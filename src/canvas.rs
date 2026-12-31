use crate::{J,loads,pattern::*,text::*,settings::repr,index::*,vault::Vault};
use std::{fs,io::Read,path::Path,collections::{HashSet,HashMap},sync::Arc};
pub const MAX:usize=5<<20;
pub const KEY:&str="notesApp";
const FIELDS:[&str;9]=["slide","slideNode","page","x","y","near","tag","by","extra"];
pub fn num(v:&J)->bool{matches!(v,J::Float(_)|J::Int(_))&&v.f().is_finite()}
pub fn validate(c:&J)->Result<(),String>{
    if !matches!(c,J::Dict(_)){return Err("a canvas is a JSON object".into())}
    for k in ["nodes","edges"]{
        if c.get(k).is_some()&&!matches!(c[k],J::List(_)){return Err("nodes and edges must be lists".into())}
        if c[k].arr().len()>5000{return Err("too many nodes".into())}
    }
    let mut ids=HashSet::new();
    for n in c["nodes"].arr(){
        let id=n["id"].s();
        if id.is_empty(){return Err("every node needs an id".into())}
        if !ids.insert(id){return Err(format!("duplicate node id {}",repr(id)))}
        if !matches!(n["type"],J::Str(_)){return Err("every node needs a type".into())}
        for k in ["x","y","width","height"]{
            if !num(&n[k]){return Err(format!("node {}: {k} must be a number",repr(id)))}
        }
        match n["type"].s(){
            "text" if n.get("text").is_some_and(|x|!matches!(x,J::Str(_)))=>return Err("text must be a string".into()),
            "file" if !matches!(n["file"],J::Str(_))=>return Err("a file node needs a file".into()),_=>{}
        }
    }
    for e in c["edges"].arr(){
        if !matches!(e["id"],J::Str(_)){return Err("every edge needs an id".into())}
        if !ids.contains(e["fromNode"].s())||!ids.contains(e["toNode"].s()){return Err(format!("edge {} points to a missing node",repr(e["id"].s())))}
    }
    Ok(())
}
pub fn parse(raw:&[u8])->Result<J,String>{
    if raw.len()>MAX{return Err("canvas too large".into())}
    let s=std::str::from_utf8(raw.strip_prefix(&[239,187,191]).unwrap_or(raw)).map_err(|_|"canvas is not UTF-8")?;
    if s.trim_matches(space).is_empty(){return Ok(obj!("nodes"=>J::List(vec![]),"edges"=>J::List(vec![])))}
    let mut c=crate::json::canvas_document(s).map_err(|e|format!("not JSON: {e}"))?;
    if matches!(c["nodes"],J::List(_))&&matches!(c["edges"],J::List(_)){
        let ids=c["nodes"].arr().iter().map(|n|n["id"].s().to_owned()).collect::<HashSet<_>>();
        c.array_mut("edges").retain(|e|matches!(e["id"],J::Str(_))&&ids.contains(e["fromNode"].s())&&ids.contains(e["toNode"].s()))
    }
    validate(&c)?;Ok(c)
}
pub fn read(v:&Vault,path:&str,max:usize)->Result<Vec<u8>,String>{
    let f=v.open(path)?;
    let m=f.metadata().map_err(|_|"not found")?;
    if !m.is_file(){return Err("not found".into())}
    let mut bytes=Vec::new();
    f.take(max as u64+1).read_to_end(&mut bytes).map_err(|_|"unreadable file")?;
    Ok(bytes)
}
fn explicit(n:&J)->bool{n["type"].s()=="file"&&n[KEY]["role"].s()=="slide"&&n[KEY]["page"].integer().is_some()}
pub fn by_name(c:&J)->bool{!c["nodes"].arr().iter().any(explicit)}
pub fn slide_meta(n:&J,names:bool)->Option<J>{
    if n["type"].s()!="file"{return None}
    if explicit(n){return Some(n[KEY].clone())}
    if !names{return None}
    let file=n["file"].s();let base=basename(file);let folder=dirname(file);
    let (name,ext)=base.rsplit_once('.')?;
    let (pdf,digits)=if ci(ext)=="png" && let Some((stem,d))=name.rsplit_once("-p").or_else(||name.rsplit_once("-P")) && !stem.is_empty()&&d.chars().count()>=3 {
        (join(folder,&format!("{stem}.pdf")),d)
    }else if !folder.is_empty() && matches!(ci(ext).as_str(),"png"|"webp"|"jpeg"|"jpg")&&name.get(..4).is_some_and(|s|s.eq_ignore_ascii_case("page")){
        let d=name[4..].strip_prefix(['-','_']).unwrap_or(&name[4..]);
        if d.chars().count()>4{return None}
        (format!("{folder}.pdf"),d)
    }else{return None};
    Some(obj!("role"=>"slide","pdf"=>pdf,"page"=>number(digits)?))
}
pub fn slides(c:&J)->Vec<&J>{
    let names=by_name(c);
    let mut nodes=c["nodes"].arr().iter().filter_map(|n|Some((n,slide_meta(n,names)?["page"].i()))).collect::<Vec<_>>();
    nodes.sort_by(|(a,i),(b,j)|i.cmp(j).then(a["y"].f().partial_cmp(&b["y"].f()).unwrap_or(std::cmp::Ordering::Equal)).then(a["x"].f().partial_cmp(&b["x"].f()).unwrap_or(std::cmp::Ordering::Equal)));
    nodes.into_iter().map(|x|x.0).collect()
}
pub fn presentation(c:&J)->J{
    let slides=slides(c);
    let Some(first)=slides.first() else{return J::Null};
    let note=slides.iter().find_map(|n|if let J::Str(s)=&n[KEY]["note"]{Some(s.as_str())}else{None});
    obj!("pdf"=>&slide_meta(first,true).unwrap()["pdf"],"note"=>note,"slides"=>slides.len())
}
pub fn note_node(c:&J)->Option<&J>{
    c["nodes"].arr().iter().find(|n|n["type"].s()=="file"&&lower(n["file"].s()).ends_with(".md")&&n[KEY]["role"].s()=="note")
}
pub fn canvas_note(c:&J)->Option<String>{
    if let J::Str(s)=&presentation(c)["note"] {Some(s.clone())}else{note_node(c).map(|n|n["file"].s().into())}
}
pub fn is_box(n:&J,names:bool)->bool{
    matches!(n["type"].s(),"text"|"file"|"link")&&!crate::ink::is_ink_node(n)&&slide_meta(n,names).is_none()
}
pub fn round4_value(v:&J)->J {
    // Python scales an integer exactly before its first float conversion.
    if let J::Int(n)=v {
        return scaled(format!("{n}0000").parse().unwrap_or_default())
    }
    round4(v.f())
}
fn round4(v:f64)->J {scaled(v*10000.)}
fn scaled(v:f64)->J {
    let x=(v+0.5).floor()/10000.;
    if x.fract()!=0.{x.into()}
    else if x.abs()<i64::MAX as f64{(x as i64).into()}
    else{J::Int(format!("{x:.0}").into())}
}
#[derive(Clone,Copy)]
struct Rect(f64,f64,f64,f64);
impl Rect {
    fn of(n:&J)->Self{Self(n["x"].f(),n["y"].f(),n["width"].f(),n["height"].f())}
    fn distance(self,x:f64,y:f64)->f64{
        (self.0-x).max(0.).max(x-(self.0+self.2)).hypot((self.1-y).max(0.).max(y-(self.1+self.3)))
    }
    fn overlap(self,r:Self)->f64 {
        ((self.0+self.2).min(r.0+r.2)-self.0.max(r.0)).max(0.)*((self.1+self.3).min(r.1+r.3)-self.1.max(r.1)).max(0.)
    }
}
fn near(page:&J,x:f64,y:f64)->J{
    if page["lines"].null(){return J::Null}
    let x=x.clamp(0.,1.)*page.get("w").map_or(1600.,J::f);
    let y=y.clamp(0.,1.)*page.get("h").map_or(900.,J::f);
    let d=|l:&J|Rect(l["x"].f(),l["y"].f(),l["w"].f(),l["h"].f()).distance(x,y);
    page["lines"].arr().iter().min_by(|a,b|d(a).partial_cmp(&d(b)).unwrap_or(std::cmp::Ordering::Equal)).map_or("",|l|l["t"].s()).into()
}
enum Page {
    Single(J),
    Cached(Arc<J>,String),
}
impl std::ops::Deref for Page{
    type Target=J;
    fn deref(&self)->&J{
        match self{
            Self::Single(j)=>j,
            Self::Cached(doc,id)=>&doc["pages"][id.as_str()],
        }
    }
}
fn link_for(n:&J,targets:&[(&J,Rect)],edges:&[J],page:&mut dyn FnMut(&J)->Page)->J{
    if targets.is_empty()||n[KEY]["general"].yes(){return J::Null}
    let arrow=edges.iter().filter(|e|e["fromNode"]==n["id"]).find_map(|e|Some((targets.iter().find(|(s,_)|s["id"]==e["toNode"])?.0,e)));
    let (s,x,y,by)=if let Some((s,e))=arrow{
        let a=&e[KEY]["at"];
        let (x,y)=if num(&a["x"])&&num(&a["y"]){(a["x"].f(),a["y"].f())}else{match e["toSide"].s(){
            "top"=>(0.5,0.),"bottom"=>(0.5,1.),"left"=>(0.,0.5),"right"=>(1.,0.5),_=>(0.5,0.5)
        }};
        (s,x,y,"arrow")
    }else{
        let r=Rect::of(n);let (x,y)=(r.0+r.2/2.,r.1+r.3/2.);
        let mut best=0;let mut overlap=0.;let mut distance=f64::INFINITY;
        for (i,(_,t)) in targets.iter().enumerate(){
            let area=t.overlap(r);
            if area>overlap{overlap=area;best=i}
            else if overlap==0.{
                let d=t.distance(x,y);
                if d<distance{distance=d;best=i}
            }
        }
        let (s,t)=targets[best];
        if t.2==0.||t.3==0.{return J::Null}
        (s,(x-t.0)/t.2,(y-t.1)/t.3,if overlap>0.{"overlap"}else{"nearest"})
    };
    let (x,y)=if let Some((_,e))=arrow && num(&e[KEY]["at"]["x"]) && num(&e[KEY]["at"]["y"]){
        let a=&e[KEY]["at"];
        (round4_value(&a["x"]),round4_value(&a["y"]))
    }else{(round4(x),round4(y))};
    if s["type"].s()=="group"{
        let k=s[KEY]["n"].i();
        return obj!("slideNode"=>&s["id"],"x"=>x,"y"=>y,"near"=>"","tag"=>format!("Extra {k}"),"by"=>by,"extra"=>k)
    }
    let k=slide_meta(s,true).unwrap()["page"].i();
    let text=near(&page(s),x.f(),y.f());
    obj!("slide"=>&s["file"],"slideNode"=>&s["id"],"page"=>k,"x"=>x,"y"=>y,"near"=>text,"tag"=>format!("Slide {k}"),"by"=>by)
}
fn highlight_text(page:&J,r:&J)->String{
    let mut lines=page["lines"].arr().iter().collect::<Vec<_>>();
    lines.sort_by(|a,b|a["y"].f().partial_cmp(&b["y"].f()).unwrap_or(std::cmp::Ordering::Equal).then(a["x"].f().partial_cmp(&b["x"].f()).unwrap_or(std::cmp::Ordering::Equal)));
    let (w,h)=(page["w"].f(),page["h"].f());
    let (x0,y0,x1,y1)=(r["x"].f()*w,r["y"].f()*h,(r["x"].f()+r["w"].f())*w,(r["y"].f()+r["h"].f())*h);
    let mut result=vec![];
    for l in lines{
        let (x,y,w,h)=(l["x"].f(),l["y"].f(),l["w"].f(),l["h"].f());
        let (a,b)=(x.max(x0),x1.min(x+w));
        if h<=0.||w<=0.||y1.min(y+h)-y.max(y0)<0.4*h||b<=a{continue}
        let t=l["t"].s().chars().collect::<Vec<_>>();let n=t.len();
        let mut i=(((a-x)/w*n as f64+1e-6).floor() as usize).min(n);
        let mut j=(((b-x)/w*n as f64-1e-6).ceil() as usize).min(n);
        let inside=|i:usize|i>0&&i<n&&!space(t[i])&&!space(t[i-1]);
        while inside(i){i-=1}while inside(j){j+=1}
        if i<j {let v=t[i..j].iter().collect::<String>();let v=v.trim_matches(space);if !v.is_empty(){result.push(v.to_owned())}}
    }
    result.join(" ").chars().take(2000).collect()
}
fn highlights(n:&J,page:&J)->Vec<J>{
    let mut seen=HashSet::new();
    n[KEY]["hl"].arr().iter().filter_map(|h|{
        if !(1..=40).contains(&h["id"].s().chars().count())||!["x","y","w","h"].iter().all(|&k|num(&h[k])){return None}
        let x=h["x"].f().clamp(0.,1.);let y=h["y"].f().clamp(0.,1.);
        let w=h["w"].f().min(1.-x);let height=h["h"].f().min(1.-y);
        if w<=0.||height<=0.{return None}
        let mut h=h.clone();
        for (k,v) in [("x",x),("y",y),("w",w),("h",height)]{h.set(k,round4(v))}
        let text=if page["lines"].truth()&&num(&page["w"])&&num(&page["h"]){highlight_text(page,&h)}else{h["t"].s().chars().take(2000).collect()};
        h.set("t",text);
        if !matches!(h["c"].s(),"yellow"|"green"|"blue"|"pink"){h.remove("c")}
        Some(h)
    }).take(200).filter(|h|seen.insert(h["id"].s().to_owned())).collect()
}
pub fn annotate(c:&mut J,mut page:impl FnMut(&J)->J){
    annotate_pages(c,|n|Page::Single(page(n)))
}
fn annotate_pages(c:&mut J,mut page:impl FnMut(&J)->Page){
    if !matches!(c["nodes"],J::List(_)){return}
    let names=by_name(c);
    let mut extras=c["nodes"].arr().iter().filter(|n|n["type"].s()=="group"&&n[KEY]["role"].s()=="extra"&&n[KEY]["n"].integer().is_some()).collect::<Vec<_>>();
    extras.sort_by(|a,b|a[KEY]["n"].i().cmp(&b[KEY]["n"].i()).then(a["y"].f().partial_cmp(&b["y"].f()).unwrap_or(std::cmp::Ordering::Equal)));
    let targets=slides(c).into_iter().chain(extras).map(|s|(s,Rect::of(s))).collect::<Vec<_>>();
    let mut changes=vec![];
    for (i,n) in c["nodes"].arr().iter().enumerate(){
        if slide_meta(n,names).is_some()&&n[KEY].get("hl").is_some(){
            let mut na=n[KEY].clone();let hl=highlights(n,&page(n));
            if hl.is_empty(){na.remove("hl")}else{na.set("hl",hl)}
            changes.push((i,na))
        }else if is_box(n,names){
            let link=link_for(n,&targets,c["edges"].arr(),&mut page);
            let mut na=if matches!(n[KEY],J::Dict(_)){n[KEY].clone()}else{obj!()};
            if link.null()&&!FIELDS.iter().any(|k|na.get(k).is_some()){continue}
            for k in FIELDS{if link.get(k).is_none(){na.remove(k)}}
            for (k,v) in link.fields(){
                if k=="near"&&v.null(){
                    let keep=n[KEY]["slide"]==link["slide"];
                    na.set(k,if keep{n[KEY]["near"].s()}else{""})
                }else{na.set(k,v)}
            }
            changes.push((i,if na.truth(){na}else{J::Null}))
        }
    }
    let nodes=c.array_mut("nodes");
    for (i,na) in changes{if na.null(){nodes[i].remove(KEY)}else{nodes[i].set(KEY,na)}}
}
pub fn boxes(c:&J)->Vec<J>{
    let names=by_name(c);
    let mut pairs=vec![];
    for n in c["nodes"].arr().iter().filter(|n|is_box(n,names)){
        let na=&n[KEY];
        let mut b=obj!("id"=>&n["id"],"type"=>&n["type"],"text"=>if n["type"].s()=="text"{n["text"].s()}else{""},"file"=>if n["type"].s()=="file"{n["file"].s()}else{""},"url"=>n.get("url").cloned().unwrap_or_else(||"".into()));
        for k in FIELDS {if let Some(v)=na.get(k){b.set(k,v)}}
        if na["general"].yes(){b.set("general",true)}
        let rank=if !b["page"].null(){0}else if b["extra"].truth(){1}else if b["general"].yes(){3}else{2};
        pairs.push(((rank,b["page"].i(),b["extra"].i()),n,b))
    }
    pairs.sort_by(|(k,a,_),(l,b,_)|k.cmp(l).then(a["y"].f().partial_cmp(&b["y"].f()).unwrap_or(std::cmp::Ordering::Equal)).then(a["x"].f().partial_cmp(&b["x"].f()).unwrap_or(std::cmp::Ordering::Equal)));
    pairs.into_iter().map(|x|x.2).collect()
}


pub fn picture(path:&str)->bool{matches!(lower(splitext(path).1).as_str(),".png"|".jpg"|".jpeg"|".webp"|".gif"|".svg"|".avif")}
pub fn note_images(text:&str,resolve:impl Fn(&str,&str)->Option<String>)->Vec<String>{
    let mut seen=HashSet::new();let mut result=vec![];let mut fence="";
    for line in text.split('\n'){
        let t=line.trim_matches(space);
        if !fence.is_empty(){if t.starts_with(fence){fence=""}continue}
        if t.starts_with("```")||t.starts_with("~~~"){fence=&t[..3];continue}
        for (_,_,g) in spans("ANY_EMBED",line){
            let (kind,target)=if let Some(w)=g[0]{("wiki",w.split(['|','#']).next().unwrap())}else{("md",g[1].unwrap().trim_matches(['<','>']))};
            let target=target.trim_matches(space);
            if !target.is_empty()&&let Some(f)=resolve(kind,target)&&picture(&f)&&seen.insert(f.clone()){result.push(f)}
        }
    }
    result
}
pub fn decks(images:&[String])->Vec<J>{
    let mut index=HashMap::new();let mut result:Vec<J>=vec![];
    for f in images{
        let (dir,name)=(dirname(f),basename(f));
        let (prefix,n)=if let Some((stem,_))=image(name,true)&&fold(stem.trim_matches(space))!="pasted"{
            (format!("{stem} image "),None)
        }else if let Some((prefix,d))=image(name,false){
            let p=ci(prefix);
            if !p.is_empty()&&!p.ends_with(['-','_',' ','.','('])&&
                !["p","page","slide","folie","seite","s"].iter().any(|x|p.strip_suffix(x).is_some_and(|v|v.is_empty()||v.ends_with(['-','_',' ','.']))){continue}
            (prefix.to_owned(),number(d))
        }else{continue};
        let name=format!("{dir}/{prefix}{}",if n.is_none(){"#"}else{""});
        let id=*index.entry(key(&name)).or_insert_with(||{
            result.push(obj!("key"=>name,"folder"=>dir,"prefix"=>prefix));result.len()-1
        });
        result[id].array_mut("files").push(f.as_str().into());
        result[id].array_mut("pages").push(n.into())
    }
    result.retain(|d|d["files"].arr().len()>1);
    for d in &mut result{
        let nums=d["pages"].arr();
        if nums.iter().any(J::null)||nums.windows(2).any(|a|a[0].i()>=a[1].i()){
            d.set("pages",(1..=nums.len()).collect::<Vec<_>>())
        }
    }
    result
}
pub fn deck_names(d:&J)->Vec<String>{
    let p=d["prefix"].s();
    let stem=p.strip_suffix(" image ").filter(|x|!x.is_empty()).unwrap_or_else(||suffix(p));
    let folder=basename(d["folder"].s());
    let mut result=vec![];
    if !stem.is_empty(){result.push(stem.into())}
    if !folder.is_empty()&&folder!=stem{result.push(folder.into())}
    result
}

type Stamp=(i64,i64);
#[derive(Copy,Clone,Eq,PartialEq)]
pub(crate) struct Identity {
    pub stamp:Stamp, dev:u64, ino:u64, changed:(i64,i64)
}
pub(crate) fn identity(m:&fs::Metadata)->Identity{
    use std::os::unix::fs::MetadataExt;
    Identity{stamp:stamp(m),dev:m.dev(),ino:m.ino(),changed:(m.ctime(),m.ctime_nsec())}
}

pub(crate) type FlatPages=Arc<Vec<(i64,String)>>;
type PageEntry=(Stamp,Option<Stamp>,FlatPages);
#[derive(Default)]
pub struct SlideText {
    pub root:String,
    flat:HashMap<String,PageEntry>,
    flat_bytes:usize,
    known:HashMap<String,(Identity,String)>,
    saved:Option<(Stamp,J)>,
    mem:HashMap<String,(Stamp,Arc<J>)>,
    bytes:usize,
}
fn safe_sha(s:&str)->bool{s.len()==64&&s.bytes().all(|x|x.is_ascii_hexdigit())}
impl SlideText {
    pub fn forget(&mut self,h:&str){self.forget_in("slide-text",h)}
    pub(crate) fn forget_in(&mut self,dir:&str,h:&str){
        if let Some((_,x))=self.mem.remove(&format!("{dir}/{h}.json")){self.bytes=self.bytes.saturating_sub(x.heap())}
        self.flat.clear();self.flat_bytes=0;
    }
    pub fn remember(&mut self,h:&str,data:J)->Result<(),&'static str>{
        self.remember_in("slide-text",h,data)
    }
    pub(crate) fn remember_in(&mut self,dir:&str,h:&str,data:J)->Result<(),&'static str>{
        let k=format!("{dir}/{h}.json");
        let bytes=self.bytes.saturating_sub(self.mem.get(&k).map_or(0,|(_,d)|d.heap())).saturating_add(data.heap());
        if bytes>32<<20{return Err("slide memory cache full")}
        self.forget_in(dir,h);self.bytes=bytes;
        self.mem.insert(k,((0,0),Arc::new(data)));
        Ok(())
    }
    pub fn hash(&mut self,v:&Vault,p:&str,only_known:bool)->Option<String>{
        let mut f=v.open(p.strip_prefix("image://").unwrap_or(p)).ok()?;
        let m=f.metadata().ok()?;if !m.is_file(){return None}
        let k=identity(&m);
        if let Some(h)=self.cached_hash(p,k){return Some(h)}
        if only_known{return None}
        let mut ctx=ring::digest::Context::new(&ring::digest::SHA256);let mut buf=[0;65536];
        loop{let n=f.read(&mut buf).ok()?;if n==0{break}ctx.update(&buf[..n])}
        let h:String=ctx.finish().as_ref().iter().map(|x|format!("{x:02x}")).collect::<String>();
        if identity(&f.metadata().ok()?)!=k{return None}
        self.save_hash(p,k,&h);Some(h)
    }
    pub(crate) fn save_hash(&mut self,p:&str,k:Identity,h:&str){
        self.known.insert(p.into(),(k,h.to_owned()));
    }
    pub(crate) fn cached_hash(&mut self,p:&str,k:Identity)->Option<String>{
        if let Some((old,h))=self.known.get(p){
            // A changed inode/ctime invalidates even a matching Python row.
            return (*old==k).then(||h.clone())
        }
        if !self.root.is_empty(){
            let file=Path::new(&self.root).join("slide-text/hashes.json");
            if let Ok(meta)=fs::symlink_metadata(&file)&&meta.is_file()&&meta.len()<16<<20 {
                let st=stamp(&meta);
                if self.saved.as_ref().is_none_or(|x|x.0!=st){self.saved=fs::read(file).ok().and_then(|b|loads(&b).ok()).map(|j|(st,j))}
                if let Some((_,doc))=&self.saved {
                    let row=&doc[p];
                    if (row[0].i(),row[1].i())==k.stamp&&safe_sha(row[2].s()){
                        let h=row[2].s().to_string();self.known.insert(p.into(),(k,h.clone()));return Some(h)
                    }
                }
            }
        }
        None
    }
    pub(crate) fn record(&mut self,dir:&str,h:&str)->Option<Arc<J>>{
        if !safe_sha(h){return None}
        let name=format!("{dir}/{h}.json");
        if self.root.is_empty(){return self.mem.get(&name).map(|(_,d)|d.clone())}
        let p=Path::new(&self.root).join(&name);
        let meta=fs::symlink_metadata(&p).ok()?;
        if !meta.is_file()||meta.len()>16<<20{return None}
        let k=stamp(&meta);
        if let Some((old,value))=self.mem.get(&name)&&*old==k{return Some(value.clone())}
        let value=Arc::new(loads(&fs::read(p).ok()?).ok()?);
        let bytes=value.heap();
        if bytes>2<<20{return Some(value)}
        if bytes>(2usize<<20).saturating_sub(self.bytes)||self.mem.len()>=256{
            self.mem.clear();self.bytes=0;
        }
        self.bytes+=bytes;
        self.mem.insert(name,(k,value.clone()));Some(value)
    }
    // Search only needs joined lines. Retaining tokenized OCR documents
    // makes a cyclic scan evict the next document on every request.
    pub fn searchable(&mut self,v:&Vault,p:&str,known:bool)->Option<FlatPages>{
        let h=self.hash(v,p,known)?;
        let stat=|dir:&str|{
            if self.root.is_empty(){return self.mem.get(&format!("{dir}/{h}.json")).map(|e|e.0)}
            let path=Path::new(&self.root).join(format!("{dir}/{h}.json"));
            fs::symlink_metadata(path).ok().filter(|m|m.is_file()&&m.len()<=16<<20).map(|m|stamp(&m))
        };
        let st=stat("slide-text")?;
        let ds=stat("slide-diagram");
        if let Some((s,d,hit))=self.flat.get(&h)&&*s==st&&*d==ds{return Some(hit.clone())}
        let doc=self.record("slide-text",&h)?;
        let diag=self.record("slide-diagram",doc["sha256"].s());
        let mut pages=vec![];
        let mut bytes=256usize;
        for (id,page) in doc["pages"].fields(){
            let Ok(num)=id.parse::<i64>()else{continue};
            let mut text=page["lines"].arr().iter().map(|l|l["t"].s()).collect::<Vec<_>>().join(" ");
            let mut desc=&page["diagram"];
            if let Some(d)=&diag {
                let e=&d["pages"][id.as_str()];
                if e["diagram"].truth()&&e["desc"].truth(){desc=&e["desc"]}
            }
            if desc.truth(){text.push_str(" · Diagramm: ");text.push_str(desc.s())}
            bytes=bytes.saturating_add(text.capacity()+64);
            pages.push((num,text));
        }
        let pages=Arc::new(pages);
        if bytes<=(14usize<<20).saturating_sub(self.flat_bytes){
            self.flat_bytes+=bytes;
            self.flat.insert(h,(st,ds,pages.clone()));
        }
        Some(pages)
    }
    pub fn get(&mut self,v:&Vault,p:&str)->Option<Arc<J>>{
        let h=self.hash(v,p,false)?;self.record("slide-text",&h)
    }
    pub fn page(&mut self,v:&Vault,p:&str,k:i64)->J{
        let Some(doc)=self.get(v,p)else{return J::Null};
        let id=k.to_string();let mut page=doc["pages"][id.as_str()].clone();
        if !page.null()&&let Some(d)=self.record("slide-diagram",doc["sha256"].s()){
            let e=&d["pages"][id.as_str()];if e["diagram"].truth()&&e["desc"].truth(){page.set("diagram",&e["desc"])}
        }
        page
    }
    // A single canvas can refer to the same PDF hundreds of times.
    // Nearby text and highlights need only geometry and lines. Borrow
    // those from the last parsed PDF without copying the whole page.
    pub fn annotate_search(&mut self,v:&Vault,c:&mut J){
        let mut last=String::new();
        let mut current=None;
        annotate_pages(c,|n|{
            let Some(m)=slide_meta(n,true)else{return Page::Single(J::Null)};
            let pdf=m["pdf"].s();
            if pdf.is_empty(){return Page::Single(self.for_node(v,n))}
            if last!=pdf {
                last=pdf.to_owned();
                current=self.get(v,pdf);
            }
            match &current{
                Some(doc)=>Page::Cached(doc.clone(),m["page"].i().to_string()),
                None=>Page::Single(J::Null),
            }
        })
    }
    pub fn for_node(&mut self,v:&Vault,n:&J)->J{
        let Some(m)=slide_meta(n,true)else{return J::Null};
        if m["pdf"].s().is_empty(){self.page(v,&format!("image://{}",n["file"].s()),1)}
        else{self.page(v,m["pdf"].s(),m["page"].i())}
    }
}

