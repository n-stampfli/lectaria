//! Block, inline and core passes for the Lectaria markdown-it configuration.
use crate::{J, text::*};
use std::{collections::HashMap, sync::LazyLock};
pub mod mdurl;
mod block;
mod inline;
pub static DATA: LazyLock<J> =
    LazyLock::new(|| crate::loads(include_bytes!("data.json")).unwrap());
pub type Result<T> = std::result::Result<T, &'static str>;
type Refs = HashMap<String, (String, String)>;
const LIMIT: &str = "Markdown is too complex";
#[derive(Clone,Debug,Default)]
pub struct Token {
    pub kind: &'static str,
    pub tag: String,
    pub nest: i32,
    pub level: usize,
    pub map: Option<[usize; 2]>,
    pub attrs: J,
    pub content: String,
    pub markup: String,
    pub info: String,
    pub meta: J,
    pub block: bool,
    pub hidden: bool,
    pub kids: Vec<Token>,
}
impl Token {
    fn bytes(&self) -> usize {
        size_of::<Self>() + self.content.capacity() + self.tag.capacity()
            + self.info.capacity() + self.markup.capacity() + self.attrs.heap() + self.meta.heap()
    }
    fn new(kind: &'static str, tag: &str, nest: i32) -> Self {
        Self {
            kind,
            tag: tag.into(),
            nest,
            attrs: obj!(),
            meta: obj!(),
            ..Self::default()
        }
    }
    fn at(mut self, l: usize, a: usize, b: usize) -> Self {
        self.level = l;
        self.block = true;
        if b > a { self.map = Some([a, b]) }
        self
    }
    fn mark(mut self, s: &str) -> Self { self.markup = s.into(); self }
    fn body(mut self, s: &str) -> Self { self.content = s.into(); self }
    pub fn json(&self) -> J {
        J::List(vec![
            self.kind.into(),
            self.tag.as_str().into(),
            self.nest.into(),
            self.level.into(),
            self.map.map(Vec::from).into(),
            self.attrs.clone(),
            self.content.as_str().into(),
            self.markup.as_str().into(),
            self.info.as_str().into(),
            self.meta.clone(),
            self.block.into(),
            self.hidden.into(),
            self.kids.iter().map(Self::json).collect::<Vec<_>>().into()
        ])
    }
}
pub fn valid_tag(t: &str) -> bool {
    t.chars().any(|c| !digit(c) && !"_/-".contains(c))
}
pub fn tagchar(c: char) -> bool { word(c) || "/-".contains(c) }
pub fn wiki(s: &str) -> Option<(usize, J)> {
    let embed = s.starts_with('!');
    let rest = s.strip_prefix('!').unwrap_or(s).strip_prefix("[[")?;
    let n = rest.find(['[', ']', '\n'])?;
    if n == 0 || !rest[n..].starts_with("]]") { return None }
    let raw = rest[..n].replace("\\|", "|");
    let (t, a) = raw.split_once('|').unwrap_or((&raw, ""));
    let (target, h) = t.split_once('#').unwrap_or((t, ""));
    Some((n + 4 + usize::from(embed),
            obj!("embed"=>embed,"link"=>obj!("raw"=>raw.as_str(),"target"=>target.trim_matches(space),"heading"=>h.trim_matches(space),"alias"=>a.trim_matches(space)))))
}
fn callout(t: &str) -> Option<(J, String, &str)> {
    let (line, rest) = t.split_once('\n').unwrap_or((t, ""));
    let (ty, after) =
        line.trim_matches(space).strip_prefix("[!")?.split_once(']')?;
    let (ty, meta) = ty.split_once('|').unwrap_or((ty, ""));
    if ty.is_empty() || ty.contains(space) { return None }
    let ty = lower(ty);
    let (sign, title) =
        if after.starts_with(['+', '-']) {
            after.split_at(1)
        } else { ("", after) };
    if !title.is_empty() && !title.starts_with([' ', '\t']) { return None }
    let title = title.trim_matches(space);
    let title =
        if title.is_empty() {
            let mut chars = ty.chars();
            format!("{}{}",chars.next()?.to_uppercase(),chars.as_str())
        } else { title.into() };
    let family = DATA[0].get(&ty).map_or("note", J::s);
    Some((obj!("type"=>ty,"family"=>family,"fold"=>sign,"metadata"=>meta.trim_matches(space)),
            title, rest))
}
fn callouts(tokens: Vec<Token>) -> Vec<Token> {
    let mut out = vec![];
    let mut stack = vec![];
    let mut iter = tokens.into_iter().peekable();
    while let Some(t) = iter.next() {
        let l = t.level;
        if t.kind == "blockquote_open" &&
                iter.peek().is_some_and(|x| x.kind == "paragraph_open") {
            let p = iter.next().unwrap();
            let mut i = iter.next().unwrap();
            if let Some((m, title, rest)) = callout(&i.content) {
                let mut op = Token::new("callout_open", "div", 1).at(l, 0, 0);
                op.map = t.map;
                op.meta = m.clone();
                out.push(op);
                let mut a =
                    Token::new("callout_title_open", "div", 1).at(l + 1, 0, 0);
                a.meta = m.clone();
                out.push(a);
                let mut text = Token::new("inline", "", 0).body(&title);
                text.map = i.map;
                text.level = l + 2;
                out.push(text);
                let mut b =
                    Token::new("callout_title_close", "div",
                            -1).at(l + 1, 0, 0);
                b.meta = m.clone();
                out.push(b);
                out.push(Token::new("callout_content_open", "div",
                            1).at(l + 1, 0, 0));
                stack.push((l, m));
                if rest.trim_matches(space).is_empty() {
                    iter.next();
                } else { i.content = rest.into(); out.extend([p, i]) }
            } else { out.extend([t, p, i]) }
        } else if t.kind == "blockquote_close" &&
                stack.last().is_some_and(|x| x.0 == l) {
            out.push(Token::new("callout_content_close", "div",
                        -1).at(l + 1, 0, 0));
            let mut c = Token::new("callout_close", "div", -1).at(l, 0, 0);
            c.meta = stack.pop().unwrap().1;
            out.push(c)
        } else { out.push(t) }
    }
    out
}
fn task_marker(text:&str)->Option<char> {
    let a=text.strip_prefix('[')?.chars().next()?;
    if "[]\n".contains(a) {return None}
    let rest=text[1+a.len_utf8()..].strip_prefix(']')?;
    (rest.is_empty() || rest.starts_with([' ','\t'])).then_some(a)
}
fn finish(tokens: &mut [Token]) {
    let mut lists = [0; 24];
    for k in 0..tokens.len() {
        if matches!(tokens[k].kind,"bullet_list_open"|"ordered_list_open") {
            lists[tokens[k].level] = k
        }
        if k < 1 || tokens[k].kind != "inline" ||
                tokens[k - 1].kind != "paragraph_open" {
            continue
        }
        if k >= 2 && tokens[k - 2].kind == "list_item_open" &&
                    let Some(a) = task_marker(&tokens[k].content) {
            let marker = format!("[{a}]");
            if tokens[k].kids.first().is_some_and(|t|
                            t.kind == "text" && t.content.starts_with(&marker)) {
                let mut task = Token::new("task_checkbox", "input", 0);
                task.meta =
                    obj!("char"=>a.to_string(),"line"=>tokens[k-2].map.unwrap()[0]);
                tokens[k].kids[0].content.drain(..marker.len());
                tokens[k].kids.insert(0, task);
                tokens[k - 2].attrs =
                    obj!("class"=>if
                        a==' '{"task-list-item"}else{"task-list-item is-checked"},"data-task"=>a.to_string());
                tokens[lists[tokens[k - 2].level -
                                    1]].attrs.set("class", "contains-task-list")
            }
        }
        let mut kids =
            tokens[k].kids.iter().filter(|t|
                    t.kind != "text" ||
                        !t.content.trim_matches(space).is_empty());
        if let Some(t) = kids.next() && kids.next().is_none() &&
                    t.kind == "wikilink" && t.meta["embed"].yes() {
            let ext = lower(splitext(t.meta["link"]["target"].s()).1);
            if ext == ".md" || !(2..=6).contains(&ext.len()) ||
                    !ext[1..].bytes().all(|b| b.is_ascii_alphanumeric()) {
                tokens[k - 1].hidden = true;
                tokens[k + 1].hidden = true
            }
        }
    }
}
const TOKEN_MEMORY: usize = 32 << 20;
fn normalize(s:&str)->Result<std::borrow::Cow<'_,str>> {
    use std::borrow::Cow;
    // The temporary split of a very wide table must also fit.
    if s.split('\n').any(|line| line.bytes().filter(|&b|b==b'|').count()*size_of::<String>()>1<<20) {
        return Err(LIMIT)
    }
    if s.contains(['\r','\0']) {
        Ok(Cow::Owned(s.replace("\r\n","\n").replace('\r',"\n").replace('\0',"�")))
    } else { Ok(Cow::Borrowed(s)) }
}

fn complete(tokens:Vec<Token>,refs:&Refs)->Result<Vec<Token>> {
    let mut tokens=callouts(tokens);
    let held=tokens.iter().map(Token::bytes).sum();
    let mut remaining=TOKEN_MEMORY.checked_sub(held).ok_or(LIMIT)?;
    for t in tokens.iter_mut().filter(|x|x.kind=="inline") {
        t.kids=inline::parse(&t.content,refs,&mut remaining)?;
    }
    finish(&mut tokens);
    Ok(tokens)
}
pub fn parse(s:&str)->Result<Vec<Token>> {
    let mut refs=Refs::new();
    let mut tokens=vec![];
    block::parse(&normalize(s)?,&mut tokens,&mut refs,&mut block::Plan::default(),None)?;
    complete(tokens,&refs)
}

// A long run of independent lines can be emitted in smaller pieces.
// Keep possible multi-line spans together. Joining on LF preserves hard and
// soft breaks (including the whitespace consumed after a break).
fn lines_independent(s:&str)->bool {
    !s.contains(['`','[','\\']) && s.lines().all(|line| {
        ['*','_','~'].iter().all(|&mark| {
            let mut runs=line.split(|c|c!=mark).filter(|r|!r.is_empty());
            while let Some(open)=runs.next() {
                if runs.next()!=Some(open) {return false}
            }
            true
        })
    })
}
// Find safe inline boundaries in a run of adjacent wiki links. The
// whitespace between them cannot open a delimiter, reference or code span.
fn wiki_chunks(mut s:&str)->Option<Vec<&str>>{
    if !s.starts_with("[["){return None}
    let mut chunks=vec![];
    let mut n=0;
    while n<s.len(){
        let (len,_)=wiki(&s[n..])?;
        n+=len;
        n=s.len()-s[n..].trim_start_matches([' ','\t']).len();
        if n>=16384 || n==s.len(){
            chunks.push(&s[..n]);s=&s[n..];n=0;
        }
    }
    (chunks.len()>1).then_some(chunks)
}
fn emit(tokens:Vec<Token>,refs:&Refs,visit:&mut impl FnMut(&[Token])->Result<()>)->Result<()> {
    if !tokens.iter().any(|t| t.kind=="inline" && t.level==1 && t.content.len()>65536) {
        let batch=complete(tokens,refs)?;
        // A synthetic opener provides list context after a batch boundary.
        let start=usize::from(batch.first().is_some_and(|t|t.hidden && t.tag.ends_with('l')));
        return visit(&batch[start..])
    }
    let mut pending=vec![];
    for t in tokens {
        if t.kind=="inline" && t.level==1 && t.content.len()>65536 &&
            pending.last().is_some_and(|p:&Token|p.kind=="paragraph_open") &&
            let Some(chunks)=wiki_chunks(&t.content) {
            pending.push(Token::new("inline","",0));
            visit(&complete(std::mem::take(&mut pending),refs)?)?;
            for chunk in chunks {
                let mut bytes=TOKEN_MEMORY;
                visit(&inline::parse(chunk,refs,&mut bytes)?)?;
            }
        } else if t.kind=="inline" && t.level==1 && t.content.len()>65536 &&
            pending.last().is_some_and(|p:&Token|p.kind=="paragraph_open") &&
            t.content.contains('\n') && lines_independent(&t.content) {
            pending.push(Token::new("inline","",0));
            visit(&complete(std::mem::take(&mut pending),refs)?)?;
            let mut rest=t.content.as_str();
            while !rest.is_empty() {
                let start=rest.floor_char_boundary(32768);let end=rest.get(start..).and_then(|s|s.find('\n')).map_or(rest.len(),|i|start+1+i);
                let mut bytes=TOKEN_MEMORY;
                let kids=inline::parse(&rest[..end],refs,&mut bytes)?;
                visit(&kids)?;
                rest=rest[end..].trim_start_matches([' ','\t']);
            }
        } else {pending.push(t)}
    }
    visit(&complete(pending,refs)?)
}

// Full token lists remain available to callers. Scans and previews use bounded
// batches. Pass one collects references and list properties, pass two
// emits finished blocks into the same renderer environment.
pub fn batches(s:&str,mut visit:impl FnMut(&[Token])->Result<()>)->Result<()> {
    if s.len()<8192 {return visit(&parse(s)?)}
    let normalized=normalize(s)?;
    let mut plan=block::Plan::default();
    let mut refs=Refs::new();
    let mut tokens=vec![];
    block::parse(&normalized,&mut tokens,&mut refs,&mut plan,Some(&mut |_|Ok(())))?;
    plan.replay=true;
    block::parse(&normalized,&mut tokens,&mut Refs::new(),&mut plan,
        Some(&mut |chunk|emit(chunk,&refs,&mut visit)))
}
pub use block::{fence,heading};
