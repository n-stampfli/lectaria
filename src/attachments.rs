use crate::{disk, J, obj, text::*, vault::Vault, writer::*,wire::Clock,sha};
use std::io::{Read,ErrorKind};

fn days(cfg:&J)->u32{cfg["trash_days"].i().clamp(0,u32::MAX as i64) as u32}
fn edited(p:&str)->bool{
    let name=lower(basename(p).strip_suffix('\n').unwrap_or(basename(p)));
    let Some(s)=name.strip_suffix(".png")else{return false};
    let Some((_,suffix))=s.rsplit_once(" (bearbeitet)")else{return false};
    suffix.is_empty()||suffix.strip_prefix('-').is_some_and(|s|!s.is_empty()&&s.chars().all(|c|decimal(c).is_some()))
}
fn magic(ext:&str)->&'static [u8]{
    match ext{
        ".png"=>b"\x89PNG\r\n\x1a\n",
        ".pdf"=>b"%PDF-",
        ".webp"=>b"RIFF",
        _=>b"\xff\xd8\xff",
    }
}
pub fn upload(v:&Vault,cfg:&J,q:impl Fn(&str)->String,reader:&mut impl Read,clock:&Clock,left:&mut usize)->Outcome{
    let size=*left;
    clock.begin(Some(size));
    let spaces=protected(cfg);
    let replace=q("replace");
    let note=q("note");
    if replace.is_empty(){v.normalize(&note).map_err(|_|err(404,"not found"))?;}
    else{v.normalize(&replace).map_err(|_|err(404,"not found"))?;}
    let name=q("name").replace('\\',"/");
    let (stem,ext)=splitext(basename(&name));
    if ext.is_empty()&&!name.is_empty(){return Err(err(400,"file name and type do not match"))}
    let ext_lower=lower(ext);
    let mut stage=disk::Upload::new(v,&spaces).map_err(failure)?;
    let mut hash=ring::digest::Context::new(&ring::digest::SHA256);
    let mut buf=[0;65536];
    let mut head=Vec::new();
    let mut window=std::time::Instant::now();
    let mut previous=size;
    while *left>0{
        let n=reader.read(&mut buf[..(*left).min(65536)]).map_err(|_|err(400,"upload incomplete"))?;
        if n==0{return Err(err(400,"upload incomplete"))}
        if clock.expired(){return Err(err(408,"request timed out"))}
        clock.progress();
        *left-=n;
        if window.elapsed().as_secs()>=10{
            if previous-*left<65536{return Err(err(408,"request timed out"))}
            previous = *left;
            window=std::time::Instant::now()
        }
        head.extend_from_slice(&buf[..n.min(16-head.len())]);
        if replace.is_empty()&&head.len()==size.min(16)&&!head.starts_with(magic(&ext_lower)){
            return Err(err(400,&format!("the file content is not a {}",ext_lower[1..].to_uppercase())))
        }
        hash.update(&buf[..n]);
        stage.chunk(&buf[..n]).map_err(failure)?;
    }
    let hash=hash.finish().as_ref().iter().map(|b|format!("{b:02x}")).collect::<String>();
    if !replace.is_empty(){
        if !edited(&replace){return Err(err(400,"only an edited copy (… (bearbeitet).png) can be replaced"))}
        if !head.starts_with(magic(".png")){return Err(err(400,"not a PNG (or too large)"))}
        let h=disk::lock(v,&spaces).map_err(failure)?;
        if v.root.join(&replace).is_symlink(){return Err(err(400,"a symlink; not replaced"))}
        v.resolve(&replace).map_err(|_|err(404,"not found"))?;
        let backup=h.picture(&replace,&mut stage,&q("base"),days(cfg)).map_err(|e|{
            if e.kind()==ErrorKind::AlreadyExists{err(409,"the edited copy changed or is not the one this app made")}
            else{failure(e)}
        })?;
        return Ok(obj!("path"=>replace.as_str(),"name"=>basename(&replace),"size"=>size,"sha"=>hash,"backup"=>backup))
    }
    let stem=stem.replace(|c:char|c<' '||r#"*"\/<>:|?#^[]"#.contains(c),"-");
    let stem=stem.trim_matches(space).trim_start_matches('.').chars().take(120).collect::<String>();
    let stem=if stem.is_empty(){"Anhang"}else{&stem};
    let folder=crate::reading::folder(v,cfg["reading_settings"]["attachment_folder"].s(),&note);
    let hold=disk::lock(v,&spaces).map_err(failure)?;
    for n in 1..1000{
        let name=if n==1{format!("{stem}{ext}")}else{format!("{stem}-{n}{ext}")};
        let path=join(&folder,&name);
        v.normalize(&path).map_err(|_|err(404,"not found"))?;
        match hold.attachment(&path,&mut stage){
            Err(e) if e.kind()==ErrorKind::AlreadyExists=>continue,
            r=>r.map_err(failure)?,
        }
        drop(hold);
        let k=key(&name);
        let unique=v.walk_files().iter().filter(|p|key(basename(p))==k).take(2).count()<=1;

        return Ok(obj!("path"=>path.as_str(),"name"=>name.as_str(),"size"=>size,"sha"=>hash,"link"=>if unique{name}else{path}))
    }
    Err(err(409,"too many files with this name"))
}


pub fn annotation(v:&Vault,cfg:&J,body:&J)->Outcome{
    let image=body["image"].s();
    v.normalize(image).map_err(|_|err(404,"not found"))?;
    if !matches!(lower(splitext(image).1).as_str(),".png"|".jpeg"|".jpg"|".gif"|".webp"){
        return Err(err(400,"only PNG, JPEG, WebP or GIF images can be annotated"))
    }
    v.resolve(image).map_err(|_|err(404,"not found"))?;
    let scene=&body["scene"];
    if scene["type"].s()!="excalidraw"||!matches!(scene["elements"],J::List(_)){
        return Err(err(400,"not an Excalidraw scene"))
    }
    let removed=!scene["elements"].arr().iter().any(|e|matches!(e,J::Dict(_))&&e["id"].s()!="slide-bg"&&!e["isDeleted"].truth());
    let data=crate::compact(scene);
    if data.len()>5<<20{return Err(err(400,"drawing too large"))}
    if !matches!(body["svg"],J::Str(_))||body["svg"].s().len()>5<<20{return Err(err(400,"overlay missing or too large"))}
    let svg=body["svg"].s();
    let mut head=svg.trim_start_matches(space);
    if head.starts_with("<?xml"){head=head[head.find("?>").map_or(1,|i|i+2)..].trim_start_matches(space)}
    if !head.starts_with("<svg")||lower(svg).contains("<script"){return Err(err(400,"overlay must be a plain SVG"))}
    let j=format!("{image}.excalidraw.json");
    let s=format!("{image}.excalidraw.svg");
    let spaces=protected(cfg);
    let mut h=disk::lock(v,&spaces).map_err(failure)?;
    if v.root.join(&j).is_symlink()||v.root.join(&s).is_symlink(){return Err(err(400,"annotation files are symlinks"))}
    let old=h.optional(&j,16<<20).map_err(failure)?;
    let current=old.as_deref().map(sha).unwrap_or_default();
    if current!=body["base"].s(){
        let value=old.as_deref().and_then(|b|crate::loads(b).ok()).unwrap_or_default();
        return Err(conflict("the drawing was changed elsewhere since you opened it",obj!("image"=>image,"scene"=>value,"hash"=>current)))
    }
    let overlay=h.optional(&s,16<<20).map_err(failure)?;
    let days=days(cfg);
    if let Some(bytes)=&old{h.trash(&j,bytes,removed,false,days).map_err(failure)?;}
    if !removed{h.sidecar(&j,data.as_bytes(),old.as_deref()).map_err(failure)?}
    let result=if removed{
        if let Some(bytes)=&overlay{h.trash(&s,bytes,true,false,days).map(drop)}else{Ok(())}
    }else{h.sidecar(&s,svg.as_bytes(),overlay.as_deref())};
    result.map_err(|e|err(500,&format!("scene committed, overlay update failed; reload and save again: {e}")))?;
    Ok(obj!("image"=>image,"hash"=>if removed{String::new()}else{sha(data.as_bytes())},"removed"=>removed,"json"=>j,"svg"=>s))
}
