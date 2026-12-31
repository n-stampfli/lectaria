//! LZ-String 1.5.0 base64, UTF-16 dictionary (pieroxy, MIT).
use std::collections::{HashMap, HashSet};
const KEY: &[u8] =
    b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/=";
struct Width {
    bits: usize,
    left: usize,
}
impl Width {
    fn grow(&mut self) {
        self.left -= 1;
        if self.left == 0 { self.left = 1 << self.bits; self.bits += 1 }
    }
}
pub fn compress(s: &str) -> String {
    let mut out = String::new();
    let mut n = 0;
    let mut bits = 0;
    let mut write =
        |mut x: usize, len: usize|
            {
                for _ in 0..len {
                    bits = bits * 2 + (x & 1);
                    x >>= 1;
                    n += 1;
                    if n == 6 { out.push(KEY[bits] as char); bits = 0; n = 0 }
                }
            };
    let mut w = Width { bits: 2, left: 2 };
    let mut dict = HashMap::new();
    let mut new = HashSet::new();
    let mut last = vec![];
    for unit in s.encode_utf16().map(Some).chain([None]) {
        let mut seq = last.clone();
        if let Some(c) = unit {
            if !dict.contains_key(&vec![c]) {
                dict.insert(vec![c], dict.len() + 3);
                new.insert(c);
            }
            seq.push(c);
            if dict.contains_key(&seq) { last = seq; continue }
        }
        if !last.is_empty() {
            if last.len() == 1 && new.remove(&last[0]) {
                let x = last[0] as usize;
                write(usize::from(x >= 256), w.bits);
                write(x, if x >= 256 { 16 } else { 8 });
                w.grow()
            } else { write(dict[&last], w.bits) }
            w.grow()
        }
        if let Some(c) = unit {
            dict.insert(seq, dict.len() + 3);
            last = vec![c]
        }
    }
    write(2, w.bits);
    write(0, 6);
    while !out.len().is_multiple_of(4) { out.push('=') }
    out
}
pub fn decompress(s: &str) -> Option<String> {
    let a: Vec<_> =
        s.chars().filter(|&c|
                        !crate::text::space(c)).map(|c|
                    KEY.iter().position(|&x| x as char == c).unwrap_or(0) as
                        u8).collect();
    if a.is_empty() { return None }
    let mut pos = 0;
    let read =
        |pos: &mut usize, n: usize|
            {
                let mut v = 0;
                for i in 0..n {
                    v |=
                        usize::from((a.get(*pos / 6).copied().unwrap_or(0) >>
                                            (5 - *pos % 6)) & 1) << i;
                    *pos += 1
                }
                v
            };
    let first =
        match read(&mut pos, 2) {
            0 => read(&mut pos, 8),
            1 => read(&mut pos, 16),
            _ => return Some(String::new()),
        };
    let mut w = Width { left: 4, bits: 3 };
    // Dictionary slices reference output units, including the self-overlap case.
    let mut dict = vec![(0,1);4];
    let mut result = vec![first as u16];
    let mut prev = 0;
    while pos / 6 < a.len() {
        if result.len() > 8_388_608 || dict.len() > 1_000_000 { return None }
        let code = read(&mut pos, w.bits);
        let start = result.len();
        match code {
            0 | 1 => {
                result.push(read(&mut pos, 8 << code) as u16);
                dict.push((start, 1));
                w.grow()
            }
            2 => return Some(String::from_utf16_lossy(&result)),
            _ if code == dict.len() => {
                result.extend_from_within(prev..);
                result.push(result[prev])
            }
            _ => {
                let &(i, n) = dict.get(code)?;
                result.extend_from_within(i..i + n)
            }
        }
        dict.push((prev, start - prev + 1));
        prev = start;
        w.grow()
    }
    Some(String::new())
}
