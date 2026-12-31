//! A shared plan drives preview and confirmation. Resolution uses the pre-move snapshot.
use crate::{J,index::Index,vault::{Resolver,kind},text::*,pattern::{ci,number,spans},render,canvas as cv,url::urlsplit,sha};
use std::collections::{HashMap,HashSet};
type Moves=HashMap<String,String>;
pub fn lecture_name(pdf:&str,notes:&[String])->String{
    let stem=nfc(basename(pdf));
    let stem=if lower(&stem).ends_with(".pdf"){&stem[..stem.len()-4]}else{&stem};
    let mut normalized=String::new();
    let mut chars=stem.chars().peekable();
    while let Some(c)=chars.next(){
        if c=='-'&&normalized.chars().next_back().and_then(decimal).is_some()&&chars.peek().is_none_or(|&x|space(x)){continue}
        normalized.push(c)
    }
    let parts=normalized.split(|c|space(c)||c=='_').filter(|s|!s.is_empty()&&*s!="-").collect::<Vec<_>>();
    let digits=|s:&str|if s.chars().count()<=3{number(s)}else{None};
    let prefixes=["vl","vorlesung","lecture"];
    let hit=parts.iter().enumerate().find_map(|(i,t)|{
        let t=ci(t);digits(&t).or_else(||prefixes.iter().find_map(|p|digits(t.strip_prefix(p)?))).map(|n|(i+1,n))
    });
    let (start,n)=hit.unwrap_or_else(||{
        let max=notes.iter().filter_map(|s|{
            let t=ci(basename(s));let t=t.strip_prefix("vl")?.trim_start_matches(space);
            let tail=t.trim_start_matches(|c|decimal(c).is_some());
            if tail.starts_with(word){return None}
            digits(&t[..t.len()-tail.len()])
        }).max().unwrap_or(0);(0,max+1)
    });
    let text=parts[start..].iter().filter(|t|{
        let t=ci(t);
        if prefixes.contains(&t.as_str())||matches!(t.as_str(),"präsentation"|"prÄsentation"|"praesentation"|"presentation"|"folien"|"folie"|"slides"|"handout"|"final"){return false}
        if let Some(v)=t.strip_prefix('v')&&v.chars().count()==1&&number(v).is_some(){return false}
        !(["hs","fs","ss","ws"].iter().any(|p|t.strip_prefix(p).is_some_and(|s|(2..=4).contains(&s.chars().count())&&number(s).is_some())))
    }).copied().collect::<Vec<_>>().join(" ");
    let text=text.split(|c|space(c)||"*\"\\/<>:|?#^[]".contains(c)).filter(|s|!s.is_empty()).collect::<Vec<_>>().join(" ");
    format!("VL {n:02} {}",text.trim_matches([' ','-','.'])).trim().into()
}
fn relpath(target:&str,base:&str)->String{
    let parts=|p:&str|p.split('/').filter(|s|!s.is_empty()&&*s!=".").map(String::from).collect::<Vec<_>>();
    let t=parts(target);let b=parts(base);
    let n=t.iter().zip(&b).take_while(|(a,b)|a==b).count();
    let r=std::iter::repeat_n("..",b.len()-n).chain(t[n..].iter().map(String::as_str)).collect::<Vec<_>>().join("/");
    if r.is_empty(){".".into()}else{r}
}
fn strip_note(p:&str)->&str{if lower(p).ends_with(".md"){&p[..p.len()-3]}else{p}}
fn moved(p:&str,old:&str,new:&str)->Option<String>{
    let x=key(p);let k=key(old);
    if x==k{Some(new.into())}else if x.starts_with(&(k+"/")){Some(new.to_owned()+&p.chars().skip(old.chars().count()).collect::<String>())}else{None}
}
pub fn settings_after_folder_move(st:&J,old:&str,new:&str)->(J,Vec<J>){
    let mut data=st.clone();let mut changes=vec![];
    let mut update=|v:&mut J,what:&str|{
        if let Some(next)=moved(v.s(),old,new){
            changes.push(obj!("what"=>what,"from"=>v.s(),"to"=>next.as_str()));*v=next.into()
        }
    };
    for s in data.array_mut("subjects"){
        let what=format!("subject {}",s["name"].s());for f in s.array_mut("folders"){update(f,&what)}
    }
    for v in data.array_mut("ignore"){update(v,"hidden folder")}
    if let Some(v)=data.field_mut("attachment_folder")&&!v.s().starts_with('/')&&!v.s().starts_with("./"){update(v,"attachment folder")}
    (data,changes)
}
struct Plan{
    single:bool, map:Moves, resolver:std::sync::Arc<Resolver>, after:Resolver, names:Moves, folder:bool
}
impl Plan{
    fn link(&self,p:&str,t:&str,src:&str)->String{
        if !self.folder{return self.names[&key(p)].clone()}
        let new=&self.map[&key(p)];
        let base=self.map.get(&key(src)).map_or(src,String::as_str);
        if self.after.resolve(t,base)==Some(new.as_str()){return t.into()}
        if !lower(t).ends_with(".md"){strip_note(new).into()}else{new.clone()}
    }
    fn wiki(&self,g:&[Option<&str>],src:&str,origin:&str)->Option<String>{
        let inner=g[1]?;let esc=inner.contains("\\|");let fixed=inner.replace("\\|","|");
        let (target,alias)=fixed.split_once('|').map_or((fixed.as_str(),None),|(x,y)|(x,Some(y)));
        let pos=target.find('#').unwrap_or(target.len());
        let tgt=target[..pos].trim_matches(space);
        if tgt.is_empty(){return None}
        let hit=self.resolver.resolve(tgt,src)?;
        self.map.get(&key(hit))?;
        let next=self.link(hit,tgt,origin);
        if next==tgt{return None}
        let alias=alias.map_or_else(String::new,|a|format!("{}{a}",if esc{"\\|"}else{"|"}));
        Some(format!("{}[[{next}{}{alias}]]",g[0]?,&target[pos..]))
    }
    fn md(&self,g:&[Option<&str>],src:&str,to:Option<&str>)->Option<String>{
        let href=g[1]?;let bracket=href.starts_with('<');
        let raw=if bracket{href.get(1..href.char_indices().next_back()?.0)?}else{href};
        let parts=urlsplit(raw).ok()?;
        if !parts.scheme.is_empty()||!parts.netloc.is_empty()||parts.path.is_empty(){return None}
        let joined=normpath(&join(dirname(src),&unquote(&parts.path)));
        if joined.starts_with(".."){return None}
        let base=dirname(to.unwrap_or(src));
        let target=if let Some(t)=self.map.get(&key(&joined)){t}else if base!=dirname(src){&joined}else{return None};
        let rel=relpath(target,base);
        let frag=if parts.fragment.is_empty(){String::new()}else{format!("#{}",parts.fragment)};
        let next=if bracket{format!("<{rel}{frag}>")}else{quote(&rel,"/")+&frag};
        if next==href||!bracket&&unquote(&next)==unquote(href){return None}
        Some(format!("{}{next})",g[0]?))
    }
    fn rewrite(&self,text:&str,src:&str,origin:&str,to:Option<&str>)->Result<(String,usize),String>{
        let (_,body)=render::frontmatter(text);
        let offset=text[..text.len()-body.len()].matches('\n').count();
        let mut code=HashSet::new();
        crate::md::batches(body,|ts|{
            for t in ts{if matches!(t.kind,"code_block"|"fence")&&let Some([a,b])=t.map{code.extend(a+offset..b+offset)}}
            Ok(())
        })?;
        let mut out=String::new();let mut count=0;
        for (i,line) in text.split('\n').enumerate(){
            if i>0{out.push('\n')}
            if code.contains(&i){out.push_str(line);continue}
            let mut start=0;
            for (a,b,_) in spans("CODE_SPAN",line).into_iter().chain([(line.len(),line.len(),vec![])]) {
                let mut seg=line[start..a].to_owned();
                for kind in ["WIKI","MDLINK"]{
                    if kind=="MDLINK"&&i<offset{continue}
                    let mut last=0;let mut s=String::new();
                    for (x,y,g) in spans(kind,&seg){
                        let result=if kind=="WIKI"{self.wiki(&g,src,origin)}else{self.md(&g,src,to)};
                        if let Some(next)=result{s.push_str(&seg[last..x]);s.push_str(&next);last=y;count+=1}
                    }
                    if last!=0{s.push_str(&seg[last..]);seg=s}
                }
                out.push_str(&seg);out.push_str(&line[a..b]);start=b;
                if out.len()>32<<20{return Err("rewrite too large".into())}
            }
        }
        Ok((out,count))
    }
    fn canvas(&self,raw:&[u8],p:&str)->Result<(J,usize,Vec<String>),String>{
        let mut c=cv::parse(raw)?;
        let src=if self.single{p}else{self.map.get(&key(p)).map_or(p,String::as_str)};
        let mut count=0;let mut examples=vec![];
        for n in c.array_mut("nodes"){
            if n["type"].s()=="file"&&let Some(new)=self.map.get(&key(n["file"].s()))&&new!=n["file"].s(){
                examples.push(format!("{} → {new}",n["file"].s()));n.set("file",new.as_str());count+=1;
            }
            if n["type"].s()=="text"&&n["text"].truth(){
                let text=n["text"].s();let (after,k)=self.rewrite(text,src,p,None)?;
                if k>0{examples.extend(changed(text,&after).take(1));n.set("text",after);count+=k}
            }
            if let Some(na)=n.field_mut("notesApp"){
                for field in ["pdf","note","slide"]{
                    if let Some(new)=self.map.get(&key(na[field].s()))&&new!=na[field].s(){na.set(field,new.as_str());count+=1}
                }
                if let Some(fr)=na.field_mut("from")&&let Some(new)=self.map.get(&key(fr["note"].s())){fr.set("note",new.as_str());count+=1}
            }
        }
        Ok((c,count,examples))
    }
}
fn changed<'a>(before:&'a str,after:&'a str)->impl Iterator<Item=String>+'a{
    before.split('\n').zip(after.split('\n')).filter(|(a,b)|a!=b).map(|(_,b)|b.to_owned())
}
pub fn decode(raw:&[u8])->Option<String>{Some(std::str::from_utf8(raw.strip_prefix(&[239,187,191]).unwrap_or(raw)).ok()?.replace("\r\n","\n"))}
pub fn preview(i:&mut Index,api:&str,old:&str,new:&str)->Result<J,String>{
    Ok(prepare(i,api,old,new)?.0)
}
type Prepared=(J,Plan,Vec<(String,String)>);
fn prepare(i:&mut Index,api:&str,old:&str,new:&str)->Result<Prepared,String>{
    let lecture=api=="lecture-rename-preview";let folder=api=="folder-rename-preview";
    let v=&i.v;
    v.normalize(old)?;
    let mut new=if lecture{new.trim_matches(space).trim_matches('/')}else{new};
    v.normalize(new)?;
    if folder&&!v.stat(old)?.is_dir(){return Err("not a folder".into())}
    if folder&&old==new{return Err("same name".into())}
    i.build();
    let mut moves=vec![];
    if lecture{
        for ext in [".md",".canvas"]{if lower(new).ends_with(ext){new=&new[..new.len()-ext.len()]}}
        let (note,canvas)=if lower(old).ends_with(".md"){(Some(old),i.alias.get(old).map(String::as_str))}
            else if lower(old).ends_with(".canvas"){(i.alias.iter().find(|x|x.1==old).map(|x|x.0.as_str()),Some(old))}
            else{return Err("only notes and canvases can be renamed here".into())};
        for (p,ext) in [(note,".md"),(canvas,".canvas")]{
            if let Some(path)=p{let target=format!("{new}{ext}");i.v.normalize(&target)?;
                if target==path{return Err("same name".into())}
                moves.push((path.to_string(),target))}
        }
    }else if folder{
        for f in &i.files{if let Some(t)=moved(f,old,new){moves.push((f.clone(),t))}}
    }else{moves.push((old.to_owned(),new.to_owned()))}
    let mut bases=obj!();
    if !folder&&!lecture{
        i.v.resolve(old)?;
        if lower(old).ends_with(".md")&&!i.v.stat(old)?.is_file(){return Err("not found".into())}
    }
    if lecture{for (p,_) in &moves{
        let data=cv::read(&i.v,p,16<<20)?;
        if data.len()>16<<20{return Err("file too large".into())}
        bases.set(p,sha(&data))
    }}
    let map=moves.iter().map(|(a,b)|(key(a),b.clone())).collect::<Moves>();
    let after=if !folder&&!lecture{
        i.files.iter().filter(|p|p.as_str()!=old).cloned().chain(std::iter::once(new.to_owned())).collect()
    }else{i.files.iter().map(|p|map.get(&key(p)).unwrap_or(p).clone()).collect::<Vec<_>>()};
    let mut names=Moves::new();
    if !folder{
        for (a,b) in &moves{
            let base=key(basename(b));let unique=after.iter().filter(|p|key(basename(p))==base).count()<=1;
            let s=if unique{basename(b)}else{b};
            let link=if lecture{strip_note(s).into()}else{s.chars().take(s.chars().count().saturating_sub(3)).collect::<String>()};
            names.insert(key(a),link);
        }
    }
    let plan=Plan{single:!lecture&&!folder,resolver:i.resolver.clone(),after:Resolver::new(&after),map,names,folder};
    let stems=if folder{vec![key(basename(old))]}else if !lecture{let s=basename(old);vec![key(&s.chars().take(s.chars().count().saturating_sub(3)).collect::<String>())]}else{moves.iter().map(|(s,_)|key(splitext(basename(s)).0)).collect()};
    let mut notes=vec![];let mut back=vec![];
    for (path,_) in &moves{
        if lower(path).ends_with(".md"){notes.push(path.clone())}
        if lecture||lower(path).ends_with(".md"){back.extend(i.backlinks(path))}
    }
    if folder||lecture{back.sort()}
    notes.extend(back);
    let mut mentions=vec![];
    let mut canvases=vec![];
    for path in &i.files{
        if !lower(path).ends_with(".md")&&kind(path)!="canvas"{continue}
        let cached=i.v.listed_stat(path).ok().and_then(|m|i.search_cache.folded(path,crate::index::stamp(&m)));
        let fresh;
        let text=if let Some(s)=cached{s}else if let Ok(s)=i.v.read_text(path){fresh=key(&s);&fresh}else{continue};
        {
            if let Some(pos)=stems.iter().position(|s|text.contains(s)){
                if kind(path)=="canvas"{canvases.push((pos,path.clone()))}else{mentions.push(path.clone())}
            }
        }
    }
    mentions.sort();notes.extend(mentions);canvases.sort_by_key(|x|x.0);
    let mut paths=canvases.into_iter().map(|x|x.1).collect::<Vec<_>>();
    if lecture{paths.extend(moves.iter().filter(|x|kind(&x.0)=="canvas").map(|x|x.0.clone()))}
    notes.retain(|s|lower(s).ends_with(".md"));
    if lecture||folder{paths.extend(notes)}else{notes.extend(paths);paths=notes}
    let mut links=vec![];let mut seen=HashSet::new();
    for p in paths {
        if !seen.insert(p.clone()){continue}
        let Ok(raw)=cv::read(&i.v,&p,16<<20)else{continue};
        let (count,examples)=if kind(&p)=="canvas"{
            let Ok((_,k,ex))=plan.canvas(&raw,&p)else{continue};(k,ex)
        }else{
            let Some(text)=decode(&raw)else{continue};
            let to=if plan.single{(p==old).then_some(new)}else{plan.map.get(&key(&p)).map(String::as_str)};
            let (after,k)=plan.rewrite(&text,&p,&p,to)?;
            (k,changed(&text,&after).take(3).collect())
        };
        if count>0{
            let mut row=obj!("path"=>p.as_str(),"hash"=>sha(&raw),"count"=>count,"examples"=>examples.into_iter().take(3).collect::<Vec<_>>());
            if lecture{row.set("required",plan.map.contains_key(&key(&p)))}
            links.push(row)
        }
    }
    if folder{return Ok((obj!("old"=>old,"new"=>new,"files"=>plan.map.len(),"links"=>links,"settings"=>settings_after_folder_move(&i.st,old,new).1),plan,moves))}
    let link=plan.names[&key(&moves[0].0)].as_str();
    if lecture{return Ok((obj!("moves"=>moves.iter().cloned().map(|(o,n)|obj!("old"=>o,"new"=>n)).collect::<Vec<_>>(),"link"=>link,"links"=>links,"bases"=>bases),plan,moves))}
    Ok((obj!("old"=>old,"new"=>new,"link"=>link,"links"=>links),plan,moves))
}


use crate::{disk::{self,Hold},writer::*,preferences};
use std::io::ErrorKind;
fn bad(s:&str)->Response{err(400,s)}
fn missing()->Response{err(404,"not found")}
fn move_cards(i:&mut Index,cfg:&J,moves:&[(String,String)],folder:bool)->Result<(),String>{
    if !cfg["settings"].truth()&&!i.review["cards"].truth(){return Ok(())}
    let (mut data,base)=crate::study::schedule(i,cfg)?;
    let Some(J::Dict(cards))=data.field_mut("cards")else{return Ok(())};
    let mut following=vec![];
    let mut keep=vec![];
    for (p,card) in std::mem::take(cards){
        let target=moves.iter().find_map(|(a,b)|{
            if folder&&key(&p).starts_with(&(key(a)+"/")){moved(&p,a,b)}
            else if !folder&&key(&p)==key(a){Some(b.clone())}else{None}
        });
        if let Some(to)=target&&to!=p{following.push((to,card))}
        else{keep.push((p,card))}
    }
    if following.is_empty(){return Ok(())}
    let mut names=HashSet::new();
    if keep.iter().chain(&following).any(|(p,_)|!names.insert(p)){return Err("review card already exists at target".into())}
    keep.extend(following);*cards=keep;
    crate::study::store(i,cfg,data,base.as_deref())
}
fn move_files(h:&mut Hold<'_>,i:&Index,moves:&[(String,String)],bases:&J,lecture:bool)->Result<(),Response>{
    for (a,b) in moves{
        let canvas=lower(a).ends_with(".canvas");
        name(&i.v,b,if canvas{".canvas"}else{".md"})?;
        if i.v.root.join(a).is_symlink(){return Err(bad("this note is a symlink; rename it in the file system"))}
        if !canvas&&!lower(a).ends_with(".md"){return Err(bad("only .md notes can be written"))}
        let bytes=h.read(a,16<<20).map_err(failure)?;
        if sha(&bytes)!=bases[a.as_str()].s(){
            return Err(if lecture{conflict(&format!("{a} changed on disk since you opened it"),J::Null)}
                else{conflict("the file changed on disk since you opened it",if canvas{J::Null}else{source(a,&bytes)})})
        }
        if lecture&&key(a)!=key(b)&&!h.free(b).map_err(failure)?{
            return Err(conflict(&format!("{b} already exists"),J::Null))
        }
    }
    for (pos,(a,b)) in moves.iter().enumerate(){
        if let Err(e)=h.move_file(a,b,bases[a.as_str()].s()){
            let mut partial=vec![];
            for (old,new) in moves[..pos].iter().rev(){
                if let Err(rollback)=h.move_file(new,old,bases[old.as_str()].s()){
                    partial.push(format!("put-back {new} to {old} failed: {rollback}"))
                }
            }
            if !partial.is_empty()||e.kind()==ErrorKind::Other{
                let mut names=vec![];
                for (a,b) in moves{
                    for p in [a,b]{if i.v.root.join(p).is_file(){names.push(p.as_str())}}
                }
                return Err(err(500,&format!("move {a} to {b} failed: {e}. {}. Files present: {}",partial.join(", "),names.join(", "))))
            }
            return Err(if e.kind()==ErrorKind::AlreadyExists{conflict("a note with this name already exists",J::Null)}else{failure(e)})
        }
    }
    Ok(())
}
impl Plan{
    fn update(&self,i:&mut Index,h:&mut Hold<'_>,item:&J,dest:&str,days:u32,approved:bool)->Result<usize,String>{
        let path=item["path"].s();
        let data=h.read(dest,16<<20).map_err(|_|"gone")?;
        let base=sha(&data);
        if base!=item["hash"].s(){return Err("changed since the preview".into())}
        if !approved{return Ok(0)}
        if kind(path)=="canvas"{
            let (c,n,_)=self.canvas(&data,path)?;
            if n==0{return Ok(0)}
            crate::board::save(i,h,dest,&base,c,J::Null,days)
                .map_err(|(code,d)|if code==409{"changed while renaming".to_string()}else{d["error"].s().to_string()})?;
            return Ok(n)
        }
        if !lower(path).ends_with(".md"){return Ok(0)}
        let text=decode(&data).ok_or("not UTF-8")?;
        let (after,n)=self.rewrite(&text,path,path,(path!=dest).then_some(dest))?;
        if n==0{return Ok(0)}
        let bytes=encode(&data,&after)?;
        if bytes.len()>5<<20{return Err("note too large".into())}
        if data!=bytes{
            h.trash(dest,&data,false,false,days).and_then(|_|h.replace(dest,&bytes,&base))
                .map_err(|e|if e.kind()==ErrorKind::AlreadyExists{"changed while renaming".to_string()}else{e.to_string()})?;
        }
        Ok(n)
    }
}
pub fn apply(i:&mut Index,cfg:&J,live:&preferences::Live,api:&str,body:&J,mut hold:disk::Hold<'_>)->Outcome{
    let folder=api=="folders/rename";
    let lecture=api=="lectures/rename";
    let J::Str(old)=&body["path"]else{return Err(bad("path missing"))};
    let old=old.as_str();
    let confirmed=&body["confirmed"];
    if !matches!(body["new"],J::Str(_))||confirmed.truth()&&!matches!(confirmed,J::List(_))||lecture&&!matches!(body["bases"],J::Dict(_)){
        return Err(bad(if lecture{"new, bases and confirmed are required"}else{"new and confirmed are required"}))
    }
    let api=if folder{"folder-rename-preview"}else if lecture{"lecture-rename-preview"}else{"rename-preview"};
    let v=i.v.clone();

    i.invalidate();
    let (preview,plan,moves)=prepare(i,api,old,body["new"].s()).map_err(|e|match e.as_str(){
        "same name"|"not a folder"|"only notes and canvases can be renamed here"=>bad(&e),
        _=>missing(),
    })?;
    let new=preview["new"].s();
    let days=cfg["trash_days"].i().clamp(0,u32::MAX as i64) as u32;
    let mut items=vec![];
    let mut required=HashSet::new();
    let mut approved=HashSet::new();
    for x in preview["links"].arr(){
        let p=x["path"].s();
        approved.insert((p,x["hash"].s()));
        if x["required"].yes(){
            if !moves.iter().any(|(a,_)|a==p){return Err(conflict("ambiguous source name",J::Null))}
            items.push(x);required.insert(p);
        }
    }
    items.extend(confirmed.arr().iter().filter(|x|matches!(x["path"],J::Str(_))&&!required.contains(x["path"].s())));
    let mut result=if folder{
        let b=basename(new);
        if b.trim_matches(space)!=b||b.contains(|c:char|c<' '||r#"*"\/<>:|?#^[]"#.contains(c)){
            return Err(bad(r#"a folder name must not contain * " \ / < > : | ? # ^ [ ] or start/end with a space"#))
        }
        if key(new).starts_with(&(key(old)+"/")){return Err(bad("a folder cannot move into itself"))}
        if v.root.join(old).is_symlink(){return Err(bad("not a folder (or a symlink; rename it in the file system)"))}
        if plan.map.len()!=moves.len()||moves.iter().any(|(p,_)|!p.starts_with(&(old.to_owned()+"/"))){
            return Err(conflict("ambiguous folder or file names",J::Null))
        }
        hold.move_dir(old,new).map_err(|e|if e.kind()==ErrorKind::AlreadyExists{
            conflict("a file or folder with this name already exists",J::Null)
        }else{failure(e)})?;
        obj!("old"=>old,"new"=>new,"files"=>plan.map.len())
    }else{
        let bases=if lecture{body["bases"].clone()}else{obj!(old=>&body["base"])};
        move_files(&mut hold,i,&moves,&bases,lecture)?;
        if lecture{obj!("moves"=>&preview["moves"])}else{obj!("old"=>old,"new"=>new)}
    };
    let mut updated=vec![];
    let mut skipped=vec![];
    let exact=moves.iter().map(|(a,b)|(a.as_str(),b.as_str())).collect::<HashMap<_,_>>();
    for item in items{
        let p=item["path"].s();
        let dest=exact.get(p).copied().unwrap_or(p);
        let can_update=approved.contains(&(p,item["hash"].s()))&&
            (plan.single||!plan.map.contains_key(&key(p))||exact.contains_key(p));
        match plan.update(i,&mut hold,item,dest,days,can_update){
            Ok(0)=>{},
            Ok(n)=>updated.push(obj!("path"=>dest,"count"=>n)),
            Err(reason)=>skipped.push(obj!("path"=>p,"reason"=>reason)),
        }
    }
    result.set("updated",updated);result.set("skipped",skipped);
    if folder{
        let (data,changes)=settings_after_folder_move(&i.st,old,new);
        let changed=!changes.is_empty();
        let mut settings=obj!("changes"=>changes);
        if changed{
            match preferences::persist(cfg,&i.st,&data,&crate::settings::digest(&i.st)){
                Ok(d)=>preferences::apply(i,cfg,live,&d),
                Err((_,e))=>settings.set("error",format!("settings not updated: {}",e["error"].s())),
            }
        }
        result.set("settings",settings);
    }
    let card_moves=if folder{vec![(old.to_owned(),new.to_owned())]}else{moves};
    if let Err(e)=move_cards(i,cfg,&card_moves,folder){
        eprintln!("review schedule not updated after a rename: {e}");
        result.set("warning",format!("review schedule not updated: {e}"));
    }
    i.invalidate();
    Ok(result)
}
