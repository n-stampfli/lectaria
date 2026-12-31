//! One mutable index per vault. The HTTP layer owns the rebuild mutex.
use crate::{J,calendar as cal,text::*,vault::{Vault,Resolver,kind},render,sha,loads};
use std::{collections::{HashMap as Map, BTreeSet as Set,VecDeque},sync::Arc,fs::{self,OpenOptions},io::Read,os::unix::fs::{MetadataExt,OpenOptionsExt},path::{Path,PathBuf},time::{Instant,Duration}};
pub fn title(p:&str)->&str {
    let s=basename(p);
    for suffix in [".excalidraw.md",".canvas",".md"] {
        if lower(s).ends_with(suffix){return &s[..s.len()-suffix.len()]}
    }
    s
}
pub fn stamp(m:&fs::Metadata)->(i64,i64){(m.mtime().saturating_mul(1000000000).saturating_add(m.mtime_nsec()),m.size() as i64)}
pub fn mtime(m:&fs::Metadata)->f64 {m.mtime() as f64+m.mtime_nsec() as f64/1e9}
pub fn strings(a:&J)->Vec<String>{a.arr().iter().map(|x|x.s().to_string()).collect()}
type CanvasScan=((String,bool),Option<(Vec<String>,Vec<String>,J)>);
type Edges=Set<(String,String)>;
fn read(path:&Path)->Option<J> {
    let f=OpenOptions::new().read(true).custom_flags(0x20800).open(path).ok()?;
    if !f.metadata().ok()?.is_file(){return None}
    let mut bytes=Vec::new();
    f.take(16<<20).read_to_end(&mut bytes).ok()?;
    loads(&bytes).ok()
}
use crate::disk::publish;
fn edge_json(e:&Edges)->J{e.iter().map(|(s,t)|obj!("source"=>s.as_str(),"target"=>t.as_str())).collect::<Vec<_>>().into()}
pub fn merge(tree:&mut J,aliases:&Map<String,String>,info:&Map<String,J>){
    let reverse=aliases.iter().map(|(k,v)|(v,k)).collect::<Map<_,_>>();
    fn walk(n:&mut J,alias:&Map<String,String>,rev:&Map<&String,&String>,info:&Map<String,J>)->i64{
        let mut removed=0;
        let mut kids=vec![];
        for mut c in std::mem::take(n.array_mut("children")){
            let p=c["path"].s().to_owned();
            if c["type"].s()=="dir" {removed+=walk(&mut c,alias,rev,info)}
            else {
                if c["type"].s()=="note" && alias.contains_key(&p){removed+=1;continue}
                if let Some(m)=info.get(&p){for k in ["sem","cur","subject"]{c.set(k,&m[k])}}
                if let Some(note)=rev.get(&p){c.set("note",note.as_str())}
            }
            kids.push(c)
        }
        n.set("children",kids);n.set("notes",n["notes"].i()-removed);removed
    }
    walk(tree,aliases,&reverse,info);
}
pub struct Index {
    pub panels:crate::concepts::Panels,
    pub review:J,
    pub warning:Option<String>,
    indexed:Vec<(usize,bool)>,
    day:String,
    pub timings:J,
    pub v:Vault,pub st:J,pub files:Vec<String>,pub resolver:Arc<Resolver>,
    pub info:Map<String,J>,pub links:Map<String,(Vec<String>,Vec<String>)>,
    pub alias:Map<String,String>,pub scans:Map<String,J>,pub graph:J,
    adj:Map<String,Set<String>>,at:Option<Instant>,dirty:bool,valid:bool,
    cache:Option<PathBuf>,pub vid:String,pub parsed:usize,pub builds:usize,
    pub slide:crate::canvas::SlideText,pub search_cache:crate::search::Cache,
    pub claims:Map<String,(String,bool)>,
}
impl Index {
    pub fn invalidate(&mut self){self.at=None;self.dirty=true;}
    pub fn new(v:Vault,st:J,cache:&str)->Self{
        let vid=sha(v.root.as_os_str().as_encoded_bytes())[..16].to_string();
        let cache=(!cache.is_empty()).then(||crate::vault::realpath(Path::new(cache))).filter(|p|!p.starts_with(&v.root));
        let mut scans=Map::new();
        if let Some(dir)=&cache && let Some(data)=read(&dir.join(format!("links-{vid}.json"))) && data["version"].i()==5 {
            for (k,v) in data["notes"].fields(){if v.arr().len()==5{scans.insert(k.clone(),v.clone());}}
        }
        Self{panels:Default::default(),review:obj!("version"=>1,"cards"=>obj!()),warning:None,indexed:vec![],day:String::new(),timings:obj!(),slide:Default::default(),search_cache:Default::default(),v,st,files:vec![],resolver:Arc::new(Resolver::new(&[])),info:Map::new(),links:Map::new(),alias:Map::new(),scans,graph:J::Null,adj:Map::new(),at:None,dirty:true,valid:false,cache,vid,parsed:0,builds:0,claims:Map::new()}
    }
    pub fn elapsed(&mut self,name:&str,t:Instant){
        let n=(t.elapsed().as_secs_f64()*10000.).round()/10.;
        self.timings.set(name,n)
    }
    pub fn list(&mut self) {
        if self.at.is_some_and(|a|a.elapsed()<Duration::from_secs(1)){return}
        let start=Instant::now();self.at=Some(start);
        let (files,failure)=self.v.walk_checked();
        let complete=failure.is_none();
        self.warning=failure.map(|folder|format!("No link history saved: cannot read folder {folder:?}"));
        if files!=self.files||self.valid!=complete{
            self.dirty=true;
            self.indexed=files.iter().enumerate().filter_map(|(n,path)|match kind(path){
                "note"|"drawing"=>Some((n,false)),
                "canvas"=>Some((n,true)),
                _=>None,
            }).collect();
            self.files=files;self.resolver=Arc::new(Resolver::new(&self.files));
        }
        self.valid=complete;self.elapsed("walk",start);
    }
    pub fn conflicts(&self,p:&str)->Vec<String>{
        if !lower(p).ends_with(".md"){return vec![]}
        let prefix=key(&format!("{}.sync-conflict-",&p[..p.len()-3]));
        self.files.iter().filter(|x|key(x).starts_with(&prefix)).cloned().collect()
    }
    fn scan(&mut self){
        let mut good=std::collections::HashSet::with_capacity(self.indexed.len());
        let mut dir=crate::vault::ListedDir::default();
        self.parsed=0;
        let mut ok=self.valid;
        for &(n,canvas) in &self.indexed {
            let p=&self.files[n];
            let Ok(m)=dir.stat(&self.v,p) else {self.warning.get_or_insert_with(||format!("No link history saved: cannot inspect {p:?}"));ok=false;continue};
            let (time,size)=stamp(&m);
            let hit=self.scans.get(p).is_some_and(|x|(x[0].i(),x[1].i())==(time,size));
            if !hit || canvas&&!self.claims.contains_key(p) {
                let result=if canvas {
                    self.claims.remove(p);
                    if let Some(c)=crate::canvas::read(&self.v,p,crate::canvas::MAX).ok()
                        .and_then(|raw|crate::canvas::parse(&raw).ok())
                        &&let Some((claim,record))=Self::canvas_scan(&c,!hit){
                        self.search_cache.scanned_canvas(p,(time,size),c);
                        self.claims.insert(p.clone(),claim);
                        record
                    }else{None}
                }else{
                    self.v.read_text(p).ok().and_then(|s|{
                        self.search_cache.scanned(p,(time,size),&s);
                        render::scan_note(&s).ok()
                    })
                };
                if !hit {
                    let Some((w,h,meta))=result else{continue};
                    self.scans.insert(p.clone(),vec![J::from(time),size.into(),w.into(),h.into(),meta].into());
                    self.parsed+=1;
                }
            }
            good.insert(p);
        }
        let gone=good.len()!=self.scans.len();
        if gone {self.scans.retain(|p,_|good.contains(p));self.claims.retain(|p,_|good.contains(p))}
        self.valid=ok;
        if self.parsed>0||gone {self.dirty=true;self.save_links()}
    }
    fn cache_folder(&self)->Option<(fs::File,PathBuf)> {
        if !self.valid || !self.v.root.is_dir(){return None}
        let dir=self.cache.as_ref()?;
        if crate::vault::realpath(dir)!=*dir{return None}
        crate::disk::cache_folder(dir)
    }
    fn save_links(&self) {
        let Some((_f,dir))=self.cache_folder() else{return};
        let notes=J::Dict(self.files.iter().filter_map(|p|Some((p.clone(),self.scans.get(p)?.clone()))).collect());
        let _=publish(&dir.join(format!("links-{}.json",self.vid)),&obj!("version"=>5,"notes"=>notes),false);
    }
    fn snapshot(&self,edges:&Edges) {
        if self.scans.is_empty(){return}
        let Some((_f,dir))=self.cache_folder() else{return};
        let path=dir.join(format!("edges-{}-{}.json",self.vid,self.day));
        if path.symlink_metadata().is_ok(){return}
        let rows=edges.iter().map(|(s,t)|vec![s.as_str(),t.as_str()]).collect::<Vec<_>>();
        let _=publish(&path,&rows.into(),true);
    }
    fn previous(&self,day:&str)->Option<(String,Edges)> {
        let prefix=format!("edges-{}-",self.vid);
        let dir=self.cache.as_ref()?;
        let date=fs::read_dir(dir).ok()?.flatten().filter_map(|e|{
            let name=e.file_name();let date=name.to_str()?.strip_prefix(&prefix)?.strip_suffix(".json")?;
            (date<=day).then(||date.to_owned())
        }).max()?;
        let data=read(&dir.join(format!("{prefix}{date}.json")))?;
        Some((date,data.arr().iter().map(|e|(e[0].s().to_owned(),e[1].s().to_owned())).collect()))
    }
    pub fn build(&mut self){
        self.build_on(cal::today())
    }
    fn build_on(&mut self,today:String){
        // A read after midnight can be the first read of a new local day
        // even when the signature of every file is unchanged.
        if self.day!=today {
            self.day=today;
            self.dirty=true;
        }
        self.list();let start=Instant::now();self.scan();
        if !self.dirty{return}
        self.elapsed("parse",start);let start=Instant::now();
        self.builds+=1;self.dirty=false;self.links.clear();self.info.clear();
        let mut ghost_room=32usize<<20;
        let mut claims:Map<String,Vec<(String,bool)>>=Map::new();
        for p in &self.files {
            let Some(x)=self.scans.get(p) else{continue};
            let mut links=render::resolve_targets(&strings(&x[2]),&strings(&x[3]),p,&self.resolver);
            // Unresolved targets each add a full ghost node, adjacency
            // entries and an edge. Never publish a partial edge history.
            let bytes=links.1.iter().fold(0usize,|n,s|n.saturating_add(2048+6*s.len()));
            if let Some(left)=ghost_room.checked_sub(bytes){
                ghost_room=left;
            }else{
                self.warning.get_or_insert_with(||format!("No link history saved: too many unresolved links at {p:?}. Missing targets from this note are omitted."));
                links.1.clear();
                self.valid=false;
            }
            self.links.insert(p.clone(),links);
            self.info.insert(p.clone(),cal::info(p,&x[4],x[0].i(),&self.st));
            if let Some((n,slides))=self.claims.get(p) && self.scans.contains_key(n) {
                claims.entry(n.clone()).or_default().push((p.clone(),*slides))
            }
        }
        self.alias.clear();
        for (n,mut choices) in claims {
            if choices.iter().any(|x|x.1){choices.retain(|x|x.1)}
            if choices.len()==1 {self.alias.insert(n,choices.pop().unwrap().0);}
        }
        self.make_graph();self.elapsed("resolve",start)
    }
    fn canvas_scan(c:&J,scan:bool)->Option<CanvasScan>{
        use crate::canvas::*;
        let note=canvas_note(c).unwrap_or_default();
        let claim=(note.clone(),presentation(c).truth());
        if !scan{return Some((claim,None))}
        let text=c["nodes"].arr().iter().filter(|n|n["type"].s()=="text").map(|n|n["text"].s()).collect::<Vec<_>>().join("\n\n");
        let (mut w,h,meta)=render::scan_note(&text).ok()?;
        for n in c["nodes"].arr(){
            if n["type"].s()=="file"&&lower(n["file"].s()).ends_with(".md"){w.push(n["file"].s().to_owned())}
        }
        if !note.is_empty()&&!w.contains(&note){w.push(note)}
        Some((claim,Some((w,h,obj!("tags"=>&meta["tags"])))))
    }


    fn make_graph(&mut self){
        let mut edges=Edges::new();let mut ghosts=std::collections::BTreeMap::new();
        let mut adj:Map<String,Set<String>>=Map::new();
        for p in &self.files{
            let Some((links,missing))=self.links.get(p) else{continue};
            if !self.alias.contains_key(p){adj.entry(p.clone()).or_default();}
            for t in links {if t!=p && self.links.contains_key(t){edges.insert((p.clone(),t.clone()));}}
            for u in missing {
                let id=format!("?{}",fold(u));ghosts.entry(id.clone()).or_insert(u);
                edges.insert((p.clone(),id));
            }
        }
        self.snapshot(&edges);
        let one=|s:String|self.alias.get(&s).cloned().unwrap_or(s);
        let mapped=edges.into_iter().map(|(s,t)|(one(s),one(t))).filter(|(s,t)|s!=t).collect::<Edges>();
        for (s,t) in &mapped{
            adj.entry(s.clone()).or_default().insert(t.clone());
            adj.entry(t.clone()).or_default().insert(s.clone());
        }
        let mut nodes=vec![];
        let merge=self.alias.iter().map(|(k,v)|(v,k)).collect::<Map<_,_>>();
        for p in &self.files{
            if !adj.contains_key(p){continue}
            let mut node=self.info[p].clone();
            node.set("id",p.as_str());node.set("label",title(p));node.set("kind",kind(p));
            node.set("folder",p.split_once('/').map_or("",|x|x.0));node.set("deg",adj[p].len());
            if let Some(&n)=merge.get(p){
                let ni=&self.info[n];
                node.set("note",n.as_str());
                node.set("tags",node["tags"].arr().iter().chain(ni["tags"].arr()).map(J::s).collect::<Set<_>>().into_iter().map(String::from).collect::<Vec<_>>());
                if ni["modified"].s()>node["modified"].s(){node.set("modified",&ni["modified"])}
                if !node["created"].truth(){node.set("created",&ni["created"])}
            }
            nodes.push(node)
        }
        for (id,label) in ghosts{
            nodes.push(obj!("id"=>id.as_str(),"label"=>label.as_str(),"kind"=>"unresolved","folder"=>"","deg"=>adj[&id].len(),"subject"=>"","group"=>"","sem"=>"","cur"=>true,"color"=>"#94a3b8","modified"=>"","created"=>"","tags"=>J::List(vec![])))
        }
        self.adj=adj;
        self.graph=obj!("nodes"=>nodes,"edges"=>edge_json(&mapped),"legend"=>self.legend())
    }
    fn legend(&self)->J{
        let st=&self.st;
        let count=|k:&str,s:&str|self.info.values().filter(|i|i[k].s()==s).count();
        let groups=st["groups"].arr().iter().cloned().map(|mut g|{g.set("count",count("group",g["name"].s()));g}).collect::<Vec<_>>();
        let mut subjects=st["subjects"].arr().iter().map(|s|obj!("name"=>&s["name"],"group"=>&s["group"],"semester"=>&s["semester"],"color"=>&s["color"],"folders"=>&s["folders"],"count"=>count("subject",s["name"].s()))).collect::<Vec<_>>();
        subjects.push(obj!("name"=>"","group"=>"","semester"=>"","color"=>"#94a3b8","count"=>count("subject","")));
        let mut sems=self.info.values().map(|i|i["sem"].s()).filter(|x|!x.is_empty()).collect::<Set<_>>().into_iter().collect::<Vec<_>>();
        sems.sort_by_key(|s|cal::order(s,st));
        obj!("groups"=>groups,"subjects"=>subjects,"semesters"=>sems,"current_semester"=>&st["current_semester"],"graph_hidden"=>strings(&st["graph_hidden"]))
    }
    pub fn local(&self,p:&str,depth:usize,limit:usize)->J{
        let center=self.alias.get(p).map_or(p,String::as_str);
        let mut dist=Map::new();let mut q=VecDeque::new();
        if self.adj.contains_key(center){dist.insert(center,0usize);q.push_back(center)}
        while let Some(n)=q.pop_front(){
            let d=dist[n];let adj=&self.adj[n];
            if d>=depth||n!=center&&adj.len()>40{continue}
            for s in adj {if !dist.contains_key(s.as_str()){dist.insert(s.as_str(),d+1);q.push_back(s)}}
        }
        let truncated=dist.len()>limit;
        if truncated {
            let mut paths=dist.into_iter().collect::<Vec<_>>();
            paths.sort_by_key(|&(p,d)|(d,std::cmp::Reverse(self.adj[p].len()),p));
            dist=paths.into_iter().take(limit).collect()
        }
        let nodes=self.graph["nodes"].arr().iter().filter_map(|n|{
            let d=dist.get(n["id"].s())?;let mut node=n.clone();node.set("dist",*d);Some(node)
        }).collect::<Vec<_>>();
        let edges=self.graph["edges"].arr().iter().filter(|e|dist.contains_key(e["source"].s())&&dist.contains_key(e["target"].s())).cloned().collect::<Vec<_>>();
        obj!("nodes"=>nodes,"edges"=>edges,"center"=>center,"truncated"=>truncated,"legend"=>&self.graph["legend"])
    }
    pub fn backlinks(&self,p:&str)->Vec<String>{
        let mut out=self.files.iter().filter(|s|s.as_str()!=p && self.links.contains_key(p)&&self.links.get(*s).is_some_and(|x|x.0.iter().any(|t|t==p))).cloned().collect::<Vec<_>>();
        out.sort_by_cached_key(|s|fold(s));out
    }
    pub fn tags(&self)->J{
        let mut all=std::collections::BTreeMap::new();
        for (p,i) in &self.info {
            for tag in i["tags"].arr(){
                let mut s=tag.s();
                loop{
                    let (paths,counts)=all.entry(fold(s)).or_insert_with(||(Set::new(),Map::new()));
                    paths.insert(p);
                    *counts.entry(s).or_insert(0usize)+=1;
                    if let Some((stem,_))=s.rsplit_once('/'){s=stem}else{break}
                }
            }
        }
        all.into_values().map(|(p,c)|{
            let name=c.into_iter().min_by_key(|&(s,n)|(std::cmp::Reverse(n),lower(s)!=s,s)).unwrap().0;
            obj!("name"=>name,"count"=>p.len())
        }).collect::<Vec<_>>().into()
    }
    pub fn tagged(&self,name:&str)->J{
        let k=fold(name.trim_matches(space).trim_start_matches('#'));
        let mut hits=self.files.iter().filter(|p|self.info.get(*p).is_some_and(|i|i["tags"].arr().iter().any(|t|fold(t.s()).strip_prefix(&k).is_some_and(|x|x.is_empty()||x.starts_with('/'))))).collect::<Vec<_>>();
        hits.sort_by_cached_key(|s|fold(s));
        hits.into_iter().map(|p|{let i=&self.info[p];obj!("path"=>p.as_str(),"label"=>title(p),"subject"=>&i["subject"],"sem"=>&i["sem"],"tags"=>&i["tags"])}).collect::<Vec<_>>().into()
    }
    pub fn semesters(&self)->J{
        let st=&self.st;let cal=st["semesters"].arr();let cur=st["current_semester"].s();
        let mut names=cal.iter().map(|s|s["name"].s()).chain(self.info.values().map(|i|i["sem"].s())).collect::<Set<_>>().into_iter().collect::<Vec<_>>();
        names.sort_by_key(|n|(n.is_empty(),std::cmp::Reverse(cal::order(n,st))));
        let semesters=names.into_iter().map(|name|{
            let mut paths=self.files.iter().filter(|p|self.info.get(*p).is_some_and(|i|i["sem"].s()==name)).collect::<Vec<_>>();
            let mut counts=Map::new();
            for &p in &paths{*counts.entry(self.info[p]["subject"].s()).or_insert(0usize)+=1}
            let mut subjects=counts.into_iter().collect::<Vec<_>>();
            subjects.sort_by_key(|&(s,n)|(s.is_empty(),std::cmp::Reverse(n),fold(s)));
            let subjects=subjects.into_iter().map(|(s,n)|obj!("name"=>s,"color"=>st["subjects"].arr().iter().find(|x|x["name"].s()==s).map_or("#94a3b8",|x|x["color"].s()),"count"=>n)).collect::<Vec<_>>();
            paths.sort_by_cached_key(|p|{let s=self.info[*p]["subject"].s();(s.is_empty(),fold(s),fold(p))});
            let notes=paths.into_iter().map(|p|obj!("path"=>p.as_str(),"label"=>title(p),"subject"=>&self.info[p]["subject"])).collect::<Vec<_>>();
            obj!("name"=>name,"start"=>cal.iter().find(|x|x["name"].s()==name).map(|x|&x["start"]),"current"=>!name.is_empty()&&cur==name,"count"=>notes.len(),"subjects"=>subjects,"notes"=>notes)
        }).collect::<Vec<_>>();
        obj!("semesters"=>semesters,"current"=>cur,"next"=>cal::next(st))
    }
    pub fn new_since(&self,since:&str)->J {
        let mut notes=vec![];let mut changed=Set::new();
        for n in self.graph["nodes"].arr(){
            if n["kind"].s()=="unresolved"{continue}
            let basis=if n["created"].truth(){"created"}else{"modified"};
            if n[basis].s()>=since{notes.push(obj!("path"=>&n["id"],"label"=>&n["label"],"date"=>&n[basis],"basis"=>basis,"subject"=>&n["subject"],"sem"=>&n["sem"]))}
            if n["modified"].s()>=since {changed.insert(n["id"].s());}
        }
        notes.sort_by(|a,b|(b["date"].s(),b["path"].s()).cmp(&(a["date"].s(),a["path"].s())));
        let snap=self.previous(since);
        let basis=snap.as_ref().map_or_else(||"approximate: all links in notes modified since then (no older link snapshot yet)".to_owned(),|x|format!("exact: compared with the link snapshot of {}",x.0));
        let added=self.graph["edges"].arr().iter().filter(|e|snap.as_ref().map_or_else(||changed.contains(e["source"].s()),|x|!x.1.contains(&(e["source"].s().into(),e["target"].s().into())))).cloned().collect::<Vec<_>>();
        obj!("since"=>since,"notes"=>notes,"links"=>added,"links_basis"=>basis)
    }
    pub fn tree(&self,attachments:bool)->J{
        let mut tree=self.v.tree(Some(&self.files),attachments);
        merge(&mut tree,&self.alias,&self.info);
        fn vote(c:&J,info:&Map<String,J>,votes:&mut Vec<(String,usize)>)->usize {
            if c["type"].s()=="dir"{return c["children"].arr().iter().map(|x|vote(x,info,votes)).sum()}
            if c["type"].s()=="file"{return 0}
            if let Some(i)=info.get(c["path"].s()){
                let name=i["group"].s();
                if let Some(x)=votes.iter_mut().find(|v|v.0==name){x.1+=1}else{votes.push((name.into(),1))}
            }
            1
        }
        let mut groups=self.st["groups"].arr().iter().map(|g|obj!("name"=>&g["name"],"color"=>&g["color"],"notes"=>0,"children"=>J::List(vec![]))).collect::<Vec<_>>();
        for c in tree["children"].arr(){
            let mut votes=vec![];let count=vote(c,&self.info,&mut votes);
            let name=votes.iter().rev().max_by_key(|x|x.1).map_or_else(||if c["type"].s()=="dir"{cal::subject(c["path"].s(),&self.st)["group"].s()}else{""},|x|&x.0);
            let Some(idx)=groups.iter().position(|g|g["name"].s()==name).or_else(||groups.iter().position(|g|g["name"]==self.st["default_group"])) else{continue};
            let g=&mut groups[idx];g.set("notes",g["notes"].i()+count as i64);
            g.array_mut("children").push(c.clone())
        }
        obj!("notes"=>&tree["notes"],"groups"=>groups,"current_semester"=>&self.st["current_semester"])
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_read_after_midnight_records_an_unchanged_graph() {
        let tmp=std::env::temp_dir().join(format!("lectaria-day-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        fs::create_dir(&tmp).unwrap();
        let root=tmp.join("vault");
        let cache=tmp.join("cache");
        fs::create_dir(&root).unwrap();
        fs::write(root.join("A.md"),"text").unwrap();
        let v=Vault::new(&root,&[]).unwrap();
        let mut i=Index::new(v,J::Null,cache.to_str().unwrap());
        for day in ["2026-03-28","2026-03-29","2026-03-29"] {
            i.build_on(day.into());
            let path=cache.join(format!("edges-{}-{day}.json",i.vid));
            assert_eq!(fs::read_to_string(path).unwrap(),"[]");
        }
        assert_eq!(i.builds,2);
        assert!(cache.join(format!("links-{}.json",i.vid)).is_file());
        assert_eq!(fs::read_dir(&cache).unwrap().count(),3);
        fs::remove_dir_all(tmp).unwrap();
    }
}

