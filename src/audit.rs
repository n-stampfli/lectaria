//! The log is a journal of intent. Each complete record is durable before its
//! note is published. Compare before/after with the note after a crash.
use crate::{J,writer,calendar as cal,vault::Vault,disk};
use std::{fmt::Write,io::{BufRead,BufReader,Read},collections::VecDeque};

fn lines(mut s:&str)->Result<Vec<&str>,&'static str>{
    let mut result=vec![];
    while !s.is_empty(){
        if result.len()>=400000{return Err("too many lines for AI diff")}
        let n=s.find(['\n','\r','\x0b','\x0c','\x1c','\x1d','\x1e','\u{85}','\u{2028}','\u{2029}'])
            .map_or(s.len(),|i|i+if s[i..].starts_with("\r\n"){2}else{s[i..].chars().next().unwrap().len_utf8()});
        result.push(&s[..n]);s=&s[n..]
    }
    Ok(result)
}
fn range(a:usize,b:usize)->String{
    if a==b{format!("{a},0")}else if a+1==b{b.to_string()}else{format!("{},{}",a+1,b-a)}
}
pub fn diff(path:&str,old:&str,new:&str)->Result<String,&'static str>{
    if old==new{return Ok(String::new())}
    let a=lines(old)?;let b=lines(new)?;
    let mut edits=vec![];let(mut x,mut y)=(0,0);
    for (i,j,n) in writer::matching(&a,&b,true)?{
        if x!=i||y!=j{edits.push((x,i,y,j))}
        x=i+n;y=j+n;
    }
    let mut edits=edits.as_slice();
    let mut s=format!("--- a/{path}\n+++ b/{path}\n");
    while !edits.is_empty(){
        let mut count=1;
        while count<edits.len()&&edits[count].0-edits[count-1].1<=4{count+=1}
        let (x,_,y,_)=edits[0];
        let (_,u,_,v)=edits[count-1];
        let left=x.saturating_sub(2);let last=(u+2).min(a.len());
        writeln!(s,"@@ -{} +{} @@",range(left,last),range(y.saturating_sub(2),(v+2).min(b.len()))).unwrap();
        let mut at=left;
        for &(i,k,j,l) in &edits[..count]{
            for line in &a[at..i]{s.push(' ');s+=line}
            for line in &a[i..k]{s.push('-');s+=line}
            for line in &b[j..l]{s.push('+');s+=line}
            at=k;
        }
        for line in &a[at..last]{s.push(' ');s+=line}
        // Mark the consumed prefix by borrowing the remaining slice.
        if count==edits.len(){break}
        edits=&edits[count..];
    }
    Ok(s)
}
fn iso()->String{
    let now=crate::http::now() as i64;
    let t=cal::wall(now);
    let offset=(t-now).abs();
    format!("{}T{:02}:{:02}:{:02}{}{:02}:{:02}",cal::civil(t.div_euclid(86400)),t.div_euclid(3600).rem_euclid(24),t.div_euclid(60).rem_euclid(60),t.rem_euclid(60),if t<now{"-"}else{"+"},offset/3600,(offset/60)%60)
}
pub fn record(ai:&J,path:&str,old:Option<&[u8]>,new:&[u8],backup:Option<&str>)->Result<String,writer::Response>{
    let before=old.and_then(crate::rename::decode).unwrap_or_default();
    let after=if old.is_some(){crate::rename::decode(new).unwrap_or_default()}else{String::from_utf8_lossy(new).into_owned()};
    let d=diff(path,&before,&after).map_err(|s|writer::err(400,s))?;
    let mut added=0usize;let mut removed=0usize;
    for line in lines(&d).map_err(|s|writer::err(400,s))?.into_iter().skip(2){
        added+=usize::from(line.starts_with('+'));removed+=usize::from(line.starts_with('-'));
    }
    let snippet=d.chars().take(20000).collect::<String>();let cut=snippet.len()<d.len();
    let entry=obj!("time"=>iso(),"client"=>ai["client"].s().chars().take(80).collect::<String>(),
        "op"=>&ai["op"],"path"=>path,"reason"=>ai["reason"].s().chars().take(500).collect::<String>(),
        "before"=>old.map_or(J::Null,|s|crate::sha(s).into()),"after"=>crate::sha(new),"backup"=>backup.map_or(J::Null,J::from),
        "added"=>added,"removed"=>removed,"diff"=>snippet,"diff_truncated"=>cut);
    Ok(crate::json::encode(&entry,false,None,false))
}
pub fn recent(v:&Vault,cfg:&J,limit:usize)->J{
    let mut entries=VecDeque::new();let mut total=0usize;
    if let Ok(f)=disk::audit_reader(v,&writer::protected(cfg)){
        let mut r=BufReader::new(f);
        let mut buf=vec![];let mut oversized=false;
        loop{
            buf.clear();
            let Ok(n)=r.by_ref().take(256*1024).read_until(b'\n',&mut buf)else{break};
            if n==0{break}
            if n==256*1024&&buf.last()!=Some(&b'\n'){oversized=true;continue}
            if std::mem::take(&mut oversized){continue}
            if let Ok(e)=crate::loads(&buf)&&v.normalize(e["path"].s()).is_ok(){
                total+=1;
                entries.push_front(e);
                if entries.len()>limit{entries.pop_back();}
            }
        }
    }
    obj!("changes"=>J::List(entries.into()),"total"=>total)
}
