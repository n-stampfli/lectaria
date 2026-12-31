//! Tool front-end. Only pinned file handles reach Poppler or Tesseract.
use crate::{J,diagram::{self,attr},text::*};
use std::{fs::File,io::{self,Read,Seek},os::unix::{io::AsRawFd,process::CommandExt},path::Path,process::{Child,Command,Stdio},time::{Duration,Instant},thread};

const MAX:u64=16<<20;
pub fn file_arg(f:&File)->String{format!("/proc/{}/fd/{}",std::process::id(),f.as_raw_fd())}
fn reap(p:&mut Child){
    let end=Instant::now()+Duration::from_secs(1);
    while Instant::now()<end{
        if !matches!(p.try_wait(),Ok(None)){return}
        thread::sleep(Duration::from_millis(5))
    }
    let _=p.kill();let _=p.try_wait();
}
fn invoke(program:&str,args:&[&str],limit:Duration)->io::Result<File>{
    if crate::shutdown::stopping(){return Err(io::ErrorKind::Interrupted.into())}
    let mut out=crate::disk::scratch()?;
    let output=out.try_clone()?;
    // Create the group before starting the tool. No tool can outlive the
    // server in the gap between the two spawns. The watcher alone reads the
    // lifetime pipe. EOF also covers an abrupt server exit. kill is a shell
    // builtin directed at the watcher's own process group.
    let mut watch=Command::new("/bin/sh").args(["-c","read -r x; kill -KILL 0"])
        .env_clear().env("PATH","").process_group(0)
        .stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
    let mut cmd=Command::new("/usr/bin/nice");
    // File limits in 512-byte units, address limit in KiB (dash).
    let vm=if program=="/usr/bin/tesseract"{"393216"}else{"196608"};
    cmd.args(["-n","19","/bin/sh","-c",r#"ulimit -c 0 && ulimit -f 32768 && ulimit -v "$1" && shift && exec "$@""#,"ocr",vm,program])
        .args(args).process_group(watch.id() as i32).stdin(Stdio::null()).stdout(output).stderr(Stdio::null())
        .env_clear().env("PATH","/usr/bin:/bin").env("LC_ALL","C.UTF-8")
        .env("HOME",std::env::temp_dir()).env("TMPDIR",std::env::temp_dir()).env("OMP_THREAD_LIMIT","1");
    let mut tool=match cmd.spawn(){
        Ok(p)=>p,
        Err(e)=>{drop(watch.stdin.take());reap(&mut watch);return Err(e)}
    };
    let start=Instant::now();
    let result=loop{
        if crate::shutdown::stopping(){break Err(io::ErrorKind::Interrupted.into())}
        match tool.try_wait(){
            Err(e)=>break Err(e),
            Ok(Some(s)) if s.success()=>break Ok(()),
            Ok(Some(_))=>break Err(io::Error::other("slide tool failed")),
            Ok(None)=>{}
        }
        if start.elapsed()>=limit{break Err(io::Error::new(io::ErrorKind::TimedOut,"slide tool timed out"))}
        thread::sleep(Duration::from_millis(10));
    };
    drop(watch.stdin.take());
    reap(&mut watch);reap(&mut tool);
    result?;
    if out.metadata()?.len()>=MAX{return Err(io::Error::other("slide output too large"))}
    out.rewind()?;
    Ok(out)
}
fn run(tool:&str,args:&[&str])->io::Result<File>{
    // Language discovery and image recognition share this process-wide slot.
    static TESSERACT:std::sync::Mutex<()>=std::sync::Mutex::new(());
    let _slot=(tool=="tesseract").then(||TESSERACT.lock().unwrap_or_else(|e|e.into_inner()));
    invoke(&format!("/usr/bin/{tool}"),args,Duration::from_secs(120))
}
fn bytes(mut f:File)->io::Result<Vec<u8>>{
    let mut out=vec![];(&mut f).take(MAX).read_to_end(&mut out)?;
    if out.is_empty(){return Err(io::Error::other("empty slide output"))}
    Ok(out)
}
fn text(f:File)->io::Result<String>{
    String::from_utf8(bytes(f)?).map_err(|_|io::Error::other("invalid UTF-8 in slide output"))
}
pub fn installed(tool:&str)->bool{Path::new("/usr/bin").join(tool).is_file()}
pub fn langs()->String{
    if !installed("tesseract"){return String::new()}
    let s=run("tesseract",&["--list-langs"]).and_then(text).unwrap_or_default();
    ["deu","eng"].into_iter().filter(|l|s.lines().any(|x|x.trim()==*l)).collect::<Vec<_>>().join("+")
}
pub fn count(path:&str)->io::Result<usize>{
    let info=text(run("pdfinfo",&[path])?)?;
    page_count(&info)
}
pub fn page_count(info:&str)->io::Result<usize>{
    let n=info.lines().find_map(|l|l.strip_prefix("Pages:")?.trim().parse::<usize>().ok()).filter(|n|*n>0)
        .ok_or_else(||io::Error::other("invalid PDF page count"))?;
    Ok(n.min(300))
}
fn round(x:f64)->f64{format!("{x:.1}").parse().unwrap_or_default()}
fn size(x:f64)->i64{x.round_ties_even() as i64}
fn line(t:&str,x:f64,y:f64,w:f64,h:f64)->J{
    obj!("t"=>t.chars().take(300).collect::<String>(),"x"=>round(x),"y"=>round(y),"w"=>round(w),"h"=>round(h))
}
fn clean(t:&str)->String{
    let mut left=t;let mut s=String::new();
    while let Some((a,tail))=left.split_once('&'){
        s.push_str(a);
        if let Some((id,end))=tail.get(..tail.floor_char_boundary(tail.len().min(32))).and_then(|v|v.split_once(';')){
            let _=end;
            if let Some(c)=match id{
                "lt"=>Some('<'),"gt"=>Some('>'),"amp"=>Some('&'),"quot"=>Some('"'),"apos"=>Some('\''),
                _=>id.strip_prefix("#x").and_then(|v|u32::from_str_radix(v,16).ok()).or_else(||id.strip_prefix('#')?.parse().ok()).and_then(char::from_u32)
            }{s.push(c);left=&tail[id.len()+1..];continue}
        }
        s.push('&');left=tail
    }
    s.push_str(left);s.trim_matches(space).to_owned()
}
pub fn layer(s:&str)->io::Result<J>{
    let invalid=||io::Error::other("invalid bbox output");
    let page=s.split_once("<page ").and_then(|a|a.1.split_once('>')).ok_or_else(invalid)?.0;
    let num=|x:&str,k:&str|attr(x,k).parse::<f64>().ok().filter(|v|v.is_finite()).ok_or_else(invalid);
    let w=num(page,"width")?;let h=num(page,"height")?;
    let scale=if w==0.{1.}else{1600./w};
    let mut lines=vec![];
    for t in s.split("<line ").skip(1){
        let Some((head,body))=t.split_once('>')else{continue};
        let Some((body,_))=body.split_once("</line>")else{continue};
        let t=body.split("<word").skip(1).filter_map(|v|Some(clean(v.split_once('>')?.1.split_once("</word>")?.0))).collect::<Vec<_>>().join(" ");
        let t=t.trim_matches(space);if t.is_empty(){continue}
        let (x,y)=(num(head,"xMin")?*scale,num(head,"yMin")?*scale);
        lines.push(line(t,x,y,num(head,"xMax")?*scale-x,num(head,"yMax")?*scale-y));
        if lines.len()==400{break}
    }
    Ok(obj!("w"=>size(w*scale),"h"=>size(h*scale),"lines"=>lines))
}
pub fn tsv(s:&str,(width,height):(i64,i64))->J{
    use std::collections::HashMap;
    let mut groups=Vec::<(i64,i64,i64,i64,String)>::new();let mut index=HashMap::new();
    for row in splitlines(s).into_iter().skip(1){
        let f=row.split('\t').take(12).collect::<Vec<_>>();
        if f.len()!=12||f[0]!="5"||f[11].trim_matches(space).is_empty()||f[10].parse::<f64>().unwrap_or(0.)<30.{continue}
        let Ok(id)=f[2..5].iter().map(|v|v.parse::<i64>()).collect::<Result<Vec<_>,_>>()else{continue};
        let Ok(nums)=f[6..10].iter().map(|v|v.parse::<i32>()).collect::<Result<Vec<_>,_>>()else{continue};
        let (x,y,w,h)=(nums[0] as i64,nums[1] as i64,nums[2] as i64,nums[3] as i64);
        let k=*index.entry(id).or_insert_with(||{groups.push((x,y,x+w,y+h,String::new()));groups.len()-1});
        let g=&mut groups[k];
        g.0=g.0.min(x);g.1=g.1.min(y);g.2=g.2.max(x+w);g.3=g.3.max(y+h);
        if g.4.len()<1200{if !g.4.is_empty(){g.4.push(' ')}g.4.extend(f[11].trim_matches(space).chars().take(300))}
        if groups.len()>20000{break}
    }
    let scale=if width>0{1600./width as f64}else{1.};
    let mut lines=groups.into_iter().map(|(x,y,u,v,s)|line(&s,x as f64*scale,y as f64*scale,(u-x) as f64*scale,(v-y) as f64*scale)).collect::<Vec<_>>();
    lines.sort_by(|a,b|a["y"].f().total_cmp(&b["y"].f()).then(a["x"].f().total_cmp(&b["x"].f())));
    lines.truncate(400);
    obj!("w"=>size(width as f64*scale),"h"=>size(height as f64*scale),"lines"=>lines)
}
pub fn image(f:&File,language:&str)->io::Result<J>{
    use std::os::unix::fs::FileExt;
    let mut buf=[0;65536];let n=f.read_at(&mut buf,0)?;
    let dims=crate::board::dimensions(&buf[..n]).filter(|&(w,h)|w>0&&h>0).ok_or_else(||io::Error::other("unsupported slide image"))?;
    if dims.0.saturating_mul(dims.1)>16_000_000{
        return Err(io::Error::other("slide image exceeds the OCR limit of 16,000,000 pixels"))
    }
    let data=text(run("tesseract",&[&file_arg(f),"stdout","-l",language,"--psm","3","tsv"])?)?;
    Ok(tsv(&data,dims))
}
pub fn page(path:&str,k:usize,language:&str)->io::Result<J>{
    let p=k.to_string();
    let e=layer(&text(run("pdftotext",&["-f",&p,"-l",&p,"-bbox-layout",path,"-"])?)?)?;
    crate::garble::select(e,!language.is_empty(),||{
        let img=run("pdftoppm",&["-f",&p,"-l",&p,"-r","150","-gray","-png","-singlefile",path])?;
        image(&img,language)
    })
}
pub fn vector(path:&str,k:usize)->io::Result<J>{
    let p=k.to_string();
    let svg=text(run("pdftocairo",&["-svg","-f",&p,"-l",&p,path,"-"])?)?;
    if !svg.contains("<svg"){return Err(io::Error::other("invalid SVG"))}
    Ok(diagram::vector(&svg))
}
pub fn detect(path:&str,k:usize,lines:&[J],layout:&J)->io::Result<J>{
    let v=vector(path,k).unwrap_or_default();let mut ras=J::Null;
    if v.null()||v["image_area"].f()>=0.4||!v["shapes"].truth()&&!v["lines"].truth(){
        let p=k.to_string();
        if let Ok(data)=run("pdftoppm",&["-f",&p,"-l",&p,"-gray","-scale-to-x","400","-scale-to-y","-1","-singlefile",path]).and_then(bytes){
            ras=diagram::raster(&data).unwrap_or_default()
        }
    }
    if v.null()&&ras.null(){return Err(io::Error::other("cannot read diagram page"))}
    Ok(diagram::entry(&v,&ras,lines,layout))
}


#[test]
fn page_bound(){
    assert_eq!(page_count("Pages: 100000\n").unwrap(),300);
    for s in ["Pages: 0","","Pages: bad"]{assert!(page_count(s).is_err())}
}
