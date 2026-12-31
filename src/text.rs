//! Python Unicode 15.1.0. Each table has a little endian row count followed
//! by fixed width records, sorted by key. See tests-compare/unicode.py.
use std::sync::LazyLock;
use std::fmt::Write;
struct Map(Vec<Vec<u32>>);
static MAPS: LazyLock<Vec<Map>> =
    LazyLock::new(||
            {
                let mut data =
                    include_bytes!("unicode.bin").chunks_exact(4).map(|b|
                            u32::from_le_bytes(b.try_into().unwrap()));
                [2, 5, 5, 5,
                                    3].into_iter().map(|width|
                            {
                                let n = data.next().unwrap();
                                Map((0..n).map(|_|
                                                data.by_ref().take(width).collect()).collect())
                            }).collect()
            });
pub fn info(cp: u32) -> u32 {
    let a = &MAPS[0].0;
    a[a.partition_point(|r| r[0] <= cp) - 1][1]
}
pub fn word(c: char) -> bool { info(c as u32) & 1 != 0 }
pub fn space(c: char) -> bool { info(c as u32) & 2 != 0 }
pub fn digit(c: char) -> bool { info(c as u32) & 4 != 0 }
pub fn decimal(c: char) -> Option<u32> {
    ((info(c as u32) >> 16)&255).checked_sub(1)
}
pub fn combining(c: char) -> u8 { (info(c as u32) >> 8) as u8 }
fn mapped(c: char, m: usize, out: &mut String) {
    if c.is_ascii(){out.push(if m==3{c}else{c.to_ascii_lowercase()});return}
    let a = &MAPS[m].0;
    if let Ok(i) = a.binary_search_by_key(&(c as u32), |r| r[0]) {
        for &cp in &a[i][1..] {
            if cp != 0 { out.push(char::from_u32(cp).unwrap()) }
        }
    } else { out.push(c) }
}
fn mapping(s: &str, m: usize) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() { mapped(c, m, &mut out) }
    out
}
pub fn lower(s: &str) -> String {
    if s.is_ascii() { return s.to_ascii_lowercase() }
    if !s.contains('Σ') { return mapping(s, 1) }
    let mut out = String::new();
    let mut before = false;
    for (i, c) in s.char_indices() {
        if c == 'Σ' && before &&
                !s[i +
                                            2..].chars().find(|c|
                                info(*c as u32) & 128 ==
                                    0).is_some_and(|c| info(c as u32) & 64 != 0) {
            out.push('ς')
        } else { mapped(c, 1, &mut out) }
        let f = info(c as u32);
        if f & 128 == 0 { before = f & 64 != 0 }
    }
    out
}
pub fn fold(s: &str) -> String {
    if s.is_ascii() { s.to_ascii_lowercase() } else { mapping(s, 2) }
}
pub fn nfd(s: &str) -> String {
    if s.is_ascii() { return s.into() }
    let mut a: Vec<_> = mapping(s, 3).chars().collect();
    let mut start = 0;
    for i in 0..=a.len() {
        if i == a.len() || combining(a[i]) == 0 {
            if i > start + 1 { a[start..i].sort_by_key(|&c| combining(c)) }
            start = i + 1;
        }
    }
    a.into_iter().collect()
}
pub fn nfc(s: &str) -> String {
    if s.is_ascii() || s.chars().all(|c|c<='\u{ff}') { return s.into() }
    let mut out = Vec::new();
    let mut start = None;
    let mut last = 0;
    let table = &MAPS[4].0;
    for c in nfd(s).chars() {
        let rank = combining(c);
        if let Some(i) = start && (last == 0 || last < rank) &&
                let Ok(j) =
                    table.binary_search_by_key(&(out[i] as u32, c as u32),
                        |r| (r[0], r[1])) {
            out[i] = char::from_u32(table[j][2]).unwrap();
            continue
        }
        if rank == 0 { start = Some(out.len()) }
        last = rank;
        out.push(c)
    }
    out.into_iter().collect()
}
pub fn key(s: &str) -> String { fold(&nfc(s)) }
pub fn splitlines(mut s: &str) -> Vec<&str> {
    let mut lines = vec![];
    while let Some(i) =
            s.find(['\n', '\r', '\x0b', '\x0c', '\x1c', '\x1d', '\x1e',
                        '\u{85}', '\u{2028}', '\u{2029}']) {
        lines.push(&s[..i]);
        s = &s[i..];
        s =
            if let Some(r) = s.strip_prefix("\r\n") {
                r
            } else { &s[s.chars().next().unwrap().len_utf8()..] };
    }
    if !s.is_empty() { lines.push(s) }
    lines
}
pub fn quote(s: &str, safe: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"_.-~".contains(&b) ||
                (b.is_ascii() && safe.contains(b as char)) {
            out.push(b as char)
        } else { write!(out,"%{b:02X}").unwrap() }
    }
    out
}
pub fn unquote(s: &str) -> String {
    let mut a = s.as_bytes();
    let mut out = vec![];
    while !a.is_empty() {
        if a[0] == b'%' && a.len() >= 3 &&
                let (Some(x), Some(y)) =
                    ((a[1] as char).to_digit(16), (a[2] as char).to_digit(16)) {
            out.push((x * 16 + y) as u8);
            a = &a[3..]
        } else { out.push(a[0]); a = &a[1..] }
    }
    String::from_utf8_lossy(&out).into_owned()
}
pub fn dirname(s: &str) -> &str {
    let p = &s[..s.rfind('/').map_or(0, |i| i + 1)];
    if p.trim_matches('/').is_empty() { p } else { p.trim_end_matches('/') }
}
pub fn basename(s: &str) -> &str { s.rsplit('/').next().unwrap() }
pub fn splitext(s: &str) -> (&str, &str) {
    if let Some(i) = s.rfind('.') && !s[i..].contains('/') &&
            !basename(&s[..i]).trim_matches('.').is_empty() {
        s.split_at(i)
    } else { (s, "") }
}
pub fn join(a: &str, b: &str) -> String {
    if b.starts_with('/') || a.is_empty() {
        b.into()
    } else if a.ends_with('/') {
        format!("{a}{b}")
    } else { format!("{a}/{b}") }
}
pub fn normpath(s: &str) -> String {
    let prefix =
        if s.starts_with("//") && !s.starts_with("///") {
            "//"
        } else if s.starts_with('/') { "/" } else { "" };
    let mut a = vec![];
    for x in s.split('/') {
        match x {
            "" | "." => (),
            ".." if !a.is_empty() && a.last() != Some(&"..") => { a.pop(); }
            ".." if !prefix.is_empty() => (),
            _ => a.push(x),
        }
    }
    if prefix.is_empty() && a.is_empty() {
        ".".into()
    } else { format!("{prefix}{}",a.join("/")) }
}
fn class(p: &[char], x: char) -> (bool, usize) {
    let neg = p.get(1) == Some(&'!');
    let mut i = 1 + usize::from(neg);
    let mut j = i + usize::from(p.get(i) == Some(&']'));
    while j < p.len() && p[j] != ']' { j += 1 }
    if j >= p.len() { return (x == '[', 1) }
    let mut ok = false;
    while i < j {
        if i + 2 < j && p[i + 1] == '-' {
            ok |= p[i] <= x && x <= p[i + 2];
            i += 3
        } else { ok |= p[i] == x; i += 1 }
    }
    (ok != neg, j + 1)
}
pub fn fnmatch(s: &str, p: &str) -> bool {
    let Some(first)=p.find(['*','?','[']) else{return s==p};
    if !s.starts_with(&p[..first]) {return false}
    let s: Vec<_> = s.chars().collect();
    let p: Vec<_> = p.chars().collect();
    let (mut i, mut j, mut star, mut retry) = (0, 0, None, 0);
    while i < s.len() {
        if p.get(j) == Some(&'*') {
            j += 1;
            star = Some(j);
            retry = i;
            continue
        }
        let (ok, n) =
            match p.get(j) {
                Some('[') => class(&p[j..], s[i]),
                Some(c) => (*c == '?' || *c == s[i], 1),
                None => (false, 0),
            };
        if ok {
            i += 1;
            j += n
        } else if let Some(k) = star {
            retry += 1;
            i = retry;
            j = k
        } else { return false }
    }
    p[j..].iter().all(|&c| c == '*')
}
