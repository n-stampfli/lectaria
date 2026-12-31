//! Canvas serialization. Preserve the old document's JSON conventions.
use crate::{J,json,text::space};
use std::fmt::Write;
pub fn equal(a:&J,b:&J)->bool{
    match (a,b){
        (J::Float(x),J::Float(y)) if x.is_nan()&&y.is_nan()=>true,
        (J::List(x),J::List(y))=>x.len()==y.len()&&x.iter().zip(y).all(|(u,v)|equal(u,v)),
        (J::Dict(x),J::Dict(y))=>x.len()==y.len()&&x.iter().all(|(k,v)|b.get(k).is_some_and(|w|equal(v,w))),
        (J::Bool(v),J::Int(_)|J::Float(_))=>equal(&J::int(i64::from(*v)),b),
        (J::Int(_)|J::Float(_),J::Bool(_))=>equal(b,a),
        (J::Float(f),J::Int(n))|(J::Int(n),J::Float(f))=>f.fract()==0.&&(format!("{f:.0}")==n.as_ref()||*f==0.&&n.as_ref()=="0"),
        _=>a==b,
    }
}
fn escapes(t:&str)->bool{
    let mut slash=false;
    for (i,b) in t.bytes().enumerate(){
        if b==b'u'&&slash&&t.as_bytes().get(i+1..i+5).is_some_and(|s|s.iter().all(u8::is_ascii_hexdigit)){return true}
        slash=b==b'\\'&&!slash;
    }
    false
}
pub fn review(v:&J)->Result<Vec<u8>,String>{
    let mut out=String::new();
    pretty(v," ",0,&mut out)?;
    out.push('\n');
    Ok(out.into_bytes())
}
fn pretty(v:&J,pad:&str,n:usize,out:&mut String)->Result<(),String>{
    let dict=matches!(v,J::Dict(_));
    let size=if dict{v.fields().len()}else{v.arr().len()};
    if size==0 {out.push_str(&crate::compact(v));return Ok(())}
    let width=pad.len().saturating_mul(n+1);
    if width.saturating_mul(size)>crate::canvas::MAX{return Err("canvas too large".into())}
    out.push(if dict{'{'}else{'['});
    for k in 0..size{
        if k>0{out.push(',')}
        if out.len().saturating_add(width)>crate::canvas::MAX{return Err("canvas too large".into())}
        out.push('\n');for _ in 0..=n{out.push_str(pad)}
        let child=if dict{
            let (key,value)=&v.fields()[k];
            out.push_str(&json::quote(key));out.push_str(": ");value
        }else{&v[k]};
        pretty(child,pad,n+1,out)?;
    }
    out.push('\n');for _ in 0..n{out.push_str(pad)}
    out.push(if dict{'}'}else{']'});
    Ok(())
}
pub fn dumps(c:&J,old:&[u8])->Result<Vec<u8>,String>{
    let raw=std::str::from_utf8(old).map_err(|_|"canvas is not UTF-8")?;
    let mut out=String::new();
    let text=if let Some(s)=raw.strip_prefix('\u{feff}'){out.push('\u{feff}');s}else{raw};
    let t=text.replace("\r\n","\n");
    let trim=t.trim_matches(space);
    if trim.is_empty()||t.split('\n').any(|s|s.starts_with("\t\"nodes\":[")||s.starts_with("\t\"edges\":[")){
        out.push_str("{\n");
        for (i,(k,v)) in c.fields().iter().enumerate(){
            if i!=0{out.push_str(",\n")}
            write!(out,"\t{}:",json::quote(k)).unwrap();
            if matches!(k.as_str(),"nodes"|"edges")&&!v.arr().is_empty(){
                out.push_str("[\n");
                for (j,item) in v.arr().iter().enumerate(){
                    if j>0{out.push_str(",\n")}
                    out.push_str("\t\t");out.push_str(&crate::compact(item))
                }
                out.push_str("\n\t]")
            }else{out.push_str(&crate::compact(v))}
        }
        out.push_str("\n}")
    }else if trim.contains('\n'){
        let second=t.trim_start_matches('\n').split('\n').nth(1).unwrap_or("");
        let pad=&second[..second.len()-second.trim_start_matches(space).len()];
        pretty(c,if pad.is_empty(){"\t"}else{pad},0,&mut out)?
    }else{out.push_str(&crate::compact(c))}
    if !trim.is_empty()&&t.ends_with('\n'){out.push('\n')}
    if escapes(&t){
        let mut ascii=String::new();
        for (i,c) in out.chars().enumerate(){
            if c<='\x7e'||i==0&&c=='\u{feff}'{ascii.push(c)}else{
                for u in c.encode_utf16(&mut [0;2]){write!(ascii,"\\u{u:04x}").unwrap()}
            }
            if ascii.len()>crate::canvas::MAX{return Err("canvas too large".into())}
        }
        out=ascii
    }
    if text.contains("\r\n"){out=out.replace('\n',"\r\n")}
    if out.len()>crate::canvas::MAX{return Err("canvas too large".into())}
    Ok(out.into_bytes())
}
