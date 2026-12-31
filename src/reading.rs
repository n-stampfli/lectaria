//! Read handlers share one index per space. No write or external service is invoked.
use crate::{J,calendar,canvas as cv,config,index::{Index,title,mtime,strings},ink,rename,render::{self,Renderer},settings,sha,text::*,vault::{kind,Vault}};
use std::{io::Read,path::Path,collections::HashMap};
pub const ROUTES:&[&str]=&["slide-concepts","slide-concepts/stats","courses","course","review","note","source","tree","graph","search","new","stats","tags","tag","semesters","settings","canvas","slide-text","annotation","attachment-folder","lecture-name","rename-preview","lecture-rename-preview","folder-rename-preview"];
type Result=std::result::Result<J,String>;
fn attachment(i:&Index,p:&str)->String {
    folder(&i.v,i.st["attachment_folder"].s(),p)
}
pub fn folder(v:&Vault,setting:&str,p:&str)->String {
    let mut bytes=vec![];
    let fallback;
    let setting=if setting.is_empty()
        &&let Ok(f)=crate::vault::checked_open(&v.root,&v.root.join(".obsidian/app.json"))
        &&f.metadata().is_ok_and(|m|m.is_file()&&m.len()<1_000_000)
        &&f.take(1_000_000).read_to_end(&mut bytes).is_ok()
        &&let Ok(d)=crate::loads(&bytes){
            fallback=d;
            fallback["attachmentFolderPath"].s()
        }else{setting};
    let folder=match setting{
        ""|"/"=>return String::new(),
        "."|"./"=>dirname(p).to_owned(),
        s if s.starts_with("./")=>join(dirname(p),&s[2..]),
        s=>s.to_owned()
    };
    let folder=normpath(folder.trim_matches('/'));
    v.normalize(&folder).unwrap_or("").into()
}
fn warnings(i:&Index,cfg:&J)->Vec<String>{
    let mut warnings=i.warning.iter().cloned().collect::<Vec<_>>();
    if cfg["writable"].yes(){
        warnings.extend(crate::disk::PRUNE_WARNING.lock().unwrap_or_else(|e|e.into_inner()).iter().cloned());
        let hint="add the line  .notes-app  to the Syncthing ignore patterns of this folder (Syncthing web UI -> folder -> Edit -> Ignore Patterns, i.e. the file .stignore in the vault root)";
        let root=&i.v.root;
        if let Ok(f)=crate::vault::checked_open(root,&root.join(".stignore")){
            let mut buf=vec![];let _=f.take(1_000_000).read_to_end(&mut buf);
            if !splitlines(&String::from_utf8_lossy(&buf)).iter().any(|line|{
                let mut p=line.trim_matches(space);
                while p.starts_with("(?")&&let Some((_,after))=p.split_once(')'){p=after}
                matches!(p,".notes-app"|"/.notes-app"|".notes-app/"|"/.notes-app/"|".*"|"/.*")
            }){warnings.push(format!("Syncthing would sync .notes-app/ (backups, trash): {hint}"))}
        }else{warnings.push(format!("no .stignore in the vault: if Syncthing syncs this folder, {hint}"))}
    }
    warnings.extend(cfg["spaces"].arr().iter().filter_map(config::problem));
    if cfg["writable"].yes()&&i.st["attachment_folder"].null(){
        warnings.push("Pasted PDFs and pictures go to the top of the vault: no attachment folder is set (Settings > Attachments, e.g. Anhänge).".into())
    }
    warnings
}
pub fn decks(i:&Index,p:&str,text:&str)->Vec<J>{
    full_decks(i,p,text).into_iter().map(|mut d|{d.remove("pages");d}).collect()
}
pub fn full_decks(i:&Index,p:&str,text:&str)->Vec<J>{
    let r=&i.resolver;
    let images=cv::note_images(text,|k,t|if k=="wiki"{r.resolve(t,p)}else{render::resolve(t,p,r)}.map(String::from));
    cv::decks(&images).iter().map(|d|{
        let names=cv::deck_names(d);let dir=d["folder"].s();
        let pdf=names.iter().find_map(|name|{
            let base=if name==basename(dir){dirname(dir)}else{dir};
            let file=format!("{name}.pdf");
            r.lookup(&join(base,&file)).or_else(||r.resolve(&file,p))
        });
        let name=pdf.map(|f|splitext(basename(f)).0).or_else(||names.first().map(String::as_str)).unwrap_or("Slides");
        obj!("key"=>&d["key"],"name"=>name,"slides"=>d["files"].arr().len(),"pdf"=>pdf,"pages"=>&d["pages"])
    }).collect()
}
fn note(i:&mut Index,p:&str,write:bool,query:&str)->Result{
    if !lower(p).ends_with(".md"){return Err("not a note".into())}
    let f=i.v.open(p)?;
    let m=f.metadata().map_err(|_|"not found")?;
    if !m.is_file(){return Err("not found".into())}
    if m.len()>16<<20{return Err("file too large".into())}
    let mut bytes=Vec::new();f.take((16<<20)+1).read_to_end(&mut bytes).map_err(|_|"not found")?;
    let text=String::from_utf8_lossy(&bytes);
    i.build();
    let r=Renderer{vault:Some(&i.v),resolver:&i.resolver,query}.render(&text,p)?;
    let canvas=i.alias.get(p);
    let folders=if i.st["canvas_folders"].null(){vec!["Vorlesung".into(),"Übung".into()]}else{strings(&i.st["canvas_folders"])};
    let default=kind(p)=="note"&&key(dirname(p)).split('/').any(|s|folders.iter().any(|x|!x.is_empty()&&s.starts_with(&key(x))));
    let mut out=obj!("path"=>p,"hash"=>sha(&bytes),"title"=>title(p),"kind"=>kind(p),"mtime"=>mtime(&m),"size"=>m.len() as i64,
        "backlinks"=>i.backlinks(p),"conflicts"=>i.conflicts(p),"decks"=>if write{decks(i,p,&text)}else{vec![]},
        "canvas"=>canvas.map(String::as_str),"canvas_slides"=>canvas.is_some_and(|c|i.claims.get(c).is_some_and(|x|x.1)),"canvas_default"=>default);
    if let Some(info)=i.info.get(p){for (k,v) in info.fields(){out.set(k,v)}}
    if let J::Dict(v)=r {for (k,x) in v{out.set(&k,x)}}
    Ok(out)
}
fn source(v:&Vault,p:&str,writable:bool)->Result{
    v.normalize(p)?;
    if !lower(p).ends_with(".md"){return Err("only .md notes can be written".into())}
    let raw=cv::read(v,p,16<<20)?;
    if raw.len()>16<<20{return Err("file too large".into())}
    let mut out=crate::writer::source(p,&raw);
    out.set("writable",writable);Ok(out)
}
fn layer(v:&Vault,c:&J)->J{
    let Some(n)=c["nodes"].arr().iter().find(|n|ink::is_ink_node(n))else{
        return obj!("path"=>J::Null,"hash"=>"","items"=>J::List(vec![]),"node"=>J::Null)
    };
    let mut out=obj!("path"=>&n["file"],"hash"=>"","items"=>J::List(vec![]),"node"=>&n["id"]);
    if let Ok(raw)=cv::read(v,n["file"].s(),16<<20) && raw.len()<=16<<20{
        out.set("hash",sha(&raw));
        if let Some((items,b))=ink::from_svg(&raw){out.set("items",ink::fit(items,b,n))}else{out.set("foreign",true)}
    }
    out
}
pub fn canvas(i:&mut Index,p:&str,write:bool,query:&str)->Result{
    i.v.normalize(p)?;
    if !lower(p).ends_with(".canvas"){return Err("not a canvas (.canvas)".into())}
    let raw=cv::read(&i.v,p,cv::MAX)?;
    let mut c=cv::parse(&raw).map_err(|e|format!("cannot read this canvas: {e}"))?;
    // Only load slide text for a highlight or a box that needs it.
    cv::annotate(&mut c,|n|i.slide.for_node(&i.v,n));
    i.list();
    let renderer=Renderer{resolver:&i.resolver,vault:Some(&i.v),query};
    let mut html_bytes=0;
    let mut html=obj!();let mut files=obj!();let names=cv::by_name(&c);
    for n in c["nodes"].arr(){
        let id=n["id"].s();
        if n["type"].s()=="text" {
            let content=renderer.render(n["text"].s(),p)?;
            html_bytes+=content["html"].s().len();
            if html_bytes>32<<20{return Err("rendered note too large".into())}
            html.set(id,&content["html"]);
        }
        if n["type"].s()=="file"{
            let f=n["file"].s();let ok=i.v.stat(f).is_ok_and(|m|m.is_file());
            let overlay=ok&&cv::slide_meta(n,names).is_some()&&i.v.stat(&format!("{f}.excalidraw.svg")).is_ok_and(|m|m.is_file());
            files.set(id,obj!("exists"=>ok,"overlay"=>overlay,"image"=>cv::picture(f)))
        }
    }
    if let Some(n)=cv::note_node(&c)&&let Ok(t)=i.v.read_text(n["file"].s())&&let Ok(r)=renderer.render(&t,n["file"].s()){
        if html_bytes+r["html"].s().len()>32<<20{return Err("rendered note too large".into())}
        html.set(n["id"].s(),&r["html"])
    }
    let pres=cv::presentation(&c);let boxes=cv::boxes(&c);let note=cv::canvas_note(&c);let ink=layer(&i.v,&c);
    Ok(obj!("path"=>p,"title"=>title(p),"hash"=>sha(&raw),"canvas"=>c,"html"=>html,"files"=>files,"presentation"=>pres,"boxes"=>boxes,"writable"=>write,"note"=>note,"ink"=>ink))
}
fn annotation(v:&Vault,p:&str)->Result{
    v.normalize(p)?;
    if !matches!(lower(splitext(p).1).as_str(),".png"|".jpeg"|".jpg"|".gif"|".webp"){return Err("only PNG, JPEG, WebP or GIF images can be annotated".into())}
    v.resolve(p)?;
    let name=format!("{p}.excalidraw.json");
    if let Ok(path)=v.resolve(&name)&&path==v.root.join(&name)&&let Ok(bytes)=cv::read(v,&name,16<<20)&&bytes.len()<=16<<20{
        return Ok(obj!("image"=>p,"scene"=>crate::loads(&bytes).unwrap_or_default(),"hash"=>sha(&bytes)))
    }
    Ok(obj!("image"=>p,"scene"=>J::Null,"hash"=>""))
}
pub fn handle(i:&mut Index,cfg:&J,sid:&str,api:&str,q:impl Fn(&str)->String,has_path:bool)->Result{
    let write=sid.is_empty()&&cfg["writable"].yes();
    let query=if sid.is_empty(){String::new()}else{format!("space={sid}&")};
    let path=q("path");let p=&path;
    match api{
        "slide-concepts"=>crate::concepts::panel(i,Some(p)),
        "slide-concepts/stats"=>crate::concepts::panel(i,None),
        "courses"=>Ok(crate::study::courses(i,write)),
        "course"=>crate::study::course(i,&q("subject")),
        "review"=>crate::study::queue(i,cfg,&q("subject")),
        "note"=>note(i,p,write,&query),
        "source"=>source(&i.v,p,write),
        "canvas"=>canvas(i,p,write,&query),
        "annotation"=>annotation(&i.v,&q("image")),
        "attachment-folder"=>{let n=q("note");i.v.normalize(&n)?;Ok(obj!("folder"=>attachment(i,&n)))}
        "lecture-name"=>{
            let f=q("folder");let f=f.trim_matches('/');
            if !f.is_empty(){i.v.normalize(f)?;}
            i.list();
            let notes=i.files.iter().filter(|x|dirname(x)==f&&lower(x).ends_with(".md")).cloned().collect::<Vec<_>>();
            let name=rename::lecture_name(&q("pdf"),&notes);let note=join(f,&format!("{name}.md"));
            let att=attachment(i,&note);
            Ok(obj!("name"=>name,"note"=>note,"attachments"=>if att.is_empty(){"/"}else{&att}))
        }
        "slide-text"=>{
            let pdf=q("pdf");i.v.normalize(&pdf)?;
            let data=i.slide.get(&i.v,&pdf).ok_or("no text known for this PDF")?;
            Ok(obj!("pdf"=>pdf,"pages"=>&data["pages"]))
        }
        "search"=>Ok(i.search(&q("q").chars().take(200).collect::<String>(),100)),
        "rename-preview"|"folder-rename-preview"|"lecture-rename-preview"=>rename::preview(i,api,p,&q("new")),
        _=>{
            if api=="graph"&&has_path{i.v.normalize(p)?;}
            let since=if api=="new"{calendar_date(&q("since"))?}else{String::new()};
            i.build();
            let st=&i.st;
            Ok(match api {
                "graph" if has_path=>{
                    let d=q("depth");
                    let depth=if !d.is_empty()&&d.chars().all(digit){crate::pattern::number(&d).ok_or("invalid depth")?.clamp(1,3)}else{1};
                    i.local(p,depth as usize,150)
                }
                "graph"=>i.graph.clone(),
                "new"=>i.new_since(&since),
                "tags"=>obj!("tags"=>i.tags()),
                "tag"=>{let s=q("name");let name=s.trim_matches(space).trim_start_matches('#');obj!("name"=>name,"notes"=>if name.is_empty(){J::List(vec![])}else{i.tagged(name)})}
                "semesters"=>i.semesters(),
                "tree"=>{
                    let mut tree=i.tree(q("attachments")=="1");
                    let ai=cfg["diagram_enabled"].yes()&&sid.is_empty();
                    tree.set("writable",write);tree.set("diagram_ai",write&&ai);tree.set("ai",ai);
                    tree.set("hidden",st["ignore"].arr().len());tree.set("settings_writable",cfg["settings"].truth()&&sid.is_empty());
                    let spaces=cfg["spaces"].arr().iter().map(|s|obj!("id"=>&s["id"],"name"=>&s["name"])).collect::<Vec<_>>();
                    let space=spaces.iter().find(|s|s["id"].s()==sid).cloned();
                    tree.set("spaces",spaces);tree.set("space",space);tree
                }
                "stats"=>{
                    let nodes=i.graph["nodes"].arr();
                    let count=nodes.iter().filter(|n|n["kind"].s()=="unresolved").count();
                    let att=attachment(i,"x/y.md");
                    obj!("files"=>i.files.len(),"notes"=>nodes.len()-count,"unresolved"=>count,"edges"=>i.graph["edges"].arr().len(),
                        "ignore"=>i.v.ignore.clone(),"attachment_folder"=>write.then_some(if att.is_empty(){"/"}else{&att}),
                        "timings_ms"=>&i.timings,"parsed_notes_last_build"=>i.parsed,"warnings"=>if sid.is_empty(){warnings(i,cfg)}else{i.warning.iter().cloned().collect()})
                }
                "settings"=>{
                    let mut top=HashMap::new();
                    for f in &i.files{if lower(f).ends_with(".md")&&let Some((k,_))=f.split_once('/'){let order=top.len();top.entry(k).or_insert((0usize,order)).0+=1}}
                    let mut folders=top.into_iter().collect::<Vec<_>>();folders.sort_by_cached_key(|x|(fold(x.0),x.1.1));
                    let folders=folders.into_iter().map(|(k,(n,_))|obj!("name"=>k,"notes"=>n,"subject"=>calendar::subject(&format!("{k}/x"),st)["name"].s())).collect::<Vec<_>>();
                    let mut env=strings(&cfg["ignore"]);
                    for sp in cfg["spaces"].arr(){let s=sp["in_vault"].s();if !s.is_empty()&&!s.split('/').any(|x|x.starts_with('.')){env.push(s.into())}}
                    obj!("settings"=>st,"hash"=>settings::digest(st),"source"=>if Path::new(cfg["settings"].s()).is_file(){"file"}else{"example"},
                        "writable"=>cfg["settings"].truth(),"env_ignore"=>env,"folders"=>folders,"legend"=>&i.graph["legend"],"warnings"=>warnings(i,cfg))
                }
                _=>unreachable!()
            })
        }
    }
}
fn calendar_date(s:&str)->std::result::Result<String,String>{settings::date(s).ok_or_else(||"since must be YYYY-MM-DD".into())}

