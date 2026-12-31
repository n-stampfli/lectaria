use super::*;
use Token as T;

fn entity(s: &str, literal_invalid: bool) -> Option<(usize, String)> {
    let n = s.as_bytes().iter().take(34).position(|&b| b == b';')?;
    let body = s.get(1..n)?;
    let val =
        if let Some(v) = body.strip_prefix('#') {
            let (radix, digits) =
                if v.starts_with(['x', 'X']) {
                    (16, &v[1..])
                } else { (10, v) };
            if v.len() > 7 || digits.starts_with('+') { return None }
            let cp = u32::from_str_radix(digits, radix).ok()?;
            let valid =
                !matches!(cp,0..=8|11|14..=31|127..=159|0xfdd0..=0xfdef) &&
                    cp & 0xffff < 0xfffe;
            if literal_invalid && (!valid || char::from_u32(cp).is_none()) {
                return None
            }
            if valid {
                    char::from_u32(cp).unwrap_or('�')
                } else { '�' }.to_string()
        } else { DATA[2].get(body)?.s().into() };
    Some((n + 1, val))
}
fn unescape(mut s: &str) -> String {
    let mut out = String::new();
    while let Some(i) = s.find(['\\', '&']) {
        out.push_str(&s[..i]);
        s = &s[i..];
        if s.starts_with('&') && let Some((n, text)) = entity(s,true) {
            out.push_str(&text);
            s = &s[n..];
            continue
        }
        if s.starts_with('\\') &&
                s.as_bytes().get(1).is_some_and(u8::is_ascii_punctuation) {
            s = &s[1..]
        }
        out.push(s.as_bytes()[0] as char);
        s = &s[1..]
    }
    out + s
}
fn label(s: &str) -> String {
    lower(&s.split(space).filter(|x|
                                !x.is_empty()).collect::<Vec<_>>().join(" ")).to_uppercase()
}
fn destination(s: &str) -> Option<(String, &str)> {
    let quoted = s.starts_with('<');
    let mut escaped = false;
    let mut level = 0;
    for (i, c) in s.char_indices().skip(usize::from(quoted)) {
        if escaped { escaped = false; continue }
        if c == '\\' {
            if !quoted && s[i+1..].starts_with(' ') {
                if i==0 || level!=0 {return None}
                return Some((mdurl::normalize(&unescape(&s[..i]))?,&s[i..]))
            }
            escaped = true; continue
        }
        if quoted {
            if c == '>' {
                return Some((mdurl::normalize(&unescape(&s[1..i]))?,
                            &s[i + 1..]))
            }
            if matches!(c,'<'|'\n') { return None }
        } else {
            if c <= ' ' || c == '\x7f' || c == ')' && level == 0 {
                return (level ==
                                    0).then(||
                                (mdurl::normalize(&unescape(&s[..i])),
                                    &s[i..])).and_then(|(a, b)| Some((a?, b)))
            }
            if c == '(' {
                level += 1;
                if level > 32 { return None }
            } else if c == ')' { level -= 1 }
        }
    }
    if quoted || level != 0 { return None }
    Some((mdurl::normalize(&unescape(s))?, ""))
}
fn title(s: &str) -> Option<(String, &str)> {
    let c =
        match s.chars().next()? {
            c @ ('"' | '\'') => c,
            '(' => ')',
            _ => return None,
        };
    let mut escaped = false;
    for (i, x) in s.char_indices().skip(1) {
        if !escaped && x == c {
            return Some((unescape(&s[1..i]), &s[i + 1..]))
        }
        if !escaped && c == ')' && x == '(' { return None }
        escaped = !escaped && x == '\\';
    }
    None
}
fn trim(s: &str) -> &str { s.trim_start_matches([' ', '\t', '\n']) }
// Parse one reference definition without copying the remainder of the
// paragraph for each candidate. The label and title can span lines.
pub fn reference(src:&str) -> Option<(String,String,String,usize)> {
    let s=src.strip_prefix('[')?;
    let mut chars=s.char_indices();
    let (id,after)=loop {
        let (i,c)=chars.next()?;
        match c {
            '['=>return None,
            ']'=>break (label(&s[..i]),s[i+1..].strip_prefix(':')?),
            '\\'=>{chars.next()?;}
            _=>{}
        }
    };
    if id.is_empty(){return None}
    let input=trim(after);
    let (url,rest)=destination(input)?;
    if rest.len()==input.len(){return None}
    let clean=|s:&str|s.trim_start_matches([' ','\t']).is_empty() ||
        s.trim_start_matches([' ','\t']).starts_with('\n');
    let candidate=trim(rest);
    let (caption,end)=if candidate!=rest && let Some((text,end))=title(candidate)
        && clean(end) {(text,end)} else if clean(rest) {(String::new(),rest)} else {return None};
    let used=1+src[..src.len()-input.len()].matches('\n').count()
        +rest[..rest.len()-end.len()].matches('\n').count();
    Some((id,url,caption,used))
}

fn link_tail<'a>(src: &'a str, text: &str, refs: &Refs, state:&mut Scan,depth:usize)
    -> Option<(String, String, &'a str)> {
    if src.strip_prefix('(').is_some_and(|p|trim(p).is_empty()) {return None}
    if let Some(p) = src.strip_prefix('(') &&
            let Some((url, r)) = destination(trim(p)) {
        let mut rest = trim(r);
        let mut t = String::new();
        if r != rest && let Some((v, p)) = title(rest) {
            t = v;
            rest = trim(p)
        }
        if let Some(after) = rest.strip_prefix(')') {
            return Some((url, t, after))
        }
    }
    if refs.is_empty() { return None }
    let (id, rest) =
        src.strip_prefix('[').and_then(|x| {
            let i = label_end(x,false,state,refs,depth+1)?;
            Some((&x[..i], &x[i + 1..]))
        }).unwrap_or(("", src));
    let (url, t) = refs.get(&label(if id.is_empty() { text } else { id }))?;
    Some((url.clone(), t.clone(), rest))
}
// Validation and emission share the backtick cache. A failed search
// remembers which lengths were actually encountered while looking ahead.
#[derive(Default)]
struct Scan {
    scanned:bool,
    last:HashMap<usize,usize>,
    skipped:HashMap<usize,usize>,
    work:usize,
}
impl Scan {
    fn backtick(&mut self,s:&str,n:usize)->Option<(usize,usize)> {
        // All slices in an inline pass point into the same immutable input.
        let start=s.as_ptr() as usize;
        if self.scanned && self.last.get(&n).copied().unwrap_or(0)<=start {return None}
        let mut off=n;
        while let Some(i)=s[off..].find('`') {
            let at=off+i;
            off=s.len()-s[at..].trim_start_matches('`').len();
            self.work+=1;
            if self.work>10_000_000 {return None}
            if off-at==n {return Some((at,off))}
            self.last.insert(off-at,start+at);
        }
        self.scanned=true;
        None
    }
}

// Silent inline rules consume a whole token before the bracket depth changes.
fn label_end(mut s:&str,disable_nested:bool,state:&mut Scan,refs:&Refs,depth:usize)->Option<usize> {
    if depth>=20 {return None}
    let len=s.len();
    let mut nesting=0;
    while !s.is_empty() && len-s.len()<=32768 {
        state.work+=1;
        if state.work>10_000_000 {return None}
        let c=s.chars().next()?;
        let mut skip=c.len_utf8();
        match c {
            '\\' => skip+=s[1..].chars().next()?.len_utf8(),
            '`' => {
                let width=s.len()-s.trim_start_matches('`').len();
                let start=s.as_ptr() as usize;
                if let Some(&n)=state.skipped.get(&start) {skip=n}
                else {
                    skip=state.backtick(s,width).map_or(width,|(_,b)|b);
                    if state.skipped.len()<100000 {state.skipped.insert(start,skip);}
                }
            }
            '<' => if let Some((n,_,_))=autolink(&s[1..]) {skip=n},
            '[' | '!' => {
                let start=s.as_ptr() as usize;
                if let Some(&n)=state.skipped.get(&start) {
                    skip=n;
                } else {
                    if let Some((size,_))=wiki(s) {skip=size}
                    else if let Some(text)=s.strip_prefix(if c=='[' {"["} else {"!["})
                        && let Some(i)=label_end(text,c=='[',state,refs,depth+1)
                        && let Some((_,_,tail))=link_tail(&text[i+1..],&text[..i],refs,state,depth+1) {
                        skip=s.len()-tail.len();
                    }
                    if state.skipped.len()<100000 {state.skipped.insert(start,skip);}
                }
                if c=='[' {
                    if skip==1 {nesting+=1}
                    else if disable_nested {return None}
                }
            }
            ']' if nesting==0 => return Some(len-s.len()),
            ']' => nesting-=1,
            _=>(),
        }
        s=&s[skip..]
    }
    None
}
fn autolink(s: &str) -> Option<(usize, String, String)> {
    let i = s.find(['>', '<'])?;
    if !s[i..].starts_with('>') { return None }
    let u = &s[..i];
    let url =
        if let Some((scheme, _)) = u.split_once(':') &&
                            (2..=32).contains(&scheme.len()) &&
                        scheme.as_bytes()[0].is_ascii_alphabetic() &&
                    scheme.bytes().all(|b|
                            b.is_ascii_alphanumeric() || b"+.-".contains(&b)) &&
                !u.chars().any(|c| c <= ' ') {
            u.to_string()
        } else {
            let (name, domain) = u.split_once('@')?;
            if name.is_empty() ||
                        !name.bytes().all(|b|
                                    b.is_ascii_alphanumeric() ||
                                        b".!#$%&'*+/=?^_`{|}~-".contains(&b)) ||
                    !domain.split('.').all(|d|
                                (1..=63).contains(&d.len()) && !d.starts_with('-') &&
                                        !d.ends_with('-') &&
                                    d.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')) {
                return None
            }
            format!("mailto:{u}")
        };
    Some((i + 2, mdurl::normalize(&url)?, mdurl::display(u.trim_matches(space))))
}
struct Delim {
    c: char,
    index: usize,
    start: usize,
    len: usize,
    open: bool,
    close: bool,
}
fn balance(out: &mut [T], ds: Vec<Delim>) -> Result<()> {
    let mut stack: Vec<Delim> = vec![];
    let mut pairs = vec![];
    let mut work = 0;
    for d in ds {
        let mut matched = false;
        if d.close {
            for i in (0..stack.len()).rev() {
                work += 1;
                if work > 1_000_000 { return Err(LIMIT) }
                let a = &stack[i];
                if a.c != d.c || a.start == d.start { continue }
                if d.c != '~' && (d.open || a.close) &&
                            (a.len + d.len).is_multiple_of(3) &&
                        !(a.len.is_multiple_of(3) && d.len.is_multiple_of(3)) {
                    continue
                }
                pairs.push((a.index, d.index, d.c));
                stack.truncate(i);
                matched = true;
                break
            }
        }
        if d.open && !matched { stack.push(d) }
    }
    let mut i = 0;
    while i < pairs.len() {
        let (a, b, c) = pairs[i];
        let (open, close, tag, m) =
            if c == '~' {
                ("s_open", "s_close", "s", "~~".into())
            } else if a > 0 && pairs.get(i + 1) == Some(&(a - 1, b + 1, c)) {
                i += 1;
                out[a - 1].content.clear();
                out[b + 1].content.clear();
                ("strong_open", "strong_close", "strong",
                    c.to_string().repeat(2))
            } else { ("em_open", "em_close", "em", c.to_string()) };
        out[a] = T::new(open, tag, 1).mark(&m);
        out[b] = T::new(close, tag, -1).mark(&m);
        i += 1
    }
    // An odd tilde belongs after all adjacent closing pairs.
    for i in 0..out.len() {
        if out[i].kind == "text" && out[i].content == "~" {
            let mut j = i;
            while j + 1 < out.len() && out[j + 1].kind == "s_close" { j += 1 }
            out.swap(i, j)
        }
    }
    Ok(())
}
fn plain(s: &str) -> T { T::new("text", "", 0).body(s) }
pub fn parse(src:&str,refs:&Refs,remaining:&mut usize)->Result<Vec<T>> {
    tokenize(src,refs,0,remaining,false,&mut Scan::default())
}
fn tokenize(src: &str, refs: &Refs, depth: usize, remaining: &mut usize, image:bool,state:&mut Scan)
    -> Result<Vec<T>> {
    if depth >= 20 { return Ok(vec![plain(src)]) }
    if src.bytes().all(|x| x == 91) {
        return Ok(if src.is_empty() { vec![] } else { vec![plain(src)] })
    }
    let mut out = vec![];
    let mut ds = vec![];
    let mut pending = String::new();
    let mut s = src;
    let mut work = 0;
    while !s.is_empty() {
        if state.work>10_000_000 || out.len()*size_of::<T>() > *remaining { return Err(LIMIT) }
        let c = s.chars().next().unwrap();
        let pos = src.len() - s.len();
        let prev = src[..pos].chars().next_back().unwrap_or(if depth>0 && !image {'['} else {' '});
        let mut flush =
            |out: &mut Vec<T>|
                {
                    if !pending.is_empty() {
                        let mut t = T::new("text", "", 0);
                        t.content = std::mem::take(&mut pending);
                        out.push(t)
                    }
                };
        match c {
            '#' if space(prev) => {
                let raw = &s[1..];
                let n = raw.find(|x| !tagchar(x)).unwrap_or(raw.len());
                let name = raw[..n].trim_end_matches('/');
                if valid_tag(name) {
                    flush(&mut out);
                    let mut t =
                        T::new("tag", "a", 0).body(&s[..1 + name.len()]);
                    t.meta = obj!("name"=>name);
                    out.push(t);
                    s = &s[1 + name.len()..];
                    continue
                }
            }
            '\n' => {
                let hard = pending.ends_with("  ");
                pending.truncate(pending.trim_end_matches(' ').len());
                if !pending.is_empty() {
                    out.push(plain(&pending));
                    pending.clear()
                }
                out.push(T::new(if hard { "hardbreak" } else { "softbreak" },
                        "br", 0));
                s = s[1..].trim_start_matches([' ', '\t']);
                continue
            }
            '\\' if s.len() > 1 => {
                flush(&mut out);
                let next = s[1..].chars().next().unwrap();
                let n = 1 + next.len_utf8();
                if next == '\n' {
                    out.push(T::new("hardbreak", "br", 0));
                    s = s[n..].trim_start_matches([' ', '\t'])
                } else {
                    let mut t =
                        plain(&s[usize::from(next.is_ascii_punctuation())..n]).mark(&s[..n]);
                    if image { t.kind="text_special" }
                    t.info = "escape".into();
                    out.push(t);
                    s = &s[n..]
                }
                continue
            }
            '&' =>
                if let Some((n, value)) = entity(s,false) {
                    flush(&mut out);
                    let mut t = plain(&value).mark(&s[..n]);
                    if image { t.kind="text_special" }
                    t.info = "entity".into();
                    out.push(t);
                    s = &s[n..];
                    continue
                },
            '`' => {
                let n = s.len() - s.trim_start_matches('`').len();
                if let Some((at,end))=state.backtick(s,n) {
                    flush(&mut out);
                    let v=s[n..at].replace('\n'," ");
                    let code=if v.starts_with(' ') && v.ends_with(' ') && !v.trim_matches(space).is_empty() {
                        &v[1..v.len()-1]
                    } else {&v};
                    out.push(T::new("code_inline","code",0).mark(&s[..n]).body(code));
                    s=&s[end..];
                }
                if src.len() - s.len() == pos {
                    pending.push_str(&s[..n]);
                    s = &s[n..]
                }
                continue
            }
            '*' | '_' | '~' => {
                let n = s.len() - s.trim_start_matches(c).len();
                let next = s[n..].chars().next().unwrap_or(' ');
                let punct =
                    |x: char|
                        x.is_ascii_punctuation() || DATA[3].s().contains(x);
                let white = |x: char| DATA[4].s().contains(x);
                let left =
                    !white(next) &&
                        (!punct(next) || white(prev) || punct(prev));
                let right =
                    !white(prev) &&
                        (!punct(prev) || white(next) || punct(next));
                let open = left && (c != '_' || !right || punct(prev));
                let close = right && (c != '_' || !left || punct(next));
                if (!open && !close) || n*size_of::<T>() > *remaining {
                    pending.push_str(&s[..n]);
                    s = &s[n..];
                    continue
                }
                flush(&mut out);
                let width = if c == '~' { 2 } else { 1 };
                let mut start = n % width;
                if start == 1 { out.push(plain("~")) }
                while start < n {
                    ds.push(Delim {
                            c,
                            index: out.len(),
                            start: pos,
                            len: n,
                            open,
                            close,
                        });
                    out.push(plain(&s[..width]));
                    start += width
                }
                s = &s[n..];
                continue
            }
            '[' | '!' => {
                if let Some((n, m)) = wiki(s) {
                    flush(&mut out);
                    let mut t = T::new("wikilink", "", 0).body(&s[..n]);
                    t.meta = m;
                    out.push(t);
                    s = &s[n..];
                    continue
                }
                let img = c == '!';
                let pre = if img { "![" } else { "[" };
                if let Some(after) = s.strip_prefix(pre) &&
                        let Some(i) = label_end(after,!img,state,refs,depth) {
                    let text = &after[..i];
                    work += i;
                    if work > 10_000_000 { return Err(LIMIT) }
                    if let Some((url, title, tail)) =
                            link_tail(&after[i + 1..], text, refs,state,depth) {
                        let kids = if img {
                            tokenize(text,refs,depth+1,remaining,true,&mut Scan::default())?
                        } else {tokenize(text,refs,depth+1,remaining,image,state)?};
                        {
                            flush(&mut out);
                            let mut t =
                                if img {
                                    T::new("image", "img", 0).body(text)
                                } else { T::new("link_open", "a", 1) };
                            t.attrs =
                                if img {
                                    obj!("src"=>url,"alt"=>"")
                                } else { obj!("href"=>url) };
                            if !title.is_empty() { t.attrs.set("title", title) }
                            if img {
                                t.kids = kids;
                                out.push(t)
                            } else {
                                out.push(t);
                                out.extend(kids);
                                out.push(T::new("link_close", "a", -1))
                            }
                            s = tail;
                            continue
                        }
                    }
                }
            }
            '<' =>
                if let Some((n, url, text)) = autolink(&s[1..]) {
                    flush(&mut out);
                    let mut a = T::new("link_open", "a", 1).mark("autolink");
                    a.info = "auto".into();
                    a.attrs = obj!("href"=>url);
                    let mut b = T::new("link_close", "a", -1).mark("autolink");
                    b.info = "auto".into();
                    out.extend([a, plain(&text), b]);
                    s = &s[n..];
                    continue
                },
            _ => (),
        }
        pending.push(c);
        s = &s[c.len_utf8()..]
    }
    if !pending.is_empty() { out.push(plain(&pending)) }
    balance(&mut out, ds)?;
    let mut level=0;
    for t in &mut out {
        if t.nest<0 {level-=1}
        t.level=level;
        if t.nest>0 {level+=1}
    }
    out.dedup_by(|next,prev| {
        if next.kind=="text" && prev.kind=="text" {
            prev.content.push_str(&next.content);
            true
        } else {false}
    });
    out.shrink_to_fit();
    *remaining = remaining.checked_sub(out.iter().map(T::bytes).sum()).ok_or(LIMIT)?;
    Ok(out)
}
