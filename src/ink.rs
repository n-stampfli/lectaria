use crate::{J,pattern,canvas::num,text::lower};
use std::collections::HashSet;
pub fn is_ink_node(n:&J)->bool{n["type"].s()=="file"&&lower(n["file"].s()).ends_with(".ink.svg")}
fn r1(n:f64)->J{
    let value=if (n*10.).fract().abs()==0.5 {format!("{n:.1}").parse().unwrap_or(n)}else{(n*10.).round()/10.};
    if value.fract()==0. {(value as i64).into()}else{value.into()}
}
pub fn from_svg(raw:&[u8])->Option<(J,[f64;4])>{
    if raw.len()>16<<20{return None}
    let s=std::str::from_utf8(raw).ok()?;
    let view=pattern::spans("VIEWBOX",s).first()?.2[0]?;
    let b:[f64;4]=view.split_whitespace().map(|s|s.parse::<f64>()).collect::<Result<Vec<_>,_>>().ok()?.try_into().ok()?;
    if b[2]<=0.||b[3]<=0.{return None}
    let meta=pattern::spans("META",s).first()?.2[0]?;
    let mut data=crate::json::loads_limit(meta.as_bytes(),1800000).ok()?;
    Some((clean(std::mem::take(data.field_mut("items")?)).ok()?,b))
}
pub fn clean(mut data:J)->Result<J,&'static str>{
    let J::List(items)=&mut data else{return Err("ink must be a list of at most 20000 strokes")};
    if items.len()>20000{return Err("ink must be a list of at most 20000 strokes")}
    let mut used=HashSet::new();let mut total=0usize;
    for it in items.iter_mut(){
        if !matches!(it,J::Dict(_)){return Err("bad stroke")}
        let id=it["id"].s().to_owned();let k=it["k"].s().to_owned();let c=lower(it["c"].s());let w=it["w"].f();
        let check=id.strip_suffix('\n').unwrap_or(&id);
        if !(1..=40).contains(&check.len())||!check.bytes().all(|b|b.is_ascii_alphanumeric()||b"_-".contains(&b))||!used.insert(id.clone()){return Err("bad or duplicate stroke id")}
        if !matches!(k.as_str(),"rect"|"ellipse"|"line"|"arrow"|"hl"|"pen"){return Err("unknown stroke kind")}
        let color=c.strip_suffix('\n').unwrap_or(&c);
        if !color.starts_with('#')||color.len()!=7||!color[1..].bytes().all(|b|b.is_ascii_hexdigit()){return Err("bad colour")}
        if !num(&it["w"])||!(0.2..=200.).contains(&w){return Err("bad width")}
        let Some(J::List(points))=it.field_mut("p") else{return Err("bad points")};
        if points.is_empty()||points.len()>20000{return Err("bad points")}
        if !matches!(k.as_str(),"hl"|"pen")&&points.len()!=2{return Err("a shape has two points")}
        total=total.saturating_add(points.len());
        if total>400000{return Err("drawing too large")}
        for point in points.iter_mut(){
            let J::List(p)=point else{return Err("bad point")};
            if !(2..=3).contains(&p.len())||!p.iter().all(num)||p[..2].iter().any(|x|x.f().abs()>1e7){return Err("bad point")}
            for n in &mut p[..2]{*n=r1(n.f())}
            if k!="pen"{p.truncate(2)}else if p.len()==3{p[2]=format!("{:.2}",p[2].f().clamp(0.,1.)).parse::<f64>().unwrap().into()}
        }
        *it=obj!("id"=>id,"k"=>k,"c"=>c,"w"=>r1(w),"p"=>J::List(std::mem::take(points)))
    }
    Ok(data)
}
pub fn fit(mut items:J,b:[f64;4],n:&J)->J{
    let [x,y,w,h]=["x","y","width","height"].map(|k|n[k].f());
    if [x,y,w,h].iter().zip(b).all(|(x,y)|(x-y).abs()<0.5){return items}
    let s=(w/b[2]).min(h/b[3]);
    let ox=x+(w-b[2]*s)/2.;let oy=y+(h-b[3]*s)/2.;
    if let J::List(list)=&mut items{
        for it in list{
            it.set("w",r1((it["w"].f()*s).clamp(0.2,200.)));
            for point in it.array_mut("p"){
                if let J::List(p)=point{p[0]=r1(ox+(p[0].f()-b[0])*s);p[1]=r1(oy+(p[1].f()-b[1])*s)}
            }
        }
    }
    items
}


fn f(v:f64)->String{
    let rounded=format!("{v:.2}");
    let s=rounded.trim_end_matches('0').trim_end_matches('.');
    if s=="-0"{"0".into()}else{s.into()}
}
fn path(points:&[J])->String{
    let mut out=String::new();
    for p in points.iter().chain(points.first().filter(|_|points.len()==1)){
        out.push_str(if out.is_empty(){"M"}else{" L"});
        out.push_str(&f(p[0].f()));out.push(' ');out.push_str(&f(p[1].f()));
    }
    out
}
fn element(it:&J)->String{
    use std::fmt::Write;
    let (k,c,id,w,p)=(it["k"].s(),it["c"].s(),it["id"].s(),it["w"].f(),it["p"].arr());
    let sw=format!(r#"stroke="{c}" stroke-width="{}""#,f(w));
    if k=="hl"||k=="pen"&&!p.iter().any(|pt|pt.arr().len()==3){
        let op=if k=="hl"{r#" stroke-opacity="0.35""#}else{""};
        return format!(r#"<path data-id="{id}" d="{}" {sw}{op}/>"#,path(p))
    }
    if k=="pen"{
        let width=|i:usize|w*(0.25+1.5*if p[i].arr().len()==3{p[i][2].f()}else{0.5});
        let stroke=|i:usize|((width(i)+width(i+1)).round_ties_even()/2.).max(0.5);
        let mut out=format!(r#"<g data-id="{id}" stroke="{c}">"#);
        let mut i=0;
        loop{
            let rw=if p.len()==1{width(0)}else{stroke(i)};
            let mut end=(i+2).min(p.len());
            while end<p.len()&&stroke(end-1)==rw{end+=1}
            write!(out,r#"<path d="{}" stroke-width="{}"/>"#,path(&p[i..end]),f(rw)).unwrap();
            if end==p.len(){break}
            i=end-1;
        }
        out.push_str("</g>");return out
    }
    let (x,y,u,v)=(p[0][0].f(),p[0][1].f(),p[1][0].f(),p[1][1].f());
    let (dx,dy)=((x-u).abs(),(y-v).abs());
    match k{
        "rect"=>format!(r#"<rect data-id="{id}" x="{}" y="{}" width="{}" height="{}" {sw}/>"#,f(x.min(u)),f(y.min(v)),f(dx),f(dy)),
        "ellipse"=>format!(r#"<ellipse data-id="{id}" cx="{}" cy="{}" rx="{}" ry="{}" {sw}/>"#,f((x+u)/2.),f((y+v)/2.),f(dx/2.),f(dy/2.)),
        "line"=>format!(r#"<path data-id="{id}" d="{}" {sw}/>"#,path(p)),
        _=>{
            let a=(v-y).atan2(u-x);let size=(w*4.).max(10.);
            let wing=|b:f64|format!("{} {}",f(u-size*b.cos()),f(v-size*b.sin()));
            format!(r#"<g data-id="{id}"><path d="{}" {sw}/><path d="M{} {} L{} L{} Z" fill="{c}" stroke="{c}" stroke-width="{}"/></g>"#,path(p),f(u),f(v),wing(a-0.45),wing(a+0.45),f((w/2.).max(1.)))
        }
    }
}
pub fn svg(items:&J)->([i64;4],Vec<u8>){
    let (mut x,mut y,mut u,mut v)=(f64::INFINITY,f64::INFINITY,f64::NEG_INFINITY,f64::NEG_INFINITY);
    for it in items.arr(){
        let w=it["w"].f();
        let pad=w*if it["k"].s()=="pen"{1.}else{0.5}+if it["k"].s()=="arrow"{4.*w+10.}else{0.}+2.;
        for p in it["p"].arr(){
            x=x.min(p[0].f()-pad);y=y.min(p[1].f()-pad);
            u=u.max(p[0].f()+pad);v=v.max(p[1].f()+pad);
        }
    }
    let (x,y)=(x.floor() as i64,y.floor() as i64);
    let [x,y,w,h]=if items.arr().is_empty(){[0,0,1,1]}else{[x,y,u.ceil() as i64-x,v.ceil() as i64-y]};
    let mut out=format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="{x} {y} {w} {h}" width="{w}" height="{h}">
<metadata id="notes-app-ink">{{"v":1,"items":{}}}</metadata>
<g fill="none" stroke-linecap="round" stroke-linejoin="round">
"#,crate::compact(items));
    for (i,it) in items.arr().iter().enumerate(){if i>0{out.push('\n')}out.push_str(&element(it))}
    out.push_str("\n</g>\n</svg>\n");
    ([x,y,w,h],out.into_bytes())
}
