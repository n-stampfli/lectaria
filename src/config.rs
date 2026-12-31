use crate::{J, settings::repr, text::*, vault::{patterns, realpath, Result}};
use std::{path::Path, fs};
pub fn spaces(spec: &str, vault: &str) -> Result<J> {
    let mut out: Vec<J> = vec![];
    let v = realpath(Path::new(vault));
    for line in
        spec.split(',').map(|s|
                    s.trim_matches(space)).filter(|s| !s.is_empty()) {
        let (name, p) = line.split_once('=').unwrap_or(("", ""));
        let name = name.trim_matches(space);
        let p = p.trim_matches(space);
        let id =
            fold(name).split(|c: char|
                                !c.is_ascii_alphanumeric()).filter(|s|
                            !s.is_empty()).collect::<Vec<_>>().join("-");
        let real =
            if p.starts_with('/') {
                realpath(Path::new(p))
            } else { Default::default() };
        let error =
            if name.is_empty() || p.is_empty() {
                format!("expected name=/path, got {}",repr(line))
            } else if name.chars().count() > 40 {
                format!("name too long: {}",repr(name))
            } else if id.is_empty() {
                format!("name needs letters or digits: {}",repr(name))
            } else if out.iter().any(|s| s["id"].s() == id) {
                format!("two spaces named {}",repr(name))
            } else if !p.starts_with('/') {
                format!("{name}: path must be absolute: {}",repr(p))
            } else if real == v {
                format!("{name}: is the vault itself")
            } else if v.starts_with(&real) {
                format!("{name}: must not contain the vault")
            } else {
                out.push(obj!("id"=>id,"name"=>name,"path"=>p,"in_vault"=>real.strip_prefix(&v).ok().and_then(Path::to_str)));
                continue
            };
        return Err(format!("NOTES_APP_EXTRA_SPACES: {error}"))
    }
    if out.len() > 8 {
        return Err("NOTES_APP_EXTRA_SPACES: at most 8 spaces".into())
    }
    Ok(out.into())
}
pub fn problem(sp: &J) -> Option<String> {
    let p = Path::new(sp["path"].s());
    let name = sp["name"].s();
    if !p.is_dir() {
        Some(format!("{name}: folder not found ({}). Nothing to show until it exists.",p.display()))
    } else if p.read_dir().is_err() {
        Some(format!("{name}: folder not readable ({}).",p.display()))
    } else { None }
}
pub fn derived(name: &str, p: &Path) -> J {
    let mut folders: Vec<_> =
        fs::read_dir(p).into_iter().flatten().flatten().filter(|e|
                            e.file_type().is_ok_and(|t|
                                    t.is_dir())).filter_map(|e|
                        e.file_name().into_string().ok()).filter(|f|
                    !f.starts_with('.')).collect();
    folders.sort();
    let group = name.chars().take(40).collect::<String>();
    obj!("groups"=>vec![obj!("name"=>group.as_str())],"default_group"=>group.as_str(),"subjects"=>folders.iter().take(40).map(|f|obj!("name"=>f.chars().take(80).collect::<String>(),"group"=>group.as_str(),"folders"=>vec![f.as_str()])).collect::<Vec<_>>())
}
pub fn ignored(cfg: &J, settings: &J) -> Vec<String> {
    let mut out = vec![];
    out.extend(cfg["ignore"].arr().iter().map(|s|s.s().to_string()));
    for sp in cfg["spaces"].arr() {
        let s = sp["in_vault"].s();
        if !s.is_empty() && !s.split('/').any(|v| v.starts_with('.')) {
            // A space is a literal directory name. Escape it before combining
            // with the user-supplied glob patterns (including a literal '[').
            let literal=nfc(s).replace('[',"[[]").replace('?',"[?]").replace('*',"[*]");
            let s=literal.as_str();
            out.push(s.into())
        }
    }
    out.extend(settings["ignore"].arr().iter().map(|s|s.s().to_string()));
    if let Some(a) = settings.get("ai_only_folders") {
        out.extend(a.arr().iter().map(|s| s.s().to_string()))
    } else { out.push("_Transkripte".into()) }
    let mut used=std::collections::HashSet::new();out.retain(|x|used.insert(x.clone()));out
}
pub fn from_env(get: impl Fn(&str) -> Option<String>) -> Result<J> {
    let v =
        get("VAULT_DIR").filter(|s|
                        !s.is_empty()).ok_or("VAULT_DIR is not set")?;
    let val =
        |k: &str, d: &str|
            get(&format!("NOTES_APP_{k}")).unwrap_or_else(|| d.into());
    let home = get("HOME").unwrap_or_default();
    let cache = val("CACHE_DIR", &format!("{home}/.cache/notes-app"));
    let settings =
        val("SETTINGS", &format!("{home}/.config/notes-app/settings.json"));
    let mut slide = val("SLIDE_CACHE", "");
    if slide.is_empty() { slide.clone_from(&cache) }
    let root = realpath(Path::new(&v));
    for (key, p) in
        [("CACHE_DIR", &cache), ("SETTINGS", &settings),
                ("SLIDE_CACHE", &slide)] {
        if !p.is_empty() && realpath(Path::new(p)).starts_with(&root) {
            return Err(format!("NOTES_APP_{key} must not be inside the vault"))
        }
    }
    let spaces = spaces(&val("EXTRA_SPACES", ""), &v)?;
    let int =
        |k, d|
            {
                let s = val(k, d);
                let trimmed = s.trim_matches(space);
                let digits = trimmed.strip_prefix(['+', '-']).unwrap_or(trimmed);
                let invalid = || format!("invalid literal for int() with base 10: {}", repr(&s));
                if digits.split('_').any(str::is_empty) { return Err(invalid()) }
                let mut ascii = String::new();
                if trimmed.starts_with('-') { ascii.push('-') }
                for c in digits.chars().filter(|&c| c != '_') {
                    let n = decimal(c).ok_or_else(invalid)?;
                    ascii.push(char::from_digit(n, 10).unwrap());
                }
                ascii.parse::<i64>().map_err(|_| invalid())
            };
    let optional = |s: String| (!s.is_empty()).then_some(s);
    Ok(obj!(
        "vault" => v,
        "host" => val("HOST","127.0.0.1"),
        "port" => int("PORT","8765")?,
        "allowed_hosts" => val("ALLOWED_HOSTS","localhost,127.0.0.1").split(',').collect::<Vec<_>>(),
        "ignore" => patterns(&val("IGNORE","")),
        "cache_dir" => optional(cache),
        "slide_cache" => optional(slide),
        "settings" => settings,
        "writable" => val("WRITE","")=="1",
        "trash_days" => int("TRASH_DAYS","30")?,
        "max_upload_mb" => int("MAX_UPLOAD_MB","100")?,
        "runner_url" => optional(val("RUNNER_URL","").trim_matches(space).into()),
        "spaces" => spaces,
        "slide_reader" => val("SLIDE_TEXT","1")!="0",
        "slide_pages" => int("SLIDE_PAGES","150")?,
        "diagram_describe" => int("DIAGRAM_DESCRIBE","20")?
    ))
}
