//! One provider exchange. Never follow redirects, retry a dispatched request,
//! print a request, or include remote bodies in errors.
use std::{io::{self,Read,Write,BufRead,BufReader},net::{TcpStream,ToSocketAddrs},sync::{Arc,OnceLock,atomic::{AtomicUsize,Ordering}},time::{Duration,Instant}};
use crate::{wire,J,writer::{err,Outcome}};
const MAX:usize=2_000_000;
static DECODES:AtomicUsize=AtomicUsize::new(0);
fn decode_slot(size:usize)->Option<Option<Slot>>{
    if size<=32768{Some(None)}else{slot(&DECODES,3).map(Some)}
}
struct Slot(&'static AtomicUsize);
impl Drop for Slot{fn drop(&mut self){self.0.fetch_sub(1,Ordering::Relaxed);}}
fn slot(n:&'static AtomicUsize,max:usize)->Option<Slot>{
    n.try_update(Ordering::Relaxed,Ordering::Relaxed,|x|(x<max).then_some(x+1)).ok().map(|_|Slot(n))
}
fn invalid()->io::Error{io::Error::new(io::ErrorKind::InvalidData,"invalid response")}
fn deadline(t:Instant)->io::Result<Duration>{
    if wire::disconnected(){return Err(io::ErrorKind::ConnectionAborted.into())}
    t.checked_duration_since(Instant::now()).filter(|x|!x.is_zero()).ok_or_else(||io::ErrorKind::TimedOut.into())
}
fn tls()->io::Result<Arc<rustls::ClientConfig>>{
    static CFG:OnceLock<Option<Arc<rustls::ClientConfig>>>=OnceLock::new();
    CFG.get_or_init(||{
        let mut roots=rustls::RootCertStore::empty();
        roots.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
        if roots.is_empty(){return None}
        #[allow(deprecated)] // The offline build supplies the ring backend.
        let provider=Arc::new(rustls::crypto::ring::default_provider());
        Some(Arc::new(rustls::ClientConfig::builder_with_provider(provider).with_safe_default_protocol_versions().ok()?.with_root_certificates(roots).with_no_client_auth()))
    }).clone().ok_or_else(invalid)
}
struct Stream(TcpStream,Instant);
impl Stream {
    fn until(&mut self,op:impl Fn(&mut TcpStream)->io::Result<usize>)->io::Result<usize>{
        loop{
            deadline(self.1)?;
            match op(&mut self.0){
                Err(e) if matches!(e.kind(),io::ErrorKind::WouldBlock|io::ErrorKind::TimedOut)=>continue,
                result=>return result,
            }
        }
    }
}
impl Read for Stream{
    fn read(&mut self,b:&mut [u8])->io::Result<usize>{
        loop{
            deadline(self.1)?;
            match self.0.read(b){
                Err(e) if matches!(e.kind(),io::ErrorKind::WouldBlock|io::ErrorKind::TimedOut)=>continue,
                result=>return result,
            }
        }
    }
}
impl Write for Stream{
    fn write(&mut self,b:&[u8])->io::Result<usize>{self.until(|s|s.write(b))}
    fn flush(&mut self)->io::Result<()>{Ok(())}
}
fn open(host:&str,port:u16,end:Instant)->io::Result<Stream>{
    static CONNECT:AtomicUsize=AtomicUsize::new(0);
    let permit=slot(&CONNECT,24).ok_or_else(invalid)?;
    let (tx,rx)=std::sync::mpsc::sync_channel(1);
    let host=host.to_string();
    std::thread::Builder::new().spawn(move||{
        let _permit=permit;
        if let Ok(addrs)=(host.as_str(),port).to_socket_addrs(){
            for addr in addrs.take(8){
                let Some(t)=end.checked_duration_since(Instant::now())else{break};
                if let Ok(stream)=TcpStream::connect_timeout(&addr,t.min(Duration::from_secs(5))){
                    let _=tx.send(stream);break
                }
            }
        }
    })?;
    loop{
        match rx.recv_timeout(deadline(end)?.min(Duration::from_millis(100))){
            Ok(s)=>{
                let d=Some(Duration::from_millis(200));
                s.set_read_timeout(d)?;s.set_write_timeout(d)?;
                return Ok(Stream(s,end))
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected)=>return Err(io::ErrorKind::NotConnected.into()),
            Err(_)=>{}
        }
    }
}
fn line(r:&mut impl BufRead,left:&mut usize)->io::Result<String>{
    let mut b=vec![];
    let n=r.take(*left as u64).read_until(b'\n',&mut b)?;
    *left=left.saturating_sub(n);
    if !b.ends_with(b"\n"){return Err(invalid())}
    Ok(String::from_utf8_lossy(&b).trim_end().to_string())
}
fn response(reader:impl Read)->io::Result<(u16,Vec<u8>)>{
    let mut r=BufReader::new(reader);let mut room=65536;
    // Share a single framing budget across interim and final responses.
    let code=loop{
        let status=line(&mut r,&mut room)?;
        let mut s=status.split_ascii_whitespace();
        if !matches!(s.next(),Some("HTTP/1.1"|"HTTP/1.0")){return Err(invalid())}
        let code=s.next().and_then(|x|x.parse::<u16>().ok()).filter(|n|(100..600).contains(n)).ok_or_else(invalid)?;
        if code>=200{break code}
        while !line(&mut r,&mut room)?.is_empty(){}
    };
    if code>=300{return Ok((code,vec![]))}
    let mut length=None;let mut chunk=false;
    loop{
        let h=line(&mut r,&mut room)?;
        if h.is_empty(){break}
        let (k,v)=h.split_once(':').ok_or_else(invalid)?;
        if k.eq_ignore_ascii_case("Content-Length"){
            if length.is_some(){return Err(invalid())}
            length=Some(v.trim().parse().map_err(|_|invalid())?);
        }
        if k.eq_ignore_ascii_case("Transfer-Encoding"){
            if !v.trim().eq_ignore_ascii_case("chunked"){return Err(invalid())}
            chunk=true
        }
    }
    let mut b=vec![];
    if chunk&&length.is_some(){return Err(invalid())}
    if chunk||length.is_some(){
        loop{
            let n=if let Some(n)=length{n}else{
                let h=line(&mut r,&mut room)?;
                usize::from_str_radix(h.split(';').next().unwrap().trim(),16).map_err(|_|invalid())?
            };
            if n>MAX.saturating_sub(b.len()){return Err(invalid())}
            let off=b.len();b.resize(off+n,0);r.read_exact(&mut b[off..])?;
            if !chunk{break}
            if n==0{while !line(&mut r,&mut room)?.is_empty(){}break}
            let mut crlf=[0;2];r.read_exact(&mut crlf)?;if crlf!=*b"\r\n"{return Err(invalid())}
        }
    }else{
        // rustls reports an unannounced peer EOF as UnexpectedEof. Only
        // close-delimited, complete JSON can be accepted in that case.
        if let Err(e)=r.take((MAX+1) as u64).read_to_end(&mut b){
            if e.kind()!=io::ErrorKind::UnexpectedEof||b.len()>MAX{return Err(e)}
            let _guard=decode_slot(b.len()).ok_or_else(invalid)?;
            if crate::json::loads_limit(&b,120000).is_err(){return Err(e)}
        }
        if b.len()>MAX{return Err(invalid())}
    }
    Ok((code,b))
}
fn exchange(host:&str,port:u16,secure:bool,end:Instant,request:&[u8])->io::Result<(u16,Vec<u8>)>{
    let stream=open(host,port,end)?;
    fn send(mut stream:impl Read+Write,req:&[u8])->io::Result<(u16,Vec<u8>)>{
        stream.write_all(req)?;stream.flush()?;response(stream)
    }
    if !secure{return send(stream,request)}
    let name=rustls::pki_types::ServerName::try_from(host.to_string()).map_err(|_|invalid())?;
    let conn=rustls::ClientConnection::new(tls()?,name).map_err(|_|invalid())?;
    send(rustls::StreamOwned::new(conn,stream),request)
}
fn echoes(d:&J,key:&str)->bool{
    match d{
        J::Str(s)=>s.contains(key),
        J::List(items)=>items.iter().any(|a|echoes(a,key)),
        J::Dict(fields)=>fields.iter().any(|(k,a)|k.contains(key)||echoes(a,key)),
        _=>false,
    }
}
pub fn call(url:&str,body:Option<&J>,key:&str,seconds:u64,who:&str)->Outcome{
    static CALLS:AtomicUsize=AtomicUsize::new(0);
    let _permit=slot(&CALLS,24).ok_or_else(||err(503,"busy, retry later"))?;
    let bad=||err(400,"the URL must start with http:// or https://");
    let u=crate::url::urlsplit(url).map_err(|_|bad())?;
    let secure=u.scheme=="https";
    if !secure&&u.scheme!="http"||url.bytes().any(|b|!(33..127).contains(&b))||u.netloc.contains(['@','\\']){return Err(bad())}
    let (host,port)=if let Some(s)=u.netloc.strip_prefix('['){
        let (host,tail)=s.split_once(']').ok_or_else(bad)?;
        (host,if tail.is_empty(){None}else{Some(tail.strip_prefix(':').ok_or_else(bad)?)})
    }else if let Some((h,p))=u.netloc.split_once(':'){(h,Some(p))}else{(u.netloc.as_str(),None)};
    if host.is_empty(){return Err(bad())}
    let port=port.map(|s|s.parse::<u16>()).transpose().map_err(|_|bad())?.unwrap_or(if secure{443}else{80});
    let mut path=u.path;if path.is_empty(){path.push('/')}
    if !u.query.is_empty(){path.push('?');path+=&u.query}
    let method=if body.is_some(){"POST"}else{"GET"};
    let mut req=format!("{method} {path} HTTP/1.1\r\nHost: {}\r\nAccept-Encoding: identity\r\nContent-Type: application/json\r\nConnection: close\r\n",u.netloc);
    if !key.is_empty(){
        if !key.bytes().all(|b|(32..127).contains(&b)){return Err(err(400,"bad key"))}
        req+=&format!("Authorization: Bearer {key}\r\n")
    }
    if let Some(data)=body{
        let b=crate::provider::ascii(data,None);
        req+=&format!("Content-Length: {}\r\n\r\n",b.len());req+=&b
    }else{req+="\r\n"}
    let slow=||err(504,&format!("{who} took too long to answer."));
    let invalid_json=||err(502,&format!("{who} did not answer with JSON. Is the URL right?"));
    let (code,b)=exchange(host,port,secure,Instant::now()+Duration::from_secs(seconds),req.as_bytes()).map_err(|e|transport_error(who,e))?;
    match code{
        200..=299=>{
            if b.is_empty(){return Ok(obj!())}
            let _decoder=decode_slot(b.len()).ok_or_else(||err(503,"busy, retry later"))?;
            let d=crate::json::loads_limit(&b,120000).map_err(|_|invalid_json())?;
            if key.chars().take(8).count()==8&&echoes(&d,key){return Err(invalid_json())}
            Ok(d)
        }
        401|403=>Err(err(502,&format!("{who} refused the key (HTTP {code}). Check the API key."))),
        404=>Err(err(502,&format!("{who} does not know this address or model (HTTP 404). Check URL and model."))),
        409=>Err(err(409,&format!("{who} is busy with another job, try again in a minute."))),
        429=>Err(err(429,&format!("{who}: too many requests or the free quota is used up (HTTP 429)."))),
        503=>Err(err(503,&format!("{who} is not available right now (HTTP 503)."))),
        504=>Err(slow()),
        _=>Err(err(502,&format!("{who} failed (HTTP {code}).")))
    }
}

fn transport_error(who:&str,e:io::Error)->crate::writer::Response{
    let slow=||err(504,&format!("{who} took too long to answer."));
    let invalid_json=||err(502,&format!("{who} did not answer with JSON. Is the URL right?"));
    if let Some(rustls::Error::InvalidCertificate(reason))=e.get_ref().and_then(|e|e.downcast_ref::<rustls::Error>()){
        use rustls::CertificateError::*;
        let why=match reason{
            Expired|ExpiredContext{..}=>"expired",
            NotValidYet|NotValidYetContext{..}=>"not yet valid",
            UnknownIssuer=>"untrusted issuer",
            NotValidForName|NotValidForNameContext{..}=>"host name mismatch",
            Revoked=>"revoked",
            _=>"validation failed",
        };
        return err(502,&format!("{who}: TLS certificate refused ({why})."))
    }
    match e.kind(){
        io::ErrorKind::TimedOut=>slow(),
        io::ErrorKind::InvalidData=>invalid_json(),
        _=>err(502,&format!("{who} is not reachable."))
    }
}
#[test]
fn certificate_reasons(){
    use rustls::CertificateError::*;
    for (why,label) in [(Expired,"expired"),(NotValidForName,"name"),(UnknownIssuer,"issuer")]{
        let e=io::Error::new(io::ErrorKind::InvalidData,rustls::Error::InvalidCertificate(why));
        let (_,j)=transport_error("service",e);
        assert!(j["error"].s().contains("certificate")&&j["error"].s().contains(label));
    }
}
#[test]
fn tls_end_without_notify(){
    struct Cut;
    impl Read for Cut{
        fn read(&mut self,_:&mut[u8])->io::Result<usize>{Err(io::ErrorKind::UnexpectedEof.into())}
    }
    let read=|b:&[u8]|response(b.chain(Cut));
    assert!(read(b"HTTP/1.1 200 OK\r\n\r\n{}").is_ok());
    assert!(read(b"HTTP/1.1 200 OK\r\n\r\n{").is_err());
    assert!(read(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\n{}").is_err());
}
