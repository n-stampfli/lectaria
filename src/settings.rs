use crate::{J, json, sha, text::*, vault::Result};
use std::{
    collections::HashMap, path::Path, fs,
};
pub fn repr(s: &str) -> String {
    let q = if s.contains('\'') && !s.contains('"') { '"' } else { '\'' };
    let mut t = q.to_string();
    for c in s.chars() {
        match c {
            '\r' => t.push_str("\\r"),
            '\n' => t.push_str("\\n"),
            '\t' => t.push_str("\\t"),
            _ if c == q || c == '\\' => { t.push('\\'); t.push(c) }
            _ if info(c as u32) & (1<<24) == 0 => {
                let code=c as u32;
                t.push_str(&match code {
                    0..=255 => format!("\\x{code:02x}"),
                    256..=65535 => format!("\\u{code:04x}"),
                    _ => format!("\\U{code:08x}"),
                })
            }
            _ => t.push(c),
        }
    }
    t.push(q);
    t
}
fn text(x: &J, name: &str, max: usize, required: bool) -> Result<String> {
    if x.null() && !required { return Ok(String::new()) }
    let s = x.s().trim_matches(space);
    if !matches!(x,J::Str(_)) || required && s.is_empty() ||
            x.s().chars().count() > max {
        return Err(format!("{name} must be text (1-{max} chars)"))
    }
    Ok(nfc(s))
}
fn folder(x: &J) -> Result<String> {
    if !matches!(x,J::Str(_)) { return Err("folder must be a string".into()) }
    let s = nfc(x.s().trim_matches(space).trim_matches('/'));
    if s.contains(['\\', '\0']) ||
            s.split('/').any(|p| p.is_empty() || p.starts_with('.')) {
        return Err(format!("bad folder: {}",repr(&s)))
    }
    Ok(s)
}
fn attachment(x: &J) -> Result<String> {
    if !matches!(x,J::Str(_)) || x.s().chars().count() > 200 {
        return Err("attachment_folder must be text".into())
    }
    Ok(match x.s().trim_matches(space) {
            "" | "/" => "/".into(),
            "." | "./" => "./".into(),
            s =>
                if let Some(p) = s.strip_prefix("./") {
                    format!("./{}",folder(&p.into())?)
                } else { folder(&s.into())? },
        })
}
// date.fromisoformat also accepts ISO week dates, including a missing
// weekday (Monday). Week one is the week that contains January 4.
fn week_date(s: &str) -> Option<String> {
    let (prefix, rest) = s.split_once('W')?;
    let extended = prefix.ends_with('-');
    let year = prefix.strip_suffix('-').unwrap_or(prefix);
    if year.len() != 4 || !year.bytes().all(|b| b.is_ascii_digit()) { return None }
    let year: i32 = year.parse().ok()?;
    let (week, suffix) = rest.split_at_checked(2)?;
    if year == 0 || !week.bytes().all(|b| b.is_ascii_digit()) { return None }
    let week: i32 = week.parse().ok()?;
    let day = if suffix.is_empty() {
        1
    } else {
        let day = if extended { suffix.strip_prefix('-')? } else { suffix };
        if day.len() != 1 { return None }
        day.parse::<i32>().ok()?
    };
    if !(1..=7).contains(&day) || !(1..=53).contains(&week) { return None }
    let jan1 = |y: i32| {
        let n = y - 1;
        365 * n + n / 4 - n / 100 + n / 400
    };
    let monday = |y| (jan1(y) + 3) / 7 * 7;
    let ordinal = monday(year) + (week - 1) * 7 + day - 1;
    if ordinal >= monday(year + 1) || ordinal >= jan1(10000) { return None }
    let y = if ordinal < jan1(year) {
        year - 1
    } else if ordinal >= jan1(year + 1) {
        year + 1
    } else { year };
    let mut remaining = ordinal - jan1(y);
    let feb = jan1(y + 1) - jan1(y) - 337;
    for (month, size) in [31, feb, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31].into_iter().enumerate() {
        if remaining < size {
            return Some(format!("{y:04}-{:02}-{:02}", month + 1, remaining + 1))
        }
        remaining -= size;
    }
    None
}

pub fn date(s: &str) -> Option<String> {
    if s.contains('W') { return week_date(s) }
    if !s.is_ascii() { return None }
    let d = s.replace('-', "");
    if d.len() != 8 || !d.bytes().all(|x| x.is_ascii_digit()) ||
            s.len() != 8 && s != format!("{}-{}-{}",&d[..4],&d[4..6],&d[6..])
        {
        return None
    }
    let y: u32 = d[..4].parse().ok()?;
    let m: usize = d[4..6].parse().ok()?;
    let day: u32 = d[6..].parse().ok()?;
    let leap =
        y.is_multiple_of(4) &&
            (!y.is_multiple_of(100) || y.is_multiple_of(400));
    if y == 0 || day == 0 ||
            day >
                *[0, 31, 28 + u32::from(leap), 31, 30, 31, 30, 31, 31, 30, 31,
                                    30, 31].get(m)? {
        return None
    }
    Some(format!("{y:04}-{m:02}-{day:02}"))
}
const PALETTE: [&str; 12] =
    ["#2563eb", "#16a34a", "#db2777", "#ea580c", "#7c3aed", "#0891b2",
            "#ca8a04", "#dc2626", "#4f46e5", "#059669", "#c026d3", "#65a30d"];
const COLORS: [&str; 4] = ["#475569", "#a16207", "#0f766e", "#9333ea"];
fn color(x: &J, default: &str) -> String {
    if x.truth() { x.s().into() } else { default.into() }
}
fn valid(c: &str) -> bool {
    c.len() == 7 && c.starts_with('#') &&
        c[1..].bytes().all(|b| b.is_ascii_hexdigit())
}
fn list<'a>(x: &'a J, max: usize, msg: &str) -> Result<&'a [J]> {
    if !matches!(x,J::List(_)) || x.arr().len() > max {
        return Err(msg.into())
    }
    Ok(x.arr())
}
pub fn validate(d: &J) -> Result<J> {
    if !matches!(d,J::Dict(_)) {
        return Err("settings must be an object".into())
    }
    let empty = J::List(vec![]);
    let fallback = J::from(vec!["Courses","Other"]);
    let g = if d["groups"].truth() { &d["groups"] } else { &fallback };
    let mut groups = vec![];
    let mut names = vec![];
    for (i, x) in list(g, 8, "groups: 1-8 entries")?.iter().enumerate() {
        let v =
            match x {
                J::Str(_) => x,
                J::Dict(_) => &x["name"],
                _ => return Err("group must be an object".into()),
            };
        let c = color(&x["color"], COLORS[i % 4]);
        if !valid(&c) { return Err(format!("bad color {}",repr(&c))) }
        let name = text(v, "group name", 40, true)?;
        names.push(name.clone());
        groups.push(obj!("name"=>name,"color"=>c))
    }
    if names.iter().enumerate().any(|(i, x)| names[..i].contains(x)) {
        return Err("group names must be unique".into())
    }
    let default =
        if d["default_group"].truth() {
            text(&d["default_group"], "default_group", 40, true)?
        } else { names.last().unwrap().clone() };
    if !names.contains(&default) {
        return Err("default_group must be one of the groups".into())
    }
    let mut subjects: Vec<J> = vec![];
    let mut seen = HashMap::new();
    let ss = if d["subjects"].truth() { &d["subjects"] } else { &empty };
    for (i, x) in
        list(ss, 200, "subjects: list of at most 200")?.iter().enumerate() {
        if !matches!(x,J::Dict(_)) {
            return Err("subject must be an object".into())
        }
        let name = text(&x["name"], "subject name", 80, true)?;
        let group =
            if x["group"].truth() {
                text(&x["group"], "subject group", 40, true)?
            } else { default.clone() };
        let prefix = format!("subject {}",repr(&name));
        if !names.contains(&group) {
            return Err(format!("{prefix}: unknown group {}",repr(&group)))
        }
        let fs =
            x.get("folders").or_else(|| x.get("folder")).unwrap_or(&empty);
        let folders =
            if matches!(fs,J::Str(_)) {
                vec![folder(fs)?]
            } else {
                list(fs, 20,
                                        &format!("{prefix}: folders must be a list"))?.iter().map(folder).collect::<Result<Vec<_>>>()?
            };
        for f in &folders {
            if let Some(old) = seen.insert(fold(f), name.clone()) {
                return Err(format!("folder {} is in two subjects ({old}, {name})",repr(f)))
            }
        }
        let c = color(&x["color"], PALETTE[i % 12]);
        if !valid(&c) { return Err(format!("{prefix}: bad color")) }
        subjects.push(obj!("name"=>name,"group"=>group,"semester"=>text(&x["semester"],"semester",20,false)?,"folders"=>folders,"color"=>lower(&c)))
    }
    if subjects.iter().enumerate().any(|(i, x)|
                subjects[..i].iter().any(|v| v["name"] == x["name"])) {
        return Err("subject names must be unique".into())
    }
    let msg = "ignore must be a list of patterns";
    let ignore = list(d.get("ignore").unwrap_or(&empty), 50, msg)?;
    if ignore.iter().any(|p| !matches!(p,J::Str(_))) {
        return Err(msg.into())
    }
    let ignore =
        ignore.iter().map(|p|
                        nfc(p.s().trim_matches(space).trim_matches('/'))).filter(|p|
                    !p.is_empty()).collect::<Vec<_>>();
    let mut semesters = vec![];
    for x in
        list(d.get("semesters").unwrap_or(&empty), 100,
                "semesters must be a list")? {
        if !matches!(x,J::Dict(_)) {
            return Err("semester must be an object".into())
        }
        let name = text(&x["name"], "semester name", 20, true)?;
        let start =
            date(&match &x["start"] {
                                J::Int(n) => n.to_string(),
                                v => v.s().into(),
                            }).ok_or_else(||
                        format!("semester {}: start must be YYYY-MM-DD",repr(&name)))?;
        semesters.push(obj!("name"=>name,"start"=>start))
    }
    semesters.sort_by(|a, b| a["start"].s().cmp(b["start"].s()));
    let mut out =
        obj!("version"=>1,"ignore"=>ignore,"groups"=>groups,"default_group"=>default.as_str(),"subjects"=>subjects,"current_semester"=>text(&d["current_semester"],"current_semester",20,false)?,"semesters"=>semesters);
    if !d["attachment_folder"].null() {
        out.set("attachment_folder", attachment(&d["attachment_folder"])?)
    }
    for k in
        ["ai_only_folders", "canvas_folders", "term_folders", "graph_hidden"]
        {
        if d[k].null() { continue }
        let max = if k == "graph_hidden" { 100 } else { 20 };
        let pre = k.split('_').next().unwrap();
        let names = matches!(pre,"canvas"|"term");
        let msg =
            format!("{k} must be a list of at most {max} folder{}",if
                names{" names"}else{"s"});
        let values = list(&d[k], max, &msg)?;
        if names && values.iter().any(|v| !matches!(v,J::Str(_))) {
            return Err(msg)
        }
        let mut a = vec![];
        for v in values {
            if k != "graph_hidden" && v.s().trim_matches(space).is_empty() {
                continue
            }
            let s =
                if names {
                    text(v, &format!("{pre} folder"), 60, true)?
                } else { folder(v)? };
            if !a.contains(&s) { a.push(s) }
        }
        out.set(k, a)
    }
    Ok(out)
}
pub fn digest(d: &J) -> String {
    sha(json::encode(d, true, None, false).as_bytes())[..16].into()
}
pub fn load(path: &Path, example: &Path) -> Result<J> {
    for p in [path, example] {
        if p.is_file() {
            let s = fs::read_to_string(p).map_err(|e| e.to_string())?;
            if s.starts_with('\u{feff}') {
                return Err("Unexpected UTF-8 BOM (decode using utf-8-sig): line 1 column 1 (char 0)".into())
            }
            return validate(&json::loads(s.as_bytes()).map_err(|_|
                                    "invalid settings JSON")?)
        }
    }
    validate(&obj!())
}
pub fn save(path: &Path, current: &J, new: &J, base: &str) -> Result<J> {
    if path.as_os_str().is_empty() {
        return Err("no settings file configured (NOTES_APP_SETTINGS)".into())
    }
    if base != digest(current) {
        return Err("settings changed meanwhile; reload".into())
    }
    let d = validate(new)?;
    crate::disk::settings(path,format!("{}\n",json::encode(&d,false,Some(0),false)).as_bytes()).map_err(|e|e.to_string())?;
    Ok(d)
}
