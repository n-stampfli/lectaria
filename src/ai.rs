//! Shared local HTTP and stdio tool dispatch. No provider calls here.
use crate::{J,http::App,writer::{self,Outcome,Response},index::{Index,title},text::{space,lower},canvas as cv,audit};
use std::sync::LazyLock;
static TOOLS:LazyLock<J>=LazyLock::new(||crate::loads(include_bytes!("tools.json")).unwrap());
fn tool(name:&str)->Option<&'static J>{TOOLS.arr().iter().find(|t|t["name"].s()==name)}
pub fn known(name:&str)->bool{tool(name).is_some()}
pub fn tools(app:&App)->J{
    TOOLS.arr().iter().filter(|t|t["annotations"]["readOnlyHint"].yes()||app.cfg["writable"].yes()).cloned().collect::<Vec<_>>().into()
}
fn error(n:u16,msg:&str)->Response{
    let kind=match n{403=>"read_only",404=>"not_found",409=>"conflict",500.. =>"io",_=>"bad_request"};
    (n,obj!("error"=>msg,"kind"=>kind,"data"=>obj!()))
}
fn bad(s:&str)->Response{error(400,s)}
fn missing()->Response{error(404,"no such note")}
fn hidden()->Response{error(404,"no such note (hidden, ignored or outside the vault)")}
fn guard(s:String)->Response{if s=="not found"{missing()}else{hidden()}}
fn find(i:&mut Index,path:&str)->Result<String,Response>{
    let name=path.trim_matches(space);
    let mut p=i.v.normalize(name).map_err(guard)?.to_owned();
    if !lower(&p).ends_with(".md"){p+=".md"}
    if i.v.stat(&p).is_ok_and(|m|m.is_file()){return Ok(p)}
    i.list();
    if let Some(found)=i.resolver.resolve(name,"")&&lower(found).ends_with(".md"){
        i.v.resolve(found).map_err(guard)?;
        return Ok(found.to_owned())
    }
    i.v.resolve(&p).map_err(guard)?;
    Err(missing())
}
fn meta(i:&Index,p:&str,out:&mut J){
    for (k,name) in [("subject","subject"),("sem","semester")]{
        let val=i.info.get(p).map(|x|&x[k]).filter(|v|v.truth()).unwrap_or(&J::Null);
        out.set(name,val)
    }
}
fn notes(i:&mut Index,a:&J,limit:usize)->Outcome{
    let f=a["folder"].s().trim_matches(space).trim_matches('/');
    let prefix=if f.is_empty(){String::new()}else{format!("{}/",i.v.normalize(f).map_err(guard)?)};
    i.build();let mut total=0usize;let mut notes=vec![];
    for p in &i.files{
        if !p.starts_with(&prefix)||!lower(p).ends_with(".md"){continue}
        total+=1;if total>limit{continue}
        if let Ok(m)=i.v.stat(p){
            let mut note=obj!("path"=>p.as_str(),"title"=>title(p));
            meta(i,p,&mut note);
            note.set("mtime",crate::index::stamp(&m).0/1_000_000_000);
            notes.push(note)
        }
    }
    Ok(obj!("total"=>total,"notes"=>notes))
}
fn search(i:&mut Index,q:&str,limit:usize)->J{
    let r=i.search(&q.chars().take(200).collect::<String>(),limit);
    let mut hits=vec![];
    for h in r["results"].arr(){
        let mut d=obj!("kind"=>&h["kind"],"path"=>&h["path"],"title"=>&h["label"],"snippet"=>&h["snippet"]);
        let keys:&[&str]=match h["kind"].s(){
            "box"=>&["node","box_type","slide","page","x","y","near","tag","by"],
            "slide"|"pdf"=>&["page","pdf","slide","node"],_=>&[]
        };
        for k in keys{if let Some(v)=h.get(k){d.set(k,v)}}
        hits.push(d)
    }
    obj!("query"=>q,"total"=>&r["total"],"results"=>hits)
}
fn canvas(i:&mut Index,p:&str)->Outcome{
    let p=i.v.normalize(p.trim_matches(space)).map_err(guard)?;
    if !lower(p).ends_with(".canvas"){return Err(bad("not a canvas path (must end in .canvas)"))}
    i.v.resolve(p).map_err(guard)?;
    let mut c=cv::read(&i.v,p,cv::MAX).and_then(|b|cv::parse(&b)).map_err(|_|bad("cannot read this canvas (not JSON Canvas)"))?;
    i.slide.annotate_search(&i.v,&mut c);
    let mut slides=vec![];
    for n in cv::slides(&c){
        let m=cv::slide_meta(n,true).unwrap();
        let mut slide=obj!("page"=>&m["page"],"file"=>&n["file"],"node"=>&n["id"]);
        let page=if m["pdf"].truth(){i.slide.page(&i.v,m["pdf"].s(),m["page"].i())}
            else{i.slide.page(&i.v,&format!("image://{}",n["file"].s()),1)};
        if let J::List(lines)=&page["lines"]{
            let mut lines=lines.iter().collect::<Vec<_>>();
            lines.sort_by(|a,b|(a["y"].f()/8.).round_ties_even().partial_cmp(&(b["y"].f()/8.).round_ties_even()).unwrap_or(std::cmp::Ordering::Equal)
                .then(a["x"].f().partial_cmp(&b["x"].f()).unwrap_or(std::cmp::Ordering::Equal)));
            let text=lines.iter().map(|l|l["t"].s()).collect::<Vec<_>>().join("\n");
            let short=text.chars().take(3000).collect::<String>();let cut=short.len()<text.len();
            slide.set("text",short);
            slide.set("text_source",match page["src"].s(){
                "ocr"=>"OCR (picture of the slide)","none"=>"no words found (no text layer, OCR not available)",
                "error"=>"could not be read",_=>"PDF text layer"
            });
            if cut{slide.set("text_cut","only the first 3000 characters")}
            if page["diagram"].truth(){slide.set("diagram",&page["diagram"])}
        }else{
            slide.set("text",J::Null);slide.set("text_status",if m["pdf"].truth(){"not read yet (the slide reader works in the background)"}
                else{"not read yet (picture only, no PDF known: the slide reader OCRs the picture in the background)"})
        }
        slides.push(slide)
    }
    let mut boxes=cv::boxes(&c);
    for b in &mut boxes{
        if let J::Dict(fields)=b{fields.retain(|(k,v)|k!="slideNode"&&!v.null()&&!matches!(v,J::Str(t) if t.is_empty()))}
    }
    let mut extra=c["nodes"].arr().iter().filter(|n|n["type"].s()=="group"&&n[cv::KEY]["role"].s()=="extra"&&n[cv::KEY]["n"].integer().is_some()).collect::<Vec<_>>();
    extra.sort_by(|a,b|a[cv::KEY]["n"].i().cmp(&b[cv::KEY]["n"].i()).then(a["y"].f().partial_cmp(&b["y"].f()).unwrap_or(std::cmp::Ordering::Equal)));
    let extra=extra.into_iter().map(|n|{
        let k=n[cv::KEY]["n"].i();obj!("extra"=>k,"label"=>format!("Extra {k}"),"node"=>&n["id"])
    }).collect::<Vec<_>>();
    i.build();
    Ok(obj!("path"=>p,"title"=>title(p),"presentation"=>cv::presentation(&c),"slides"=>slides,"extra_pages"=>extra,"boxes"=>boxes,"backlinks"=>i.backlinks(p),
        "how_to_read"=>"boxes with general=true belong to the whole lecture, not to a slide; extra=N: on the blank page 'Extra N' the student added"))
}
pub fn call(app:&App,name:&str,args:&J,client:&str)->Outcome{
    let t=tool(name).ok_or_else(||bad(&format!("unknown tool: {name}")))?;
    if !matches!(args,J::Null|J::Dict(_)){return Err(bad("arguments must be an object"))}
    let schema=&t["inputSchema"];
    for k in schema["required"].arr(){
        if args.get(k.s()).is_none(){return Err(bad(&format!("missing argument: {}",k.s())))}
    }
    for (k,v) in args.fields(){
        let Some(prop)=schema["properties"].get(k)else{return Err(bad(&format!("unknown argument: {k}")))};
        let kind=prop["type"].s();
        if !matches!((kind,v),("string",J::Str(_))|("integer",J::Int(_))){return Err(bad(&format!("{k} must be a {kind}")))}
    }
    let (v,cfg)=app.current();
    let writable=cfg["writable"].yes();
    let p=args["path"].s();
    if !t["annotations"]["readOnlyHint"].yes(){
        if !writable{return Err(error(403,"read-only: the notes app runs without NOTES_APP_WRITE=1"))}
        v.normalize(p).map_err(guard)?;
        let (api,op)=match name{"create_note"=>("notes/create","create"),"append_to_note"=>("notes/append","append"),"write_note"=>("notes/save","write"),_=>return Err(bad("unknown tool"))};
        let mut body=obj!("path"=>p,"text"=>args["text"].s());
        if let Some(hash)=args.get("base_hash"){body.set("base",hash)}
        let audit=obj!("client"=>client,"reason"=>&args["reason"],"op"=>op);
        return match writer::notes(&v,&cfg,api,&body,Some(&audit)){
            Ok(mut d)=>{d.remove("backup");app.invalidate();Ok(d)}
            Err((409,d))=>{
                let (_,mut e)=error(409,d["error"].s());
                if d["current"].truth(){e.set("data",obj!("current_hash"=>&d["current"]["hash"],"current_text"=>&d["current"]["text"]))}
                Err((409,e))
            }
            Err((404,_))=>Err(missing()),
            Err((503,_))=>Err(error(503,"vault busy, retry later")),
            Err((_,d)) if d["error"].s().contains("the AI log is a symlink")=>Err(bad("the AI log is a symlink")),
            Err((400,d))=>Err(bad(d["error"].s())),
            Err(_)=>Err(error(500,"could not write the note")),
        }
    }
    let limit=|n:i64,max|args.get("limit").map_or(n,|x|x.integer().unwrap_or(if x.f()<0.{1}else{max})).clamp(1,max) as usize;
    if name=="recent_ai_changes"{return Ok(audit::recent(&v,&cfg,limit(20,200)))}
    let idx=app.index("",&v);
    let mut i=idx.lock().unwrap_or_else(|e|e.into_inner());
    match name{
        "list_notes"=>notes(&mut i,args,limit(500,2000)),
        "read_canvas"=>canvas(&mut i,p),
        "search_notes"=>Ok(search(&mut i,args["query"].s(),limit(20,100))),
        "get_backlinks"|"read_note"=>{
            let p=find(&mut i,p)?;
            i.build();
            let (links,missing_links)=i.links.get(&p).cloned().unwrap_or_default();
            let back=i.backlinks(&p);
            if name=="get_backlinks"{return Ok(obj!("path"=>p,"backlinks"=>back,"links"=>links,"unresolved_links"=>missing_links))}
            let b=cv::read(&i.v,&p,16<<20).map_err(|_|missing())?;
            let text=crate::rename::decode(&b).ok_or_else(||bad("not UTF-8 text; edit it in Obsidian"))?;
            let mut d=obj!("path"=>p.as_str(),"title"=>title(&p),"hash"=>crate::sha(&b),"text"=>text,"links"=>links,"unresolved_links"=>missing_links,"backlinks"=>back);
            meta(&i,&p,&mut d);d.set("writable",writable);Ok(d)
        }
        _=>Err(bad("unknown tool"))
    }
}
