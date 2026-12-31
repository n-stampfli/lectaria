use crate::{J,index::{Index,title,stamp},canvas as cv,text::*};
use std::{collections::{HashMap,HashSet},sync::Arc};
fn spaces(s:&str)->String{s.split(space).filter(|x|!x.is_empty()).collect::<Vec<_>>().join(" ")}
fn slice(s:&str,a:usize,b:usize,collapse:bool)->String{
    let mut it=s.chars().skip(a);
    let part=it.by_ref().take(b-a).collect::<String>();
    format!("{}{}{}",if a>0{"…"}else{""},if collapse{spaces(&part)}else{part.trim_matches(space).into()},if it.next().is_some(){"…"}else{""})
}
fn first(body:&str,words:&[String])->Option<usize>{
    words.iter().filter_map(|w|body.find(w)).min().map(|n|body[..n].chars().count())
}
type Entries=HashMap<String,((i64,i64),String,String)>;
struct SearchCanvas{
    boxes:Vec<J>,
    slides:Vec<(J,J,J)>,
}
#[derive(Default)]
pub struct Cache {
    texts:Entries,
    boards:HashMap<String,((i64,i64),J)>,
    canvases:HashMap<String,((i64,i64),Arc<SearchCanvas>)>,
    bytes:usize,
}
impl Cache{
    // The link pass already read this version. Reuse its text in search.
    pub fn scanned(&mut self,p:&str,k:(i64,i64),s:&str){
        if self.texts.contains_key(p)||s.len()>128<<10||s.len()*2>(20usize<<20).saturating_sub(self.bytes){return}
        let plain=nfc(s);
        let body=fold(&plain);
        let bytes=plain.capacity()+body.capacity();
        if bytes<=(20usize<<20).saturating_sub(self.bytes){
            self.bytes+=bytes;
            self.texts.insert(p.into(),(k,plain,body));
        }
    }

    pub fn scanned_canvas(&mut self,p:&str,k:(i64,i64),c:J){
        if self.canvases.contains_key(p)||self.boards.contains_key(p){return}
        let bytes=c.heap();
        if bytes<=(44usize<<20).saturating_sub(self.bytes){
            self.bytes+=bytes;
            self.boards.insert(p.into(),(k,c));
        }
    }
    pub fn folded(&self,p:&str,k:(i64,i64))->Option<&str>{
        self.texts.get(p).filter(|x|x.0==k).map(|x|x.2.as_str())
    }
}
impl Index{
    fn canvas(&mut self,path:&str,k:(i64,i64))->Option<Arc<SearchCanvas>>{
        if let Some((old,c))=self.search_cache.canvases.get(path)&&k==*old{return Some(c.clone())}
        let pending=self.search_cache.boards.remove(path);
        if let Some((_,c))=&pending{self.search_cache.bytes=self.search_cache.bytes.saturating_sub(c.heap())}
        let mut c=if let Some((old,c))=pending&&old==k{c}
            else{cv::parse(&cv::read(&self.v,path,cv::MAX).ok()?).ok()?};
        self.slide.annotate_search(&self.v,&mut c);
        let boxes=cv::boxes(&c);
        let slides=cv::slides(&c).into_iter().map(|s|(s["file"].clone(),s["id"].clone(),cv::slide_meta(s,true).unwrap())).collect::<Vec<_>>();
        let bytes=boxes.iter().map(|b|b.heap()+32).sum::<usize>()+
            slides.iter().map(|(f,id,m)|96+f.heap()+id.heap()+m.heap()).sum::<usize>();
        let c=Arc::new(SearchCanvas{boxes,slides});
        if bytes<=(44usize<<20).saturating_sub(self.search_cache.bytes){
            self.search_cache.bytes+=bytes;self.search_cache.canvases.insert(path.into(),(k,c.clone()));
        }
        Some(c)
    }
    pub fn search(&mut self,q:&str,limit:usize)->J{
        let words=q.split(space).filter(|x|!x.is_empty()).map(key).collect::<Vec<_>>();
        let mut hits=vec![];
        if words.is_empty(){return obj!("q"=>q,"results"=>J::List(hits),"total"=>0)}
        let start=std::time::Instant::now();self.list();
        let mut dir=crate::vault::ListedDir::default();
        let cache=&mut self.search_cache;
        for p in &self.files{
            if !lower(p).ends_with(".md"){continue}
            let Ok(m)=dir.stat(&self.v,p)else{continue};
            let k=stamp(&m);
            let temp;
            let (_,plain,body)=if let Some(v)=cache.texts.get(p)&&v.0==k{v}else{
                let Ok(text)=self.v.read_text(p)else{continue};
                let plain=nfc(&text);
                let body=fold(&plain);
                if cache.bytes+plain.len()+body.len()<=44<<20{
                    cache.bytes+=plain.len()+body.len();cache.texts.insert(p.clone(),(k,plain,body));&cache.texts[p]
                }else{temp=(k,plain,body);&temp}
            };
            let name=key(title(p));
            if !words.iter().all(|w|body.contains(w)||name.contains(w)){continue}
            let score=words.iter().map(|w|10*usize::from(name.contains(w))+body.matches(w).take(20).count()).sum::<usize>();
            let snippet=first(body,&words).map_or_else(String::new,|i|slice(plain,i.saturating_sub(70),i+130,true));
            hits.push(obj!("kind"=>"note","path"=>p.as_str(),"label"=>title(p),"score"=>score,"snippet"=>snippet));
        }
        let mut done=HashSet::new();let mut on=HashSet::new();
        for p in self.files.clone().into_iter().filter(|p|crate::vault::kind(p)=="canvas"){
            let Ok(m)=dir.stat(&self.v,&p)else{continue};
            let Some(c)=self.canvas(&p,stamp(&m))else{continue};
            let name=title(&p);
            for b in &c.boxes{
                let file=basename(b["file"].s());
                let own=key(&format!("{} {} {file}",b["text"].s(),b["url"].s()));
                let tag=if b["tag"].truth(){b["tag"].s()}else if b["general"].yes(){"General"}else{""};
                let label=key(&format!("{name} {tag}"));let near=key(b["near"].s());
                if !words.iter().all(|w|own.contains(w)||label.contains(w)||near.contains(w)){continue}
                let score=words.iter().map(|w|10*usize::from(label.contains(w))+2*own.matches(w).take(20).count()+usize::from(near.contains(w))).sum::<usize>();
                let snippet=spaces(&nfc([b["text"].s(),b["url"].s(),file].into_iter().find(|x|!x.is_empty()).unwrap_or("")));
                let mut hit=obj!("kind"=>"box","path"=>p.as_str(),"node"=>&b["id"],"box_type"=>&b["type"],
                    "label"=>if tag.is_empty(){name.to_owned()}else{format!("{name} · {tag}")},"score"=>score,"snippet"=>slice(&snippet,0,200,false));
                if snippet.chars().count()>200{hit.set("snippet",snippet.chars().take(200).collect::<String>()+"…")}
                for k in ["slide","slideNode","page","x","y","near","tag","by"]{if let Some(x)=b.get(k){hit.set(k,x)}}
                hits.push(hit)
            }
            let mut last=String::new();
            let mut current=None;
            for (file,node,meta) in &c.slides{
                let page=meta["page"].i();let pdf=meta["pdf"].s();
                let id=if pdf.is_empty(){(format!("image://{}",file.s()),1)}else{on.insert(pdf.to_owned());(pdf.to_owned(),page)};
                if !done.insert(id.clone()){continue}
                if last!=id.0{
                    current=self.slide.searchable(&self.v,&id.0,false);
                    last=id.0.clone();
                }
                if let Some(pages)=&current
                    &&let Some((_,text))=pages.iter().find(|x|x.0==id.1)
                    &&let Some((snippet,score))=page_hit(text,&words){
                    hits.push(obj!("kind"=>"slide","path"=>p.as_str(),"label"=>format!("{name} · Slide {page} (on the slide)"),"score"=>score,"snippet"=>snippet,"pdf"=>&meta["pdf"],"page"=>page,"slide"=>file,"node"=>node))
                }
            }
        }
        for p in &self.files{
            if !lower(p).ends_with(".pdf")||on.contains(p){continue}
            let Some(pages)=self.slide.searchable(&self.v,p,true)else{continue};
            for &(k,ref text) in pages.iter(){
                if let Some((snippet,score))=page_hit(text,&words){
                    hits.push(obj!("kind"=>"pdf","path"=>p.as_str(),"label"=>format!("{} · page {k}",basename(p)),"score"=>score,"snippet"=>snippet,"pdf"=>p.as_str(),"page"=>k))
                }
            }
        }
        hits.sort_by_cached_key(|h|(matches!(h["kind"].s(),"slide"|"pdf"),-h["score"].i(),fold(h["path"].s()),h["node"].s().to_owned(),h["page"].i()));
        self.elapsed("search",start);
        let total=hits.len();hits.truncate(limit);
        obj!("q"=>q,"results"=>hits,"total"=>total)
    }
}
fn page_hit(text:&str,words:&[String])->Option<(String,usize)>{
    let body=key(text);
    if !words.iter().all(|w|body.contains(w)){return None}
    let i=first(&body,words)?.saturating_sub(60);
    Some((slice(text,i,i+180,false),words.iter().map(|w|body.matches(w).take(5).count()).sum()))
}

