//! Text changes preserve the byte conventions of the original note.
use crate::{J, obj, disk, sha, text::{lower,space}, vault::Vault};
use std::{collections::HashMap, io::ErrorKind, path::Path};

const MAX:usize=5<<20;
const COMPLEX:&str="mixed line endings: diff too complex, file unchanged";
type Range=(usize,usize,usize,usize);
type Block=(usize,usize,usize);

/// SequenceMatcher with autojunk disabled. The suffix lengths for the
/// preceding row are consumed in descending column order. Visit rows in
/// ascending order and prefer the leftmost column on equal length.
pub fn matches(a:&[&str],b:&[&str])->Result<Vec<Block>,&'static str>{
    matching(a,b,false)
}
pub(crate) fn matching(a:&[&str],b:&[&str],auto:bool)->Result<Vec<Block>,&'static str>{
    let mut index:HashMap<&str,Vec<usize>>=HashMap::new();
    for (j,line) in b.iter().enumerate(){index.entry(line).or_default().push(j)}
    if auto&&b.len()>=200{index.retain(|_,v|v.len()<=b.len()/100+1)}
    let mut suffix=vec![(0u32,0u32);b.len()+1];
    let mut epoch=0u32;
    let mut pending:Vec<Range>=vec![(0,a.len(),0,b.len())];
    let mut room=16_000_000usize;
    let mut blocks=vec![];
    while let Some((lo,hi,left,right))=pending.pop(){
        let mut best=(lo,left,0);
        epoch+=1;
        for (i,line) in a.iter().enumerate().take(hi).skip(lo){
            room=room.checked_sub(1).ok_or(COMPLEX)?;
            epoch+=1;
            let Some(cols)=index.get(line)else{continue};
            let start=cols.partition_point(|&j|j<left);
            let end=cols.partition_point(|&j|j<right);
            room=room.checked_sub(end-start).ok_or(COMPLEX)?;
            for &j in cols[start..end].iter().rev(){
                let (row,prev)=suffix[j];
                let k=if row==epoch-1{prev+1}else{1};
                suffix[j+1]=(epoch,k);
                let n=k as usize;
                let p=(i+1-n,j+1-n,n);
                if n>best.2 || (n==best.2&&p<best){best=p}
            }
        }
        let (mut i,mut j,mut n)=best;
        if auto{
            while i>lo&&j>left&&a[i-1]==b[j-1]{i-=1;j-=1;n+=1}
            while i+n<hi&&j+n<right&&a[i+n]==b[j+n]{n+=1}
            best=(i,j,n);
        }
        if n==0{continue}
        blocks.push(best);
        if i>lo&&j>left{pending.push((lo,i,left,j))}
        if i+n<hi&&j+n<right{pending.push((i+n,hi,j+n,right))}
    }
    blocks.sort_unstable();
    blocks.push((a.len(),b.len(),0));
    Ok(blocks)
}
pub fn encode(old:&[u8],text:&str)->Result<Vec<u8>,&'static str>{
    let raw=std::str::from_utf8(old).map_err(|_|"not UTF-8 text; edit it in Obsidian")?;
    let mut out=String::with_capacity(text.len());
    let raw=if let Some(s)=raw.strip_prefix('\u{feff}'){out.push('\u{feff}');s}else{raw};
    let crlf=raw.matches("\r\n").count();
    let count=raw.bytes().filter(|&x|x==b'\n').count();
    let majority=crlf>0 && crlf>=count-crlf;
    let text=text.replace("\r\n","\n");
    if crlf==0||crlf==count{
        if majority{out.push_str(&text.replace('\n',"\r\n"))}else{out.push_str(&text)}
        return Ok(out.into_bytes())
    }
    let n=text.matches('\n').count();
    if count.max(n)>400_000{return Err(COMPLEX)}
    let mut ends=Vec::with_capacity(count);
    let mut old=Vec::with_capacity(count+1);
    for (i,s) in raw.split('\n').enumerate(){
        let cr=i<count&&s.ends_with('\r');
        ends.push(cr);
        old.push(if cr{&s[..s.len()-1]}else{s});
    }
    let mut new=Vec::with_capacity(n+1);
    new.extend(text.split('\n'));
    let mut output=vec![majority;n+1];
    ends[count]=majority;
    let pre=old.iter().zip(&new).take_while(|(a,b)|a==b).count();
    let suf=old[pre..].iter().rev().zip(new[pre..].iter().rev()).take_while(|(a,b)|a==b).count();
    let (x,y)=(old.len()-suf,new.len()-suf);
    output[..pre].copy_from_slice(&ends[..pre]);
    output[y..].copy_from_slice(&ends[x..]);
    let (mut i,mut j)=(0,0);
    for (a,b,k) in matches(&old[pre..x],&new[pre..y])?{
        let replaced=(a-i).min(b-j);
        output[pre+j..pre+j+replaced].copy_from_slice(&ends[pre+i..pre+i+replaced]);
        output[pre+b..pre+b+k].copy_from_slice(&ends[pre+a..pre+a+k]);
        (i,j)=(a+k,b+k);
    }
    for (i,s) in new.into_iter().enumerate(){
        out.push_str(s);
        if i<n {out.push_str(if output[i]{"\r\n"}else{"\n"})}
    }
    Ok(out.into_bytes())
}

pub type Response=(u16,J);
pub type Outcome=Result<J,Response>;
pub fn err(code:u16,s:&str)->Response{(code,obj!("error"=>s))}
pub fn conflict(msg:&str,current:J)->Response{(409,obj!("error"=>msg,"current"=>current))}
pub fn failure(e:std::io::Error)->Response{
    match e.kind(){
        ErrorKind::TimedOut=>err(503,"vault busy, retry later"),
        ErrorKind::NotFound|ErrorKind::NotADirectory=>err(404,"not found"),
        ErrorKind::PermissionDenied=>err(403,"read-only space or permission denied"),
        ErrorKind::FileTooLarge=>err(413,"file too large"),
        ErrorKind::AlreadyExists=>conflict("file changed meanwhile",J::Null),
        _ if e.raw_os_error()==Some(36)=>err(400,"file name too long"),
        _ if e.raw_os_error()==Some(40)=>err(400,"symlink not writable"),
        _=>err(500,&format!("could not write the note: {e}")),
    }
}
pub fn name(v:&Vault,p:&str,ext:&str)->Result<(),Response>{
    if p.split('/').any(|part|part.len()>255){return Err(err(400,"file name too long"))}
    v.normalize(p).map_err(|_|err(404,"not found"))?;
    if !lower(p).ends_with(ext){
        return Err(err(400,if ext==".md"{"a note name must end in .md"}else{"a canvas name must end in .canvas"}))
    }
    let file=p.rsplit('/').next().unwrap();
    let stem=&file[..file.len()-ext.len()];
    if stem.is_empty()||stem.trim_matches(space)!=stem||stem.contains(|c:char|c<' '||r#"*"\/<>:|?#^[]"#.contains(c)){
        return Err(err(400,r#"a note name must not contain * " \ / < > : | ? # ^ [ ] or start/end with a space"#))
    }
    Ok(())
}
pub fn source(p:&str,raw:&[u8])->J{
    let text=crate::rename::decode(raw);
    let ok=text.is_some();
    let mut out=obj!("path"=>p,"hash"=>sha(raw),"editable"=>ok,"crlf"=>raw.windows(2).any(|s|s==b"\r\n"),"bom"=>raw.starts_with(&[239,187,191]),"text"=>text.unwrap_or_default());
    if !ok{out.set("reason","not UTF-8 text; edit it in Obsidian")}
    out
}
pub fn notes(v:&Vault,cfg:&J,api:&str,body:&J,ai:Option<&J>)->Outcome{
    let J::Str(path)=&body["path"]else{return Err(err(400,"path missing"))};
    let p=path.as_str();
    let text=match body.get("text"){
        Some(J::Str(t))=>t.as_str(),
        None if api=="notes/create"=>"",
        _ if api=="notes/delete"=>"",
        _=>return Err(err(400,"text must be a string")),
    };
    let spaces=protected(cfg);
    let days=cfg["trash_days"].i().clamp(0,u32::MAX as i64) as u32;
    if api=="notes/create"{
        name(v,p,".md")?;
        if text.len()>MAX{return Err(err(400,"note too large"))}
        let hold=disk::lock(v,&spaces).map_err(failure)?;
        let result=if let Some(who)=ai{
            let line=crate::audit::record(who,p,None,text.as_bytes(),None)?;
            hold.audited(p,text.as_bytes(),None,&line)
        }else{hold.create(p,text.as_bytes())};
        result.map_err(|e|if e.kind()==ErrorKind::AlreadyExists{
            conflict("a note with this name already exists",J::Null)
        }else{failure(e)})?;
        return Ok(obj!("path"=>p,"hash"=>sha(text.as_bytes())))
    }
    v.normalize(p).map_err(|_|err(404,"not found"))?;
    let mut hold=disk::lock(v,&spaces).map_err(failure)?;
    if api=="notes/delete"&&v.root.join(p).is_symlink(){
        return Err(err(400,"this note is a symlink; delete it in the file system"))
    }
    if !lower(p).ends_with(".md"){return Err(err(400,"only .md notes can be written"))}
    v.resolve(p).map_err(|_|err(404,"not found"))?;
    let old=hold.read(p,16<<20).map_err(failure)?;
    let read_hash;
    let append=api=="notes/append";
    let base=if append&&body.get("base").is_none(){
        read_hash=sha(&old);read_hash.as_str()
    }else{body["base"].s()};
    if sha(&old)!=base{return Err(conflict("the note changed on disk since you opened it",source(p,&old)))}
    if api=="notes/delete"{
        let trash=hold.trash(p,&old,true,true,days).map_err(failure)?;
        return Ok(obj!("path"=>p,"trash"=>trash.unwrap()))
    }
    let mut joined;
    let text=if append{
        if text.is_empty(){return Err(err(400,"text must be a non-empty string"))}
        joined=crate::rename::decode(&old).ok_or_else(||err(400,"not UTF-8 text; edit it in Obsidian"))?;
        let newline=joined.ends_with('\n');
        if !joined.is_empty()&&!newline{joined.push('\n')}
        joined+=&text.replace("\r\n","\n");
        if newline&&!joined.ends_with('\n'){joined.push('\n')}
        &joined
    }else{text};
    let new=encode(&old,text).map_err(|s|err(400,s))?;
    if new.len()>MAX{return Err(err(400,"note too large"))}
    if new==old{return Ok(obj!("path"=>p,"hash"=>base,"changed"=>false))}
    let backup=hold.trash(p,&old,false,ai.is_some()||body["overwrite"].yes(),days).map_err(failure)?;
    let result=if let Some(who)=ai{
        let line=crate::audit::record(who,p,Some(&old),&new,backup.as_deref())?;
        hold.audited(p,&new,Some(base),&line)
    }else{hold.replace(p,&new,base)};
    result.map_err(|e|{
        if e.kind()==ErrorKind::AlreadyExists{
            conflict("the file changed on disk while it was being saved",hold.read(p,16<<20).map_or(J::Null,|d|source(p,&d)))
        }else{failure(e)}
    })?;
    Ok(obj!("path"=>p,"hash"=>sha(&new),"changed"=>true,"backup"=>backup.map_or(J::Null,J::Str)))
}
pub fn protected(cfg:&J)->Vec<std::path::PathBuf>{
    cfg["spaces"].arr().iter().map(|s|crate::vault::realpath(Path::new(s["path"].s()))).collect()
}
