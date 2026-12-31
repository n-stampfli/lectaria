use crate::{text::*, J};
use std::{
    fs::{self, File, OpenOptions},
    io::Read, path::{Path, PathBuf},
    os::{fd::AsRawFd, unix::fs::OpenOptionsExt},
    collections::HashMap,
};
pub type Result<T> = std::result::Result<T, String>;
pub fn kind(name: &str) -> &'static str {
    let s = lower(name);
    if s.contains(".sync-conflict-") {
        "conflict"
    } else if s.ends_with(".excalidraw.md") {
        "drawing"
    } else if s.ends_with(".md") {
        "note"
    } else if s.ends_with(".canvas") { "canvas" } else { "file" }
}
pub fn patterns(s: &str) -> Vec<String> {
    s.split(',').map(|p|
                        p.trim_matches(space).trim_matches('/')).filter(|p|
                    !p.is_empty()).map(String::from).collect()
}
#[derive(Ord,PartialOrd,Eq,PartialEq)]
pub(crate) enum Part { Num(usize, String), Text(String), }
pub(crate) fn natural(s: &str) -> (Vec<Part>, String) {
    let mut v = vec![];
    for c in nfd(&fold(s)).chars().filter(|&c| combining(c) == 0) {
        if let Some(d) = decimal(c) {
            if !matches!(v.last(),Some(Part::Num(..))) {
                v.push(Part::Num(0, String::new()))
            }
            if let Some(Part::Num(n, t)) = v.last_mut() && (d != 0 || *n > 0)
                {
                *n += 1;
                t.push(char::from_digit(d, 10).unwrap())
            }
        } else if let Some(Part::Text(t)) = v.last_mut() {
            t.push(c)
        } else { v.push(Part::Text(c.to_string())) }
    }
    (v, key(s))
}
#[derive(Clone)]
pub struct Vault {
    pub root: PathBuf,
    pub ignore: Vec<String>,
}
impl Vault {
    pub fn new(root: &Path, patterns: &[String]) -> Result<Self> {
        if !root.is_dir() {
            return Err(format!("VAULT_DIR is not a directory: {}",root.display()))
        }
        Ok(Self {
                root: root.canonicalize().map_err(|e| e.to_string())?,
                ignore: patterns.iter().map(|x| nfc(x)).collect(),
            })
    }
    pub fn ignored(&self, s: &str) -> bool {
        if self.ignore.is_empty() { return false }
        let s = nfc(s);
        self.ignore.iter().any(|p|
                s.split('/').any(|x| fnmatch(x, p)) ||
                        s.match_indices('/').any(|(i, _)| fnmatch(&s[..i], p)) ||
                    fnmatch(&s, p))
    }
    pub fn normalize<'a>(&self, s: &'a str) -> Result<&'a str> {
        if s.is_empty() || s.contains(['\0', '\\']) {
            return Err("bad path".into())
        }
        if s.starts_with('/') { return Err("absolute path".into()) }
        for x in s.split('/') {
            if matches!(x,""|"."|"..") {
                return Err("bad path component".into())
            }
            if x.starts_with('.') { return Err("hidden path".into()) }
        }
        if self.ignored(s) { return Err("ignored path".into()) }
        Ok(s)
    }
    fn check(&self, p: &Path) -> Result<()> {
        let rel = p.strip_prefix(&self.root).map_err(|_| "outside vault")?;
        if !rel.as_os_str().is_empty() {
            self.normalize(rel.to_str().ok_or("bad path")?)?;
        }
        Ok(())
    }
    pub fn resolve(&self, s: &str) -> Result<PathBuf> {
        let path = self.root.join(self.normalize(s)?);
        let real = realpath(&path);
        self.check(&real)?;
        if !real.exists() { return Err("not found".into()) }
        Ok(real)
    }
    // Verify the kernel's opened object, not just an earlier canonical name.
    // Once verified the descriptor stays pinned even if the link changes.
    pub fn open(&self, s: &str) -> Result<File> {
        self.open_named(s).map(|x| x.0)
    }
    pub fn open_named(&self, s: &str) -> Result<(File, String)> {
        let attempt=|retry:bool| {
            let p=self.resolve(s)?;
            let f=checked_open(&self.root,&p)?;
            let actual=descriptor(&f)?;
            if actual!=p {
                // Linux appends this suffix to an unlinked open file. Only
                // accept it on retry and for the exact previously checked path.
                let mut removed=p.as_os_str().to_os_string();
                removed.push(" (deleted)");
                if !retry || actual.as_os_str()!=removed {
                    return Err("file changed during open".into())
                }
            }
            Ok((f,basename(s).to_owned()))
        };
        attempt(false).or_else(|_|attempt(true))
    }
    // Only for names already normalized by walk_checked. O_PATH pins the
    // inode without reading it. Revalidate any redirected descriptor.
    pub(crate) fn listed_stat(&self,s:&str)->Result<fs::Metadata>{
        let p=self.root.join(s);
        let f=OpenOptions::new().read(true).custom_flags(0x200000).open(&p).map_err(|_|"not found")?;
        let actual=descriptor(&f)?;
        if actual!=p {self.check(&actual)?;}
        f.metadata().map_err(|_|"not found".into())
    }
    pub fn stat(&self, s: &str) -> Result<fs::Metadata> {
        self.open(s)?.metadata().map_err(|e| e.to_string())
    }
    pub fn read_text(&self, s: &str) -> Result<String> {
        Self::read_opened(self.open(s)?)
    }
    pub fn read_opened(f:File)->Result<String> {
        let mut bytes = vec![];
        f.take(16 * 1024 * 1024 +
                            1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
        if bytes.len() > 16 * 1024 * 1024 {
            return Err("file too large".into())
        }
        Ok(String::from_utf8_lossy(&bytes).replace("\r\n",
                    "\n").replace('\r', "\n"))
    }
    pub fn walk_files(&self) -> Vec<String> {
        self.walk_checked().0
    }
    pub fn walk_checked(&self)->(Vec<String>,Option<String>){
        let mut failure=None;
        let mut stack = vec![String::new()];
        let mut files = vec![];
        while let Some(dir) = stack.pop() {
            let p = self.root.join(&dir);
            let Ok(d) = checked_open(&self.root, &p) else {failure=Some(dir.clone());continue};
            if descriptor(&d).as_ref() != Ok(&p) {failure=Some(dir.clone());continue}
            let Ok(items) = fs::read_dir(fd_path(&d)) else {failure=Some(dir.clone());continue};
            for entry in items {
                let Ok(e)=entry else {failure=Some(dir.clone());continue};
                let Ok(name) = e.file_name().into_string() else { continue };
                let s = join(&dir, &name);
                if self.normalize(&s).is_err() { continue }
                let Ok(t)=e.file_type() else {failure=Some(dir.clone());continue};
                if t.is_dir() {
                    stack.push(s)
                } else if t.is_file() ||
                        t.is_symlink() && self.stat(&s).is_ok_and(|m| m.is_file()) {
                    files.push(s)
                }
            }
        }
        files.sort_by_cached_key(|s| natural(s));
        (files,failure)
    }
    pub fn tree(&self, files: Option<&[String]>, attachments: bool) -> J {
        #[derive(Default)]
        struct Node {
            order:usize,
            kids: HashMap<String, Node>,
            notes: usize,
            file: bool,
        }
        impl Node {
            fn dump(self, name: &str, path: &str) -> J {
                if self.file {
                    return obj!("name"=>name,"path"=>path,"type"=>kind(name))
                }
                let mut kids: Vec<_> = self.kids.into_iter().collect();
                kids.sort_by_cached_key(|(s, n)|
                        (if n.file && kind(s) != "file" {
                                0
                            } else if n.notes > 0 { 1 } else { 2 }, natural(s),n.order));
                obj!("name"=>name,"path"=>path,"type"=>"dir","notes"=>self.notes,"children"=>kids.into_iter().map(|(s,n)|n.dump(&s,&join(path,&s))).collect::<Vec<_>>())
            }
        }
        let owned;
        let files =
            if let Some(f) = files {
                f
            } else { owned = self.walk_files(); &owned };
        let mut root = Node::default();
        for (order,f) in files.iter().enumerate() {
            let k = kind(f);
            if k == "file" && !attachments || f.matches('/').count() > 128 {
                continue
            }
            let mut n = &mut root;
            for part in f.split('/') {
                if matches!(k,"note"|"drawing"|"canvas") { n.notes += 1 }
                n = n.kids.entry(part.into()).or_insert_with(||Node{order,..Node::default()})
            }
            n.file = true
        }
        root.dump("", "")
    }
}
/// Reuse a verified directory descriptor while visiting consecutive names
/// from walk_checked. No client-supplied string may bypass normalize here.
#[derive(Default)]
pub(crate) struct ListedDir(Option<(String,File,PathBuf)>);
impl ListedDir {
    pub fn stat(&mut self,vault:&Vault,path:&str)->Result<fs::Metadata>{
        let (dir,name)=path.rsplit_once('/').unwrap_or(("",path));
        if self.0.as_ref().is_none_or(|x|x.0!=dir) {
            let p=vault.root.join(dir);
            let f=checked_open(&vault.root,&p)?;
            if descriptor(&f)?!=p{return Err("file changed during open".into())}
            let pinned=PathBuf::from(fd_path(&f));
            self.0=Some((dir.into(),f,pinned));
        }
        let (_,_,pinned)=self.0.as_ref().unwrap();
        let meta=fs::symlink_metadata(pinned.join(name)).map_err(|_|"not found")?;
        if meta.is_symlink(){vault.stat(path)}else{Ok(meta)}
    }
}
fn fd_path(f: &File) -> String { format!("/proc/self/fd/{}",f.as_raw_fd()) }
fn descriptor(f: &File) -> Result<PathBuf> {
    fs::read_link(fd_path(f)).map_err(|e| e.to_string())
}
pub fn checked_open(root: &Path, path: &Path) -> Result<File> {
    // Linux O_NOFOLLOW | O_NONBLOCK, including FIFOs swapped for attachments.
    let f =
        OpenOptions::new().read(true).custom_flags(0x20000 |
                            0x800).open(path).map_err(|_| "not found")?;
    if !descriptor(&f)?.starts_with(root) {
        return Err("outside vault".into())
    }
    Ok(f)
}
pub fn realpath(p: &Path) -> PathBuf {
    let path =
        if p.is_absolute() {
            p.to_owned()
        } else { std::env::current_dir().unwrap_or_default().join(p) };
    if let Ok(x) = path.canonicalize() { return x }
    let mut out = PathBuf::new();
    for c in path.components() {
        if c == std::path::Component::ParentDir { out.pop(); continue }
        out.push(c);
        if let Ok(p) = out.canonicalize() { out = p }
    }
    out
}
#[derive(Default)]
pub struct Resolver {
    paths: HashMap<String, String>,
    names: HashMap<String, Vec<String>>,
}
impl Resolver {
    pub fn new(files: &[String]) -> Self {
        let mut r = Self::default();
        for f in files {
            let k = key(f);
            r.names.entry(basename(&k).into()).or_default().push(f.clone());
            r.paths.entry(k).or_insert_with(|| f.clone());
        }
        r
    }
    pub fn lookup(&self, s: &str) -> Option<&str> {
        self.paths.get(&key(s)).map(String::as_str)
    }
    pub fn resolve(&self, target: &str, source: &str) -> Option<&str> {
        let t = target.trim_matches(space).trim_matches('/');
        if t.is_empty() { return None }
        let ext = splitext(t).1;
        let src = dirname(source);
        let mut candidates = vec![];
        if !ext.is_empty() && !ext.contains(' ') {
            candidates.push(t.to_string())
        }
        if !lower(t).ends_with(".md") { candidates.push(format!("{t}.md")) }
        for cand in candidates {
            let ck = key(&cand);
            if let Some(f) = self.paths.get(&ck) { return Some(f) }
            if !src.is_empty() {
                let r = normpath(&join(src, &cand));
                if !r.starts_with("..") && let Some(f) = self.lookup(&r) {
                    return Some(f)
                }
            }
            let suffix = format!("/{ck}");
            if let Some(list) = self.names.get(basename(&ck)) &&
                    let Some(f) =
                        list.iter().filter(|f|
                                    key(f).ends_with(&suffix)).min_by_key(|f|
                                (dirname(f) != src, f.matches('/').count(),
                                    f.chars().count(), key(f))) {
                return Some(f)
            }
        }
        None
    }
}
