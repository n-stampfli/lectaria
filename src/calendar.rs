//! Local civil dates from the host's TZif transition table.
use std::{fs, sync::LazyLock};
use crate::{J,text::*};

fn zone_path()->Result<String,String>{
    let tz=std::env::var("TZ").unwrap_or_else(|_|"/etc/localtime".to_owned());
    let name=tz.strip_prefix(':').unwrap_or(&tz);
    if name.is_empty(){return Ok("/usr/share/zoneinfo/UTC".into())}
    let path=if name.starts_with('/') {name.to_owned()}else{format!("/usr/share/zoneinfo/{name}")};
    if !name.contains("..") && (path.starts_with("/usr/share/zoneinfo/")||path=="/etc/localtime") &&
        fs::read(&path).is_ok_and(|b|b.starts_with(b"TZif")) {return Ok(path)}
    Err(format!("unsupported TZ {tz:?}, use an installed time zone such as Europe/Zurich"))
}
pub fn validate()->Result<(),String>{zone_path().map(drop)}
fn zone()->Vec<(i64,i64)> {
    let Ok(path)=zone_path()else{return vec![]};
    let Ok(buf)=fs::read(path) else{return vec![]};
    let mut b=buf.as_slice();
    for w in [4,8] {
        if b.len()<44 || !b.starts_with(b"TZif"){break}
        let counts=b[20..44].as_chunks::<4>().0.iter().map(|x|u32::from_be_bytes(*x) as usize).collect::<Vec<_>>();
        let [gmt,std,leap,n,types,letters]=counts[..] else{break};
        let len=44+n*(w+1)+types*6+letters+leap*(w+4)+std+gmt;
        if b.len()<len || types==0 {break}
        if w==4 && b[4]!=0 {b=&b[len..];continue}
        let offsets=&b[44+n*(w+1)..];
        let offset=|i:usize|i32::from_be_bytes(offsets[6*i..6*i+4].try_into().unwrap()) as i64;
        let mut v=vec![(i64::MIN,offset(0))];
        for i in 0..n {
            let t=&b[44+w*i..44+w*(i+1)];
            let k=b[44+w*n+i] as usize;
            if k>=types {return vec![]}
            let sec=if w==4{i32::from_be_bytes(t.try_into().unwrap()) as i64}else{i64::from_be_bytes(t.try_into().unwrap())};
            v.push((sec,offset(k)));
        }
        return v
    }
    vec![]
}
pub fn wall(sec:i64)->i64 {
    static ZONE:LazyLock<Vec<(i64,i64)>>=LazyLock::new(zone);
    let off=ZONE.get(ZONE.partition_point(|x|x.0<=sec).wrapping_sub(1)).map_or(0,|x|x.1);
    sec+off
}
pub fn local(sec:i64)->String {
    civil(wall(sec).div_euclid(86400))
}
pub fn today()->String {local(crate::http::now() as i64)}
pub fn civil(days:i64)->String {
    let z=days+719468;
    let era=z.div_euclid(146097);
    let d=z.rem_euclid(146097);
    let y=(d-d/1460+d/36524-d/146096)/365;
    let day=d-(365*y+y/4-y/100);
    let m=(5*day+2)/153;
    let month=(m+2)%12+1;
    format!("{:04}-{month:02}-{:02}",y+era*400+i64::from(month<3),day-(153*m+2)/5+1)
}
pub fn days(iso:&str)->i64{
    let mut low:i64=-719162;
    let mut high=2932896;
    while low<high {
        let m=(high+low).div_euclid(2i64);
        if civil(m).as_str()<iso {low=m+1}else{high=m}
    }
    low
}
fn term(s:&str)->Option<(String,i64,usize)>{
    let s=fold(s);
    let (kind,num)=s.split_at_checked(2)?;
    if !matches!(kind,"hs"|"fs"|"ss"|"ws"){return None}
    let num=num.strip_prefix(space).unwrap_or(num);
    let len=num.chars().count();
    if !(2..=4).contains(&len){return None}
    Some((kind.into(),num.chars().try_fold(0i64,|v,c|Some(10*v+decimal(c)? as i64))?%100,len))
}
pub fn order<'a>(s:&'a str,st:&J)->(u8,usize,&'a str) {
    if let Some(i)=st["semesters"].arr().iter().position(|x|x["name"].s()==s){return (0,i,"")}
    if let Some((kind,y,_))=term(s){return (1,y as usize*2+usize::from(matches!(kind.as_str(),"hs"|"ws")),"")}
    (2,0,s)
}
pub fn next(st:&J)->J{
    let Some((k,y,2))=term(st["current_semester"].s()) else{return J::Null};
    let (k,y,day)=match k.as_str(){"hs"=>("FS",y+1,"02-15"),"fs"=>("HS",y,"09-14"),_=>return J::Null};
    let name=format!("{k}{:02}",y%100);
    let get=|s:&str|st["semesters"].arr().iter().find(|x|x["name"].s()==s).map(|x|x["start"].s());
    let start=if let Some(date)=get(&name){date.to_owned()}else if let Some(date)=get(&format!("{k}{:02}",(y+99)%100)){civil(days(date)+364)}else{
        let d=days(&format!("20{:02}-{day}",y%100));civil(d+(-d-3).rem_euclid(7))
    };
    obj!("name"=>name,"start"=>start)
}
pub fn subject<'a>(p:&str,st:&'a J)->&'a J {
    let path=key(p);
    st["subjects"].arr().iter().flat_map(|s|s["folders"].arr().iter().map(move|x|(fold(x.s()),s)))
        .filter(|(p,_)|path.strip_prefix(p).is_some_and(|x|x.is_empty()||x.starts_with('/')))
        .min_by_key(|(p,_)|std::cmp::Reverse(p.chars().count())).map_or(&J::Null,|x|x.1)
}
pub fn info(p:&str,m:&J,ns:i64,st:&J)->J{
    let modified=local((ns as f64/1e9).floor() as i64);
    let created=crate::settings::date(m["created"].s()).unwrap_or_default();
    let date=if created.is_empty(){&modified}else{&created};
    let sub=subject(p,st);
    let sem=[m["semester"].s(),sub["semester"].s()].into_iter().find(|x|!x.is_empty())
        .or_else(||st["semesters"].arr().iter().rev().find(|x|x["start"].s()<=date.as_str()).map(|x|x["name"].s()))
        .map(str::to_string).unwrap_or_else(||{
            let y=date[..4].parse::<i32>().unwrap_or_default();
            let month=date[5..7].parse::<u32>().unwrap_or_default();
            if (2..=7).contains(&month){format!("FS{:02}",y%100)}else{format!("HS{:02}",(y-i32::from(month==1)).rem_euclid(100))}
        });
    obj!("subject"=>sub["name"].s(),"group"=>if sub.null(){&st["default_group"]}else{&sub["group"]},
        "sem"=>sem.as_str(),"cur"=>!st["current_semester"].truth()||sem==st["current_semester"].s(),
        "color"=>if sub.null(){"#94a3b8"}else{sub["color"].s()},"modified"=>modified,"created"=>created,"tags"=>&m["tags"])
}

