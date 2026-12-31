//! Obsidian reading view and link extraction. Rendering and scans share tokens.
use crate::{
    md::{self, Token, Result},
    text::*, url::urlsplit, vault::{Resolver, Vault},
    J,
};
use std::collections::{BTreeMap, BTreeSet, HashMap};
pub fn frontmatter(text: &str) -> (&str, &str) {
    let s = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut lines = s.split_inclusive('\n');
    let delim =
        |s: &str| s.trim_end_matches([' ', '\t', '\r', '\n']) == "---";
    if let Some(first) = lines.next() && delim(first) && first.ends_with('\n')
        {
        let mut pos = first.len();
        for x in lines {
            if delim(x) {
                return (s[first.len()..pos].trim_end_matches(['\r', '\n']),
                        &s[pos + x.len()..])
            }
            pos += x.len()
        }
    }
    ("", s)
}
fn image(path: &str) -> bool {
    matches!(lower(splitext(path).1).as_str(),".png"|".jpg"|".jpeg"|".gif"|".webp"|".svg"|".bmp"|".avif")
}
pub fn code_ranges(line:&str)->Vec<(usize,usize)> {
    let mut ranges=Vec::new();
    let mut pos=0;
    while let Some(offset)=line[pos..].find('`') {
        let a=pos+offset;
        let b=line.len()-line[a..].trim_start_matches('`').len();
        let n=b-a;
        if let Some(j)=line[b..].find('`') &&
            line[b+j..].starts_with(&line[a..b]) {
            pos=b+j+n;
            ranges.push((a,pos));
        } else {
            pos=a+n/2*2;
            if pos>a {ranges.push((a,pos))} else {pos=b}
        }
    }
    ranges
}
fn spaced(s:&str)->String {
    let mut out=String::new();
    let mut prev=0;
    for (a,b) in code_ranges(s) {
        out.push_str(&spaced_plain(&s[prev..a]));
        out.push_str(&s[a..b]);
        prev=b;
    }
    out+&spaced_plain(&s[prev..])
}
fn spaced_plain(mut s: &str) -> String {
    let mut out = String::new();
    let mut skip_images_until = s.len();
    while let Some(i) = s.find(['!', '`']) {
        out.push_str(&s[..i]);
        s = &s[i..];
        if s.starts_with('`') {
            let n = s.len() - s.trim_start_matches('`').len();
            if let Some(j) = s[n..].find('`') &&
                    s[n + j..].starts_with(&s[..n]) {
                out.push_str(&s[..2 * n + j]);
                s = &s[2 * n + j..];
                continue
            }
            out.push_str(&s[..n]);
            s = &s[n..];
            continue
        }
        if s.len() <= skip_images_until && s.starts_with("![") {
            // Every nested opener before this bracket shares its destination.
            let j = s.find(']').unwrap_or(s.len());
            skip_images_until = s.len() - j;
            if s[j..].starts_with("](") {
            let rest = &s[j + 2..];
            if let Some(k) = rest.find(['(', ')', '<', '>', '\n']) &&
                            rest[k..].starts_with(')') && rest[..k].contains(' ') &&
                    image(&rest[..k]) {
                out.push_str(&s[..j + 2]);
                out.push('<');
                out.push_str(&rest[..k]);
                out.push_str(">)");
                s = &rest[k + 1..];
                continue
            }
        }
        }
        out.push('!');
        s = &s[1..]
    }
    out + s
}
fn fenced<'a>(line: &'a str, mark: &mut &'a str) -> bool {
    let was = !mark.is_empty();
    if let Some((m, rest)) = md::fence(line) {
        if !was {
            *mark = m
        } else if m.starts_with(*mark) && rest.trim_matches(space).is_empty()
            {
            *mark = ""
        }
        true
    } else { was }
}
pub fn strip_hidden(body: &str) -> String {
    let mut out = String::new();
    let mut mark = "";
    let mut comment = false;
    let mut s = body;
    while !s.is_empty() {
        let end =
            if let Some(i) =
                    s.find(['\n', '\r', '\x0b', '\x0c', '\x1c', '\x1d', '\x1e',
                                '\u{85}', '\u{2028}', '\u{2029}']) {
                i +
                    if s[i..].starts_with("\r\n") {
                        2
                    } else { s[i..].chars().next().unwrap().len_utf8() }
            } else { s.len() };
        let mut line = &s[..end];
        s = &s[end..];
        let nl = if line.ends_with('\n') { "\n" } else { "" };
        if !comment && fenced(line, &mut mark) {
            out.push_str(line);
            continue
        }
        let mut clean = String::new();
        while let Some((a, b)) = line.split_once("%%") {
            if !comment { clean.push_str(a) }
            line = b;
            comment = !comment
        }
        clean.push_str(if comment { nl } else { line });
        if clean.contains("](") { clean = spaced(&clean) }
        if clean.trim_matches(space).is_empty() {
            out.push_str(&clean);
            continue
        }
        let mut text = clean.trim_end_matches(['\n', '\r']);
        if let Some((pre, id)) =
                            text.trim_end_matches([' ', '\t']).rsplit_once('^') &&
                        pre.ends_with([' ', '\t']) && !id.is_empty() &&
                id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
            text = pre.trim_end_matches([' ', '\t'])
        }
        out.push_str(text);
        out.push_str(nl)
    }
    if out.contains("==⚠") {
        out.split('\n').map(|s|
                        if s.starts_with("==⚠") {
                            ""
                        } else { s }).collect::<Vec<_>>().join("\n")
    } else { out }
}
pub fn slug(s: &str) -> String {
    let t =
        lower(s).split(|c|
                            !word(c)).filter(|x|
                        !x.is_empty()).collect::<Vec<_>>().join("-");
    if t.is_empty() { "section".into() } else { t }
}
pub fn note_href(path: &str, heading: &str) -> String {
    let mut s = format!("#/n/{}",quote(path,"/"));
    if !heading.is_empty() {
        s.push_str("?h=");
        s.push_str(&quote(&slug(heading), "/"))
    }
    s
}
pub fn file_href(path: &str, query: &str) -> String {
    format!("/api/file?{query}path={}",quote(path,"/"))
}
fn plain(mut s: &str) -> String {
    let mut out = String::new();
    while let Some(i) = s.find(['[', '!']) {
        out.push_str(&s[..i]);
        s = &s[i..];
        if let Some((n, m)) = md::wiki(s) {
            let l = &m["link"];
            out.push_str(if l["alias"].truth() {
                    l["alias"].s()
                } else { l["target"].s() });
            s = &s[n..]
        } else { out.push(s.as_bytes()[0] as char); s = &s[1..] }
    }
    out + s
}
pub fn resolve<'a>(href: &str, src: &str, r: &'a Resolver) -> Option<&'a str> {
    let u = urlsplit(href).ok()?;
    if !u.scheme.is_empty() || !u.netloc.is_empty() ||
                href.starts_with(['#', '/']) || u.path.is_empty() {
        return None
    }
    let path = unquote(&u.path);
    let lookup =
        |p: &str|
            {
                let x = normpath(&join(dirname(src), p));
                if x.starts_with("..") {
                    None
                } else { r.lookup(&x).or_else(|| r.resolve(p, src)) }
            };
    if normpath(&join(dirname(src), &path)).starts_with("..") { return None }
    lookup(&path).or_else(||
            lookup(&path.split('/').map(|p|
                                    p.trim_matches(space)).collect::<Vec<_>>().join("/")))
}
pub fn resolve_targets(wikis: &[String], hrefs: &[String], src: &str,
    r: &Resolver) -> (Vec<String>, Vec<String>) {
    let mut links = BTreeSet::new();
    let mut missing = BTreeSet::new();
    for w in wikis {
        match if w.is_empty() { Some(src) } else { r.resolve(w, src) } {
            Some(f) if lower(f).ends_with(".md") => {
                links.insert(f.to_owned());
            }
            None => { missing.insert(w.clone()); }
            _ => (),
        }
    }
    for h in hrefs {
        if let Some(p) = resolve(h, src, r) && lower(p).ends_with(".md") {
            links.insert(p.to_string());
        }
    }
    (links.into_iter().collect(), missing.into_iter().collect())
}
fn tags(fm: &str) -> Vec<String> {
    let mut tags = vec![];
    let mut list = false;
    for line in fm.split('\n') {
        let mut v = None;
        if let Some((k, x)) = line.split_once(':') &&
                matches!(lower(k.trim_end_matches([' ','\t'])).as_str(),"tags"|"tag")
            {
            list = x.trim_matches(space).is_empty();
            v = Some(x.trim_matches(space).trim_matches(['[', ']']))
        } else if list && line.starts_with([' ', '\t']) &&
                let Some(x) =
                    line.trim_start_matches([' ', '\t']).strip_prefix('-') {
            v = Some(x)
        } else { list = false }
        if let Some(x) = v {
            for piece in x.split(',') {
                let name =
                    piece.trim_matches(space).trim_matches(['\'',
                                        '"']).trim_matches(space).trim_start_matches('#');
                if md::valid_tag(name) && name.chars().all(md::tagchar) {
                    tags.push(name.to_string())
                }
            }
        }
    }
    tags
}
fn meta(fm: &str) -> J {
    let mut m = obj!();
    for l in fm.split('\n') {
        let Some((k, v)) = l.split_once(':') else { continue };
        let v =
            v.trim_matches(space).trim_matches(['\'',
                            '"']).trim_matches(space);
        if v.contains(['#', '\'', '"']) { continue }
        match lower(k.trim_end_matches(space)).as_str() {
            "semester" | "semester_" if !v.is_empty() && m["semester"].null()
                => m.set("semester", v.chars().take(20).collect::<String>()),
            "created" | "erstellt" | "date" | "datum" if m["created"].null()
                => {
                let chars: Vec<_> = v.chars().collect();
                if let Some(d) =
                        chars.windows(10).find(|w|
                                w.iter().enumerate().all(|(i, &c)|
                                        if i == 4 || i == 7 {
                                            c == '-'
                                        } else { decimal(c).is_some() })) {
                    m.set("created", d.iter().collect::<String>())
                }
            }
            _ => (),
        }
    }
    m
}
pub fn scan(fm: &str, tokens: &[Token]) -> (Vec<String>, Vec<String>, J) {
    let mut w = vec![];
    let mut h = vec![];
    let mut tags = tags(fm);
    for c in tokens.iter().flat_map(|t| &t.kids) {
        match c.kind {
            "wikilink" => w.push(c.meta["link"]["target"].s().to_owned()),
            "link_open" => h.push(c.attrs["href"].s().to_owned()),
            "tag" => tags.push(c.meta["name"].s().into()),
            _ => (),
        }
    }
    let mut m = meta(fm);
    let mut unique = BTreeMap::new();
    for t in tags { unique.entry(fold(&t)).or_insert(t); }
    m.set("tags", unique.into_values().collect::<Vec<_>>());
    (w, h, m)
}
pub fn scan_note(text: &str) -> Result<(Vec<String>, Vec<String>, J)> {
    let (fm, body) = frontmatter(text);
    let text=strip_hidden(body);
    if text.len()<8192{return Ok(scan(fm,&md::parse(&text)?))}
    let mut targets=vec![];
    let mut hrefs=vec![];
    let mut unique=BTreeMap::new();
    for tag in tags(fm){unique.entry(fold(&tag)).or_insert(tag);}
    md::batches(&text,|tokens|{
        for c in tokens.iter().flat_map(|t|std::iter::once(t).chain(t.kids.iter())){
            match c.kind{
                "wikilink"=>targets.push(c.meta["link"]["target"].s().to_owned()),
                "link_open"=>hrefs.push(c.attrs["href"].s().to_owned()),
                "tag"=>{let s=c.meta["name"].s();unique.entry(fold(s)).or_insert_with(||s.to_owned());}
                _=>{}
            }
        }
        Ok(())
    })?;
    let mut m=meta(fm);
    m.set("tags",unique.into_values().collect::<Vec<_>>());
    Ok((targets,hrefs,m))
}
fn heading(s: &str) -> Option<(usize, &str)> {
    let t = s.trim_start_matches(' ');
    if s.len() - t.len() > 3 || !t.contains([' ', '\t']) { return None }
    md::heading(t)
}
fn indent(s: &str) -> usize {
    let mut n = 0;
    for c in s.chars().take_while(|&c| space(c)) {
        n += if c == '\t' { 4 - n % 4 } else { 1 }
    }
    n
}
pub fn note_section(text: &str, reference: &str) -> Option<String> {
    let (_, body) = frontmatter(text);
    if reference.is_empty() { return Some(body.into()) }
    let body = body.replace("\r\n", "\n");
    let lines: Vec<_> = body.split('\n').collect();
    let mut fence = "";
    let mask: Vec<_> = lines.iter().map(|s| fenced(s, &mut fence)).collect();
    let norm =
        |s: &str|
            fold(&s.split(space).filter(|p|
                                    !p.is_empty()).collect::<Vec<_>>().join(" "));
    let want = norm(reference.rsplit('#').next()?);
    for (i, &s) in lines.iter().enumerate() {
        if mask[i] { continue }
        let mut a = i;
        let mut b = i + 1;
        if reference.starts_with('^') {
            let x = s.trim_end_matches(space);
            if x == reference {
                b = i;
                while b > 0 && lines[b - 1].trim_matches(space).is_empty() {
                    b -= 1
                }
                if b == 0 { return None }
                a = b - 1;
                while a > 0 && !lines[a - 1].trim_matches(space).is_empty() &&
                        !mask[a - 1] {
                    a -= 1
                }
            } else if x.strip_suffix(reference).is_some_and(|s|
                        s.ends_with([' ', '\t'])) {
                let t = s.trim_start_matches([' ', '\t']);
                let m = t.trim_start_matches(|c| decimal(c).is_some());
                if m.starts_with(if m.len() == t.len() {
                                &['-', '*', '+'][..]
                            } else { &['.', ')'][..] }) &&
                        m[1..].starts_with([' ', '\t']) {
                    while b < lines.len() &&
                                !lines[b].trim_matches(space).is_empty() &&
                            indent(lines[b]) > indent(s) {
                        b += 1
                    }
                    return Some(lines[a..b].iter().map(|x|
                                            x.strip_prefix(&s[..s.len() -
                                                                    t.len()]).unwrap_or(x)).collect::<Vec<_>>().join("\n"))
                }
                while a > 0 && !lines[a - 1].trim_matches(space).is_empty() &&
                            !mask[a - 1] && heading(lines[a - 1]).is_none() {
                    a -= 1
                }
                while b < lines.len() &&
                            !lines[b].trim_matches(space).is_empty() &&
                        heading(lines[b]).is_none() {
                    b += 1
                }
            } else { continue }
        } else if let Some((n, title)) = heading(s) && norm(title) == want {
            while b < lines.len() &&
                    (mask[b] ||
                            heading(lines[b]).is_none_or(|(level, _)| level > n)) {
                b += 1
            }
        } else { continue }
        return Some(lines[a..b].join("\n"))
    }
    None
}

fn html(s: &str) -> String {
    s.replace('&',
                    "&amp;").replace('<',
                "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}
fn esc(s: &str) -> String { html(s).replace('\'', "&#x27;") }
fn attrs(j: &J) -> String {
    let mut s = String::new();
    for (k, v) in j.fields() {
        let x = if let J::Int(n) = v { n.as_ref() } else { v.s() };
        s += &format!(" {}=\"{}\"",html(k),html(x))
    }
    s
}
fn alt(kids: &[Token]) -> String {
    kids.iter().map(|c|
                match c.kind {
                    "text" => c.content.clone(),
                    "image" => alt(&c.kids),
                    "softbreak" => "\n".into(),
                    _ => String::new(),
                }).collect()
}
fn callout(t: &Token) -> String {
    let m = &t.meta;
    let family = m["family"].s();
    let sign = m["fold"].s();
    match t.kind {
            "callout_open" => {
                let mut a = format!("data-callout=\"{}\"",esc(m["type"].s()));
                if m["family"] != m["type"] {
                    a += &format!(" data-callout-family=\"{}\"",esc(family))
                }
                if m["metadata"].truth() {
                    a +=
                        &format!(" data-callout-metadata=\"{}\"",esc(m["metadata"].s()))
                }
                if sign.is_empty() {
                    return format!("<div class=\"callout\" {a}>\n")
                }
                return format!("<details class=\"callout is-collapsible\" {a} data-callout-fold=\"{sign}\"{}>\n",if
                        sign=="+"{" open"}else{""})
            }
            "callout_title_open" =>
                return format!("<{} class=\"callout-title\"><span class=\"callout-icon\">{}</span><span class=\"callout-title-inner\">",if
                        sign.is_empty(){"div"}else{"summary"},md::DATA[1][family].s()),
            "callout_title_close" =>
                if sign.is_empty() {
                    "</span></div>\n"
                } else {
                    "</span><span class=\"callout-fold\" aria-hidden=\"true\"></span></summary>\n"
                },
            "callout_content_open" => "<div class=\"callout-content\">\n",
            "callout_close" if !sign.is_empty() => "</details>\n",
            _ => "</div>\n",
        }.into()
}
#[derive(Default)]
struct Env {
    links: BTreeSet<String>,
    unresolved: BTreeSet<String>,
    slugs: HashMap<String, usize>,
    headings: Vec<J>,
    metadata:usize,
    offset: usize,
}
pub struct Renderer<'a> {
    pub resolver: &'a Resolver,
    pub vault: Option<&'a Vault>,
    pub query: &'a str,
}
struct Budget {
    stack: Vec<String>,
    count: usize,
    chars: usize,
}
impl Renderer<'_> {
    pub fn render(&self, text: &str, src: &str) -> Result<J> {
        let (fm, body) = frontmatter(text);
        let mut env=Env{offset:text[..text.len()-body.len()].matches('\n').count(),..Env::default()};
        let mut budget=Budget{stack:vec![src.into()],count:200,chars:1_000_000};
        let html=self.blocks(body,src,&mut env,&mut budget)?;
        Ok(obj!("html"=>html,"frontmatter"=>fm,"headings"=>env.headings,"links"=>env.links.into_iter().collect::<Vec<_>>(),"unresolved"=>env.unresolved.into_iter().collect::<Vec<_>>()))
    }
    fn blocks(&self,body:&str,src:&str,e:&mut Env,b:&mut Budget)->Result<String> {
        let mut out=String::new();
        md::batches(&strip_hidden(body),|tokens| {
            let content=self.sequence(tokens,src,e,b)?;
            if crate::wire::disconnected(){return Err("client disconnected")}
            if out.len()+content.len()+e.metadata>32<<20 {return Err("rendered note too large")}
            out.push_str(&content);
            Ok(())
        })?;
        Ok(out)
    }
    pub fn from_tokens(&self, text: &str, src: &str, tokens: &[Token],
        fm: &str, body: &str) -> Result<J> {
        let mut env =
            Env {
                offset: text[..text.len() - body.len()].matches('\n').count(),
                ..Env::default()
            };
        let mut budget =
            Budget { stack: vec![src.into()], count: 200, chars: 1_000_000 };
        let html = self.sequence(tokens, src, &mut env, &mut budget)?;
        Ok(obj!("html"=>html,"frontmatter"=>fm,"headings"=>env.headings,"links"=>env.links.into_iter().collect::<Vec<_>>(),"unresolved"=>env.unresolved.into_iter().collect::<Vec<_>>()))
    }
    fn file(&self, path: &str) -> String { file_href(path, self.query) }
    fn slide(&self, p: &str, img: &str) -> String {
        let overlay =
            self.resolver.lookup(&format!("{p}.excalidraw.svg")).map(|svg|
                        format!("<img class=\"overlay\" src=\"{}\" alt=\"\" aria-hidden=\"true\" loading=\"lazy\">",esc(&self.file(svg)))).unwrap_or_default();
        format!("<span class=\"slide\" data-path=\"{}\">{img}{overlay}</span>",esc(p))
    }
    fn transclude(&self, v: &Vault, p: &str, l: &J, label: &str,
        b: &mut Budget) -> Result<String> {
        let h = l["heading"].s();
        let block = h.starts_with('^');
        let label =
            if block && !l["alias"].truth() {
                esc(l["target"].s())
            } else { label.into() };
        let href = esc(&note_href(p, if block { "" } else { h }));
        let head =
            format!("<div class=\"transclusion\" data-path=\"{}\"><div class=\"transclusion-head\"><a class=\"wikilink\" href=\"{href}\">{label}</a></div><div class=\"transclusion-body\">",esc(p));
        let error =
            |msg: &str|
                Ok(format!("{head}<p class=\"transclusion-error\">{msg}</p></div></div>"));
        if b.stack.iter().any(|s| s == p) {
            return error("↻ This note embeds itself here; not shown again.")
        }
        let Ok(text) =
            v.read_text(p) else { return error("Could not read this note.") };
        let Some(part) =
            note_section(&text.chars().take(200000).collect::<String>(),
                h) else {
                return error(&format!("{} “{}” not found in this note.",if
                                block{"block"}else{"heading"},esc(h)))
            };
        let n = part.chars().count();
        if b.count == 0 || n > b.chars {
            return Ok(format!("<div class=\"embed-note\"><a class=\"wikilink\" href=\"{href}\">{label}</a> (not shown here: too much embedded on one page)</div>"))
        }
        b.count -= 1;
        b.chars -= n;
        b.stack.push(p.into());
        let result=self.blocks(&part,p,&mut Env::default(),b);
        b.stack.pop();
        let Ok(html)=result else {return error("This embedded note is too large to show.")};
        Ok(format!("{head}{html}</div></div>\n"))
    }
    fn wikilink(&self, t: &Token, src: &str, e: &mut Env, b: &mut Budget)
        -> Result<String> {
        let l = &t.meta["link"];
        let target = l["target"].s();
        let a = l["alias"].s();
        let h = l["heading"].s();
        let label =
            esc(&if !a.is_empty() {
                        a.into()
                    } else if !target.is_empty() && !h.is_empty() {
                        format!("{target} > {h}")
                    } else { format!("{target}{h}") });
        let Some(p) =
            (if target.is_empty() {
                    Some(src)
                } else {
                    self.resolver.resolve(target, src)
                }) else {
                if e.unresolved.insert(target.into()) {e.metadata+=target.len()+80}
                return Ok(format!("<a class=\"wikilink unresolved\" title=\"Not found: {}\">{label}</a>",esc(target)))
            };
        let note = lower(p).ends_with(".md");
        if note && e.links.insert(p.into()) {e.metadata+=80+p.len()}
        let href = esc(&if note { note_href(p, h) } else { self.file(p) });
        if t.meta["embed"].yes() {
            if image(p) {
                let mut alt = a;
                let mut size = String::new();
                let nums: Vec<_> = a.split('x').collect();
                if nums.len() <= 2 &&
                        nums.iter().all(|s|
                                !s.is_empty() && s.chars().all(|c| decimal(c).is_some())) {
                    size = format!(" width=\"{}\"",nums[0]);
                    if nums.len() == 2 {
                        size += &format!(" height=\"{}\"",nums[1])
                    }
                    alt = ""
                }
                let alt = esc(if alt.is_empty() { basename(p) } else { alt });
                return Ok(self.slide(p,
                            &format!("<img class=\"embed\" src=\"{href}\" alt=\"{alt}\"{size} loading=\"lazy\" data-path=\"{}\">",esc(p))))
            }
            if note && let Some(v) = self.vault && b.stack.len() <= 4 &&
                    !lower(p).ends_with(".excalidraw.md") {
                return self.transclude(v, p, l, &label, b)
            }
            if note {
                return Ok(format!("<div class=\"embed-note\"><a class=\"wikilink\" href=\"{href}\">{label}</a></div>"))
            }
            return Ok(format!("<a class=\"embed-file\" href=\"{href}\" target=\"_blank\" rel=\"noopener noreferrer\">{}</a>",esc(basename(p))))
        }
        Ok(format!("<a class=\"wikilink\" href=\"{href}\"{}>{label}</a>",if
                note{""}else{" target=\"_blank\" rel=\"noopener noreferrer\""}))
    }
    fn link(&self, t: &Token, src: &str, e: &mut Env) -> String {
        let mut a = t.attrs.clone();
        let image = t.kind == "image";
        let href = t.attrs[if image { "src" } else { "href" }].s();
        let parts = urlsplit(href).unwrap_or_default();
        let hit = resolve(href, src, self.resolver);
        if image {
            if let Some(p) = hit {
                a.set("src", self.file(p));
                a.set("class", "embed");
                a.set("data-path", p)
            } else if !matches!(parts.scheme.as_str(),"http"|"https"|"data") {
                let path = unquote(&parts.path);
                let want = esc(if path.is_empty() { href } else { &path });
                return format!("<span class=\"embed-missing\" title=\"Not found in the vault: {want}\">Picture not found: <code>{want}</code></span>")
            }
            a.set("loading", "lazy");
            a.set("alt", alt(&t.kids));
            let img = format!("<img{} />",attrs(&a));
            return if let Some(p) = hit { self.slide(p, &img) } else { img }
        }
        if let Some(p) = hit {
            if lower(p).ends_with(".md") {
                if e.links.insert(p.into()) {e.metadata+=80+p.len()}
                a.set("href", note_href(p, &unquote(&parts.fragment)));
                a.set("class", "wikilink")
            } else { a.set("href", self.file(p)); a.set("target", "_blank") }
        } else if matches!(parts.scheme.as_str(),"http"|"https"|"mailto") {
            a.set("target", "_blank");
            a.set("rel", "noopener noreferrer");
            a.set("class", "external")
        } else if !href.starts_with('#') { a.set("class", "unresolved") }
        format!("<a{}>",attrs(&a))
    }
    fn sequence(&self, tokens: &[Token], src: &str, e: &mut Env,
        b: &mut Budget) -> Result<String> {
        let nested = b.stack.len() > 1;
        let mut out = String::new();
        for (i, t) in tokens.iter().enumerate() {
            if t.hidden { continue }
            let next = tokens.get(i + 1);
            let content = &t.content;
            let item =
                match t.kind {
                    "inline" => self.sequence(&t.kids, src, e, b)?,
                    "text" => html(content),
                    "code_inline" => format!("<code>{}</code>",html(content)),
                    "code_block" =>
                        format!("<pre><code>{}</code></pre>\n",html(content)),
                    "hardbreak" | "softbreak" => "<br />\n".into(),
                    "tag" => {
                        let name = t.meta["name"].s();
                        format!("<a class=\"tag\" href=\"#/tag/{}\">#{}</a>",quote(name,""),esc(name))
                    }
                    "task_checkbox" => {
                        let loc =
                            if nested {
                                " disabled".into()
                            } else {
                                format!(" data-line=\"{}\"",e.offset+t.meta["line"].i()as
                                    usize)
                            };
                        format!("<input type=\"checkbox\" class=\"task-list-item-checkbox\"{loc}{}>",if
                            t.meta["char"].s()==" "{""}else{" checked"})
                    }
                    "wikilink" => self.wikilink(t, src, e, b)?,
                    "link_open" | "image" => self.link(t, src, e),
                    "fence" => {
                        let lang = lower(content_lang(&t.info));
                        let code = esc(content);
                        if lang == "mermaid" {
                            let line =
                                if nested {
                                    -1
                                } else { (t.map.unwrap()[0] + e.offset) as i64 };
                            format!("<pre class=\"mermaid\" data-line=\"{line}\">{code}</pre>\n")
                        } else {
                            let class =
                                if lang.is_empty() {
                                    String::new()
                                } else { format!(" class=\"language-{}\"",esc(&lang)) };
                            format!("<pre><code{class}>{code}</code></pre>\n")
                        }
                    }
                    "heading_open" if nested => format!("<{}>",t.tag),
                    "heading_open" => {
                        let text = plain(&next.unwrap().content);
                        let base = slug(&text);
                        let n = e.slugs.entry(base.clone()).or_default();
                        let id = if *n == 0 { base } else { format!("{base}-{n}") };
                        *n += 1;
                        e.metadata+=384+text.len()+2*id.len();
                        if e.metadata>24<<20 {return Err("heading metadata too large")}
                        e.headings.push(obj!("level"=>i32::from(t.tag.as_bytes()[1]-48),"text"=>text,"id"=>id.as_str()));
                        format!("<{} id=\"{}\">",t.tag,esc(&id))
                    }
                    k if k.starts_with("callout_") => callout(t),
                    _ => {
                        let lead =
                            if t.block && t.nest != -1 && i > 0 && tokens[i - 1].hidden
                                {
                                "\n"
                            } else { "" };
                        let lf =
                            t.block &&
                                !(t.nest == 1 &&
                                            next.is_some_and(|x|
                                                    x.kind == "inline" || x.hidden ||
                                                        x.nest == -1 && x.tag == t.tag));
                        format!("{lead}<{}{}{}{}>{}",if
                            t.nest==-1{"/"}else{""},t.tag,attrs(&t.attrs),if
                            t.nest==0{" /"}else{""},if lf{"\n"}else{""})
                    }
                };
            out.push_str(&item);
            if out.len() > 32 * 1024 * 1024 {
                return Err("rendered note too large")
            }
        }
        Ok(out)
    }
}
fn content_lang(s: &str) -> &str {
    s.trim_matches(space).split(space).next().unwrap_or("")
}
