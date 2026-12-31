//! Longest whole-name matches on lecture slides.
use crate::{J,calendar,canvas as cv,index::{Index,title},reading,render,study,text::*};
use std::{collections::{HashMap,HashSet},time::Instant};

fn folded(s:&str)->String{key(s).replace('ä',"ae").replace('ö',"oe").replace('ü',"ue")}
fn date(s:&str)->bool{
    for (sep,widths) in [('-',[(4,4),(2,2),(2,2)]),('.',[(1,2),(1,2),(2,4)])]{
        let mut rest=s;
        for (n,(min,max)) in widths.into_iter().enumerate(){
            let tail=rest.trim_start_matches(|c|decimal(c).is_some());
            if !(min..=max).contains(&rest[..rest.len()-tail.len()].chars().count()){break}
            if (n==2||n==1&&sep=='-')&&!tail.starts_with(word){return true}
            let Some(next)=tail.strip_prefix(sep)else{break};
            rest=next;
        }
    }
    false
}
fn joined(s:&str)->String{
    let mut out=String::new();
    let mut left=s;
    while let Some((n,c))=left.char_indices().find(|(_,c)|matches!(c,'-'|'\u{ad}')){
        let (prefix,tail)=left.split_at(n);
        out.push_str(prefix);
        left=&tail[c.len_utf8()..];
        let after=left.trim_start_matches(space);
        if out.ends_with(word)&&left[..left.len()-after.len()].contains('\n')&&after.starts_with(|c:char|c.is_ascii_lowercase()||"äöüß".contains(c)){left=after}
        else{out.push(c)}
    }
    out.push_str(left);out
}
struct Name{p:String,kind:&'static str}
type Names=HashMap<String,Vec<Name>>;
fn add(names:&mut Names,p:&str,name:&str){
    let name=nfc(name);let name=name.trim_matches(space);
    if date(name)||!name.chars().any(char::is_alphabetic){return}
    let w=name.split(|c|!word(c)).filter(|x|!x.is_empty()).collect::<Vec<_>>();
    if w.is_empty()||w.len()>6{return}
    let len=w.iter().map(|x|x.chars().count()).sum::<usize>();
    let (gram,kind)=if w.len()==1{
        let t=w[0];
        if !t.chars().all(char::is_alphabetic){return}
        if (2..=8).contains(&len)&&t.chars().all(char::is_uppercase){(t.to_string(),"caps")}
        else if len<4{return}
        else{(folded(t),if t.starts_with(char::is_uppercase){"noun"}else{"word"})}
    }else if len>=4{(folded(&w.join(" ")),"multi")}else{return};
    let list=names.entry(gram).or_default();
    if !list.iter().any(|e|e.p==p){list.push(Name{p:p.into(),kind})}
}
fn matches(s:&str,names:&Names,mut hit:impl FnMut(Vec<&Name>,String)){
    let text=joined(&nfc(s));
    let words=text.split(|c|!word(c)).filter(|x|!x.is_empty()).collect::<Vec<_>>();
    let folds=words.iter().map(|s|folded(s)).collect::<Vec<_>>();
    let mut j=0;
    'next:while j<words.len(){
        let original=words[j];
        for n in (1..=6.min(words.len()-j)).rev(){
            let block=&folds[j..j+n];
            let gram=block.join(" ");
            for e in ["","e","s","es","n","en"]{
                if !e.is_empty()&&block[n-1].chars().count()<3+e.len(){continue}
                let Some(entries)=gram.strip_suffix(e).and_then(|g|names.get(g))else{continue};
                let found=entries.iter().filter(|a|a.kind!="noun"||original.starts_with(char::is_uppercase)).collect::<Vec<_>>();
                if !found.is_empty(){hit(found,words[j..j+n].join(" "));j+=n;continue 'next}
            }
        }
        if let Some(entries)=names.get(original){
            let found=entries.iter().filter(|e|e.kind=="caps").collect::<Vec<_>>();
            if !found.is_empty(){hit(found,original.to_owned())}
        }
        j+=1;
    }
}
struct Lecture{note:Option<String>,canvas:Option<String>,slides:Vec<(i64,String)>}
fn lectures(i:&Index)->Vec<Lecture>{
    let mut done=HashSet::new();
    let reverse=i.alias.iter().map(|(p,c)|(c,p)).collect::<HashMap<_,_>>();
    let mut out=vec![];
    for p in &i.files{
        if !lower(p).ends_with(".canvas")||lower(p).contains(".sync-conflict-"){continue}
        let Some(c)=cv::read(&i.v,p,cv::MAX).ok().and_then(|b|cv::parse(&b).ok())else{continue};
        let slides=cv::slides(&c).into_iter().map(|n|{
            let m=cv::slide_meta(n,true).unwrap();
            (m["page"].i(),if m["pdf"].s().is_empty(){format!("image://{}",n["file"].s())}else{m["pdf"].s().to_string()})
        }).collect::<Vec<_>>();
        if slides.is_empty(){continue}
        let note=reverse.get(p).map(|p|(*p).clone());
        if let Some(n)=&note{done.insert(n.clone());}
        out.push(Lecture{note,canvas:Some(p.clone()),slides})
    }
    for p in &i.files{
        if done.contains(p)||!lower(p).ends_with(".md"){continue}
        let Ok(text)=i.v.read_text(p)else{continue};
        if !text.contains('!'){continue}
        let mut slides=vec![];
        for d in reading::full_decks(i,p,&text){
            if d["pdf"].truth(){
                slides.extend(d["pages"].arr().iter().map(|n|(n.i(),d["pdf"].s().to_owned())))
            }
        }
        if !slides.is_empty(){out.push(Lecture{note:Some(p.clone()),canvas:None,slides})}
    }
    out
}
#[derive(Default)]
pub struct Panels{
    version:usize,
    entries:HashMap<String,J>,
    stats:J,
}
pub fn panel(i:&mut Index,p:Option<&str>)->Result<J,String>{
    if let Some(p)=p{i.v.normalize(p)?;}
    i.build();
    if i.panels.version!=i.builds||i.panels.stats.null(){i.panels=build(i)}
    if let Some(p)=p{
        let mut item=i.panels.entries.get(i.alias.get(p).map_or(p,String::as_str)).cloned().unwrap_or_default();
        item.set("common",&i.panels.stats["common"]);
        Ok(obj!("path"=>p,"lecture"=>item))
    }else{Ok(i.panels.stats.clone())}
}
fn build(i:&mut Index)->Panels{
    let start=Instant::now();
    let lectures=lectures(i);
    let a=start.elapsed().as_secs_f64();
    let skip=lectures.iter().filter_map(|l|l.note.as_ref()).collect::<HashSet<_>>();
    let mut names=Names::new();
    for p in &i.files{
        let low=lower(p);
        if skip.contains(p)||!low.ends_with(".md")||low.ends_with(".excalidraw.md")||low.contains(".sync-conflict-")||date(title(p)){continue}
        let Ok(text)=i.v.read_text(p)else{continue};
        add(&mut names,p,title(p));
        for name in study::aliases(render::frontmatter(&text).0){add(&mut names,p,&name)}
    }
    let b=start.elapsed().as_secs_f64();
    let mut raw=vec![];let mut per=HashMap::<String,usize>::new();
    let mut total=0usize;let mut with_text=0usize;
    for l in &lectures{
        let subject=calendar::subject(l.note.as_ref().or(l.canvas.as_ref()).unwrap(),&i.st);
        let linked=[l.note.as_ref(),l.canvas.as_ref()].into_iter().flatten().filter_map(|p|i.links.get(p)).flat_map(|x|&x.0).collect::<HashSet<_>>();
        let mut hits=vec![];let mut seen=HashMap::<String,usize>::new();
        let mut count=0usize;
        total+=l.slides.len();
        for (page,pdf) in &l.slides{
            let data=i.slide.page(&i.v,pdf,if pdf.starts_with("image://"){1}else{*page});
            if !data["lines"].truth(){continue}
            count+=1;
            let text=data["lines"].arr().iter().map(|l|l["t"].s()).collect::<Vec<_>>().join("\n");
            matches(&text,&names,|mut list,words|{
                if list.len()>1{list.retain(|x|subject.truth()&&calendar::subject(&x.p,&i.st)["name"]==subject["name"])}
                if list.len()!=1{return}
                let item=list[0];let p=&item.p;
                if l.note.as_ref()==Some(p){return}
                let k=*seen.entry(p.clone()).or_insert_with(||{
                    if matches!(item.kind,"noun"|"word"){*per.entry(p.clone()).or_default()+=1}
                    hits.push(obj!("path"=>p.as_str(),"title"=>title(p),"slides"=>J::List(vec![]),"words"=>J::List(vec![]),"linked"=>linked.contains(p)));
                    hits.len()-1
                });
                for (key,x) in [("slides",J::from(*page)),("words",J::from(words))]{
                    let a=hits[k].array_mut(key);if !a.contains(&x){a.push(x)}
                }
            })
        }
        raw.push((count,hits));with_text+=count;
    }
    let common=per.into_iter().filter(|(_,n)|*n>5&&*n as f64>0.6*lectures.len() as f64).map(|x|x.0).collect::<HashSet<_>>();
    let mut titles=common.iter().map(|p|title(p).to_owned()).collect::<Vec<_>>();titles.sort();
    let mut entries=HashMap::new();let mut sample=vec![];
    let(mut num,mut already,mut links)=(0usize,0usize,0usize);
    for (l,(count,mut hits)) in lectures.into_iter().zip(raw){
        let k=l.canvas.as_ref().or(l.note.as_ref()).unwrap().clone();
        hits.retain(|x|!common.contains(x["path"].s()));
        for h in &mut hits{h.array_mut("slides").sort_by_key(J::i)}
        hits.sort_by_cached_key(|h|(h["slides"][0].i(),fold(h["title"].s())));
        if !hits.is_empty(){
            num+=1;links+=hits.len();already+=hits.iter().filter(|h|h["linked"].yes()).count();
            if sample.len()<5{
                let h=&hits[sample.len()%hits.len()];
                sample.push(obj!("lecture"=>k.as_str(),"concept"=>&h["path"],"slides"=>&h["slides"],"words"=>&h["words"]))
            }
        }
        entries.insert(k.clone(),obj!("lecture"=>k,"note"=>l.note.map_or(J::Null,J::from),"canvas"=>l.canvas.map_or(J::Null,J::from),"slides"=>l.slides.len(),"slides_with_text"=>count,"concepts"=>hits));
    }
    let end=start.elapsed().as_secs_f64();
    let timings=obj!("lectures_s"=>a,"names_s"=>b-a,"match_s"=>end-b,"total_s"=>end);
    let stats=obj!("lectures"=>entries.len(),"lectures_with_links"=>num,"links"=>links,"links_already_linked"=>already,"slides"=>total,"slides_with_text"=>with_text,"names"=>names.len(),"common"=>titles,"timings"=>timings,"sample"=>sample);
    Panels{version:i.builds,stats,entries}
}
