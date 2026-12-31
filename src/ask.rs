//! Search and prepare the cited excerpts under the index lock. The caller
//! releases it before dispatching a provider request.
use crate::{J,canvas as cv,index::Index,text::*,provider::Config,writer::{Outcome,err},transcripts};
use std::collections::{HashMap,BTreeSet};
pub fn keywords(q:&str)->Vec<String>{
    let mut v=vec![];
    for w in nfc(q).split(|c|!word(c)&&!matches!(c,'`'|'.')){
        let k=key(w.trim_matches('.'));
        if !k.is_empty()&&(k.chars().count()>=3||k.chars().all(digit))
            &&!include_str!("stop.txt").split_whitespace().any(|a|a==k)&&!v.contains(&k){
            v.push(k);if v.len()==12{break}
        }
    }
    v
}
fn href(h:&J)->String{
    let p=quote(h["path"].s(),"/");
    match h["kind"].s(){
        "note"=>format!("#/n/{p}"),
        "slide"|"box"=>format!("#/c/{p}{}",if h["node"].truth(){format!("?box={}",quote(h["node"].s(),"/"))}else{String::new()}),
        _=>format!("/api/file?path={p}{}",if h["page"].truth(){format!("#page={}",h["page"].i())}else{String::new()})
    }
}
fn retrieve(i:&mut Index,words:&[String])->Vec<J>{
    let mut found=HashMap::new();
    let mut rows=vec![];
    for w in words{
        let response=i.search(w,400);let hits=response["results"].arr();
        let idf=(1.+i.files.len().max(1) as f64/(1+hits.len()) as f64).ln();
        for h in hits{
            let key=(h["kind"].s().to_owned(),h["path"].s().to_owned(),h["node"].s().to_owned(),h["page"].i());
            let k=*found.entry(key).or_insert_with(||{rows.push((h.clone(),0f64,BTreeSet::new()));rows.len()-1});
            let (_,rank,hit)=&mut rows[k];
            *rank+=idf*(1.+(1.+h.get("score").map_or(1.,J::f)).ln());
            hit.insert(w.clone());
        }
    }
    for (h,r,w) in &mut rows{
        *r*=1.+w.len() as f64/words.len() as f64;
        if matches!(h["kind"].s(),"slide"|"pdf"){*r*=0.9}
    }
    rows.sort_by(|a,b|b.1.total_cmp(&a.1).then_with(||fold(a.0["path"].s()).cmp(&fold(b.0["path"].s()))));
    rows.into_iter().take(8).enumerate().map(|(n,(h,_,w))|
        obj!("n"=>n+1,"kind"=>&h["kind"],"path"=>&h["path"],"node"=>&h["node"],"page"=>&h["page"],
            "label"=>&h["label"],"snippet"=>h["snippet"].s(),"href"=>href(&h),"words"=>w.into_iter().collect::<Vec<_>>())).collect()
}
fn clean(s:&str)->String{s.split(space).filter(|x|!x.is_empty()).collect::<Vec<_>>().join(" ")}
fn window(s:&str,words:&[String])->String{
    let plain=nfc(s);let k=key(&plain);
    let start=words.iter().filter_map(|w|k.find(w)).min().map_or(0,|a|k[..a].chars().count().saturating_sub(350));
    clean(&plain.chars().skip(start).take(1400).collect::<String>())
}
fn excerpt(i:&mut Index,s:&J,words:&[String])->Option<String>{
    let path=s["path"].s();
    if s["kind"].s()=="note"{return Some(window(&i.v.read_text(path).ok()?,words))}
    let mut id=path.to_owned();let mut page=s["page"].i();
    if s["kind"].s()!="pdf"{
        let c=cv::parse(&cv::read(&i.v,path,cv::MAX).ok()?).ok()?;
        let n=c["nodes"].arr().iter().find(|n|n["id"]==s["node"])?;
        if s["kind"].s()=="box"{
            return Some(window(["text","file","url"].into_iter().find_map(|k|n[k].truth().then(||n[k].s())).unwrap_or_default(),words))
        }
        let m=cv::slide_meta(n,true)?;
        if m["pdf"].truth(){id=m["pdf"].s().into();page=m["page"].i()}
        else{id=format!("image://{}",n["file"].s());page=1}
    }
    let data=i.slide.page(&i.v,&id,page);
    if data.null(){return None}
    let mut t=window(&data["lines"].arr().iter().map(|l|l["t"].s()).collect::<Vec<_>>().join(" "),words);
    if data["diagram"].truth(){t+="\nStructure of this diagram slide:\n";t+=data["diagram"].s()}
    Some(t)
}
pub fn ask(app:&crate::http::App,cfg:&Config,b:&J)->Outcome{
    let q=b["q"].s().trim_matches(space).chars().take(500).collect::<String>();
    if q.is_empty(){return Err(err(400,"type a question"))}
    let words=keywords(&q);
    let (v,settings)=app.current();
    let idx=app.index("",&v);
    let mut i=idx.lock().unwrap_or_else(|e|e.into_inner());
    let mut sources=retrieve(&mut i,&words);
    let mut excerpts=vec![];
    if cfg.on(){for s in &sources{excerpts.push(excerpt(&mut i,s,&words).unwrap_or_else(||s["snippet"].s().into()))}}
    let origin=b["from"].s();
    if !origin.is_empty(){
        let href=format!("#/{}/{}",if lower(origin).ends_with(".canvas"){"c"}else{"n"},quote(origin,"/"));
        for t in transcripts::find(&mut i,&settings,origin,&words){
            let s=clean(t["text"].s());let mut snippet=s.chars().take(200).collect::<String>();if snippet.len()<s.len(){snippet.push('…')}
            sources.push(obj!("n"=>sources.len()+1,"kind"=>"transcript","path"=>&t["path"],"node"=>J::Null,"page"=>J::Null,"label"=>&t["label"],"snippet"=>snippet,"href"=>href.as_str(),"words"=>J::List(vec![])));
            excerpts.push(window(t["text"].s(),&words));
        }
    }
    drop(i);
    let count=sources.len();
    let mut out=obj!("q"=>q.as_str(),"sources"=>sources,"mode"=>"search");
    if !cfg.on(){out.set("note","AI is off (Settings > AI): these are the best matching notes and slides.");return Ok(out)}
    if count==0{out.set("note","Nothing in your notes or slides matches these words.");return Ok(out)}
    let blocks=out["sources"].arr().iter().zip(excerpts).map(|(s,t)|{
        let kind=match s["kind"].s(){
            "box"=>"box on a lecture canvas","slide"=>"text on a slide","pdf"=>"text on a PDF page","transcript"=>"transcript of what was said in the lecture",a=>a
        };
        format!("[{}] {} ({kind})\n{t}",s["n"].i(),s["label"].s())
    }).collect::<Vec<_>>();
    let prompt=format!("Question: {q}\n\nSources:\n\n{}",blocks.join("\n\n"));
    let schema=crate::loads(include_bytes!("ask.json")).unwrap();
    let r=match cfg.complete(include_str!("ask.txt"),&prompt,Some(&schema),120,None){
        Ok(r)=>r,Err((_,e))=>{out.set("error",&e["error"]);return Ok(out)}
    };
    let answer=match &r["json"]["answer"]{J::Str(a)=>a,_=>r["text"].s()}.trim_matches(space);
    if answer.is_empty(){out.set("error","The AI gave no answer.");return Ok(out)}
    let mut s=answer;let mut text=String::new();let mut cited=BTreeSet::new();
    while let Some((before,tail))=s.split_once('['){
        text+=before;s=tail;
        let mut n=0;let mut digits=0;
        for c in tail.chars().take(4){let Some(a)=decimal(c)else{break};digits+=1;n=10*n+a as usize}
        let cut=tail.char_indices().nth(digits).map_or(tail.len(),|x|x.0);
        if (1..=3).contains(&digits)&&tail[cut..].starts_with(']'){
            if !(1..=count).contains(&n){s=&tail[cut+1..];continue}
            if digits<=2{cited.insert(n);}
        }
        text.push('[')
    }
    text+=s;
    out.set("mode","ai");out.set("answer",text);out.set("cited",cited.into_iter().collect::<Vec<_>>());Ok(out)
}
