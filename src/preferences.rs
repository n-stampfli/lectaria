//! Private settings and browser-extracted slide text.
use crate::{J,canvas::{self as cv,SlideText},config,disk,index::Index,settings,text::*,writer::*};
use std::{path::Path,sync::{Arc,Mutex}};
pub type Live=Arc<Mutex<Option<J>>>;
pub fn outside(cfg:&J,p:&Path)->bool{
    let dest=crate::vault::realpath(p);
    !protected(cfg).iter().any(|s|dest.starts_with(s))&&!dest.starts_with(crate::vault::realpath(Path::new(cfg["vault"].s())))
}
pub fn persist(cfg:&J,current:&J,next:&J,base:&str)->Outcome{
    let path=Path::new(cfg["settings"].s());
    if path.as_os_str().is_empty(){return Err(err(400,"no settings file configured (NOTES_APP_SETTINGS)"))}
    if !outside(cfg,path){return Err(err(403,"settings must be outside the vault and spaces"))}
    if settings::digest(current)!=base{return Err(err(409,"settings changed meanwhile; reload"))}
    if path.is_file(){
        let file=settings::load(path,Path::new("")).map_err(|s|err(400,&s))?;
        if settings::digest(&file)!=base{return Err(err(409,"settings changed meanwhile; reload"))}
    }
    let clean=settings::validate(next).map_err(|s|err(400,&s))?;
    settings::save(path,current,&clean,base).map_err(|s|err(500,&format!("could not write the settings file: {s}")))
}
pub fn apply(i:&mut Index,cfg:&J,live:&Live,d:&J){
    i.v.ignore=config::ignored(cfg,d);
    i.st=d.clone();
    i.invalidate();
    *live.lock().unwrap_or_else(|e|e.into_inner())=Some(d.clone());
}
pub fn save(i:&mut Index,cfg:&J,live:&Live,body:&J,_lock:disk::Hold<'_>)->Outcome{
    let d=persist(cfg,&i.st,&body["settings"],body["base"].s())?;
    apply(i,cfg,live,&d);
    let digest=settings::digest(&d);
    Ok(obj!("settings"=>d,"hash"=>digest))
}
fn rounded(x:&J)->J{
    match x{J::Float(f)=>format!("{f:.1}").parse::<f64>().unwrap_or(*f).into(),x=>x.clone()}
}
fn clean(pages:&J)->Outcome{
    if !matches!(pages,J::Dict(_))||pages.fields().len()>300{return Err(err(400,"pages must be an object (at most 300)"))}
    let mut out=obj!();
    for (key,p) in pages.fields(){
        let Some(k)=crate::pattern::number(key)else{return Err(err(400,"bad page"))};
        if !matches!(p["lines"],J::List(_)){return Err(err(400,"bad page"))}
        if !cv::num(&p["w"])||!cv::num(&p["h"])||p["lines"].arr().len()>400{
            return Err(err(400,"bad page size or too many lines"))
        }
        let mut lines=vec![];
        for t in p["lines"].arr(){
            if !matches!(t["t"],J::Str(_))||!["x","y","w","h"].iter().all(|c|cv::num(&t[*c])){
                return Err(err(400,"bad text line"))
            }
            let s=t["t"].s().trim_matches(space);
            if !s.is_empty(){lines.push(obj!("t"=>s.chars().take(300).collect::<String>(),"x"=>rounded(&t["x"]),"y"=>rounded(&t["y"]),"w"=>rounded(&t["w"]),"h"=>rounded(&t["h"])))}
        }
        out.set(&k.to_string(),obj!("w"=>&p["w"],"h"=>&p["h"],"lines"=>lines))
    }
    Ok(out)
}
pub fn put(i:&mut Index,cfg:&J,b:&J,_lock:disk::Hold<'_>)->Outcome{
    let pdf=b["pdf"].s();
    i.v.normalize(pdf).map_err(|_|err(404,"not found"))?;

    let hash=i.slide.hash(&i.v,pdf,false).ok_or_else(||err(400,"PDF not found"))?;
    let mut pages=clean(&b["pages"])?;
    if let Some(old)=i.slide.get(&i.v,pdf){
        for (k,e) in old["pages"].fields(){
            if e["lines"].truth()&&(e["src"].s()=="ocr"||!pages[k.as_str()]["lines"].truth()){pages.set(k,e)}
        }
    }
    let n=pages.fields().len();
    let data=obj!("pdf"=>pdf,"sha256"=>hash.as_str(),"pages"=>pages);
    store(&mut i.slide,cfg,&hash,data)?;
    drop(_lock);
    i.invalidate();
    Ok(obj!("pdf"=>pdf,"pages"=>n))
}
pub(crate) fn store(slide:&mut SlideText,cfg:&J,hash:&str,data:J)->Result<(),Response>{
    if slide.root.is_empty(){slide.remember(hash,data).map_err(|e|err(413,e))?}
    else{
        let file=Path::new(&slide.root).join(format!("slide-text/{hash}.json"));
        if !outside(cfg,&file){return Err(err(403,"slide cache must be outside the vault and spaces"))}
        let encoded=crate::json::encode(&data,false,None,false);
        if encoded.len()>16<<20{return Err(err(413,"slide text too large"))}
        disk::settings(&file,encoded.as_bytes()).map_err(failure)?;
        slide.forget(hash);
    }
    Ok(())
}
