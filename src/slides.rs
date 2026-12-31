//! Single background reader. Helper processes run without vault or index locks.
use std::fs::File;
use crate::{J,calendar,canvas as cv,diagram,disk,garble,http::{self,App},index::{Index,stamp},ocr,preferences,writer,vault::Vault,text::lower};
use std::{io::{self,Read},collections::{HashSet,HashMap},path::Path,sync::{Arc,Mutex,OnceLock,LazyLock},thread,time::{Duration,Instant}};
static LANG:LazyLock<String>=LazyLock::new(ocr::langs);
fn timestamp()->String{
    let t=calendar::wall(http::now() as i64);
    format!("{} {:02}:{:02}:{:02}",calendar::civil(t.div_euclid(86400)),t.div_euclid(3600).rem_euclid(24),t.div_euclid(60).rem_euclid(60),t.rem_euclid(60))
}
// Entries are keyed by file content, shared by duplicate paths. Attempt bits
// live for this process only, independently for reading and detection.
#[derive(Default)]
struct Attempts{
    failed_info:bool,
    text:[u64;5],
    diagram:[u64;5],
}
fn attempted(bits:&[u64;5],page:usize)->bool{bits[page/64]&(1<<(page%64))!=0}
fn mark(bits:&mut [u64;5],page:usize){bits[page/64]|=1<<(page%64)}
#[derive(Default)]
struct History{
    attempts:HashMap<String,Attempts>,
    counts:HashMap<String,usize>,
}
pub struct Worker{
    state:Mutex<J>,runner:OnceLock<thread::Thread>,active:Mutex<History>
}
impl Default for Worker{
    fn default()->Self{
        let diagrams=obj!("last_run"=>J::Null,"pages_checked"=>0,"diagrams"=>0,"described"=>0,"waiting"=>0,"describe"=>"off","errors"=>obj!());
        let state=obj!("running"=>false,"last_run"=>J::Null,"last_run_seconds"=>J::Null,"pdfs"=>0,"pages"=>0,"pages_text"=>0,"pages_ocr"=>0,"pages_missing"=>0,"errors"=>obj!(),"diagrams"=>diagrams);
        Self{state:Mutex::new(state),runner:OnceLock::new(),active:Mutex::default()}
    }
}
fn available()->bool{ocr::installed("pdftotext")&&ocr::installed("pdfinfo")}
fn language()->&'static str{if ocr::installed("pdftoppm"){&LANG}else{""}}
impl Worker{
    pub fn start(app:&Arc<App>){
        if !app.cfg["slide_reader"].yes()||!available(){return}
        let server=app.clone();
        match thread::Builder::new().name("slides".into()).stack_size(4<<20).spawn(move||{
            thread::sleep(Duration::from_secs(20));
            loop{
                if std::panic::catch_unwind(std::panic::AssertUnwindSafe(||server.slides.run(&server))).is_err(){
                    let mut state=server.slides.state.lock().unwrap_or_else(|e|e.into_inner());
                    state.set("running",false);state.set("errors",obj!("(run)"=>"slide worker failed"));
                    eprintln!("notes-app: slide worker failed")
                }
                thread::park_timeout(Duration::from_secs(600));
                thread::sleep(Duration::from_secs(30));
            }
        }){
            Ok(t)=>{let _=app.slides.runner.set(t.thread().clone());}
            Err(e)=>eprintln!("notes-app: slide worker unavailable: {e}"),
        }
    }
    pub fn poke(&self){if let Some(t)=self.runner.get(){t.unpark()}}
    pub fn status(&self,cfg:&J,provider:&crate::provider::Config)->J{
        let ocr=if !ocr::installed("tesseract"){"skipped: tesseract not installed (pages without a text layer stay without words)".into()}
            else if LANG.is_empty(){"skipped: tesseract has neither deu nor eng".into()}
            else if !ocr::installed("pdftoppm"){"skipped: pdftoppm (poppler-utils) not installed".into()}
            else{format!("on ({})",*LANG)};
        let mut d=self.state.lock().unwrap_or_else(|e|e.into_inner()).clone();
        let mut diagrams=std::mem::take(d.field_mut("diagrams").unwrap());d.remove("diagrams");
        d.set("reading",if available(){"on"}else{"off: poppler-utils not installed (pdftotext, pdfinfo)"});
        d.set("ocr",ocr);d.set("max_pages_per_run",&cfg["slide_pages"]);
        diagrams.set("describe",match provider.kind(){
            "runner"=>"off: provider runner is never used for this (Claude usage)".into(),
            p@("local"|"api")=>format!("on ({p})"),
            _=>String::from("off: no local or free AI provider (Settings > AI)")
        });
        d.set("diagrams",diagrams);d
    }
    pub fn run(&self,app:&App){
        let Some(_work)=crate::shutdown::begin()else{return};
        let Ok(mut history)=self.active.try_lock().or_else(|e|match e{
            std::sync::TryLockError::Poisoned(e)=>Ok(e.into_inner()),_=>Err(())
        })else{return};
        let (v,cfg)=app.current();
        let state=app.index("",&v);
        let lock=||state.lock().unwrap_or_else(|e|e.into_inner());
        let mut out=self.state.lock().unwrap_or_else(|e|e.into_inner()).clone();
        out.set("running",true);*self.state.lock().unwrap_or_else(|e|e.into_inner())=out.clone();
        let start=Instant::now();let mut errors=obj!();let mut diagrams=out["diagrams"].clone();
        let (files,valid)=v.walk_checked();
        let (mut pdfs,images)=order(&v,&files);
        let real=pdfs.len();pdfs.extend(images);
        let mut hashes=obj!();
        // A browser may have supplied an arbitrary subset of the pages.
        // Never infer the page count from the largest cached page number.
        let counts_file=Path::new(cfg["slide_cache"].s()).join("slide-counts.json");
        let use_disk=cfg["slide_cache"].truth()&&preferences::outside(&cfg,&counts_file);
        let saved=if use_disk&&counts_file.symlink_metadata().is_ok_and(|m|m.is_file()&&m.len()<16<<20){
            std::fs::read(&counts_file).ok().and_then(|b|crate::loads(&b).ok()).unwrap_or(J::Null)
        }else{J::Null};
        let mut counts=obj!();
        let max=cfg["slide_pages"].i().max(0) as usize;
        let mut budget=max;
        let mut waiting=0usize;let mut total=0usize;let mut text=0usize;let mut recognized=0usize;
        let mut jobs=vec![];
        for (n,p) in pdfs.iter().enumerate(){
            if crate::shutdown::stopping(){return}
            let pic=n>=real;
            let result=(||->io::Result<()>{
                let (f,h,meta)=open(&v,p,&state)?;
                hashes.set(p,J::List(vec![meta.stamp.0.into(),meta.stamp.1.into(),h.as_str().into()]));
                let path=ocr::file_arg(&f);
                let count=if pic{1}else{
                    if history.attempts.get(&h).is_some_and(|a|a.failed_info){
                        return Err(io::Error::other("PDF page count failed since startup"))
                    }
                    let n=if let Some(n)=history.counts.get(&h){*n}
                    else if (1..=300).contains(&saved[h.as_str()].i()){saved[h.as_str()].i() as usize}
                    else{ocr::count(&path).inspect_err(|_|{
                        history.attempts.entry(h.clone()).or_default().failed_info=true;
                    })?};
                    history.counts.insert(h.clone(),n);
                    counts.set(&h,n);n
                };
                let attempts=history.attempts.entry(h.clone()).or_default();
                let lang=language();
                if !pic{jobs.push((p,h.clone(),meta))}
                for k in 1..=count{
                    if crate::shutdown::stopping(){return Ok(())}
                    let id=k.to_string();
                    let mut page=lock().slide.record("slide-text",&h).map_or(J::Null,|doc|doc["pages"][id.as_str()].clone());
                    let retry=page["src"].s()=="error"&&!attempted(&attempts.text,k);
                    if page.null()||retry||!lang.is_empty()&&garble::reread(&page){
                        if budget==0{waiting+=1}
                        else{
                            budget-=1;

                            let result=if pic{
                                if lang.is_empty(){Ok(blank("none"))}else{ocr::image(&f,lang).map(garble::filtered)}
                            }else{ocr::page(&path,k,lang)};
                            let mut next=match result{
                                Ok(e)=>e,
                                Err(e)=>{report(&mut errors,&format!("{p}#{k}"),e);blank("error")}
                            };
                            if page["lines"].truth()&&(!next["lines"].truth()||matches!(page["src"].s(),"ocr"|"error")&&garble::chars(page["lines"].arr())>garble::chars(next["lines"].arr())){
                                next=page.clone();next.set("gc",3)
                            }
                            if next["src"].s()=="error"||retry{
                                mark(&mut attempts.text,k);
                                if retry&&matches!(next["src"].s(),"error"|"none"){next=page.clone()}
                            }
                            let old=page.clone();
                            let save=if old==next{Ok(())}else{commit(&v,&cfg,&state,p,meta,|i|{
                                let mut pages=i.slide.record("slide-text",&h).map_or_else(||obj!(),|x|x["pages"].clone());
                                if pages[id.as_str()]!=old{return Ok(())}
                                pages.set(&id,&next);
                                let d=obj!("pdf"=>p.as_str(),"sha256"=>h.as_str(),"pages"=>pages);
                                preferences::store(&mut i.slide,&cfg,&h,d).map_err(|(_,e)|io::Error::other(e["error"].s().to_owned()))?;
                                i.panels=Default::default();i.search_cache=Default::default();Ok(())
                            })};
                            match save{Ok(())=>page=next,Err(e)=>report(&mut errors,&format!("{p}#{k}"),e)}
                        }
                    }
                    total+=1;
                    if !page.null()&&matches!(page["src"].s(),""|"text"|"ocr"){text+=1;recognized+=usize::from(page["src"].s()=="ocr")}
                }
                Ok(())
            })();
            if let Err(e)=result{report(&mut errors,p,e)}
        }
        if valid.is_none()&&cfg["slide_cache"].truth(){
            if use_disk&&counts!=saved&&(!counts.fields().is_empty()||!saved.null())
                &&let Err(e)=disk::settings(&counts_file,crate::json::encode(&counts,false,None,false).as_bytes()){
                report(&mut errors,"(page counts)",e)
            }
            let path=Path::new(cfg["slide_cache"].s()).join("slide-text/hashes.json");
            let same=std::fs::symlink_metadata(&path).is_ok_and(|m|m.is_file()&&m.len()<16<<20)&&std::fs::read(&path).ok().and_then(|b|crate::loads(&b).ok()).as_ref()==Some(&hashes);
            if !same&&preferences::outside(&cfg,&path)&&let Err(e)=disk::settings(&path,crate::json::encode(&hashes,false,None,false).as_bytes()){report(&mut errors,"(hashes)",e)}
        }
        out.set("running",false);out.set("last_run",timestamp());out.set("last_run_seconds",format!("{:.2}",start.elapsed().as_secs_f64()).parse::<f64>().unwrap_or_default());
        out.set("pdfs",pdfs.len());out.set("pages",total);out.set("pages_text",text);out.set("pages_ocr",recognized);out.set("pages_missing",total.saturating_sub(text));out.set("errors",errors);out.set("pages_waiting",waiting);
        *self.state.lock().unwrap_or_else(|e|e.into_inner())=out.clone();
        if waiting>0&&max>0{self.poke()}
        let (mut checked,mut yes,mut pending)=(0usize,0usize,0usize);
        let mut errors=obj!();budget=max;
        let mut descriptions=cfg["diagram_describe"].i().max(0);
        let mut unavailable=false;
        for (p,h,meta) in jobs{
            let Some(doc)=lock().slide.record("slide-text",&h)else{continue};
            if doc["sha256"].s()!=h{continue}
            let Ok(f)=v.open(p)else{continue};
            if f.metadata().ok().is_none_or(|m|cv::identity(&m)!=meta){continue}
            let path=ocr::file_arg(&f);
            let mut data=lock().slide.record("slide-diagram",&h).map_or_else(||obj!("pdf"=>p.as_str(),"sha256"=>h.as_str(),"pages"=>obj!()),|a|(*a).clone());
            let mut pages=doc["pages"].fields().iter().filter_map(|(k,v)|Some((k.parse::<usize>().ok().filter(|n|(1..=300).contains(n))?,v))).collect::<Vec<_>>();
            pages.sort_by_key(|x|x.0);
            let tried=&mut history.attempts.entry(h.clone()).or_default().diagram;
            for (k,layer) in &pages{
                if crate::shutdown::stopping(){return}
                let id=k.to_string();
                let old=&data["pages"][id.as_str()];
                if !attempted(tried,*k)&&(old["reason"].s()=="error"||old["v"].i()!=5){
                    if budget==0{pending+=1;continue}
                    budget-=1;

                    if data["layout_v"].i()!=5{
                        let last=pages.len().min(12).saturating_sub(1);
                        let sample=if last<2{vec![]}else{(0..=last).filter_map(|n|ocr::vector(&path,1+((n*(pages.len()-1)) as f64/last as f64).round_ties_even() as usize).ok()).collect()};
                        data.set("layout",diagram::layout(&sample));data.set("layout_v",5)
                    }
                    let mut entry=ocr::detect(&path,*k,layer["lines"].arr(),&data["layout"]).unwrap_or_else(|e|{
                        report(&mut errors,&format!("{p}#{k}"),e);
                        obj!("v"=>5,"diagram"=>false,"reason"=>"error","f"=>obj!(),"geom"=>obj!())
                    });
                    if entry["reason"].s()=="error"{mark(tried,*k)}
                    let result=commit(&v,&cfg,&state,p,meta,|i|{
                        let mut fresh=i.slide.record("slide-diagram",&h).map_or_else(||data.clone(),|a|(*a).clone());
                        let current=&fresh["pages"][id.as_str()];
                        if current!=&data["pages"][id.as_str()]||entry["reason"].s()=="error"&&!current.null(){
                            data=fresh;return Ok(())
                        }
                        for field in ["pdf","sha256","layout","layout_v"]{fresh.set(field,&data[field])}
                        for key in ["desc","desc_model","desc_at"]{
                            if let Some(old)=fresh["pages"][id.as_str()].get(key){entry.set(key,old)}
                        }
                        if !matches!(fresh["pages"],J::Dict(_)){return Err(io::Error::other("invalid diagram cache"))}
                        fresh.field_mut("pages").unwrap().set(&id,entry);
                        data=fresh;
                        store_diagrams(i,&cfg,&h,&data)
                    });
                    if let Err(e)=result{report(&mut errors,&format!("{p}#{k}"),e)}
                }
                checked+=1;
                let previous=&data["pages"][id.as_str()];
                if !previous["diagram"].yes(){continue}
                yes+=1;
                if unavailable||previous["desc"].truth()||previous["desc_fail"].i()>=2{continue}
                let ai=app.providers.get();
                if !matches!(ai.kind(),"local"|"api"){continue}
                if descriptions==0{pending+=1;continue}
                descriptions-=1;
                let prompt=diagram::prompt(previous,layer["lines"].arr());
                let schema=crate::loads(include_bytes!("description.json")).unwrap();
                let result=match ai.complete(include_str!("description.txt"),&prompt,Some(&schema),180,None){
                    Ok(d)=>d,
                    Err((_,e))=>{
                        unavailable=true;errors.set("(describe)",e["error"].s().chars().take(200).collect::<String>());continue
                    }
                };
                let description=match &result["json"]["description"]{J::Str(t)=>t,_=>result["text"].s()};
                let description=description.trim_matches(crate::text::space).chars().take(4000).collect::<String>();
                let save=commit(&v,&cfg,&state,p,meta,|i|{
                    let Some(doc)=i.slide.record("slide-diagram",&h)else{return Ok(false)};
                    let mut d=(*doc).clone();
                    if &d["pages"][id.as_str()]!=previous{return Ok(false)}
                    let e=d.field_mut("pages").unwrap().field_mut(&id).unwrap();
                    if description.is_empty(){e.set("desc_fail",previous["desc_fail"].i().saturating_add(1))}
                    else{
                        e.set("desc",description.as_str());e.set("desc_model",format!("{}:{}",ai.kind(),ai.model()));e.set("desc_at",timestamp())
                    }
                    store_diagrams(i,&cfg,&h,&d)?;
                    i.search_cache=Default::default();
                    Ok(!description.is_empty())
                });
                match save{
                    Ok(true)=>diagrams.set("described",diagrams["described"].i().saturating_add(1)),
                    Err(e)=>report(&mut errors,&format!("{p}#{k}"),e),
                    _=>{}
                }
            }
        }
        diagrams.set("last_run",timestamp());diagrams.set("pages_checked",checked);diagrams.set("diagrams",yes);diagrams.set("waiting",pending);diagrams.set("errors",errors);out.set("diagrams",diagrams);
        *self.state.lock().unwrap_or_else(|e|e.into_inner())=out;
    }
}
fn blank(src:&str)->J{obj!("w"=>1600,"h"=>900,"lines"=>J::List(vec![]),"src"=>src)}
fn report(errors:&mut J,key:&str,e:io::Error){
    if errors.fields().len()<1000{errors.set(key,e.to_string().chars().take(200).collect::<String>())}
}
fn open(v:&Vault,p:&str,index:&Mutex<Index>)->io::Result<(File,String,cv::Identity)>{
    let mut f=v.open(p.strip_prefix("image://").unwrap_or(p)).map_err(io::Error::other)?;
    let meta=f.metadata()?;
    if !meta.is_file(){return Err(io::Error::other("not a file"))}
    let identity=cv::identity(&meta);
    let known=index.lock().unwrap_or_else(|e|e.into_inner()).slide.cached_hash(p,identity);
    if let Some(h)=known{return Ok((f,h,identity))}
    let mut hash=ring::digest::Context::new(&ring::digest::SHA256);
    let mut buf=[0;65536];
    loop{let n=f.read(&mut buf)?;if n==0{break}hash.update(&buf[..n]);}
    let h:String=hash.finish().as_ref().iter().map(|v|format!("{v:02x}")).collect();
    if cv::identity(&f.metadata()?)!=identity{return Err(io::Error::other("slide changed while hashing"))}
    index.lock().unwrap_or_else(|e|e.into_inner()).slide.save_hash(p,identity,&h);
    Ok((f,h,identity))
}
fn commit<T>(v:&Vault,cfg:&J,index:&Mutex<Index>,p:&str,meta:cv::Identity,f:impl FnOnce(&mut Index)->io::Result<T>)->io::Result<T>{
    let spaces=writer::protected(cfg);
    let _hold=disk::lock(v,&spaces)?;
    let mut i=index.lock().unwrap_or_else(|e|e.into_inner());
    if i.v.stat(p.strip_prefix("image://").unwrap_or(p)).ok().is_none_or(|m|cv::identity(&m)!=meta){return Err(io::Error::other("slide changed meanwhile"))}
    f(&mut i)
}
fn store_diagrams(i:&mut Index,cfg:&J,h:&str,d:&J)->io::Result<()>{
    let file=Path::new(&i.slide.root).join(format!("slide-diagram/{h}.json"));
    if i.slide.root.is_empty(){
        i.slide.remember_in("slide-diagram",h,d.clone()).map_err(io::Error::other)?;
    }else{
        if !preferences::outside(cfg,&file){return Err(io::Error::other("invalid diagram location"))}
        disk::settings(&file,crate::json::encode(d,false,None,false).as_bytes())?;
        i.slide.forget_in("slide-diagram",h);
    }
    Ok(())
}
fn order(v:&Vault,files:&[String])->(Vec<String>,Vec<String>){
    let mut pdfs=vec![];let mut images=vec![];let mut seen=HashSet::new();
    let have=files.iter().collect::<HashSet<_>>();
    for path in files{
        if !lower(path).ends_with(".canvas")||lower(path).contains(".sync-conflict-"){continue}
        let Some(c)=cv::read(v,path,cv::MAX).ok().and_then(|b|cv::parse(&b).ok())else{continue};
        let pdf=cv::presentation(&c)["pdf"].s().to_owned();
        if have.contains(&pdf)&&seen.insert(pdf.clone()){pdfs.push(pdf)}
        for s in cv::slides(&c){
            if let Some(m)=cv::slide_meta(s,true)&&!m["pdf"].truth(){
                let f=s["file"].s();
                if have.contains(&f.to_owned())&&seen.insert(f.into()){images.push(format!("image://{f}"))}
            }
        }
    }
    let mut rest=files.iter().filter(|p|lower(p).ends_with(".pdf")&&!seen.contains(*p)).cloned().collect::<Vec<_>>();
    rest.sort_by_cached_key(|p|std::cmp::Reverse(v.stat(p).map_or(0,|m|stamp(&m).0)));
    pdfs.extend(rest);
    (pdfs,images)
}
