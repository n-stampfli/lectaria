//! Linux publication primitives. Each directory is an open handle. Only a
//! single path component is ever appended to its /proc/self/fd name.
use crate::{calendar, sha, text::key, vault::Vault};
use std::{
    collections::HashMap, fs::{self, File, OpenOptions, Permissions},
    io::{Error, ErrorKind, Read, Write, Result},
    os::{fd::AsRawFd,unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt}},
    path::{Path, PathBuf}, sync::{LazyLock, Mutex, MutexGuard, TryLockError,
        atomic::{AtomicU64, Ordering}}, time::{Instant, Duration},
};

fn change<T>(_name:&str,f:impl FnOnce()->Result<T>)->Result<T>{
    let result=f()?;
    Ok(result)
}
fn sync(f:&File)->Result<()> {change("fsync",||f.sync_all())}
fn unlink(p:&Path)->Result<()> {change("unlink",||fs::remove_file(p))}
fn renamed(from:&Path,to:&Path)->Result<()> {change("rename",||fs::rename(from,to))}
fn link(from:&Path,to:&Path)->Result<()> {change("link",||fs::hard_link(from,to))}
fn write(f:&mut File,mut bytes:&[u8])->Result<()> {
    while !bytes.is_empty(){
        let n=change("write",||f.write(bytes))?;
        if n==0{return Err(ErrorKind::WriteZero.into())}
        bytes=&bytes[n..];
    }
    Ok(())
}
fn uid()->String{
    static SEQ:AtomicU64=AtomicU64::new(0);
    format!("{}-{}",std::process::id(),SEQ.fetch_add(1,Ordering::Relaxed))
}
fn conflict()->Error{Error::new(ErrorKind::AlreadyExists,"file changed meanwhile")}
fn same(a:&fs::Metadata,b:&fs::Metadata)->bool{a.dev()==b.dev()&&a.ino()==b.ino()}
fn regular(path:&Path)->Result<File>{
    let f=OpenOptions::new().read(true).custom_flags(0x20800).open(path)?;
    if !f.metadata()?.is_file(){return Err(ErrorKind::InvalidInput.into())}
    Ok(f)
}
fn digest(mut f:&File)->Result<String>{
    use ring::digest::{Context,SHA256};
    let mut c=Context::new(&SHA256);
    let mut buf=[0;16384];
    loop {
        let n=f.read(&mut buf)?;
        if n==0{break}
        c.update(&buf[..n]);
    }
    Ok(c.finish().as_ref().iter().map(|v|format!("{v:02x}")).collect())
}
struct Dir{file:File, real:PathBuf}
impl Dir{
    fn open(path:&Path,real:PathBuf)->Result<Self>{
        let file=OpenOptions::new().read(true).custom_flags(0x30000).open(path)?;
        let d=Self{file,real};
        d.path()?;
        Ok(d)
    }
    fn path(&self)->Result<PathBuf>{
        let p=PathBuf::from(format!("/proc/self/fd/{}",self.file.as_raw_fd()));
        if fs::read_link(&p)?!=self.real{return Err(conflict())}
        Ok(p)
    }
    fn at(&self,name:&str)->Result<PathBuf>{
        if matches!(name,""|"."|"..")||name.contains('/') {return Err(ErrorKind::InvalidInput.into())}
        Ok(self.path()?.join(name))
    }
    fn child(&self,name:&str,make:bool,mode:u32)->Result<Self>{
        let path=self.at(name)?;
        let open=||Self::open(&path,self.real.join(name));
        match open(){
            Err(e) if make&&e.kind()==ErrorKind::NotFound=>{
                match change("mkdir",||fs::DirBuilder::new().mode(mode).create(&path)){
                    Err(e) if e.kind()==ErrorKind::AlreadyExists=>{},
                    r=>r?,
                }
                sync(&self.file)?;
                open()
            }
            r=>r,
        }
    }
    fn parent<'a>(&self,rel:&'a str,make:bool)->Result<(Self,&'a str)>{
        let mut d=Self{file:self.file.try_clone()?,real:self.real.clone()};
        let mut parts=rel.split('/');
        let name=parts.next_back().ok_or(ErrorKind::InvalidInput)?;
        for part in parts{d=d.child(part,make,0o755)?}
        d.at(name)?;
        Ok((d,name))
    }
    fn unused(&self,name:&str,except:Option<&Path>)->Result<()>{
        let k=key(name);
        for entry in fs::read_dir(self.path()?)?{
            let e=entry?;
            if let Some(s)=e.file_name().to_str() && key(s)==k &&
                Some(self.real.join(s).as_path())!=except{return Err(conflict())}
        }
        Ok(())
    }
    fn install(&self,name:&str,data:&[u8],mode:u32,policy:Policy)->Result<()>{
        self.install_reader(name,data,mode,policy)
    }
    fn install_reader(&self,name:&str,input:impl Read,mode:u32,policy:Policy)->Result<()>{
        self.publish(name,input,mode,policy,false,||Ok(()))
    }
    fn publish(&self,name:&str,mut input:impl Read,mode:u32,policy:Policy,logged:bool,audit:impl FnOnce()->Result<()>)->Result<()>{
        let dest=self.at(name)?;
        let suffix=format!(".{}.tmp",uid());
        let stem=&name[..name.floor_char_boundary(254usize.saturating_sub(suffix.len()).min(name.len()))];
        let tmp=self.at(&format!(".{stem}{suffix}"))?;
        let mut f=change("temp",||OpenOptions::new().create_new(true).write(true).mode(0o600).open(&tmp))?;
        let staged=(||{
            let mut buf=[0;65536];
            loop{
                let n=input.read(&mut buf)?;
                if n==0{break}
                write(&mut f,&buf[..n])?;
            }
            change("chmod",||f.set_permissions(Permissions::from_mode(mode)))?;
            sync(&f)?;
            self.path()?;
            if !same(&f.metadata()?,&tmp.symlink_metadata()?){return Err(conflict())}
            if logged&&let Policy::Replace(expected)=policy&&digest(&regular(&dest)?)?!=expected{return Err(conflict())}
            audit()?;
            self.path()?;
            match policy{
                Policy::New=>link(&tmp,&dest),
                Policy::Replace(expected)=>{
                    if digest(&regular(&dest)?)?!=expected{return Err(conflict())}
                    renamed(&tmp,&dest)
                }

            }
        })();
        if let Err(e)=staged{
            if tmp.symlink_metadata().is_ok_and(|m|f.metadata().is_ok_and(|x|same(&m,&x))){let _=unlink(&tmp);}
            return Err(e)
        }
        let finish=||->Result<()>{
            if matches!(policy,Policy::New){unlink(&tmp)?}
            sync(&self.file)
        };
        finish().map_err(|e|Error::other(format!("{name} published, cleanup or directory sync failed: {e}")))
    }
}
enum Policy<'a>{New,Replace(&'a str)}

type Backups=HashMap<PathBuf,Instant>;
static LOCK:LazyLock<Mutex<Backups>>=LazyLock::new(||Mutex::new(HashMap::new()));
pub struct Hold<'a>{
    root:Dir,
    backups:MutexGuard<'static,Backups>,
    vault:&'a Vault,
    spaces:&'a [PathBuf],
}
fn retry(start:Instant)->Result<()>{
    if start.elapsed()>=Duration::from_secs(5){
        return Err(Error::new(ErrorKind::TimedOut,"vault busy, retry later"))
    }
    std::thread::sleep(Duration::from_millis(10));
    Ok(())
}
pub fn lock<'a>(vault:&'a Vault,spaces:&'a [PathBuf])->Result<Hold<'a>>{
    let start=Instant::now();
    let backups=loop{
        match LOCK.try_lock(){
            Ok(g)=>break g,
            Err(TryLockError::WouldBlock)=>retry(start)?,
            Err(TryLockError::Poisoned(_))=>return Err(Error::other("writer unavailable")),
        }
    };
    let root=Dir::open(&vault.root,vault.root.clone())?;
    match root.file.try_lock(){
        Ok(())=>{},
        Err(fs::TryLockError::Error(e))=>return Err(e),
        Err(fs::TryLockError::WouldBlock)=>{
            // At most one outstanding blocking syscall, even if an external
            // writer never releases its lock. A late handoff drops the fd.
            static WAITER: Mutex<()>=Mutex::new(());
            let (tx,rx)=std::sync::mpsc::sync_channel(0);
            let end=start+Duration::from_secs(5);
            let file=root.file.try_clone()?;
            std::thread::Builder::new().name("vault-lock".into()).spawn(move||{
                let Ok(_single)=WAITER.try_lock() else{return};
                let result=file.lock();
                if Instant::now()<end{let _=tx.send(result);}
            })?;
            rx.recv_timeout(end.saturating_duration_since(Instant::now()))
                .map_err(|_|Error::new(ErrorKind::TimedOut,"vault busy, retry later"))??;
            if Instant::now()>=end{return Err(Error::new(ErrorKind::TimedOut,"vault busy, retry later"))}
        }
    }
    root.path()?;
    Ok(Hold{root,backups,vault,spaces})
}
impl Hold<'_>{
    fn allowed(&self,rel:&str)->Result<()>{
        let target=self.root.real.join(rel);
        if self.spaces.iter().any(|p|target.starts_with(p)||p.starts_with(&target)){
            return Err(Error::new(ErrorKind::PermissionDenied,"read-only space"))
        }
        Ok(())
    }
    fn checked<'a>(&self,rel:&'a str,make:bool)->Result<(Dir,&'a str)>{
        self.vault.normalize(rel).map_err(|s|Error::new(ErrorKind::InvalidInput,s))?;
        self.allowed(rel)?;
        self.root.parent(rel,make)
    }
    pub fn read(&self,rel:&str,max:u64)->Result<Vec<u8>>{
        let (dir,name)=self.checked(rel,false)?;
        let mut b=Vec::new();
        regular(&dir.at(name)?)?.take(max.saturating_add(1)).read_to_end(&mut b)?;
        if b.len() as u64>max{return Err(Error::new(ErrorKind::FileTooLarge,"file too large"))}
        Ok(b)
    }
    pub fn create(&self,rel:&str,data:&[u8])->Result<()>{
        let (dir,name)=self.checked(rel,true)?;
        dir.unused(name,None)?;
        dir.install(name,data,0o644,Policy::New)
    }
    pub fn replace(&self,rel:&str,data:&[u8],base:&str)->Result<()>{
        let (dir,name)=self.checked(rel,false)?;
        let old=regular(&dir.at(name)?)?;
        if digest(&old)?!=base{return Err(conflict())}
        dir.install(name,data,old.metadata()?.mode()&0o777,Policy::Replace(base))
    }
    pub fn move_file(&mut self,from:&str,to:&str,base:&str)->Result<()>{
        let (src,a)=self.checked(from,false)?;
        let f=regular(&src.at(a)?)?;
        if digest(&f)?!=base{return Err(conflict())}
        let (dst,b)=self.checked(to,true)?;
        dst.unused(b,Some(&src.real.join(a)))?;
        transfer(&src,a,&dst,b,&f,base)?;
        self.backups.remove(&src.real.join(a));
        Ok(())
    }
    pub fn move_dir(&mut self,from:&str,to:&str)->Result<()>{
        if Path::new(to).starts_with(from){return Err(ErrorKind::InvalidInput.into())}
        let (src,a)=self.checked(from,false)?;
        let folder=src.child(a,false,0)?;
        let (dst,b)=self.checked(to,true)?;
        dst.unused(b,Some(&folder.real))?;
        change("mkdir",||fs::create_dir(dst.at(b)?))?;
        let claim=dst.child(b,false,0)?;
        folder.path()?;
        claim.path()?;
        renamed(&src.at(a)?,&dst.at(b)?)?;
        self.backups.retain(|p,_|!p.starts_with(&folder.real));
        sync(&dst.file).and_then(|_|sync(&src.file))
            .map_err(|e|Error::other(format!("moved {from} to {to}, directory sync failed: {e}")))
    }
    pub fn trash(&mut self,rel:&str,old:&[u8],remove:bool,force:bool,days:u32)->Result<Option<String>>{
        let (src,a)=self.checked(rel,false)?;
        let f=regular(&src.at(a)?)?;
        let base=sha(old);
        if digest(&f)?!=base{return Err(conflict())}
        let path=src.real.join(a);
        self.backups.retain(|_,at|at.elapsed()<=Duration::from_secs(600));
        if !remove&&!force&&self.backups.contains_key(&path){return Ok(None)}
        let dest=self.trash_name(rel,days)?;
        let (dir,name)=self.root.parent(&dest,false)?;
        if remove{
            transfer(&src,a,&dir,name,&f,&base)?;
            self.backups.remove(&path);
        }else{
            dir.install(name,old,0o644,Policy::New)?;
            self.backups.insert(path,Instant::now());
        }
        Ok(Some(dest))
    }
    fn trash_name(&self,rel:&str,days:u32)->Result<String>{
        self.allowed(".notes-app")?;
        let now=calendar::wall(crate::http::now() as i64);
        let trash=self.root.child(".notes-app",true,0o755)?.child("trash",true,0o755)?;
        if days>0{
            let cutoff=stamp(now.saturating_sub(i64::from(days.min(3652059))*86400));
            if let Err(e)=prune(&trash,&cutoff){prune_failed("trash",&e)}
        }
        let mut dest=format!("{}/{rel}",stamp(now));
        let (dir,b)=trash.parent(&dest,true)?;
        if dir.at(b)?.symlink_metadata().is_ok(){
            let ext=Path::new(b).extension().and_then(|e|e.to_str()).map_or(0,|e|e.len()+1);
            let id=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().subsec_nanos()%1_000_000;
            let mut seq=id;
            loop{
                let candidate=format!("{}-{seq}{}",&b[..b.len()-ext],&b[b.len()-ext..]);
                match dir.at(&candidate)?.symlink_metadata(){
                    Err(e) if e.kind()==ErrorKind::NotFound=>{
                        dest.replace_range(dest.len()-b.len()..,&candidate);
                        break
                    }
                    Err(e)=>return Err(e),
                    Ok(_)=>seq+=1,
                }
            }
        }
        Ok(format!(".notes-app/trash/{dest}"))
    }
}
fn transfer(src:&Dir,a:&str,dst:&Dir,b:&str,f:&File,base:&str)->Result<()>{
    let target=dst.at(b)?;
    let old=src.at(a)?;
    sync(f)?;
    link(&old,&target)?;
    let finish=||->Result<()>{
        sync(&dst.file)?;
        if !same(&f.metadata()?,&target.symlink_metadata()?)||
           !same(&f.metadata()?,&src.at(a)?.symlink_metadata()?)||
           digest(&regular(&target)?)?!=base{return Err(conflict())}
        unlink(&old)
    };
    finish().map_err(|e|Error::other(format!("linked {} to {}, source removal failed: {e}",a,b)))?;
    sync(&src.file).map_err(|e|Error::other(format!("moved {a} to {b}, source sync failed: {e}")))
}
fn stamp(wall:i64)->String{
    let s=wall.rem_euclid(86400);
    format!("{}T{:02}-{:02}-{:02}",calendar::civil(wall.div_euclid(86400)),s/3600,s/60%60,s%60)
}
fn valid_stamp(name:&str)->bool{
    if name.len()!=19||!name.is_ascii(){return false}
    let number=|i|name[i..i+2].parse::<i64>().unwrap_or(-1);
    let day=calendar::days(&name[..10]);
    let (h,m,s)=(number(11),number(14),number(17));
    (0..24).contains(&h)&&(0..60).contains(&m)&&(0..60).contains(&s)&&
        stamp(day*86400+h*3600+m*60+s)==name
}
pub static PRUNE_WARNING:Mutex<Option<String>>=Mutex::new(None);
fn prune_failed(stamp:&str,e:&Error){
    let mut warning=PRUNE_WARNING.lock().unwrap_or_else(|e|e.into_inner());
    let msg=format!("could not prune .notes-app/trash/{stamp}: {e}");
    if warning.as_ref()!=Some(&msg){eprintln!("notes-app: {msg}");*warning=Some(msg)}
}
fn prune(dir:&Dir,cutoff:&str)->Result<()>{
    for entry in fs::read_dir(dir.path()?)?{
        let e=entry?;
        if let Some(name)=e.file_name().to_str()&&name<cutoff&&valid_stamp(name)&&e.file_type()?.is_dir()
            &&let Err(e)=remove_tree(dir,name.as_ref(),0){
            prune_failed(name,&e)
        }
    }
    Ok(())
}
fn remove_tree(parent:&Dir,name:&std::ffi::OsStr,depth:usize)->Result<()>{
    if depth>256{return Err(Error::other("trash too deep"))}
    let dir=Dir::open(&parent.path()?.join(name),parent.real.join(name))?;
    for entry in fs::read_dir(dir.path()?)?{
        let e=entry?;
        if e.file_type()?.is_dir(){
            remove_tree(&dir,&e.file_name(),depth+1)?;
        }else{unlink(&dir.path()?.join(e.file_name()))?}
    }
    dir.path()?;
    change("rmdir",||fs::remove_dir(parent.path()?.join(name)))?;
    sync(&parent.file)
}
pub fn leftovers(root:&Path)->usize{
    let mut count=0;
    let mut todo=vec![root.to_owned()];
    while let Some(path)=todo.pop(){
        if let Ok(d)=Dir::open(&path,path.clone())&&let Ok(p)=d.path()&&let Ok(entries)=fs::read_dir(p){
            for e in entries.flatten(){
                let Ok(t)=e.file_type()else{continue};
                let name=e.file_name();
                if t.is_dir(){todo.push(path.join(name))}
                else if t.is_file()&&name.as_encoded_bytes().starts_with(b".")&&name.as_encoded_bytes().ends_with(b".tmp"){count+=1}
            }
        }
    }
    count
}
// Config and index files are outside the vault. Walk from / to avoid
// following links during creation of the configured directory.
fn private_dir(path:&Path)->Result<Dir>{
    let absolute=std::path::absolute(path)?;
    let mut real=PathBuf::from("/");
    let mut fd=File::open("/")?;
    let mut parts=absolute.strip_prefix("/").map_err(Error::other)?.iter().peekable();
    while let Some(part)=parts.next(){
        if part==".." {return Err(ErrorKind::InvalidInput.into())}
        let p=PathBuf::from(format!("/proc/self/fd/{}",fd.as_raw_fd()));
        if fs::read_link(&p)?!=real{return Err(conflict())}
        let child=p.join(part);
        // O_PATH allows search-only ancestors. Final directories must sync.
        let flags=if parts.peek().is_some(){0x230000}else{0x30000};
        let open=||OpenOptions::new().read(true).custom_flags(flags).open(&child);
        fd=match open(){
            Err(e) if e.kind()==ErrorKind::NotFound=>{
                let parent=File::open(p)?;
                match change("mkdir",||fs::DirBuilder::new().mode(0o700).create(&child)){
                    Err(e) if e.kind()==ErrorKind::AlreadyExists=>{},
                    r=>r?,
                }
                sync(&parent)?;
                open()?
            }
            r=>r?,
        };
        real.push(part);
    }
    let d=Dir{file:fd,real};
    d.path()?;
    Ok(d)
}
pub fn secret(path:&Path,data:&[u8])->Result<()>{
    let d=private_dir(path.parent().ok_or(ErrorKind::InvalidInput)?)?;
    let name=path.file_name().and_then(|x|x.to_str()).ok_or(ErrorKind::InvalidInput)?;
    match regular(&d.at(name)?){
        Ok(f)=>d.install(name,data,0o600,Policy::Replace(&digest(&f)?)),
        Err(e) if e.kind()==ErrorKind::NotFound=>d.install(name,data,0o600,Policy::New),
        Err(e)=>Err(e),
    }
}
pub fn settings(path:&Path,data:&[u8])->Result<()>{
    private_file(path,data,None)
}
pub fn private_file(path:&Path,data:&[u8],base:Option<&str>)->Result<()>{
    let d=private_dir(path.parent().ok_or(ErrorKind::InvalidInput)?)?;
    let name=path.file_name().and_then(|x|x.to_str()).ok_or(ErrorKind::InvalidInput)?;
    match regular(&d.at(name)?){
        Ok(f) if base.is_some()=>d.install(name,data,f.metadata()?.mode()&0o777,Policy::Replace(base.unwrap())),
        Ok(f)=>d.install(name,data,f.metadata()?.mode()&0o777,Policy::Replace(&digest(&f)?)),
        Err(e) if base.is_some()=>Err(e),
        Err(e) if e.kind()==ErrorKind::NotFound=>d.install(name,data,0o600,Policy::New),
        Err(e)=>Err(e),
    }
}
pub fn cache_folder(path:&Path)->Option<(File,PathBuf)>{
    let d=private_dir(path).ok()?;
    let fd=d.path().ok()?;
    Some((d.file,fd))
}
pub fn publish(path:&Path,data:&crate::J,once:bool)->Result<()>{
    let dir=path.parent().ok_or(ErrorKind::InvalidInput)?;
    if once && path.symlink_metadata().is_ok(){return Ok(())}
    let tmp=dir.join(format!(".tmp-{}",uid()));
    let mut f=change("temp",||OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp))?;
    let result=(||{
        write(&mut f,crate::json::encode(data,false,None,false).as_bytes())?;
        sync(&f)?;
        if once {link(&tmp,path)?;unlink(&tmp)?}else{renamed(&tmp,path)?}
        sync(&File::open(dir)?)
    })();
    if result.is_err(){let _=unlink(&tmp);}
    result
}

/// One hidden spool per connection. No vault lock while polling the body.
/// Unlink it immediately, so even a killed client cannot leave partial data.
pub struct Upload{
    file:File,
}
impl Upload{
    pub fn new(v:&Vault,spaces:&[PathBuf])->Result<Self>{
        if spaces.iter().any(|s|v.root.starts_with(s)){return Err(ErrorKind::PermissionDenied.into())}
        let root=Dir::open(&v.root,v.root.clone())?;
        let tmp=root.at(&format!(".upload-{}.tmp",uid()))?;
        let file=change("temp",||OpenOptions::new().read(true).write(true).create_new(true).mode(0o600).open(&tmp))?;
        unlink(&tmp)?;
        Ok(Self{file})
    }
    pub fn bytes(mut self,size:usize)->Result<Vec<u8>>{
        use std::io::Seek;
        self.file.rewind()?;
        let mut b=vec![0;size];
        self.file.read_exact(&mut b)?;
        Ok(b)
    }
    pub fn chunk(&mut self,b:&[u8])->Result<()>{write(&mut self.file,b)}
}
impl Hold<'_>{
    pub fn attachment(&self,rel:&str,stage:&mut Upload)->Result<()>{
        use std::io::Seek;
        let (dir,name)=self.checked(rel,true)?;
        dir.unused(name,None)?;
        stage.file.rewind()?;
        dir.install_reader(name,&stage.file,0o644,Policy::New)
    }
    pub fn picture(&self,rel:&str,stage:&mut Upload,base:&str,days:u32)->Result<String>{
        use std::io::Seek;
        let (dir,name)=self.checked(rel,false)?;
        let mut old=regular(&dir.at(name)?)?;
        if digest(&old)?!=base{return Err(conflict())}
        let backup=self.trash_name(rel,days)?;
        let (dst,b)=self.root.parent(&backup,false)?;
        old.rewind()?;
        dst.install_reader(b,&old,0o644,Policy::New)?;
        stage.file.rewind()?;
        dir.install_reader(name,&stage.file,old.metadata()?.mode()&0o777,Policy::Replace(base))?;
        Ok(backup)
    }
    pub fn sidecar(&self,rel:&str,data:&[u8],prior:Option<&[u8]>)->Result<()>{
        let (dir,name)=self.checked(rel,false)?;
        if let Some(old)=prior{dir.install(name,data,0o644,Policy::Replace(&sha(old)))}
        else{dir.install(name,data,0o644,Policy::New)}
    }
    pub fn optional(&self,rel:&str,max:u64)->Result<Option<Vec<u8>>>{
        match self.read(rel,max){
            Err(e) if e.kind()==ErrorKind::NotFound=>Ok(None),
            r=>r.map(Some),
        }
    }
}

impl Hold<'_>{
    pub fn free(&self,rel:&str)->Result<bool>{
        match self.checked(rel,false){
            Ok((d,name))=>match d.unused(name,None){
                Ok(())=>Ok(true),
                Err(e) if e.kind()==ErrorKind::AlreadyExists=>Ok(false),
                Err(e)=>Err(e),
            },
            Err(e) if e.kind()==ErrorKind::NotFound=>Ok(true),
            Err(e)=>Err(e),
        }
    }
}

/// O_TMPFILE and O_DIRECTORY. The tool gets a file descriptor, never a temp name.
pub fn scratch()->Result<File>{
    OpenOptions::new().read(true).write(true).mode(0o600).custom_flags(0x410000).open(std::env::temp_dir())
}

const LOG:&str="ai-log.jsonl";
pub fn audit_reader(v:&Vault,spaces:&[PathBuf])->Result<File>{
    let journal=v.root.join(".notes-app");
    if spaces.iter().any(|p|journal.starts_with(p)||p.starts_with(&journal)){
        return Err(ErrorKind::PermissionDenied.into())
    }
    let dir=Dir::open(&v.root,v.root.clone())?.child(".notes-app",false,0o755)?;
    let f=regular(&dir.at(LOG)?)?;
    if f.metadata()?.nlink()!=1{return Err(ErrorKind::PermissionDenied.into())}
    Ok(f)
}
impl Hold<'_>{
    fn append_log(&self,line:&str)->Result<()>{
        use std::os::unix::fs::FileExt;
        let d=self.root.child(".notes-app",true,0o755)?;
        let p=d.at(LOG)?;
        if p.is_symlink(){return Err(Error::other("the AI log is a symlink"))}
        let mut file=change("log-open",||OpenOptions::new().append(true).read(true).create(true)
            .custom_flags(0x20800).mode(0o644).open(&p))?;
        let meta=file.metadata()?;
        if !meta.is_file()||meta.nlink()!=1{return Err(ErrorKind::PermissionDenied.into())}
        let mut buf=String::new();
        if meta.len()>0{
            let mut last=[0];
            file.read_exact_at(&mut last,meta.len()-1)?;
            if last!=*b"\n"{buf.push('\n')}
        }
        buf.push_str(line);buf.push('\n');
        let n=change("log-append",||file.write(buf.as_bytes()))?;
        if n!=buf.len(){return Err(ErrorKind::WriteZero.into())}
        sync(&file)?;sync(&d.file)
    }
    pub fn audited(&self,path:&str,data:&[u8],expected:Option<&str>,line:&str)->Result<()>{
        self.allowed(".notes-app")?;
        let (dir,name)=self.checked(path,expected.is_none())?;
        let (mode,policy)=if let Some(hash)=expected{
            let f=regular(&dir.at(name)?)?;
            (f.metadata()?.mode()&0o777,Policy::Replace(hash))
        }else{
            dir.unused(name,None)?;(0o644,Policy::New)
        };
        dir.publish(name,data,mode,policy,true,||self.append_log(line))
    }
}

