//! Linear scans of the delimiters used by Canvas, ink and rename.
use crate::{text::*,J};
pub type Match<'a>=(usize,usize,Vec<Option<&'a str>>);
pub fn ci(s:&str)->String{
    s.chars().map(|c|match c{'İ'|'ı'=>'i','ſ'=>'s','K'=>'k',_=>c.to_ascii_lowercase()}).collect()
}
pub fn number(s:&str)->Option<i64>{
    if s.is_empty(){return None}
    s.chars().try_fold(0i64,|a,c|a.checked_mul(10)?.checked_add(decimal(c)?.into()))
}
pub fn suffix(s:&str)->&str{
    let t=s.trim_end_matches(['-','_',' ']);
    for w in ["p","page","slide","folie","seite"] {
        if let Some((pos,_))=t.char_indices().rev().nth(w.len()-1) && ci(&t[pos..])==w{
            return t[..pos].trim_end_matches(['-','_',' '])
        }
    }
    t
}
pub fn image(s:&str,hashed:bool)->Option<(&str,&str)> {
    let s=s.strip_suffix('\n').unwrap_or(s);
    let (stem,ext)=s.rsplit_once('.')?;
    if stem.contains('\n')||!matches!(ci(ext).as_str(),"png"|"webp"|"jpeg"|"jpg"|"gif")&&(hashed||ci(ext)!="avif"){return None}
    if hashed {
        let (left,h)=stem.rsplit_once(' ')?;
        if h.len()!=16||!h.bytes().all(|c|c.is_ascii_hexdigit()){return None}
        let (name,w)=left.rsplit_once(' ')?;
        if name.is_empty()||ci(w)!="image"{return None}
        Some((name,h))
    } else {
        let name=stem.trim_end_matches(|c|decimal(c).is_some());
        let digits=&stem[name.len()..];
        (1..=4).contains(&digits.chars().count()).then_some((name,digits))
    }
}
fn link(s:&str,embed:bool)->Option<(usize,&str,&str)>{
    let mut tail=if embed{s.strip_prefix("![")?}else{s.strip_prefix('!').unwrap_or(s).strip_prefix('[')?};
    loop {
        let j=tail.find(|c|c==']'||c=='\n'||embed&&c=='[')?;
        if !tail[j..].starts_with('['){tail=tail[j..].strip_prefix("](")?;break}
        let k=j+tail[j..].find([']','\n'])?;
        tail=tail[k..].strip_prefix(']')?;
    }
    let open=&s[..s.len()-tail.len()];
    if embed{tail=tail.trim_start_matches(space)}
    let angle=tail.strip_prefix('<').and_then(|x|x.find(['>','\n']).filter(|&i|i>0&&x[i..].starts_with('>')).map(|i|i+2));
    let bare=tail.find(|c|c==')'||space(c)).unwrap_or(tail.len());
    for end in [angle,Some(bare)].into_iter().flatten(){
        if end==0{continue}
        let mut rest=&tail[end..];
        if embed {
            let first=rest.trim_start_matches(space);
            if first!=rest && let Some(c@('"'|'\''))=first.chars().next(){
                let i=first[1..].find([c,'\n'])?+1;
                if first[i..].starts_with('\n'){continue}
                rest=&first[i+1..]
            }
            rest=rest.trim_start_matches(space)
        }
        if rest.starts_with(')'){return Some((s.len()-rest.len()+1,open,&tail[..end]))}
    }
    None
}
pub fn source(s:&str)->bool{
    let s=s.trim_matches(space);
    if !s.get(..7).is_some_and(|x|x.eq_ignore_ascii_case("quelle:")){return false}
    let Some(t)=s[7..].trim_start_matches(space).strip_prefix("[[").and_then(|x|x.strip_suffix("]]")) else{return false};
    let t=ci(t);
    !t.contains(']') && (t.ends_with(".pdf")&&t.len()>4||t.rfind(".pdf|").is_some_and(|i|i>0))
}
pub fn spans<'a>(name:&str,s:&'a str)->Vec<Match<'a>> {
    let mut out=vec![];
    let mut i=0;
    if name=="CODE_SPAN" {
        let mut runs=vec![];
        while let Some(n)=s[i..].find('`'){
            let a=i+n;i=s.len()-s[a..].trim_start_matches('`').len();runs.push((a,i-a))
        }
        let mut after=0;
        for (j,&(pos,n)) in runs.iter().enumerate(){
            if pos<after{continue}
            if let Some(&(a,m))=runs[j+1..].iter().filter(|(_,k)|*k<=n).max_by_key(|(a,k)|(*k,std::cmp::Reverse(*a))){
                out.push((pos,a+m,vec![Some(&s[pos..pos+m])]));after=a+m;
            }
        }
        return out
    }
    while i<s.len(){
        let a=&s[i..];
        if name=="META"||name=="VIEWBOX"{
            let (op,close)=if name=="META"{("<metadata id=\"notes-app-ink\">","</metadata>")}else{("viewBox=\"","\"")};
            let Some(j)=a.find(op) else{break};let start=i+j; i=start+op.len();
            let Some(n)=s[i..].find(close) else{break};
            let part=&s[i..i+n];
            if name=="VIEWBOX" && (part.is_empty()||!part.bytes().all(|c|c.is_ascii_digit()||b"-. ".contains(&c))){continue}
            i+=n+close.len();out.push((start,i,vec![Some(part)]));continue
        }
        let Some(j)=a.find(['!','[']) else{break};
        i+=j;let a=&s[i..];
        if matches!(name,"EMBED"|"ANY_EMBED"|"WIKI"){
            let bang=usize::from(a.starts_with('!'));
            if (bang>0||name=="WIKI")&&let Some(t)=a[bang..].strip_prefix("[[")
                && let Some(k)=t.find(['[',']','\n']) && k>0 && t[k..].starts_with("]]"){
                let end=i+bang+k+4;
                let mut g=vec![Some(&t[..k])];
                if name=="WIKI"{g.insert(0,Some(&a[..bang]))}else if name=="ANY_EMBED"{g.push(None)}
                out.push((i,end,g));i=end;continue
            }
        }
        if matches!(name,"ANY_EMBED"|"MDLINK") && let Some((n,p,t))=link(a,name=="ANY_EMBED"){
            let g=if name=="ANY_EMBED"{vec![None,Some(t)]}else{vec![Some(p),Some(t),Some(")")]};
            out.push((i,i+n,g));i+=n;continue
        }
        i+=1;
    }
    out
}
pub fn explain(name:&str,s:&str)->J{
    match name{
        "HASHED"|"NUMBERED"=>image(s,name=="HASHED").map(|(a,b)|vec![a,b]).into(),
        "DECK_SUFFIX"=>if let Some(t)=s.strip_suffix('\n'){format!("{}\n",suffix(t)).into()}else{suffix(s).into()},
        "SOURCE_LINE"=>source(s).into(),
        _=>spans(name,s).into_iter().map(|(a,b,g)|vec![J::from(&s[a..b]),g.into()]).collect::<Vec<_>>().into()
    }
}

