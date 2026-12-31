//! Ask's dedicated lookup. The normal index never gains access to AI-only folders.
use crate::{J,config,index::Index,text::*,reading,study,render};
use std::collections::HashSet;
fn date(s:&str)->Option<String>{
    let chars=s.chars().collect::<Vec<_>>();
    chars.windows(10).find(|w|w.iter().enumerate().all(|(k,c)|if matches!(k,4|7){*c=='-'}else{decimal(*c).is_some()})).map(|w|w.iter().collect())
}
fn vl(s:&str)->Option<u32>{
    let s=lower(s);
    for (pos,_) in s.match_indices("vl"){
        if s[..pos].ends_with(word){continue}
        let t=s[pos+2..].trim_start_matches(space);
        let tail=t.trim_start_matches(|c|decimal(c).is_some());
        if tail.starts_with(word){continue}
        let n=&t[..t.len()-tail.len()];
        let short=n.trim_start_matches('0');
        if !n.is_empty()&&short.chars().count()<=3{return Some(short.chars().fold(0,|x,c|x*10+decimal(c).unwrap()))}
    }
    None
}
pub fn shown(deck:&str,files:&HashSet<String>,folders:&HashSet<String>)->bool{
    let d=key(deck);
    if d.is_empty(){return false}
    let sep=[' ','-','_','.'];
    files.iter().any(|p|p.strip_prefix(&d).is_some_and(|s|s.is_empty()||s.starts_with(sep)))||
        folders.iter().any(|p|(p.chars().count()>=6||p.split(space).filter(|x|!x.is_empty()).count()>1)&&d.strip_suffix(p).is_some_and(|s|s.is_empty()||s.ends_with(sep)))
}
fn sections(s:&str)->Vec<(String,String)>{
    let mut out=vec![];let mut heading="";let mut text=vec![];
    for line in render::frontmatter(s).1.split('\n').chain(["## "]){
        if let Some(h)=line.strip_prefix("## "){
            let body=text.join("\n");
            if !body.trim_matches(space).is_empty(){out.push((heading.to_owned(),body.trim_matches(space).to_owned()))}
            heading=h.trim_matches(space);text.clear()
        }else if !line.starts_with("# "){text.push(line)}
    }
    out
}
fn deck(s:&str)->Option<&str>{s.split_once(" · Folie").map(|x|x.0.trim_matches(space))}
fn references(i:&mut Index,origin:&str,note:&str)->(HashSet<String>,HashSet<String>){
    let mut paths=vec![];
    if lower(origin).ends_with(".canvas")&&let Some(c)=study::canvas(i,origin){
        for n in c["nodes"].arr(){if n["type"].s()=="file"{paths.push(n["file"].s().to_owned())}}
    }
    if lower(note).ends_with(".md")&&let Ok(s)=i.v.read_text(note){
        let mut t=s.as_str();
        while let Some((_,tail))=t.split_once("!["){
            t=tail;
            if let Some(p)=t.strip_prefix('['){
                let end=p.find([']','|','#']).unwrap_or(p.len());
                if end>0{paths.push(unquote(p[..end].trim_matches(space)));t=&p[end..];continue}
            }
            let Some((_,rest))=t.split_once(']')else{break};
            let Some(rest)=rest.strip_prefix('(')else{continue};
            let rest=rest.strip_prefix('<').unwrap_or(rest);
            let Some(n)=rest.find([')', '>'])else{continue};
            if rest[n..].starts_with(')')||rest[n..].starts_with(">)"){
                paths.push(unquote(rest[..n].trim_matches(space)));t=&rest[n..]
            }
        }
    }
    let actual=reading::folder(&i.v,i.st["attachment_folder"].s(),note);
    let mut never=HashSet::new();
    for f in [i.st["attachment_folder"].s(),&actual]{never.insert(key(basename(f.trim_matches('/'))));}
    for p in [origin,note]{never.extend(dirname(p).split('/').map(key))}
    let files=paths.iter().map(|p|key(basename(p))).collect();
    let folders=paths.iter().filter_map(|p|{
        let d=dirname(p.trim_start_matches(['.','/']));let f=key(basename(d));
        (d.contains('/')&&!f.is_empty()&&!never.contains(&f)).then_some(f)
    }).collect();
    (files,folders)
}
pub fn find(i:&mut Index,cfg:&J,origin:&str,words:&[String])->Vec<J>{
    if i.v.normalize(origin).is_err(){return vec![]}
    i.build();
    let note=i.alias.iter().find_map(|(note,c)|(c==origin).then(||note.clone())).unwrap_or_else(||origin.to_string());
    let course=key(&format!("{} {note} {origin}",crate::calendar::subject(&note,&i.st)["name"].s()));
    let names=format!("{} {}",basename(origin),basename(&note));
    let when=date(&names).unwrap_or_else(||i.info.get(&note).map_or("",|x|x["created"].s()).to_owned());
    let number=vl(&names);
    let (files,folders)=references(i,origin,&note);
    let mut st=i.st.clone();
    let roots=st.get("ai_only_folders").cloned().unwrap_or_else(||J::List(vec!["_Transkripte".into()]));
    st.set("ai_only_folders",J::List(vec![]));
    let mut v=i.v.clone();v.ignore=config::ignored(cfg,&st);
    let mut picked=vec![];
    for rel in v.walk_files(){
        if !lower(&rel).ends_with(".md")||!roots.arr().iter().any(|f|rel.strip_prefix(f.s()).is_some_and(|s|s.starts_with('/'))){continue}
        let Ok(text)=v.read_text(&rel)else{continue};
        let mut parts=sections(&text);
        let mine=|h:&str|deck(h).is_some_and(|d|shown(d,&files,&folders));
        let rank=if parts.iter().any(|(h,_)|mine(h)){
            parts.retain(|(h,_)|mine(h));0
        }else{
            let dir=dirname(&rel);
            if !dir.contains('/')||!course.contains(&key(basename(dir))){continue}
            if date(basename(&rel)).as_ref()==Some(&when){1}
            else if number.is_some(){parts.retain(|(h,_)|vl(h)==number);if parts.is_empty(){continue}2}
            else{continue}
        };
        picked.push((rank,rel,parts));
    }
    picked.sort_by(|a,b|a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
    let mut out=vec![];
    for (_,path,parts) in picked.into_iter().take(2){
        let mut scores=parts.iter().enumerate().map(|(n,(h,t))|{
            let h=key(h);let t=key(t);
            let score=words.iter().map(|w|t.matches(w).count()+3*h.matches(w).count()).sum::<usize>();
            (std::cmp::Reverse(score),n)
        }).collect::<Vec<_>>();
        scores.sort_unstable();
        let hits=scores.iter().take_while(|s|s.0.0>0).count();
        scores.truncate(if hits==0{2}else{hits.min(3)});
        scores.sort_by_key(|s|s.1);
        let file=basename(&path);
        for (_,n) in scores{
            let (h,t)=&parts[n];
            let mut label=format!("Transkript {}",&file[..file.len()-3]);
            if !h.is_empty(){label.push_str(" · ");label.push_str(h)}
            out.push(obj!("path"=>path.as_str(),"heading"=>h.as_str(),"text"=>t.as_str(),"label"=>label))
        }
    }
    out
}
