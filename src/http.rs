//! One request per connection. An admitted body keeps its reservation through
//! parsing and rendering. File replies retain just an open descriptor.
use crate::{
    config, drawing, vault::{self, Vault, Resolver},
    wire::Clock, render::Renderer, json, text::*, url::urlsplit, J, loads,
    compact,
};
use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, LazyLock, Mutex, Condvar,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
    io::{self, Read, Write, BufRead},
    path::{Path, PathBuf},
    fs::File,
};
const CSP: &str =
    "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self' data:; connect-src 'self'; object-src 'none'; base-uri 'none'; frame-ancestors 'none'; form-action 'none'";
const FILE_CSP: &str =
    "default-src 'none'; img-src 'self' data:; style-src 'unsafe-inline'; sandbox";
const PDF_CSP: &str = "default-src 'none'; object-src 'self'";
const JSON: &str = "application/json; charset=utf-8";
pub const DEFAULT_ORIGINS: &str =
    "";
pub const READ: &[&str] =
    &["tree", "source", "canvas", "slide-text/status", "slide-text",
                "annotation", "attachment-folder", "folder-rename-preview",
                "lecture-name", "lecture-rename-preview", "rename-preview",
                "ai/tools", "ai/log", "tags", "tag", "semesters",
                "slide-concepts/stats", "slide-concepts", "courses", "course",
                "review", "search", "new", "ai-provider", "settings", "graph",
                "stats", "note"];
pub const SPACE: &[&str] =
    &["tree", "note", "graph", "search", "file", "tags", "tag", "stats",
                "new", "drawing", "slide-concepts", "slide-concepts/stats",
                "annotation", "canvas", "slide-text"];
const NOTE_BODY: usize = (10 << 20) + 4096;
const BUSY: &str = "server busy, retry later";
const OFF: &str = "read-only server (start with NOTES_APP_WRITE=1 to edit)";
const NOT_FOUND: &str = "not found";
pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}
fn date(secs: u64) -> String {
    let days = secs / 86400;
    let z = days + 719468;
    let era = z / 146097;
    let d = z % 146097;
    let y = (d - d / 1460 + d / 36524 - d / 146096) / 365;
    let day = d - (365 * y + y / 4 - y / 100);
    let m = (5 * day + 2) / 153;
    let month = (m + 2) % 12;
    let year = y + era * 400 + u64::from(month < 2);
    let wd =
        ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue",
                    "Wed"][(days % 7) as usize];
    let mon =
        ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct",
                    "Nov", "Dec"][month as usize];
    format!("{wd}, {:02} {mon} {year} {:02}:{:02}:{:02} GMT",day-(153*m+2)/5+1,secs/3600%24,secs/60%60,secs%60)
}
fn ago(s: u64) -> String {
    match s {
        0..60 => "just now".into(),
        60..3600 => format!("{} min ago",s/60),
        3600..86400 => format!("{} h ago",s/3600),
        _ => format!("{} d ago",s/86400),
    }
}
struct Snapshot {
    at: Instant,
    files: Vec<String>,
    resolver: Arc<Resolver>,
}
pub struct App {
    pub providers:crate::provider::Providers,
    pub slides:crate::slides::Worker,
    pub cfg: J,
    live:crate::preferences::Live,
    settings_stamp:Mutex<Option<(i64,i64)>>,
    pub vault: Vault,
    static_dir: PathBuf,
    origins: Vec<String>,
    cache: Mutex<Option<Snapshot>>,
    tile: Mutex<Option<(Instant, usize, Option<SystemTime>)>>,
    indexes:Mutex<std::collections::HashMap<String,Arc<Mutex<crate::index::Index>>>>,
    log: bool,
}
impl App {
    pub fn new(cfg: J, vault: Vault, root: &Path, origins: &str, log: bool)
        -> Self {
        Self {
            providers:crate::provider::Providers::new(&cfg),
            slides:Default::default(),
            settings_stamp:Mutex::new(Path::new(cfg["settings"].s()).metadata().ok().map(|m|crate::index::stamp(&m))),
            live:Default::default(),
            indexes:Mutex::new(Default::default()),
            cfg,
            vault,
            static_dir: root.join("static"),
            origins: origins.split(',').map(|s|
                                s.trim_matches(space)).filter(|s|
                            !s.is_empty()).map(String::from).collect(),
            cache: Mutex::new(None),
            tile: Mutex::new(None),
            log,
        }
    }
    pub(crate) fn index(&self,sid:&str,v:&Vault)->Arc<Mutex<crate::index::Index>>{
        let mut indexes=self.indexes.lock().unwrap_or_else(|e|e.into_inner());
        let st=if sid.is_empty(){self.cfg["reading_settings"].clone()}else{
            let sp=self.cfg["spaces"].arr().iter().find(|x|x["id"].s()==sid).unwrap();
            settings_for_space(sp["name"].s(),&v.root)
        };
        if let Some(hit)=indexes.get(sid){
            if sid.is_empty(){return hit.clone()}
            let i=hit.lock().unwrap_or_else(|e|e.into_inner());
            if i.st==st&&i.v.root==v.root{return hit.clone()}
        }
        let mut cache=self.cfg["cache_dir"].s();
        if !cache.is_empty()&&self.cfg["spaces"].arr().iter().any(|sp|vault::realpath(Path::new(cache)).starts_with(vault::realpath(Path::new(sp["path"].s())))){cache=""}
        let mut i=crate::index::Index::new(v.clone(),st,cache);
        i.slide.root=if sid.is_empty(){self.cfg["slide_cache"].s()}else{cache}.into();
        let index=Arc::new(Mutex::new(i));indexes.insert(sid.to_owned(),index.clone());index
    }
    pub(crate) fn refresh_settings(&self){
        let path=Path::new(self.cfg["settings"].s());
        if path.as_os_str().is_empty(){return}
        let mut last=self.settings_stamp.lock().unwrap_or_else(|e|e.into_inner());
        let Ok(meta)=path.symlink_metadata()else{return};
        let stamp=crate::index::stamp(&meta);
        if !meta.is_file()||*last==Some(stamp){return}
        let state=self.index("",&self.vault);
        {
            let mut i=state.lock().unwrap_or_else(|e|e.into_inner());
            let Ok(d)=crate::settings::load(path,Path::new(""))else{return};
            *last=Some(stamp);
            if d==i.st{return}
            crate::preferences::apply(&mut i,&self.cfg,&self.live,&d);
        }
        *self.cache.lock().unwrap_or_else(|e|e.into_inner())=None;
        *self.tile.lock().unwrap_or_else(|e|e.into_inner())=None;
    }
    pub(crate) fn current(&self)->(Vault,J){
        let mut v=self.vault.clone();
        let mut cfg=self.cfg.clone();
        if let Some(d)=self.live.lock().unwrap_or_else(|e|e.into_inner()).as_ref(){
            v.ignore=config::ignored(&cfg,d);cfg.set("reading_settings",d);
        }
        (v,cfg)
    }
    pub(crate) fn invalidate(&self){
        *self.cache.lock().unwrap_or_else(|e|e.into_inner())=None;
        *self.tile.lock().unwrap_or_else(|e|e.into_inner())=None;
        if let Some(idx)=self.indexes.lock().unwrap_or_else(|e|e.into_inner()).get(""){
            idx.lock().unwrap_or_else(|e|e.into_inner()).invalidate()
        }
    }
    fn snapshot(&self) -> std::sync::MutexGuard<'_, Option<Snapshot>> {
        let mut guard = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        if guard.as_ref().is_none_or(|s|
                    s.at.elapsed() >= Duration::from_secs(1)) {
            let at = Instant::now();
            let files = self.current().0.walk_files();
            let resolver = Arc::new(Resolver::new(&files));
            *guard = Some(Snapshot { at, files, resolver })
        }
        guard
    }
    fn resolver(&self) -> Arc<Resolver> {
        self.snapshot().as_ref().unwrap().resolver.clone()
    }
    fn launcher(&self) -> J {
        let mut guard = self.tile.lock().unwrap_or_else(|e| e.into_inner());
        if guard.as_ref().is_none_or(|v|
                    v.0.elapsed() >= Duration::from_secs(60)) {
            let at = Instant::now();
            let mut count = 0;
            let mut newest = None;
            for s in &self.snapshot().as_ref().unwrap().files {
                if matches!(vault::kind(s),"note"|"drawing") {
                    count += 1;
                    if let Ok(m) = self.vault.stat(s) &&
                            let Ok(t) = m.modified() {
                        newest = newest.max(Some(t))
                    }
                }
            }
            *guard = Some((at, count, newest))
        }
        let (_, n, last) = guard.unwrap();
        let mut data =
            obj!("value"=>n.to_string(),"unit"=>if n==1{"note"}else{"notes"});
        if let Some(t) = last {
            data.set("caption",
                format!("last edit {}",ago((UNIX_EPOCH+Duration::from_secs(now())).duration_since(t).unwrap_or_default().as_secs())))
        }
        data
    }
    fn host_ok(&self, h: &str) -> bool {
        let h = lower(h);
        let n =
            if h.ends_with(']') {
                &h
            } else { h.rsplit_once(':').map_or(h.as_str(), |x| x.0) };
        self.cfg["allowed_hosts"].arr().iter().any(|x|
                {
                    let s = lower(x.s().trim_matches(space));
                    x.s() == "*" || s == h || s == n
                })
    }
}
struct Permit(&'static AtomicUsize, usize);
impl Drop for Permit {
    fn drop(&mut self) { self.0.fetch_sub(self.1, Ordering::Relaxed); }
}
fn reserve(a: &'static AtomicUsize, n: usize, max: usize) -> Option<Permit> {
    a.try_update(Ordering::Relaxed, Ordering::Relaxed,
                |v|
                    v.checked_add(n).filter(|&x|
                            x <= max)).ok().map(|_| Permit(a, n))
}
static BODIES: AtomicUsize = AtomicUsize::new(0);
const SMALL:usize=64<<10;
static SMALL_BODIES:AtomicUsize=AtomicUsize::new(0);
static REPLIES:AtomicUsize=AtomicUsize::new(0);

// Independent lane for small previews. Large requests stay FIFO.
// Admission covers parsing and serialization only, never network writes.
struct Queue {
    used:usize,
    quick:usize,
    next:u64,
    waiting:std::collections::VecDeque<u64>,
}
static QUEUE: Mutex<Queue> = Mutex::new(Queue {
    used:0, quick:0, next:0, waiting:std::collections::VecDeque::new(),
});
static WAKE:Condvar=Condvar::new();
struct Work(usize);
impl Drop for Work {
    fn drop(&mut self) {
        let mut q=QUEUE.lock().unwrap_or_else(|e|e.into_inner());
        if self.0==0 { q.quick-=1 } else { q.used-=self.0 }
        WAKE.notify_all();
    }
}
fn admit(weight:usize,quick:bool)->Option<Work> {
    let deadline=Instant::now()+Duration::from_secs(10);
    let mut q=QUEUE.lock().unwrap_or_else(|e|e.into_inner());
    if quick {
        while q.quick>=2 {
            let wait=deadline.saturating_duration_since(Instant::now());
            if wait.is_zero(){return None}
            q=WAKE.wait_timeout(q,wait).unwrap_or_else(|e|e.into_inner()).0;
        }
        q.quick+=1;
        return Some(Work(0))
    }
    let ticket=q.next;
    q.next=q.next.wrapping_add(1);
    q.waiting.push_back(ticket);
    loop {
        if crate::wire::disconnected() {
            q.waiting.retain(|&n|n!=ticket);
            WAKE.notify_all();
            return None
        }
        if q.waiting.front()==Some(&ticket) && q.used+weight<=8 {
            q.waiting.pop_front();
            q.used+=weight;
            WAKE.notify_all();
            return Some(Work(weight))
        }
        let left=deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            q.waiting.retain(|&n|n!=ticket);
            WAKE.notify_all();
            return None
        }
        q=WAKE.wait_timeout(q,left.min(Duration::from_millis(100))).unwrap_or_else(|e|e.into_inner()).0;
    }
}

// Keep capacity for a full small request in every connection slot. Large
// bodies grow only after a successful read, in at most 64 KiB steps.
fn spool(r:&mut impl Read,size:usize,clock:&Clock,left:&mut usize,stage:&mut crate::disk::Upload)->io::Result<()>{
    clock.begin(Some(size));
    let mut buf=[0;65536];
    let mut start=Instant::now();
    let mut prior=size;
    while *left>0{
        let n=r.read(&mut buf[..SMALL.min(*left)])?;
        if n==0{return Err(io::ErrorKind::UnexpectedEof.into())}
        *left-=n;
        if clock.expired(){return Err(io::ErrorKind::TimedOut.into())}
        if start.elapsed().as_secs()>=10{
            if prior-*left<SMALL{return Err(io::ErrorKind::TimedOut.into())}
            prior = *left;start=Instant::now();
        }
        clock.progress();
        stage.chunk(&buf[..n])?;
    }
    Ok(())
}
fn receive(r:&mut impl Read,size:usize,clock:&Clock,left:&mut usize)->Result<(Vec<u8>,Permit),u16> {
    clock.begin(Some(size));
    let (pool,max)=if size<=SMALL {(&SMALL_BODIES,crate::wire::SLOTS*SMALL)}
        else {(&BODIES,21<<20)};
    let mut permit=Permit(pool,0);
    let mut data=Vec::new();
    let mut window=Instant::now();
    let mut start=0;
    // Large requests cannot each hold half a buffer while waiting on
    // one another. Gate them only after the first 64 KiB have arrived.
    static LARGE:AtomicUsize=AtomicUsize::new(0);
    let mut large=None;
    let mut buf=[0u8;16384];
    while *left>0 {
        let want=buf.len().min(*left);
        let n=r.read(&mut buf[..want]).map_err(|_|408u16)?;
        if clock.expired(){return Err(408)}
        if n==0{return Err(400)}
        if size>SMALL && window.elapsed()>=Duration::from_secs(10) {
            if data.len()+n-start<SMALL {return Err(408)}
            start=data.len()+n;
            window=Instant::now();
        }
        clock.progress();
        *left-=n;
        let next=(data.len()+n).next_multiple_of(SMALL).min(size);
        if next>permit.1 {
            let deadline=Instant::now()+Duration::from_secs(4);
            if size>5<<20 && next>SMALL && large.is_none(){
                loop{
                    if let Some(p)=reserve(&LARGE,1,1){large=Some(p);break}
                    if Instant::now()>=deadline{return Err(503)}
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
            let mut step=loop{
                if let Some(p)=reserve(pool,next-permit.1,max){break p}
                if Instant::now()>=deadline{return Err(503)}
                std::thread::sleep(Duration::from_millis(10));
            };
            permit.1+=step.1;
            step.1=0;
            data.reserve_exact(next-data.len());
        }
        data.extend_from_slice(&buf[..n]);
    }
    Ok((data,permit))
}

// Reuse the allocator arena for serialized large jobs. A separate
// network thread owns each body while queued and each reply while sending.
type Job=Box<dyn FnOnce()+Send>;
fn process(large:bool,work:impl FnOnce()->Reply+Send+'static)->Reply {
    if !large {
        static SMALL:LazyLock<[std::sync::mpsc::Sender<Job>;2]>=LazyLock::new(||[worker(),worker()]);
        static NEXT:AtomicUsize=AtomicUsize::new(0);
        return submit(&SMALL[NEXT.fetch_add(1,Ordering::Relaxed)%2],work);
    }
    static RENDER:LazyLock<std::sync::mpsc::Sender<Job>>=LazyLock::new(worker);
    submit(&RENDER,work)
}
fn worker()->std::sync::mpsc::Sender<Job>{
        let (tx,rx)=std::sync::mpsc::channel::<Job>();
        std::thread::Builder::new().stack_size(4<<20).spawn(move||{
            for job in rx {job()}
        }).expect("render worker");
        tx
}
fn submit(worker:&std::sync::mpsc::Sender<Job>,work:impl FnOnce()->Reply+Send+'static)->Reply{
    let (send,receive)=std::sync::mpsc::channel();
    let peer=crate::wire::peer_copy();
    let _=worker.send(Box::new(move||{
        crate::wire::set_peer(peer);
        let result=std::panic::catch_unwind(std::panic::AssertUnwindSafe(work));
        crate::wire::set_peer(None);
        if let Ok(reply)=result {let _=send.send(reply);}
    }));
    receive.recv().unwrap_or_else(|_|error(500,"request failed"))
}

fn ready(mut response:Reply)->Reply {
    // Bound retained output independently of work. Keep connection slots
    // for small replies when all 72 large file slots have been taken.
    if response.body.len()>256<<10 {
        let bytes=response.body.len().max(2<<20);
        if bytes>32<<20 {return error(413,"response too large")}
        let end=Instant::now()+Duration::from_secs(10);
        let held=loop {
            if let Some(p)=reserve(&REPLIES,bytes,32<<20){break p}
            if Instant::now()>=end || crate::wire::disconnected(){return error(503,BUSY)}
            std::thread::sleep(Duration::from_millis(20));
        };
        response.permit=Some(held);
    }
    response
}
static DOWNLOADS: AtomicUsize = AtomicUsize::new(0);
static MIME: LazyLock<J> =
    LazyLock::new(|| loads(include_bytes!("mime.json")).unwrap());
fn mime(name: &str, attachment: bool) -> String {
    let (base, ext) = splitext(name);
    let mut s = name.to_string();
    if let Some(v) = MIME[1].get(&lower(ext)) {
        s = format!("{base}{}",v.s())
    }
    let (base, mut ext) = splitext(&s);
    if MIME[2].get(ext).is_some() { ext = splitext(base).1 }
    let mut typ =
        MIME[0].get(&lower(ext)).map_or("application/octet-stream", J::s);
    if attachment &&
            matches!(typ,"text/html"|"application/xhtml+xml"|"text/xml"|"application/xml"|"text/javascript"|"application/javascript")
        {
        typ = "text/plain"
    }
    if typ.starts_with("text/") ||
            !attachment &&
                matches!(typ,"application/javascript"|"application/manifest+json")
        {
        format!("{typ}; charset=utf-8")
    } else { typ.into() }
}
fn gzip(bytes: &[u8]) -> Vec<u8> {
    let mut out = vec![31,139,8,0,0,0,0,0,0,255];
    out.extend(miniz_oxide::deflate::compress_to_vec(bytes, 5));
    let mut crc = !0u32;
    for b in bytes {
        crc ^= u32::from(*b);
        for _ in 0..8 {
            crc = crc >> 1 ^ (0xedb88320 & 0u32.wrapping_sub(crc & 1))
        }
    }
    out.extend((!crc).to_le_bytes());
    out.extend((bytes.len() as u32).to_le_bytes());
    out
}
struct Reply {
    code: u16,
    body: Vec<u8>,
    file: Option<(File, u64)>,
    kind: String,
    extra: String,
    csp: &'static str,
    permit: Option<Permit>,
}
fn json(code:u16,value:J)->Reply {json_ref(code,&value)}
fn json_ref(code:u16,value:&J)->Reply {
    if code==200 && value.wire_len()>32<<20 {return error(413,"response too large")}
    Reply {
        code,
        body: compact(value).into_bytes(),
        file: None,
        kind: JSON.into(),
        extra: "Cache-Control: no-store\r\nVary: Accept-Encoding\r\n".into(),
        csp: CSP,
        permit: None,
    }
}
fn error(status: u16, msg: &str) -> Reply { json(status, obj!("error"=>msg)) }
fn reason(code: u16) -> &'static str {
    match code {
        200 => "OK",
        302 => "Found",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        409 => "Conflict",
        413 => "Content Too Large",
        414 => "URI Too Long",
        415 => "Unsupported Media Type",
        421 => "Misdirected Request",
        431 => "Request Header Fields Too Large",
        503 => "Service Unavailable",
        505 => "HTTP Version Not Supported",
        _ => "Internal Server Error",
    }
}
impl Reply {
    fn send(mut self, mut w: impl Write, head: bool, pack: bool)
        -> io::Result<()> {
        if self.body.len()>256<<10 {crate::wire::reply_timeout()}
        if pack && self.body.len() > 8192 && self.kind == JSON {
            self.body = gzip(&self.body);
            self.extra += "Content-Encoding: gzip\r\n"
        }
        let size = self.file.as_ref().map_or(self.body.len() as u64, |x| x.1);
        let mut h =
            format!("HTTP/1.0 {} {}\r\nServer: notes-app\r\nDate: {}\r\n",self.code,reason(self.code),date(now()));
        if self.code == 302 {
            h += &self.extra;
            h += "Content-Length: 0\r\n"
        } else {
            h +=
                &format!("Content-Type: {}\r\nContent-Length: {size}\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nCross-Origin-Opener-Policy: same-origin\r\n",self.kind);
            if self.csp == CSP { h += &self.extra }
            h += &format!("Content-Security-Policy: {}\r\n",self.csp);
            if self.csp != CSP { h += &self.extra }
            if self.code == 503 && (self.body == br#"{"error":"vault busy, retry later"}"# ||
                    self.body == br#"{"error":"server busy, retry later"}"#) {
                h += "Retry-After: 1\r\n"
            }
        }
        h += "\r\n";
        let mut buf = h.into_bytes();
        if !head && self.body.len() < 16384 { buf.extend(&self.body) }
        w.write_all(&buf)?;
        if !head {
            if self.body.len() >= 16384 { w.write_all(&self.body)? }
            if let Some((mut f, mut left)) = self.file {
                let mut b = [0; 16384];
                while left > 0 {
                    let n = f.read(&mut b[..left.min(16384) as usize])?;
                    if n == 0 { break }
                    w.write_all(&b[..n])?;
                    left -= n as u64
                }
            }
        }
        w.flush()
    }
}
fn file(f: File, name: &str, attachment: bool, cache: &str, head: bool)
    -> Reply {
    let Ok(m) = f.metadata() else { return error(404, NOT_FOUND) };
    if !m.is_file() { return error(404, NOT_FOUND) }
    let size = m.len();
    let permit =
        if size > 512 << 10 && !head {
            let Some(p) =
                reserve(&DOWNLOADS, 1, 72) else { return error(503, BUSY) };
            Some(p)
        } else { None };
    let kind = mime(name, attachment);
    let csp =
        if !attachment {
            CSP
        } else if kind == "application/pdf" { PDF_CSP } else { FILE_CSP };
    Reply {
        code: 200,
        body: vec![],
        kind,
        extra: format!("Cache-Control: {cache}\r\n"),
        csp,
        file: Some((f, size)),
        permit,
    }
}
fn static_file(app: &App, s: &str, head: bool) -> Reply {
    if s.contains(['\\', '\0']) ||
            s.split('/').any(|x| matches!(x,""|"."|"..")) {
        return error(404, NOT_FOUND)
    }
    let Ok(p) =
        app.static_dir.join(s).canonicalize() else {
            return error(404, NOT_FOUND)
        };
    if !p.starts_with(&app.static_dir) { return error(404, NOT_FOUND) }
    let Ok(f) =
        vault::checked_open(&app.static_dir,
            &p) else { return error(404, NOT_FOUND) };
    file(f, p.file_name().and_then(|x| x.to_str()).unwrap_or(""), false,
        if s.starts_with("vendor/") {
            "public, max-age=86400"
        } else { "no-cache" }, head)
}


fn param(q: &str, key: &str, blank: bool) -> String {
    for kv in q.split('&') {
        let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
        if (blank || !v.is_empty()) && unquote(&k.replace('+', " ")) == key {
            return unquote(&v.replace('+', " "))
        }
    }
    String::new()
}
fn settings_for_space(name:&str,p:&Path)->J{
    crate::settings::validate(&config::derived(name,p)).unwrap_or_default()
}
struct Request {
    method: String,
    target: String,
    headers: Vec<(String, String)>,
}
impl Request {
    fn h(&self, key: &str) -> &str {
        self.headers.iter().find(|(k, _)|
                    k.eq_ignore_ascii_case(key)).map_or("", |x| x.1.as_str())
    }
    fn size(&self) -> Option<usize> {
        let s = self.h("content-length").trim_matches(space);
        let d = s.strip_prefix('+').unwrap_or(s);
        if d.split('_').any(|x|
                    x.is_empty() || !x.bytes().all(|c| c.is_ascii_digit())) {
            return None
        }
        d.replace('_', "").parse().ok()
    }
    fn route(&self, app: &App, r: &mut impl Read, clock: &Clock,
        left: &mut usize) -> Reply {
        let Some(_active)=crate::shutdown::begin()else{return error(503,BUSY)};
        app.refresh_settings();
        let get = matches!(&*self.method,"GET"|"HEAD");
        let head = self.method == "HEAD";
        let refused = || error(405, "read-only");
        if matches!(&*self.method,"DELETE"|"PATCH") { return refused() }
        if !get && !matches!(&*self.method,"POST"|"PUT") {
            return refused()
        }
        let bad_host = || error(421, "host not allowed");
        if get && !app.host_ok(self.h("host")) { return bad_host() }
        let Ok(url) =
            urlsplit(&self.target) else { return error(400, "invalid URL") };
        let path = url.path.as_str();
        let q = |k:&str| param(&url.query, k, get);
        let api = path.strip_prefix("/api/").unwrap_or("");
        let sid = q("space");
        let mut space_vault = None;
        if !sid.is_empty() && (!get || path.starts_with("/api/")) {
            let Some(sp) =
                app.cfg["spaces"].arr().iter().find(|s|
                        s["id"].s() ==
                            sid) else { return error(404, "unknown space") };
            let name = sp["name"].s();
            if !get { return error(403, &format!("{name} is read-only")) }
            if !SPACE.contains(&api) {
                return error(403,
                        &format!("not available in {name} (read-only)"))
            }
            if let Some(msg) = config::problem(sp) { return error(503, &msg) }
            let p = Path::new(sp["path"].s());
            let real = vault::realpath(p);
            if app.vault.root.starts_with(&real) {
                return error(403, "invalid space root")
            }
            let settings = config::derived(name, p);
            match Vault::new(p, &config::ignored(&J::Null, &settings)) {
                Ok(v) => space_vault = Some(v),
                Err(e) => return error(503, &e),
            }
        }
        if get {
            let active=app.current().0;
            let v = space_vault.as_ref().unwrap_or(&active);
            return match path {
                    "/" | "/index.html" => static_file(app, "index.html", head),
                    "/sw.js" => static_file(app, "sw.js", head),
                    "/ask" => {
                        let term = q("q");
                        let mut reply = json(302, J::Null);
                        reply.body.clear();
                        let tail =
                            if term.is_empty() {
                                String::new()
                            } else { format!("?q={}",quote(&term,"")) };
                        reply.extra = format!("Location: /#/ask{tail}\r\n");
                        reply
                    }
                    "/launcher-status" => {
                        let mut reply = json(200, app.launcher());
                        reply.extra =
                            "Cache-Control: no-store\r\nVary: Origin\r\n".into();
                        let origin = self.h("origin");
                        if app.origins.iter().any(|s| s == origin) {
                            reply.extra +=
                                &format!("Access-Control-Allow-Origin: {origin}\r\n")
                        }
                        reply
                    }
                    "/api/file" =>
                        match v.open_named(&q("path")) {
                            Ok((f, name)) =>
                                file(f, &name, true, "private, no-cache", head),
                            Err(_) => error(404, NOT_FOUND),
                        },
                    "/api/drawing" => {
                        let rel = q("path");
                        if v.normalize(&rel).is_err() {
                            return error(404, NOT_FOUND)
                        }
                        if !lower(&rel).ends_with(".excalidraw.md") {
                            return error(400, "not an Excalidraw drawing")
                        }
                        let Ok(f)=v.open(&rel) else {return error(404,NOT_FOUND)};
                        let size=f.metadata().map_or(u64::MAX,|m|m.len());
                        let weight=if size<=32768 {1} else if size<=262144 {2} else {8};
                        let Some(_work)=admit(weight,false) else {return error(503,BUSY)};
                        let resolver =
                            if space_vault.is_some() {
                                Arc::new(Resolver::new(&v.walk_files()))
                            } else { app.resolver() };
                        process(weight==8,move||{
                        let text =
                            match Vault::read_opened(f) {
                                Ok(t) => t,
                                Err(e) if e == "file too large" => return error(413, &e),
                                Err(_) => return error(404, NOT_FOUND),
                            };
                        let mut d = drawing::parse(&text);

                        let mut files = obj!();
                        for (id, x) in d["files"].fields() {
                            files.set(id, resolver.resolve(x.s(), &rel))
                        }
                        d.set("files", files);
                        d.set("path", rel);
                        ready(json(200,d))
                        })
                    }
                    _ if path.starts_with("/static/") =>
                        static_file(app, &unquote(&path[8..]), head),
                    _ if api=="ai-provider"=>json(200,app.providers.get().public()),
                    _ if api=="slide-text/status"=>json(200,app.slides.status(&app.cfg,&app.providers.get())),
                    _ if crate::reading::ROUTES.contains(&api)=>{
                        let state=app.index(&sid,v);
                        static READS:LazyLock<std::sync::mpsc::Sender<Job>>=LazyLock::new(worker);
                        let mut cfg=app.cfg.clone();
                        cfg.set("diagram_enabled",app.providers.get().on());
                        let api=api.to_string();
                        ready(submit(&READS,move||{
                        if crate::wire::disconnected(){return error(408,"client disconnected")}
                        let q=|k:&str|param(&url.query,k,true);
                        let mut i=state.lock().unwrap_or_else(|e|e.into_inner());
                        let has_path=url.query.split('&').any(|pair|unquote(pair.split('=').next().unwrap_or(""))=="path");
                        if api=="graph" && !has_path {
                            i.build();
                            let reply=json_ref(200,&i.graph);
                            drop(i);return reply
                        }
                        let reply=match crate::reading::handle(&mut i,&cfg,&sid,&api,q,has_path){
                            Ok(d)=>json(200,d),
                            Err(e)=>match e.as_str(){
                                "bad path"|"absolute path"|"bad path component"|"hidden path"|"ignored path"|"outside vault"|"file changed during open"|"not found"=>error(404,NOT_FOUND),
                                "no such course (Settings > Subjects)"|"not a note"|"no text known for this PDF"=>error(404,&e),
                                "file too large"|"Markdown is too complex"|"rendered note too large"|"heading metadata too large"=>error(413,&e),
                                _=>error(400,&e)
                            }
                        };
                        drop(i);reply
                        }))
                    }
                    _ if api=="ai/log"&&q("limit").chars().all(digit)&&q("limit").chars().any(|x|decimal(x).is_none())=>error(400,"invalid limit"),
                    _ if api=="ai/tools"=>json(200,obj!("tools"=>crate::ai::tools(app),"writable"=>&app.cfg["writable"])),
                    _ if api=="ai/log"=>{
                        let n=q("limit");
                        let count=if n.is_empty()||!n.chars().all(digit){50}else{n.chars().fold(0usize,|n,c|(n*10+decimal(c).unwrap_or_default() as usize).min(500))};
                        json(200,crate::audit::recent(v,&app.cfg,count))
                    }
                    _ => error(404, NOT_FOUND),
                }
        }
        let put = self.method == "PUT";
        let upload = api == "attachments";
        let max =
            if put {
                if api != "settings" { return refused() }
                if !app.cfg["writable"].yes(){return error(403,OFF)}
                65536
            } else {
                if api == "diagram/describe" && !app.providers.get().on()
                    {
                    return error(404, "AI is off (Settings > AI)")
                }
                if matches!(api,"ai-provider/save"|"ai-provider/models"|"ai-provider/test")
                        && !app.cfg["settings"].truth() {
                    return error(403,
                            "no settings file here (NOTES_APP_SETTINGS)")
                }
                let max =
                    match api {
                        "ask" | "ai-provider/save" | "ai-provider/models" |
                            "ai-provider/test" | "diagram/describe" => 65536,
                        "review/grade" => 4096,
                        "canvas/save" | "canvas/save-copy" | "canvas/create" |
                            "canvas/copy-notes" | "slide-text" => 20 << 20,
                        "attachments" =>
                            app.cfg["max_upload_mb"].i().max(0).saturating_mul(1 << 20)
                                as usize,
                        "render" | "ai/call" | "notes/save" | "notes/create" |
                            "notes/delete" | "notes/rename" | "lectures/rename" |
                            "annotations/save" | "folders/rename" => NOTE_BODY,
                        _ => return refused(),
                    };
                if !matches!(api,"render"|"ask"|"ai/call") &&
                        !app.cfg["writable"].yes() {
                    return error(403, OFF)
                }
                max
            };
        if !app.host_ok(self.h("host")) { return bad_host() }
        let typ =
            self.h("content-type").split(';').next().unwrap().trim_matches(space);
        if !upload && typ != "application/json" {
            return error(415, "application/json required")
        }
        let origin = self.h("origin");
        if !origin.is_empty() &&
                urlsplit(origin).ok().is_none_or(|u|
                        lower(&u.netloc) != lower(self.h("host"))) {
            return error(403, "cross-origin request refused")
        }
        if upload {
            let typ = lower(typ);
            if !matches!(typ.as_str(),"application/pdf"|"image/png"|"image/jpeg"|"image/webp")
                {
                return error(415, "PDF, PNG, JPEG or WebP expected")
            }
            let name = q("name");
            let replace = q("replace");
            let name =
                if name.is_empty() { basename(&replace) } else { &name };
            let expect =
                match lower(splitext(name).1).as_str() {
                    ".pdf" => "application/pdf",
                    ".png" => "image/png",
                    ".jpeg" | ".jpg" => "image/jpeg",
                    ".webp" => "image/webp",
                    _ => "",
                };
            if expect != typ {
                return error(400, "file name and type do not match")
            }
        }
        let Some(size) =
            self.size().filter(|&n|
                    n > 0 &&
                        n <=
                            max) else {
                return error(413,
                        if upload {
                            "file missing or too large"
                        } else { "body missing or too large" })
            };
        if upload {
            let (vault,cfg)=app.current();
            let result=crate::attachments::upload(&vault,&cfg,q,r,clock,left);
            if let Ok(d)=&result{
                app.invalidate();
                if d["path"].s().to_ascii_lowercase().ends_with(".pdf"){app.slides.poke()}
            }
            return match result{Ok(d)=>json(200,d),Err((code,d))=>json(code,d)}
        }
        let mut stage=None;
        let (data,permit)=if (api.starts_with("canvas/")||api=="slide-text")&&size>5<<20{
            let mut tmp=match crate::disk::Upload::new(&app.vault,&crate::writer::protected(&app.cfg)){
                Ok(tmp)=>tmp,Err(e)=>return error(500,&format!("cannot spool request: {e}")),
            };
            if let Err(e)=spool(r,size,clock,left,&mut tmp){
                return match e.kind(){
                    io::ErrorKind::UnexpectedEof=>error(400,"incomplete request body"),
                    io::ErrorKind::TimedOut=>error(408,"request timed out"),
                    _=>error(500,&format!("spooling request failed: {e}")),
                }
            }
            stage=Some(tmp);
            (vec![],Permit(&BODIES,0))
        }else{match receive(r,size,clock,left) {
            Ok(pair)=>pair,
            Err(503)=>return error(503,BUSY),
            Err(408)=>return error(408,"request timed out"),
            Err(_)=>return error(400,"incomplete request body"),
        }};
        if matches!(api,"ai-provider/save"|"ai-provider/test"|"ai-provider/models"|"ask"|"diagram/describe"|"ai/call"){
            let body=match loads(&data){
                Ok(d@J::Dict(_))=>d,
                Ok(_)=>return error(400,"JSON object expected"),
                Err(json::Error::TooDeep)=>return error(400,"JSON nested too deeply"),
                Err(json::Error::Surrogate)=>return error(400,"unpaired surrogate in JSON"),
                Err(_)=>return error(400,"invalid JSON"),
            };
            drop(data);drop(permit);
            if crate::wire::disconnected(){return error(408,"client disconnected")}
            let result=match api{
                "ai/call"=>{
                    let client=body["client"].s();
                    let client=if client.trim_matches(space).is_empty(){"http"}else{client};
                    crate::ai::call(app,&crate::mcp::name(body.get("tool")),&body["arguments"],client).map(|d|obj!("result"=>d))
                }
                "ask"=>crate::ask::ask(app,&app.providers.get(),&body),
                "diagram/describe"=>app.providers.get().diagram(&body),
                _=>app.providers.handle(&app.cfg,api,&body),
            };
            return match result{Ok(d)=>json(200,d),Err((n,e))=>json(n,e)}
        }
        let weight=if size<=8192 {1} else if size<=32768 {2} else {8};
        if crate::wire::disconnected(){return error(408,"client disconnected")}

        let preview=api=="render";
        let (vault,current)=app.current();
        let live=app.live.clone();
        let resolver=preview.then(||app.resolver());
        let board=matches!(api,"canvas/save"|"canvas/save-copy"|"canvas/create"|"canvas/copy-notes");
        let indexed=board||matches!(api,"review/grade"|"settings"|"slide-text"|"notes/rename"|"lectures/rename"|"folders/rename");
        let idx=indexed.then(||app.index("",&vault));
        let writing=indexed||matches!(api,"annotations/save"|"notes/save"|"notes/create"|"notes/delete");
        let cfg=writing.then_some(current);
        let route=api.to_owned();
        let _large=if weight==8{
            let Some(w)=admit(weight,false)else{return error(503,BUSY)};
            Some(w)
        }else{None};
        let queued=Instant::now();
        let work=move||{
        if writing&&queued.elapsed()>=Duration::from_secs(5){return error(503,BUSY)}
        let _work=if weight==8||writing{None}else{
            let Some(w)=admit(weight,size<=32768)else{return error(503,BUSY)};
            Some(w)
        };
        if crate::wire::disconnected(){return error(408,"client disconnected")}
        let data=if let Some(tmp)=stage{
            match tmp.bytes(size){Ok(b)=>b,Err(e)=>return error(500,&format!("cannot read staged request: {e}"))}
        }else{data};
        let body =
            match if board{json::loads_limit(&data,1_800_000)}else{loads(&data)} {
                Ok(x @ J::Dict(_)) => x,
                Ok(_) => return error(400, "JSON object expected"),
                Err(json::Error::TooDeep) =>
                    return error(400, "JSON nested too deeply"),
                Err(json::Error::Surrogate) =>
                    return error(400, "unpaired surrogate in JSON"),
                Err(_) => return error(400, "invalid JSON"),
            };
        drop(data);
        drop(permit);
        if let Some(cfg)=cfg {
            let result=if let Some(idx)=idx{
                let spaces=crate::writer::protected(&cfg);
                let hold=match crate::disk::lock(&vault,&spaces){
                    Ok(h)=>h,Err(e)=>{let (code,d)=crate::writer::failure(e);return json(code,d)}
                };
                let mut i=idx.lock().unwrap_or_else(|e|e.into_inner());
                match route.as_str(){
                    "notes/rename"|"lectures/rename"|"folders/rename"=>crate::rename::apply(&mut i,&cfg,&live,&route,&body,hold),
                    "review/grade"=>crate::study::grade(&mut i,&cfg,&body,hold),
                    "settings"=>crate::preferences::save(&mut i,&cfg,&live,&body,hold),
                    "slide-text"=>crate::preferences::put(&mut i,&cfg,&body,hold),
                    _=>crate::board::handle(&mut i,&cfg,&route,body,hold),
                }
            }else{match route.as_str(){
                "annotations/save"=>crate::attachments::annotation(&vault,&cfg,&body),
                _=>crate::writer::notes(&vault,&cfg,&route,&body,None),
            }};
            return match result{
                Ok(d)=>json(200,d),Err((code,d))=>json(code,d),
            }
        }
        let Some(resolver)=resolver else { return refused() };
        let path =
            if !body["path"].truth() {
                "Untitled.md"
            } else if matches!(body["path"],J::Str(_)) {
                body["path"].s()
            } else { return error(400, "path and text must be strings") };
        let J::Str(s) =
            &body["text"] else {
                return error(400, "path and text must be strings")
            };
        if path.len() > 4096 || vault.normalize(path).is_err() { return error(404, NOT_FOUND) }
        let renderer =
            Renderer {
                resolver: &resolver,
                vault: Some(&vault),
                query: "",
            };
        match renderer.render(s, path) {
                Ok(mut d) => {
                    if let J::Dict(ref mut a) = d {
                        a.retain(|(k, _)|
                                matches!(k.as_str(),"html"|"headings"|"unresolved"))
                    }
                    json(200, d)
                }
                Err(msg) => error(413, msg),
            }
        };
        let response=if writing{
            static WRITERS:LazyLock<[std::sync::mpsc::Sender<Job>;2]>=LazyLock::new(||[worker(),worker()]);
            submit(&WRITERS[usize::from(weight==8)],work)
        }else{process(weight==8,work)};
        if writing&&api!="review/grade"&&(response.code==200 || response.code==500) {
            app.invalidate();
        }
        ready(response)
    }
}
fn read_head(r: &mut impl BufRead, req: &mut Request)
    -> std::result::Result<(), (u16, &'static str)> {
    let mut total = 0;
    loop {
        let mut line = vec![];
        let n =
            r.take(65537).read_until(b'\n',
                        &mut line).map_err(|_| (408, "request timed out"))?;
        if n == 0 { return Err((400, "incomplete request")) }
        total += n;
        if n > 65536 || total > 131072 || req.headers.len() > 99 {
            return Err((431, "headers too large"))
        }
        let line: String = line.into_iter().map(char::from).collect();
        let line = line.trim_end_matches(['\r', '\n']);
        if req.method.is_empty() {
            let parts: Vec<_> = line.split_whitespace().collect();
            if parts.first() == Some(&"HEAD") { req.method = "HEAD".into() }
            let [method, target, version] =
                parts[..] else { return Err((400, "bad request")) };
            if !matches!(version,"HTTP/1.1"|"HTTP/1.0") {
                return Err((400, "bad HTTP version"))
            }
            req.method = method.into();
            req.target =
                if target.starts_with("//") {
                    format!("/{}",target.trim_start_matches('/'))
                } else { target.into() };
        } else if line.is_empty() {
            break
        } else {
            let Some((k, v)) =
                line.split_once(':') else { return Err((400, "bad header")) };
            if k.is_empty() || k.contains(char::is_whitespace) {
                return Err((400, "bad header"))
            }
            let v = v.trim_start_matches([' ', '\t']);
            if k.eq_ignore_ascii_case("transfer-encoding") ||
                    k.eq_ignore_ascii_case("content-length") &&
                        req.headers.iter().any(|(key, val)|
                                key.eq_ignore_ascii_case(k) && val != v) {
                return Err((400, "ambiguous request framing"))
            }
            req.headers.push((k.into(), v.into()))
        }
    }
    Ok(())
}
pub fn serve(app: &App, mut r: impl BufRead, w: impl Write, clock: &Clock)
    -> io::Result<usize> {
    let mut req =
        Request {
            method: String::new(),
            target: String::new(),
            headers: vec![],
        };
    clock.begin(None);
    let head = read_head(&mut r, &mut req);
    let mut left = req.size().unwrap_or(0);
    let reply =
        match head {
            Err((status, msg)) => error(status, msg),
            Ok(()) if clock.expired() => error(408, "request timed out"),
            Ok(()) =>
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(||
                                req.route(app, &mut r, clock,
                                    &mut left))).unwrap_or_else(|_|
                        error(500, "request failed")),
        };
    if app.log {
        eprintln!("{} {} -> {}",req.method,req.target.split('?').next().unwrap_or(""),reply.code)
    }
    reply.send(w, req.method == "HEAD",
            req.h("accept-encoding").contains("gzip"))?;
    Ok(left)
}


#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn launcher_cache_counts_once() {
        let dir =
            std::env::temp_dir().join(format!("lectaria-cache-{}",std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let v = Vault::new(&dir, &[]).unwrap();
        let app = App::new(obj!(), v, &dir, DEFAULT_ORIGINS, false);
        assert_eq!(app.launcher(),obj!("value"=>"0","unit"=>"notes"));
        std::fs::write(dir.join("new.md"), "x").unwrap();
        std::fs::write(dir.join("new.sync-conflict-1.md"), "x").unwrap();
        *app.cache.lock().unwrap() = None;
        for _ in 0..20 { assert_eq!(app.launcher()["value"].s(),"0") }
        assert!(app.cache.lock().unwrap().is_none());
        app.tile.lock().unwrap().as_mut().unwrap().0 -=
            Duration::from_secs(60);
        assert_eq!(app.launcher()["unit"].s(),"note");
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn one_write_and_no_head_body() {
        struct Writes(Vec<Vec<u8>>);
        impl Write for Writes {
            fn write(&mut self, b: &[u8]) -> io::Result<usize> {
                self.0.push(b.to_vec());
                Ok(b.len())
            }
            fn flush(&mut self) -> io::Result<()> { Ok(()) }
        }
        for head in [true, false] {
            let mut w = Writes(vec![]);
            error(404, NOT_FOUND).send(&mut w, head, false).unwrap();
            assert_eq!(w.0.len(),1);
            assert_eq!(w.0[0].ends_with(b"\r\n\r\n"),head);
        }
    }
    #[test]
    fn boundaries() {
        assert_eq!(date(0),"Thu, 01 Jan 1970 00:00:00 GMT");
        for (s, v) in
            [(0, "just now"), (59, "just now"), (60, "1 min ago"),
                    (3599, "59 min ago"), (3600, "1 h ago"),
                    (259200, "3 d ago")] {
            assert_eq!(ago(s),v)
        }
        for ext in ["html", "xml", "js", "xhtml", "mjs"] {
            assert_eq!(mime(&format!("a.{ext}"),true),"text/plain; charset=utf-8")
        }
    }
}

