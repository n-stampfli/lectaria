//! URL handling for markdown-it. This encoding differs from urllib.quote.
use crate::text::{quote, unquote, lower, space};
fn adapt(delta: usize, n: usize, first: bool) -> usize {
    let mut d = delta / if first { 700 } else { 2 };
    d += d / n;
    let mut k = 0;
    while d > 455 { d /= 35; k += 36 }
    k + 36 * d / (d + 38)
}
const DIGITS: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789";
fn puny(s: &str) -> String {
    if s.is_ascii() || s.len() > 512 { return s.into() }
    let mut out: String = s.chars().filter(char::is_ascii).collect();
    let basic = out.len();
    let mut h = basic;
    if basic > 0 { out.push('-') }
    let (mut n, mut delta, mut bias) = (128, 0, 72);
    let codes: Vec<_> = s.chars().map(|c| c as usize).collect();
    while h < codes.len() {
        let m = *codes.iter().filter(|&&c| c >= n).min().unwrap();
        delta += (m - n) * (h + 1);
        n = m;
        for &c in &codes {
            if c < n { delta += 1 }
            if c != n { continue }
            let mut q = delta;
            let mut k: usize = 36;
            loop {
                let t = k.saturating_sub(bias).clamp(1, 26);
                if q < t { break }
                out.push(DIGITS[t + (q - t) % (36 - t)] as char);
                q = (q - t) / (36 - t);
                k += 36
            }
            out.push(DIGITS[q] as char);
            bias = adapt(delta, h + 1, h == basic);
            delta = 0;
            h += 1
        }
        delta += 1;
        n += 1
    }
    format!("xn--{out}")
}
fn decode(s: &str) -> Option<String> {
    let tail = s.strip_prefix("xn--")?;
    if tail.len() > 512 { return None }
    let (pre, mut x) = tail.rsplit_once('-').unwrap_or(("", tail));
    let mut out: Vec<_> = pre.chars().collect();
    let (mut n, mut i, mut bias) = (128usize, 0usize, 72);
    while !x.is_empty() {
        let old = i;
        let mut w = 1usize;
        let mut k: usize = 36;
        loop {
            let (&b, _) = x.as_bytes().split_first()?;
            let d = DIGITS.iter().position(|&d| d == b.to_ascii_lowercase())?;
            x = &x[1..];
            i = i.checked_add(d.checked_mul(w)?)?;
            let t = k.saturating_sub(bias).clamp(1, 26);
            if d < t { break }
            w = w.checked_mul(36 - t)?;
            k += 36
        }
        if i > 0x10ffff * 513 { return None }
        let count = out.len() + 1;
        bias = adapt(i - old, count, old == 0);
        n += i / count;
        i %= count;
        out.insert(i, char::from_u32(n as u32)?);
        i += 1
    }
    Some(out.into_iter().collect())
}
fn host(s: &str, display: bool) -> String {
    let start =
        if let Some(i) = s.find("://") && matches!(&s[..i],"http"|"https") {
            i + 3
        } else if s.starts_with("//") {
            2
        } else if s.starts_with("mailto:") { 7 } else { return s.into() };
    let end =
        start + s[start..].find(['/', '?', '#']).unwrap_or(s.len() - start);
    let start = s[start..end].rfind('@').map_or(start, |i| start + i + 1);
    let end=s[start..end].find(|c:char|"%/;?#'{}|\\^<>\"` \r\n\t".contains(c)).map_or(end,|i|start+i);
    let mut pos=start;
    for part in s[start..end].split('.') {
        let valid=|c:char|c.is_ascii_alphanumeric() || "+-_".contains(c);
        if part.chars().count()>63 || part.chars().any(|c|c.is_ascii()&&!valid(c)) {
            pos+=part.chars().take(63).take_while(|&c|valid(c)).count();
            break
        }
        pos+=part.len()+1;
    }
    let end=end.min(pos);
    let name =
        s[start..end].split(['.', '。', '．',
                                '｡']).map(|x|
                        if display {
                            decode(x).unwrap_or_else(|| x.into())
                        } else { puny(x) }).collect::<Vec<_>>().join(".");
    format!("{}{}{}",&s[..start],name,&s[end..])
}
pub fn normalize(s: &str) -> Option<String> {
    let s = host(s.trim_matches(space), false);
    let mut t = String::new();
    for (i, c) in s.char_indices() {
        if c == '%' &&
                s.as_bytes().get(i +
                                1..i +
                                3).is_some_and(|b| b.iter().all(u8::is_ascii_hexdigit)) {
            t.push('%')
        } else if c.is_ascii_alphanumeric() ||
                ";/?:@&=+$,-_.!~*'()#".contains(c) {
            t.push(c)
        } else { t.push_str(&quote(&c.to_string(), "")) }
    }
    let l = lower(&t);
    if ["vbscript:", "javascript:", "file:",
                            "data:"].iter().any(|v| l.starts_with(v)) &&
            !["gif", "png", "jpeg",
                                "webp"].iter().any(|v|
                        l.starts_with(&format!("data:image/{v};"))) {
        return None
    }
    Some(t)
}
pub fn display(s: &str) -> String {
    let mut out = String::new();
    for (i, part) in host(s, true).split('%').enumerate() {
        if i != 0 {
            if let Some(b) =
                        part.get(..2).and_then(|s| u8::from_str_radix(s, 16).ok())
                    && b";/?:@&=+$,#%".contains(&b) {
                out.push_str(&format!("%25{b:02X}{}", &part[2..]));
                continue
            } else { out.push('%') }
        }
        out.push_str(part)
    }
    unquote(&out)
}
