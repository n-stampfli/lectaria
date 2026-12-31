//! Derived course material and the private SM-2 schedule.
use crate::obj;
use crate::{J,calendar as cal,canvas as cv,disk,format,index::{Index,title},render,sha,text::*,vault::natural,writer::{Outcome,err}};
use std::{collections::{HashMap,HashSet},path::{Path,PathBuf}};

fn folders(st:&J)->J{
    st.get("term_folders").cloned().unwrap_or_else(||J::List(vec!["Begriff".into()]))
}
fn term(p:&str,st:&J)->bool{
    let p=key(p);
    p.ends_with(".md")&&!p.ends_with(".excalidraw.md") &&
        dirname(&p).split('/').any(|part|folders(st).arr().iter().any(|x|x.truth()&&part.starts_with(&key(x.s()))))
}
fn terms(i:&Index,sub:&str)->Vec<String>{
    let mut out=i.files.iter().filter(|p|term(p,&i.st)&&!lower(p).contains(".sync-conflict-")&&
        (sub.is_empty()||cal::subject(p,&i.st)["name"].s()==sub)).cloned().collect::<Vec<_>>();
    out.sort_by_cached_key(|p|natural(title(p)));out
}
pub fn aliases(fm:&str)->Vec<String>{
    let lines=splitlines(fm);
    let mut out=vec![];
    for (n,line) in lines.iter().enumerate(){
        let Some((k,v))=line.trim_matches(space).split_once(':')else{continue};
        if !matches!(key(k.trim_end_matches(space)).as_str(),"aliases"|"alias"){continue}
        let v=v.trim_matches(space);
        let mut add=|a:&str|{
            let name=nfc(a.trim_matches(space).trim_matches(['\'','"']));
            if out.len()<20&&!name.is_empty()&&!out.contains(&name){out.push(name)}
        };
        if v.is_empty(){
            for line in &lines[n+1..]{
                let Some(s)=line.trim_start_matches(space).strip_prefix('-').filter(|s|s.starts_with(space))else{break};
                add(s)
            }
        }else{
            let v=if v.starts_with('['){v.trim_matches(['[',']'])}else{v};
            v.split(',').for_each(add)
        }
    }
    out
}
fn definition(text:&str)->(String,Vec<String>){
    let (fm,body)=render::frontmatter(text);
    let mut body=body.trim_start_matches(['\n','\r']);
    if body.trim_start_matches([' ','\t']).strip_prefix('#').is_some_and(|t|t.starts_with([' ','\t'])){
        body=body.split_once('\n').map_or("",|(_,t)|t);
    }
    (body.trim_matches(space).chars().take(20000).collect(),aliases(fm))
}
pub fn sm2(state:&J,grade:&str,today:&str)->Option<J>{
    let d:f64=match grade{"again"=>4.,"hard"=>2.,"good"=>1.,"easy"=>0.,_=>return None};
    let mut s=if state.null(){obj!()}else if matches!(state,J::Dict(_)){state.clone()}else{return None};
    let ef=s.get("ef").map_or(2.5,J::f);
    let (n,iv)=if d>2.{
        s.set("lapses",s["lapses"].i().checked_add(i64::from(state.truth()))?);
        (0,0)
    }else{
        let n=s["n"].i().checked_add(1)?;
        let iv=match n{1=>1,2=>6,_=>(s["iv"].i() as f64*ef).round_ties_even().max(1.) as i64};
        (n,iv)
    };
    let date=cal::days(today).checked_add(iv)?;
    if date>cal::days("9999-12-31")||!ef.is_finite(){return None}
    let ef=(ef+0.1-d*(0.08+d*0.02)).max(1.3);
    s.set("ef",format!("{ef:.3}").parse::<f64>().ok()?);
    s.set("n",n);s.set("iv",iv);s.set("due",cal::civil(date));s.set("last",today);
    s.set("reviews",s["reviews"].i().checked_add(1)?);
    if s.get("first").is_none(){s.set("first",today)}
    Some(s)
}
fn path(i:&Index,cfg:&J)->Option<PathBuf>{
    cfg["settings"].truth().then(||Path::new(cfg["settings"].s()).with_file_name(format!("review-{}.json",i.vid)))
}
pub fn schedule(i:&Index,cfg:&J)->Result<(J,Option<String>),String>{
    let Some(p)=path(i,cfg)else{return Ok((i.review.clone(),None))};
    if !crate::preferences::outside(cfg,&p)||p.is_symlink(){return Err("unsafe review path".into())}
    match std::fs::read(p){
        Err(e) if e.kind()==std::io::ErrorKind::NotFound=>Ok((obj!("version"=>1,"cards"=>obj!()),None)),
        Err(e)=>Err(e.to_string()),
        Ok(raw)=>{
            let data=crate::loads(&raw).map_err(|_|"invalid review file")?;
            if !matches!(data["cards"],J::Dict(_)){return Err("invalid cards".into())}
            Ok((data,Some(sha(&raw))))
        }
    }
}
pub fn store(i:&mut Index,cfg:&J,data:J,base:Option<&str>)->Result<(),String>{
    if let Some(p)=path(i,cfg){
        disk::private_file(&p,&format::review(&data)?,base).map_err(|e|e.to_string())?
    }
    i.review=data;Ok(())
}
pub fn grade(i:&mut Index,cfg:&J,b:&J,_hold:disk::Hold<'_>)->Outcome{
    let g=b["grade"].s();
    if !matches!(b["path"],J::Str(_))||!matches!(g,"again"|"hard"|"good"|"easy"){
        return Err(err(400,"path and grade (again, hard, good, easy) needed"))
    }
    let p=i.v.normalize(b["path"].s()).map_err(|_|err(404,"not found"))?;
    i.v.resolve(p).map_err(|_|err(404,"not found"))?;
    if !term(p,&i.st){return Err(err(400,"not a Begriff note (Settings > Review cards)"))}
    let failed=|_:String|err(500,"could not write the review file");
    let (mut data,base)=schedule(i,cfg).map_err(failed)?;
    let state=sm2(&data["cards"][p],g,&cal::today()).ok_or_else(||err(400,"invalid review state or date out of range"))?;
    data.field_mut("cards").unwrap().set(p,&state);
    store(i,cfg,data,base.as_deref()).map_err(failed)?;
    Ok(obj!("path"=>p,"state"=>state))
}
pub fn queue(i:&mut Index,cfg:&J,sub:&str)->Result<J,String>{
    i.list();
    if let Ok((data,_))=schedule(i,cfg){i.review=data}
    let paths=terms(i,sub);
    let today=cal::today();
    let sched=&i.review["cards"];
    let lookup=sched.fields().iter().map(|(p,v)|(p,v)).collect::<HashMap<_,_>>();
    let room=20usize.saturating_sub(lookup.values().filter(|v|v["first"].s()==today).count());
    let mut due=vec![];let mut new=vec![];let mut later=vec![];
    for p in &paths{
        match lookup.get(p){
            None=>new.push(p),
            Some(s) if s["due"].s()<=today.as_str()=>due.push(p),
            Some(s)=>later.push(s["due"].s()),
        }
    }
    due.sort_by_key(|p|lookup[p]["due"].s());
    let mut cards=vec![];let mut empty=0usize;
    let mut room_bytes=32usize<<20;
    for &p in due.iter().chain(new.iter().take(room)){
        if cards.len()>=200{break}
        let Ok(text)=i.v.read_text(p)else{continue};
        let (back,al)=definition(&text);
        if back.is_empty(){empty+=1;continue}
        let renderer=render::Renderer{vault:Some(&i.v),resolver:&i.resolver,query:""};
        let html=renderer.render(&back,p)?;
        let s=cal::subject(p,&i.st);
        let c=obj!("path"=>p.as_str(),"term"=>title(p),"aliases"=>al,"back"=>back,"html"=>&html["html"],"subject"=>s["name"].s(),"color"=>s["color"].s(),"state"=>&sched[p.as_str()]);
        room_bytes=room_bytes.checked_sub(c.wire_len()).ok_or("rendered note too large")?;
        cards.push(c)
    }
    Ok(obj!("today"=>today,"subject"=>sub,"cards"=>cards,"due"=>due.len(),"new"=>new.len(),"new_today"=>new.len().min(room),"total"=>paths.len(),"empty"=>empty,"next_due"=>later.into_iter().min().map_or(J::Null,J::from),"writable"=>cfg["writable"].yes()))
}
pub fn courses(i:&mut Index,write:bool)->J{
    i.list();
    let cur=&i.st["current_semester"];
    let mut counts=HashMap::new();
    for p in terms(i,""){*counts.entry(cal::subject(&p,&i.st)["name"].s()).or_insert(0usize)+=1}
    let mut out=i.st["subjects"].arr().iter().map(|s|obj!("name"=>&s["name"],"group"=>&s["group"],"semester"=>s["semester"].s(),"color"=>s["color"].s(),"terms"=>*counts.get(s["name"].s()).unwrap_or(&0),"current"=>cur.truth()&&s["semester"]==*cur)).collect::<Vec<_>>();
    out.sort_by_cached_key(|x|(!x["current"].yes(),natural(x["name"].s())));
    obj!("courses"=>out,"writable"=>write,"term_folders"=>folders(&i.st))
}

fn article(s:&str)->Option<(&str,&str)>{
    let boundary=|s:&str|!s.starts_with(word);
    let ws=|c|space(c);
    let digit=|c|decimal(c).is_some();
    let mut s=if let Some(x)=s.strip_prefix("ikel").filter(|x|boundary(x)){x}
        else if let Some(x)=s.strip_prefix('.') {x}else if boundary(s){s}else{return None};
    s=s.trim_start_matches(ws);
    let start=s;
    s=s.trim_start_matches(digit);
    if s.len()==start.len()||start[..start.len()-s.len()].chars().count()>4{return None}
    if s.starts_with(|c:char|c.is_ascii_lowercase()){s=&s[1..]}
    if !boundary(s){return None}
    let art=&start[..start.len()-s.len()];
    loop{
        let tail=s.trim_start_matches(ws);
        if let Some(x)=tail.strip_prefix("ff.").or_else(||tail.strip_prefix("f.")){s=x;continue}
        let Some(k)=["Abs","Ziff","lit","Satz","al.","S."].into_iter().find(|k|tail.starts_with(k))else{break};
        let mut t=&tail[k.len()..];
        if matches!(k,"Abs"|"Ziff"|"lit"){t=t.strip_prefix('.').unwrap_or(t)}
        t=t.trim_start_matches(ws);
        if k=="lit"{
            if !t.starts_with(|c:char|c.is_ascii_lowercase())||!boundary(&t[1..]){break}
            s=&t[1..]
        }else{
            let rest=t.trim_start_matches(digit);
            if rest==t{break}
            s=if k=="Abs"&&rest.starts_with(|c:char|c.is_ascii_lowercase()){&rest[1..]}else{rest}
        }
    }
    if !s.starts_with(ws){return None}
    let s=s.trim_start_matches(ws);
    let end=s.bytes().take_while(u8::is_ascii_alphabetic).count();
    let law=&s[..end];
    ((2..=8).contains(&end)&&law.as_bytes()[0].is_ascii_uppercase()&&law.as_bytes()[end-1].is_ascii_uppercase()&&boundary(&s[end..])).then_some((art,law))
}
fn places(mut a:Vec<String>)->Vec<String>{
    a.sort_by_key(|s|match s.as_str(){"link"=>0,"note"=>1,"boxes"=>2,"highlight"=>i64::MAX,_=>s.strip_prefix("slide ").and_then(|n|n.parse::<i64>().ok()).unwrap_or(0).saturating_add(3)});
    a.dedup();a
}
pub fn canvas(i:&mut Index,p:&str)->Option<J>{
    let mut c=cv::parse(&cv::read(&i.v,p,cv::MAX).ok()?).ok()?;
    i.slide.annotate_search(&i.v,&mut c);
    Some(c)
}
fn words(s:&str)->Vec<&str>{s.split(|c|!word(c)).filter(|s|!s.is_empty()).collect()}
pub fn course(i:&mut Index,sub:&str)->Result<J,String>{
    let subject=i.st["subjects"].arr().iter().find(|s|s["name"].s()==sub).ok_or("no such course (Settings > Subjects)")?.clone();
    i.build();
    let paths=terms(i,sub);
    let known=paths.iter().collect::<HashSet<_>>();
    let reverse=i.alias.iter().map(|(p,c)|(c,p)).collect::<HashMap<_,_>>();
    let mut lectures=vec![];
    let mut seen=HashSet::new();
    for p in &i.files{
        let low=lower(p);
        if known.contains(p)||low.ends_with(".excalidraw.md")||low.contains(".sync-conflict-")||cal::subject(p,&i.st)["name"].s()!=sub{continue}
        let (n,c)=if low.ends_with(".md"){(Some(p),i.alias.get(p))}
            else if low.ends_with(".canvas"){(reverse.get(p).copied(),Some(p))}else{continue};
        let open=c.or(n).unwrap();
        if !seen.insert(open){continue}
        lectures.push(obj!("label"=>title(n.unwrap_or(open)),"note"=>n.map_or(J::Null,|p|p.as_str().into()),"canvas"=>c.map_or(J::Null,|p|p.as_str().into()),"open"=>open.as_str()))
    }
    lectures.sort_by_cached_key(|l|natural(l["label"].s()));
    let mut info=vec![];
    let mut names:HashMap<String,Vec<usize>>=HashMap::new();
    for (k,p) in paths.iter().enumerate(){
        let aliases=i.v.read_text(p).ok().map(|s|aliases(render::frontmatter(&s).0)).unwrap_or_default();
        for name in std::iter::once(title(p)).chain(aliases.iter().map(String::as_str)){
            let folded=key(name);
            let w=words(&folded);
            if w.len()>6||w.iter().map(|s|s.chars().count()).sum::<usize>()<2{continue}
            for e in ["","e","s","es","n","en","er","ern"]{
                names.entry(w.join(" ")+e).or_default().push(k);
            }
        }
        info.push(obj!("path"=>p.as_str(),"term"=>title(p),"aliases"=>aliases,"lectures"=>J::List(vec![])))
    }
    let mut laws=HashMap::new();
    let mut refs=vec![];
    for lec in &mut lectures{
        let mut parts=vec![];
        let mut hls=vec![];
        if let Ok(s)=i.v.read_text(lec["note"].s()){parts.push(("note".to_owned(),s))}
        if let Some(c)=canvas(i,lec["canvas"].s()){
            let boxes=c["nodes"].arr().iter().filter(|n|n["type"].s()=="text").map(|n|n["text"].s()).collect::<Vec<_>>().join("\n\n");
            if !boxes.trim_matches(space).is_empty(){parts.push(("boxes".to_owned(),boxes))}
            for slide in cv::slides(&c){
                let m=cv::slide_meta(slide,true).unwrap();
                let e=i.slide.for_node(&i.v,slide);
                if e["lines"].truth(){parts.push((format!("slide {}",m["page"].i()),e["lines"].arr().iter().map(|l|l["t"].s()).collect::<Vec<_>>().join(" ")))}
                for h in slide[cv::KEY]["hl"].arr(){
                    hls.push(obj!("slide"=>&slide["id"],"page"=>&m["page"],"id"=>&h["id"],"t"=>h["t"].s()));
                    if h["t"].truth(){parts.push(("highlight".into(),h["t"].s().to_owned()))}
                }
            }
        }
        lec.set("highlights",hls);
        let mut where_terms=HashMap::<usize,Vec<String>>::new();
        let mut where_laws=HashMap::<usize,Vec<String>>::new();
        for f in ["note","canvas"]{
            if let Some((links,_))=i.links.get(lec[f].s()){
                for (k,p) in paths.iter().enumerate(){if links.contains(p){where_terms.entry(k).or_default().push("link".into())}}
            }
        }
        for (loc,text) in parts{
            let text=nfc(&text);
            let folded=fold(&text);
            let words=words(&folded);
            let mut found=HashSet::new();
            for w in 1..=6{
                for gram in words.windows(w){
                    if let Some(hits)=names.get(&gram.join(" ")){found.extend(hits.iter().copied())}
                }
            }
            for k in found{where_terms.entry(k).or_default().push(loc.clone())}
            for (pos,_) in text.match_indices("Art"){
                if text[..pos].ends_with(word){continue}
                if let Some((art,law))=article(&text[pos+3..]){
                    let name=format!("Art. {art} {law}");
                    let id=*laws.entry(name.clone()).or_insert_with(||{
                        refs.push(obj!("ref"=>name,"art"=>art,"law"=>law,"lectures"=>J::List(vec![])));refs.len()-1
                    });
                    where_laws.entry(id).or_default().push(loc.clone())
                }
            }
        }
        lec.set("terms",where_terms.len());lec.set("laws",where_laws.len());
        for (dest,entries) in [(&mut info,where_terms),(&mut refs,where_laws)]{
            for (k,v) in entries{dest[k].array_mut("lectures").push(obj!("open"=>&lec["open"],"label"=>&lec["label"],"where"=>places(v)))}
        }
    }
    refs.sort_by_cached_key(|x|(fold(x["law"].s()),natural(x["art"].s())));
    Ok(obj!("subject"=>sub,"color"=>subject["color"].s(),"semester"=>subject["semester"].s(),"folders"=>&subject["folders"],"term_folders"=>folders(&i.st),"terms"=>info,"laws"=>refs,"lectures"=>lectures))
}
