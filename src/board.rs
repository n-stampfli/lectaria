//! Canvas and optional drawing layer commit. Plan both byte streams first.
use crate::{J,disk::Hold,canvas as cv,ink,index::Index,text::*,format,sha,reading,writer::*};
use std::io::ErrorKind;
fn bad(s:&str)->Response{err(400,s)}
fn missing()->Response{err(404,"not found")}
fn take(d:&mut J,k:&str)->J{d.field_mut(k).map(std::mem::take).unwrap_or_default()}
fn id(s:&str)->String{
    ring::digest::digest(&ring::digest::SHA1_FOR_LEGACY_USE_ONLY,s.as_bytes()).as_ref()[..6].iter().map(|b|format!("{b:02x}")).collect()
}
fn validate(c:&J)->Result<(),Response>{
    cv::validate(c).map_err(|e|bad(&e))?;
    for n in c["nodes"].arr().iter().filter(|n|n["type"].s()=="file"){
        let f=n["file"].s();
        if f.contains(['\0','\\'])||f.split('/').any(|x|matches!(x,""|"."|"..")){
            return Err(bad(&format!("file node {}: not a vault path",crate::settings::repr(n["id"].s()))))
        }
    }
    Ok(())
}
struct Layer{path:String,old:Option<Vec<u8>>,data:Option<Vec<u8>>}
impl Layer{
    fn plan(i:&Index,h:&Hold<'_>,path:&str,c:&mut J,items:J,base:&str)->Result<Self,Response>{
        let pos=c["nodes"].arr().iter().position(ink::is_ink_node);
        let mut layer=pos.map(|n|c.array_mut("nodes").remove(n));
        let (file,old)=if let Some(layer)=&layer{
            let p=layer["file"].s();
            i.v.normalize(p).map_err(|_|missing())?;
            if i.v.root.join(p).is_symlink(){return Err(bad("the drawing file is a symlink"))}
            let old=h.optional(p,16<<20).map_err(failure)?;
            if let Some(b)=&old&&ink::from_svg(b).is_none(){return Err(bad(&format!("{p} was not made by notes-app; not overwritten")))}
            if old.as_deref().map(sha).unwrap_or_default()!=base{return Err(err(409,"the drawing changed on disk since it was loaded"))}
            (p.to_owned(),old)
        }else{
            if !base.is_empty(){return Err(err(409,"the drawing was removed elsewhere since it was loaded"))}
            let folder=reading::folder(&i.v,i.st["attachment_folder"].s(),path);
            let stem=splitext(basename(path)).0;
            let mut found=None;
            for n in 1..1000{
                let p=join(&folder,&format!("{}{}.ink.svg",stem,suffix(n)));
                i.v.normalize(&p).map_err(|_|missing())?;
                if h.free(&p).map_err(failure)?{found=Some(p);break}
            }
            (found.ok_or_else(||bad("too many drawings with this name"))?,None)
        };
        if items.arr().is_empty(){
            if let Some(node)=layer{c.array_mut("edges").retain(|e|e["fromNode"]!=node["id"]&&e["toNode"]!=node["id"])}
            return Ok(Self{path:file,old,data:None})
        }
        let ([x,y,w,height],data)=ink::svg(&items);
        if data.len()>16<<20{return Err(bad("drawing too large"))}
        let mut node=layer.take().unwrap_or_else(||{
            let mut name=format!("ink-{}",id(&file));
            while c["nodes"].arr().iter().any(|n|n["id"].s()==name){name.push('x')}
            obj!("id"=>name,"type"=>"file","file"=>file.as_str())
        });
        node.set("x",x);node.set("y",y);node.set("width",w);node.set("height",height);
        if !matches!(node[cv::KEY],J::Dict(_)){node.set(cv::KEY,obj!())}
        node.field_mut(cv::KEY).unwrap().set("role","ink");
        c.array_mut("nodes").insert(0,node);
        Ok(Self{path:file,old,data:Some(data)})
    }
    fn commit(self,h:&mut Hold<'_>,days:u32)->Result<bool,Response>{
        if self.old==self.data{return Ok(false)}
        if let Some(old)=&self.old{
            h.trash(&self.path,old,self.data.is_none(),false,days).map_err(failure)?;
            if let Some(bytes)=self.data{h.replace(&self.path,&bytes,&sha(old)).map_err(failure)?}
        }else if let Some(bytes)=self.data{
            h.create(&self.path,&bytes).map_err(|e|if e.kind()==ErrorKind::AlreadyExists{err(409,"a drawing with this name already exists")}else{failure(e)})?
        }
        Ok(true)
    }
}
fn suffix(n:usize)->String{if n==1{String::new()}else{format!("-{n}")}}
fn create(i:&mut Index,h:&Hold<'_>,path:&str,c:&mut J)->Result<String,Response>{
    name(&i.v,path,".canvas")?;
    validate(c)?;
    cv::annotate(c,|n|i.slide.for_node(&i.v,n));
    let data=format::dumps(c,&[]).map_err(|e|bad(&e))?;
    h.create(path,&data).map_err(failure)?;
    Ok(sha(&data))
}
pub(crate) fn save(i:&mut Index,h:&mut Hold<'_>,p:&str,base:&str,mut c:J,mut drawing:J,days:u32)->Outcome{
    validate(&c)?;
    let items=if drawing.null(){None}else{
        if !matches!(drawing,J::Dict(_))||drawing.get("base").is_some_and(|b|!matches!(b,J::Str(_))){return Err(bad("bad ink"))}
        Some(ink::clean(take(&mut drawing,"items")).map_err(bad)?)
    };
    i.v.normalize(p).map_err(|_|missing())?;
    if !lower(p).ends_with(".canvas"){return Err(bad("not a canvas (.canvas)"))}
    i.v.resolve(p).map_err(|_|missing())?;
    if i.v.root.join(p).is_symlink(){return Err(bad("this canvas is a symlink; change it in the file system"))}
    let old=h.read(p,cv::MAX as u64).map_err(failure)?;
    if sha(&old)!=base{return Err(err(409,"the canvas changed on disk since it was loaded"))}
    let layer=items.map(|items|Layer::plan(i,h,p,&mut c,items,drawing["base"].s())).transpose()?;
    cv::annotate(&mut c,|n|i.slide.for_node(&i.v,n));
    let data=format::dumps(&c,&old).map_err(|e|bad(&e))?;
    let same=data==old||cv::parse(&old).is_ok_and(|before|format::equal(&before,&c));
    drop(c);
    let ink_done=layer.map(|l|l.commit(h,days)).transpose()?.unwrap_or(false);
    if same{return Ok(obj!("changed"=>false,"backup"=>J::Null,"hash"=>base))}
    let backup=h.trash(p,&old,false,false,days).and_then(|b|h.replace(p,&data,base).map(|_|b))
        .map_err(|e|if ink_done{err(500,&format!("drawing committed, canvas update failed: {e}"))}else{failure(e)})?;
    Ok(obj!("changed"=>true,"backup"=>backup.map_or(J::Null,J::Str),"hash"=>sha(&data)))
}
fn copy(i:&mut Index,h:&mut Hold<'_>,p:&str,mut c:J,mut drawing:J,days:u32)->Outcome{
    i.v.normalize(p).map_err(|_|missing())?;
    let stem=if lower(p).ends_with(".canvas"){splitext(p).0}else{p};
    let wall=crate::calendar::wall(crate::http::now() as i64);
    let stamp=format!("{} {:02}-{:02}",crate::calendar::civil(wall/86400),wall/3600%24,wall/60%60);
    if !drawing.null()&&matches!(c["nodes"],J::List(_)){c.array_mut("nodes").retain(|n|!ink::is_ink_node(n))}
    for n in 1..50{
        let extra=if n==1{String::new()}else{format!(" {n}")};
        let path=format!("{stem} (Konflikt {stamp}){extra}.canvas");
        if !h.free(&path).map_err(failure)?{continue}
        if drawing["items"].truth(){
            let items=ink::clean(take(&mut drawing,"items")).map_err(bad)?;
            drawing=obj!("items"=>items,"base"=>"");
            validate(&c)?;
            let mut test=c.clone();
            Layer::plan(i,h,&path,&mut test,drawing["items"].clone(),"")?;
            cv::annotate(&mut test,|n|i.slide.for_node(&i.v,n));
            format::dumps(&test,&[]).map_err(|e|bad(&e))?;
        }
        let mut hash=create(i,h,&path,&mut c)?;
        if drawing["items"].truth(){hash=save(i,h,&path,&hash,c,drawing,days)?["hash"].s().to_owned()}
        return Ok(obj!("path"=>path,"hash"=>hash))
    }
    Err(bad("too many conflict copies"))
}
pub fn handle(i:&mut Index,cfg:&J,api:&str,mut body:J,mut hold:Hold<'_>)->Outcome{
    let days=cfg["trash_days"].i().clamp(0,u32::MAX as i64) as u32;
    if api=="canvas/create"{return open(i,&hold,&body)}
    if !matches!(body["path"],J::Str(_)){return Err(bad("path missing"))}
    let c=take(&mut body,"canvas");
    let ink=take(&mut body,"ink");
    let path=body["path"].s();
    if api=="canvas/copy-notes"&&path.trim_matches('/').is_empty(){return Err(bad("path missing"))}
    let base=body["base"].s();
    if api=="canvas/save-copy"{return copy(i,&mut hold,path,c,ink,days)}
    let result=if api=="canvas/copy-notes"{
        boxes(i,&mut hold,path,&body,days)
    }else{save(i,&mut hold,path,base,c,ink,days)};
    drop(hold);
    if let Err((code,_))=&result&&*code!=409{return result}
    i.invalidate();
    let mut current=reading::canvas(i,path,true,"").map_err(|e|err(500,&format!("cannot load saved canvas: {e}")))?;
    match result{
        Ok(r)=>{
            for (k,v) in r.fields(){current.set(k,v)}
            Ok(current)
        }
        Err((_,d))=>Err(conflict(d["error"].s(),current)),
    }
}

pub(crate) fn dimensions(b:&[u8])->Option<(i64,i64)>{
    let be=|i:usize|i64::from(u16::from_be_bytes([b[i],b[i+1]]));
    let le=|i:usize|i64::from(u16::from_le_bytes([b[i],b[i+1]]));
    if b.len()>=24&&b.starts_with(b"\x89PNG\r\n\x1a\n")&&&b[12..16]==b"IHDR"{
        return Some((be(16)*65536+be(18),be(20)*65536+be(22)))
    }
    if b.len()>=30&&b.starts_with(b"RIFF")&&&b[8..12]==b"WEBP"{
        return match &b[12..16]{
            b"VP8X"=>Some((1+le(24)+65536*b[26] as i64,1+le(27)+65536*b[29] as i64)),
            b"VP8L" if b[20]==47=>Some((1+(le(21)&16383),1+(((le(21)>>14)+(le(23)<<2))&16383))),
            b"VP8 " if b[23..26]==[157,1,42]=>Some((le(26)&16383,le(28)&16383)),
            _=>None,
        }
    }
    if b.len()>=10&&matches!(&b[..6],b"GIF87a"|b"GIF89a"){return Some((le(6),le(8)))}
    if b.starts_with(&[255,216]){
        let mut i=2;
        while i+9<b.len()&&b[i]==255{
            match b[i+1]{
                216|1|208..=215=>i+=2,
                192..=195|197..=199|201..=203|205..=207=>return Some((be(i+7),be(i+5))),
                _=>i+=2+be(i+2) as usize,
            }
        }
    }
    None
}
fn slide_file(f:&str)->Option<(&str,i64)>{
    let (name,ext)=splitext(basename(f));
    if !ext.eq_ignore_ascii_case(".png"){return None}
    let pos=name.as_bytes().windows(2).rposition(|s|s.eq_ignore_ascii_case(b"-p"))?;
    let digits=&name[pos+2..];
    if pos==0||digits.chars().count()<3{return None}
    Some((&name[..pos],crate::pattern::number(digits)?))
}
fn open(i:&mut Index,h:&Hold<'_>,b:&J)->Outcome{
    let note=b["note"].s();
    let plain=b["plain"].yes();
    let mut pdf=b["pdf"].clone();
    let mut pages=vec![];
    let deck=!b["deck"].null();
    if !plain&&!deck{i.v.normalize(pdf.s()).map_err(|_|missing())?;}
    i.v.normalize(note).map_err(|_|missing())?;
    let md=lower(note);
    let mut stem=splitext(basename(note)).0.to_owned();
    let mut text=String::new();
    if plain||deck{
        if !md.ends_with(".md")||plain&&md.ends_with(".excalidraw.md"){
            return Err(bad(if plain{"note must be a .md note"}else{"note must be a .md"}))
        }
        text=i.v.read_text(note).map_err(|_|missing())?;
        if !plain{
            i.list();
            let decks=reading::decks(i,note,&text);
            let Some((at,d))=decks.iter().enumerate().find(|(_,d)|key(d["key"].s())==key(b["deck"].s()))else{
                return Err(bad("this note has no slide pictures (2 or more numbered pictures from one folder)"))
            };
            stem=d["name"].s().to_owned();pdf=d["pdf"].clone();
            let r=&i.resolver;
            let images=cv::note_images(&text,|k,t|if k=="wiki"{r.resolve(t,note)}else{crate::render::resolve(t,note,r)}.map(String::from));
            let raw=&cv::decks(&images)[at];
            pages.extend(raw["pages"].arr().iter().zip(raw["files"].arr()).map(|(n,f)|(n.i(),f.s().to_owned())))
        }
    }else{
        if !md.ends_with(".md")||!lower(pdf.s()).ends_with(".pdf"){return Err(bad("pdf must be a .pdf and note a .md"))}
        i.v.resolve(pdf.s()).and_then(|_|i.v.resolve(note)).map_err(|_|missing())?;
        i.list();
        stem=splitext(basename(pdf.s())).0.to_owned();
        for file in &i.files{
            if dirname(file)==dirname(pdf.s())&&let Some((s,page))=slide_file(file)&&s==stem{pages.push((page,file.clone()))}
        }
        pages.sort();
        if pages.is_empty(){return Err(bad("no page images for this PDF (paste the PDF into a note first)"))}
    }
    if !plain&&!b["name"].s().trim_matches(space).is_empty(){stem=b["name"].s().into()}
    let vault=i.v.clone();
    let same=|p:&str|cv::read(&vault,p,cv::MAX).and_then(|raw|cv::parse(&raw)).is_ok_and(|c|{
        if plain{return cv::canvas_note(&c).as_deref()==Some(note)}
        (pdf.truth()&&cv::presentation(&c)["pdf"]==pdf)||deck&&cv::slides(&c).iter().any(|s|pages.iter().any(|(_,f)|f==s["file"].s()))
    });
    i.build();
    if let Some(p)=i.alias.get(note)&&(plain||same(p)){return Ok(obj!("path"=>p.as_str(),"created"=>false))}
    let stem=if plain{&stem}else{stem.trim_matches(space)};
    if !plain&&(stem.is_empty()||stem!=basename(stem)||stem.starts_with('.')){return Err(bad("bad canvas name"))}
    for n in 1..50{
        let path=join(dirname(note),&format!("{stem}{}.canvas",suffix(n)));
        let k=key(&path);
        if let Some(p)=i.files.iter().find(|f|key(f)==k){
            if same(p){return Ok(obj!("path"=>p.as_str(),"created"=>false))}
            continue
        }
        let mut nodes=vec![];
        if plain{
            let height=(26*lines(&text,80)+80).clamp(600,3000);
            nodes.push(obj!("id"=>"note","type"=>"file","file"=>note,"x"=>0,"y"=>0,"width"=>600,"height"=>height,"notesApp"=>obj!("role"=>"note")))
        }else{
            let mut y=0i64;
            for (page,file) in &pages{
                let buf=cv::read(&i.v,file,65535).map_err(|_|missing())?;
                let (w,h)=dimensions(&buf).unwrap_or((1600,900));
                if w==0{return Err(bad("invalid slide dimensions"))}
                let height=((800*h) as f64/w as f64).round_ties_even().max(1.) as i64;
                nodes.push(obj!("id"=>format!("slide-{page}"),"type"=>"file","file"=>file.as_str(),"x"=>0,"y"=>y,"width"=>800,"height"=>height,
                    "notesApp"=>obj!("role"=>"slide","pdf"=>&pdf,"page"=>*page,"px"=>vec![J::int(w),J::int(h)],"note"=>note)));
                y+=height+60
            }
        }
        let mut c=obj!("nodes"=>nodes,"edges"=>J::List(vec![]));
        match create(i,h,&path,&mut c){Err((409,_))=>continue,other=>other?};
        return Ok(obj!("path"=>path,"created"=>true))
    }
    Err(bad("too many canvases with this name"))
}
fn lines(s:&str,width:usize)->usize{s.split('\n').map(|l|l.chars().count().div_ceil(width).max(1)).sum()}


fn missing_slide(target:&str,files:&std::collections::HashMap<&str,i64>)->bool{
    let t=unquote(target.split(['#','|']).next().unwrap().trim_matches(space)).replace('\\',"/");
    let page=|s:&str|{
        let (stem,ext)=splitext(basename(s));
        let stem=lower(stem);
        stem.strip_prefix("page").is_some_and(|digits|{
            let digits=digits.strip_prefix(['_','-']).unwrap_or(digits);
            digits.chars().count()<=4&&crate::pattern::number(digits).is_some()
        })&&matches!(lower(ext).as_str(),".png"|".webp"|".jpg"|".jpeg")
    };
    let m=slide_file(&t);
    if m.is_none()&&!page(&t){return false}
    files.keys().any(|p|{
        (dirname(&t).is_empty()||key(basename(dirname(&t)))==key(basename(dirname(p))))&&
        m.map_or_else(||page(p),|(s,_)|slide_file(p).is_some_and(|(stem,_)|key(stem)==key(s)))
    })
}
fn under(i:&Index,note:&str,text:&str,c:&J)->std::collections::BTreeMap<i64,Vec<String>>{
    let files=cv::slides(c).iter().map(|n|(n["file"].s(),cv::slide_meta(n,true).unwrap()["page"].i())).collect();
    let mut out=std::collections::BTreeMap::<i64,Vec<String>>::new();
    let mut cur=None;let mut fence="";
    for l in text.split('\n'){
        let s=l.trim_matches(space);
        if !fence.is_empty(){
            if s.starts_with(fence){fence=""}
            if let Some(n)=cur{out.entry(n).or_default().push(l.to_owned())}
            continue
        }
        if s.starts_with("```")||s.starts_with("~~~"){fence=if s.starts_with('~'){"~~~"}else{"```"}}
        let mut line=l.to_string();
        if fence.is_empty(){
            let mut drop_all=String::new();let mut last=0;let mut page=None;let mut missing=vec![];
            for (a,b,g) in crate::pattern::spans("ANY_EMBED",l){
                let t=if let Some(w)=g[0]{w.split(['|','#']).next().unwrap()}else{g[1].unwrap().trim_matches(['<','>'])}.trim_matches(space);
                let found=if g[0].is_some(){i.resolver.resolve(t,note)}else{crate::render::resolve(t,note,&i.resolver)};
                if found.is_none()&&!t.is_empty()&&missing_slide(t,&files){missing.push((a,b))}
                if let Some(n)=found.and_then(|p|files.get(p))&&*n!=0{page=Some(*n)}
                drop_all.push_str(&l[last..a]);last=b;
            }
            if let Some(n)=page{
                cur=page;
                drop_all.push_str(&l[last..]);
                let rest=drop_all.trim_matches(space);
                if !rest.is_empty(){out.entry(n).or_default().push(rest.into())}
                continue
            }
            if !missing.is_empty(){
                for (a,b) in missing.into_iter().rev(){line.replace_range(a..b,"")}
                if line.trim_matches(space).is_empty(){continue}
            }
            let trimmed=line.trim_start_matches(' ');
            let after=trimmed.trim_start_matches('#');
            if line.len()-trimmed.len()<=3&&(1..=6).contains(&(trimmed.len()-after.len()))&&after.starts_with([' ','\t'])||crate::pattern::source(&line){cur=None;continue}
        }
        if let Some(n)=cur{out.entry(n).or_default().push(line)}
    }
    out
}
fn boxes(i:&mut Index,h:&mut Hold<'_>,path:&str,b:&J,days:u32)->Outcome{
    let note=b["note"].s();
    let text=i.v.read_text(note).map_err(|_|missing())?;
    let old=h.read(path,cv::MAX as u64).map_err(failure)?;
    let mut c=cv::parse(&old).map_err(|e|bad(&format!("cannot read this canvas: {e}")))?;
    let base=b["base"].s();
    if sha(&old)!=base{return Err(err(409,"the canvas changed on disk since it was loaded"))}
    i.list();
    let mut added=0usize;
    let names=cv::by_name(&c);
    let slide=|n:&J|cv::slide_meta(n,names).map(|d|d["page"].i());
    let have=|c:&J,page:i64,bid:&str|c["nodes"].arr().iter().any(|n|n["id"].s()==bid||n[cv::KEY]["from"]["note"].s()==note&&n[cv::KEY]["from"]["page"].integer()==Some(page));
    for (page,mut content) in under(i,note,&text,&c){
        while content.last().is_some_and(|s|s.trim_matches(space).is_empty()){content.pop();}
        let text=content.into_iter().skip_while(|s|s.trim_matches(space).is_empty()).collect::<Vec<_>>().join("\n");
        if text.is_empty(){continue}
        let Some(s)=c["nodes"].arr().iter().rev().find(|n|slide(n)==Some(page))else{continue};
        let bid=format!("note-{}",id(&format!("{note}#{page}")));
        if b["auto"].yes()&&s[cv::KEY]["notesCopied"].truth()||have(&c,page,&bid){continue}
        let height=((28*lines(&text,30)+28).max(80) as f64).min((s["height"].f()*1.5).max(120.)) as i64;
        let x=(s["x"].f()+s["width"].f()+40.) as i64;
        let mut y=J::int(s["y"].f() as i64);
        for _ in 0..20{
            let bottom=c["nodes"].arr().iter().filter(|n|cv::is_box(n,names)&&
                n["x"].f()<x as f64+380.&&n["x"].f()+n["width"].f()>x as f64&&
                n["y"].f()<y.f()+height as f64&&n["y"].f()+n["height"].f()>y.f())
                .max_by(|a,b|(a["y"].f()+a["height"].f()).total_cmp(&(b["y"].f()+b["height"].f())));
            let Some(n)=bottom else{break};
            let next=n["y"].f()+n["height"].f()+20.;
            y=if matches!(n["y"],J::Float(_))||matches!(n["height"],J::Float(_)){next.into()}else{J::int(next as i64)};
        }
        c.array_mut("nodes").push(obj!("id"=>bid,"type"=>"text","text"=>text,"x"=>x,"y"=>y,"width"=>380,"height"=>height,"notesApp"=>obj!("from"=>obj!("note"=>note,"page"=>page))));
        added+=1;
    }
    if added>0{
        for idx in 0..c["nodes"].arr().len(){
            let Some(page)=slide(&c["nodes"][idx])else{continue};
            if have(&c,page,&format!("note-{}",id(&format!("{note}#{page}")))){
                let n=&mut c.array_mut("nodes")[idx];
                let mut m=cv::slide_meta(n,true).unwrap();m.set("notesCopied",true);n.set(cv::KEY,m)
            }
        }
        save(i,h,path,base,c,J::Null,days)?;
    }
    Ok(obj!("added"=>added))
}
