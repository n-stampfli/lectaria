//! Heuristics shared by stored text, OCR fallback and line filtering.
use crate::{J,text::*};
const EDGE:&str=".,;:!?\"'»«“”„‚‘’()–—-•·…*";
const PAIRS:&str=" en er ch de ei ie in te nd ge es un re an he be st ne ic ng se di au it le da is ve or el al ar ns nt on ti at ht li ra ss ll ur sc ac et ed to ta me ri ro as ig rt la ma ";
fn letter(c:char)->bool{word(c)&&decimal(c).is_none()&&c!='_'}
fn letters(s:&str)->impl Iterator<Item=&str>{
    s.split(|c|!letter(c)).filter(|w|w.chars().nth(1).is_some())
}
fn pairs(s:&str)->(usize,usize){
    let mut n=0;let mut hit=0;
    for w in letters(&fold(s)){
        let mut prev=None;
        for c in w.chars(){
            if let Some(a)=prev{
                n+=1;
                let pair=[b' ',a,c as u8,b' '];
                if c.is_ascii()&&PAIRS.as_bytes().windows(4).any(|p|p==pair){hit+=1}
            }
            prev=Some(if c.is_ascii(){c as u8}else{0})
        }
    }
    (hit,n)
}
fn abbrev(s:&str)->bool{
    let n=s.chars().filter(|c|c.is_uppercase()).count();n>=2&&2*n>=s.chars().count()
}
fn upper(c:char)->bool{c.is_ascii_uppercase()||"ÄÖÜ".contains(c)}
fn mixed(v:&[char])->bool{
    let digit=|c:&&char|decimal(**c).is_some();
    let n=v.iter().take_while(digit).count();
    if n>0{
        let tail=&v[n..];
        return tail.len()<=4&&tail.iter().all(|&c|letter(c))||
            tail.len()>1&&tail[0]=='x'&&tail[1..].iter().all(|&c|decimal(c).is_some())
    }
    let n=v.iter().take_while(|&&c|letter(c)).count();
    let k=v[n..].iter().take_while(digit).count();
    if n==0||k==0{return false}
    let tail=&v[n+k..];
    n<=4&&v[..n].iter().all(|&c|upper(c))&&(tail.is_empty()||tail.len()==1&&tail[0].is_ascii_lowercase())||
        tail.is_empty()&&(n==1&&v[0].is_ascii_lowercase()&&v[0]!='l'&&k==1||n>=3&&k<=3)
}
fn junk(s:&str)->bool{
    let chars=s.chars().collect::<Vec<_>>();
    if chars.len()>=2{
        let n=chars.len();
        if letter(chars[n-2])&&"[{".contains(chars[n-1])||"]}".contains(chars[0])&&letter(chars[1])||
            chars.windows(3).any(|v|letter(v[0])&&"[]{}".contains(v[1])&&letter(v[2])){return true}
    }
    s.split(|c|"-/_.:,’'()[]=+&".contains(c)).any(|t|t.chars().any(digit)&&t.chars().any(char::is_alphabetic)&&!mixed(&t.chars().collect::<Vec<_>>()))
}
fn broken(t:&str)->bool{
    let v=t.chars().collect::<Vec<_>>();
    v.windows(2).any(|p|matches!(p[0],'a'..='z'|'à'..='ö'|'ø'..='ÿ')&&matches!(p[1],'A'..='Z'|'À'..='Ö'|'Ø'..='Þ'))||
        v.windows(3).enumerate().any(|(i,p)|letter(p[0])&&p[1]=='('&&letter(p[2])&&v[i+2..].iter().find(|&&c|c=='('||c==')')!=Some(&')'))
}
fn stub(t:&str)->bool{
    let a=t.chars().collect::<Vec<_>>();
    let tail=|c|matches!(c,'y'|'à'..='ö'|'ø'..='ÿ');
    match a.as_slice(){
        ['l',c]=>tail(*c),
        [a,b,c]=>letter(*a)&&*b=='l'&&tail(*c)||*a=='l'&&*b=='y'&&letter(*c),
        _=>false
    }
}
fn words(s:&str)->impl Iterator<Item=&str>{s.split(space).filter(|s|!s.is_empty())}
pub fn bad(s:&str)->bool{
    let (h,n)=pairs(&letters(s).filter(|w|!abbrev(w)).collect::<Vec<_>>().join(" "));
    if n>=12&&h==0{return true}
    let (h,n)=pairs(&letters(s).collect::<Vec<_>>().join(" "));
    if n>=5&&(h as f64)<0.15*n as f64{
        let b=words(s).filter(|t|broken(t)&&!abbrev(&letters(t).collect::<String>())).count();
        let l=words(s).filter(|t|t.len()==1&&"bcdfghjklmnpqtvwxz".contains(t)).count()+usize::from(s.matches('(').count()!=s.matches(')').count());
        if b>0&&b+l>=2{return true}
    }
    let tokens=words(s).map(|raw|(raw,raw.trim_matches(|c|EDGE.contains(c)))).filter(|(_,t)|!t.is_empty()).collect::<Vec<_>>();
    let pieces=tokens.iter().filter(|x|x.1.chars().any(char::is_alphabetic)).collect::<Vec<_>>();
    let any=pieces.iter().any(|x|junk(x.1));
    let mut weird=0;let mut strong=false;
    for &&(raw,t) in &pieces{
        let first=t.strip_prefix('l').is_some_and(|p|p.starts_with('[')||p.starts_with(upper));
        strong|=first;
        weird+=usize::from(first||junk(t)||stub(t)||matches!(raw,"l"|"y"|"p")||t.strip_prefix('/').is_some_and(|s|s.starts_with(char::is_uppercase))||any&&t.contains('l')&&t.chars().any(digit))
    }
    let j=tokens.iter().filter(|x|junk(x.1)).count();
    weird>=2&&(strong||weird as f64>=0.6*pieces.len() as f64)||j>=3&&j as f64>=0.3*tokens.len() as f64
}
pub fn page(lines:&[J])->bool{
    let texts=lines.iter().map(|l|l["t"].s()).collect::<Vec<_>>();
    let refs=texts.iter().flat_map(|s|words(s)).map(|s|s.trim_end_matches([',',';','.'])).collect::<Vec<_>>();
    if refs.len()<=12&&refs.iter().all(|&t|!t.is_empty()&&t.chars().all(digit)||matches!(t,"f"|"ff")||t.chars().all(char::is_alphabetic)&&t.chars().count()<=6&&abbrev(t)){return false}
    let mut chars=String::new();
    for w in texts.iter().flat_map(|s|s.split(' ')){
        let mut prev=None;
        let t=w.chars().filter(|&c|{let keep=word(c)||prev!=Some(c);prev=Some(c);keep}).collect::<String>();
        if t.chars().nth(1).is_some(){chars.push_str(&t)}
    }
    let n=chars.chars().count();
    if n>=8{
        let odd=chars.chars().filter(|&c|c=='�'||c.is_control()||info(c as u32)>>24==0&&!space(c)&&!matches!(c as u32,0xad|0x600..=0x605|0x61c|0x6dd|0x70f|0x890..=0x891|0x8e2|0x180e|0x200b..=0x200f|0x202a..=0x202e|0x2060..=0x2064|0x2066..=0x206f|0xfeff|0xfff9..=0xfffb|0x110bd|0x110cd|0x13430..=0x1343f|0x1bca0..=0x1bca3|0x1d173..=0x1d17a|0xe0001|0xe0020..=0xe007f)).count();
        if odd as f64>=0.15*n as f64||chars.matches("(cid:").count()>=3{return true}
        let other=chars.chars().filter(|&c|!digit(c)).count();
        if other>=15&&(chars.chars().filter(|c|c.is_alphabetic()).count() as f64)<0.55*other as f64{return true}
    }
    let (hit,n)=pairs(&texts.join(" "));
    if n>=5&&(hit as f64)<(if n>=20{0.25}else{0.2})*n as f64{return true}
    let mut total=0;let mut bad=0;
    for t in texts{let (h,n)=pairs(t);if n>=6{total+=n;if (h as f64)<0.15*n as f64{bad+=n}}}
    total>=20&&bad as f64>=0.4*total as f64
}
pub fn garbled(lines:&[J])->bool{page(lines)||lines.iter().any(|l|bad(l["t"].s()))}
pub fn chars(lines:&[J])->usize{lines.iter().map(|l|l["t"].s().chars().filter(|&c|c!=' ').count()).sum()}
pub fn reread(e:&J)->bool{
    let l=e["lines"].arr();
    if e["src"].s()=="ocr"{return false}
    e["src"].s()=="none"||matches!(e["src"].s(),""|"text")&&(chars(l)<8||e["gc"].i()!=3&&garbled(l))
}
pub fn filtered(mut e:J)->J{
    e.array_mut("lines").retain(|l|!bad(l["t"].s()));e.set("src","ocr");e.set("gc",3);e
}
pub fn select(mut e:J,ocr:bool,read:impl FnOnce()->std::io::Result<J>)->std::io::Result<J>{
    let lines=e["lines"].arr();let enough=chars(lines)>=8;
    if enough&&ocr&&garbled(lines){
        let o=filtered(read()?);
        let good=if page(lines){0}else{lines.iter().filter(|l|!bad(l["t"].s())).map(|l|l["t"].s().chars().filter(|&c|c!=' ').count()).sum::<usize>()};
        let words=o["lines"].arr();
        if !words.is_empty()&&!page(words)&&2*chars(words)>=good{return Ok(o)}
        e.set("src","text");e.set("gc",3);
    }else if !enough&&ocr{
        e=read()?;e.set("src","ocr")
    }else{e.set("src",if enough{"text"}else{"none"})}
    Ok(e)
}
