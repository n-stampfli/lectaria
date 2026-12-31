use lectaria::{
    J, config, http::{self, App},
    settings, vault::{self, Vault},
    vendor, wire,
};
use std::{env, path::Path, process::ExitCode, sync::Arc, net::TcpListener};
fn messages(v: &Vault, data: &J, config: &J) {
    if config["writable"].yes() {
        let hint =
            "add the line  .notes-app  to the Syncthing ignore patterns of this folder (Syncthing web UI -> folder -> Edit -> Ignore Patterns, i.e. the file .stignore in the vault root)";
        let st = v.root.join(".stignore");
        if !st.is_file() {
            eprintln!("notes-app: WARNING: no .stignore in the vault: if Syncthing syncs this folder, {hint}")
        } else if !read_hidden(v,
                            ".stignore").lines().any(|s|
                        {
                            let mut p = s.trim();
                            while p.starts_with("(?") {
                                if let Some((_, after)) = p.split_once(')') {
                                    p = after
                                } else { break }
                            }
                            matches!(p,".notes-app"|"/.notes-app"|".notes-app/"|"/.notes-app/"|".*"|"/.*")
                        }) {
            eprintln!("notes-app: WARNING: Syncthing would sync .notes-app/ (backups, trash): {hint}")
        }
    }
    for sp in config["spaces"].arr() {
        if let Some(msg) = config::problem(sp) {
            eprintln!("notes-app: WARNING: {msg}")
        }
    }
    if config["writable"].yes() && data["attachment_folder"].null() {
        eprintln!("notes-app: WARNING: Pasted PDFs and pictures go to the top of the vault: no attachment folder is set (Settings > Attachments, e.g. Anhänge).")
    }
    for sp in config["spaces"].arr() {
        println!("notes-app: read-only space {}: {}",settings::repr(sp["name"].s()),sp["path"].s())
    }
}
// Fixed startup metadata only. User paths cannot select a hidden file.
fn read_hidden(v: &Vault, name: &str) -> String {
    use std::io::Read;
    let mut b = vec![];
    if let Ok(f) = vault::checked_open(&v.root, &v.root.join(name)) &&
                f.take(1_000_000).read_to_end(&mut b).is_ok() &&
            b.len() < 1_000_000 {
        return String::from_utf8_lossy(&b).into_owned()
    }
    String::new()
}
fn start() -> Result<(), String> {
    lectaria::shutdown::watch().map_err(|e|format!("signal monitoring: {e}"))?;
    let root = &env::current_dir().map_err(|e| e.to_string())?;
    let problems = vendor::problems(root)?;
    let (missing, bad): (Vec<_>, Vec<_>) =
        problems.into_iter().partition(|x| x.starts_with("missing:"));
    if !bad.is_empty() {
        return Err(format!("notes-app: third-party browser files do not match scripts/vendor.lock:\n  {}\nrun scripts/fetch-vendor.sh",bad.join("\n  ")))
    }
    if !missing.is_empty() {
        eprintln!("notes-app: WARNING: third-party browser files missing (run scripts/fetch-vendor.sh):\n  {}",missing.join("\n  "))
    }
    lectaria::calendar::validate()?;
    let mut cfg = config::from_env(|k| env::var(k).ok())?;
    for field in ["cache_dir","slide_cache","settings"]{
        if !cfg[field].s().is_empty(){
            cfg.set(field,vault::realpath(Path::new(cfg[field].s())).to_string_lossy().into_owned());
        }
    }
    if missing.iter().any(|s| s.starts_with("missing: static/vendor/cm/")) {
        eprintln!("notes-app: WARNING: editor files missing, editing is OFF{}",if
        cfg["writable"].yes(){" (read-only)"}else{""});
        cfg.set("writable", false)
    }
    let mut data =
        settings::load(Path::new(cfg["settings"].s()),
                &root.join("config/settings.example.json"))?;
    let vault =
        Vault::new(Path::new(cfg["vault"].s()),
                &config::ignored(&cfg, &data))?;
    if data["attachment_folder"].null() &&
                let Ok(obs) =
                    lectaria::loads(read_hidden(&vault,
                                ".obsidian/app.json").as_bytes()) &&
            matches!(obs["attachmentFolderPath"],J::Str(_)) {
        let mut candidate = data.clone();
        candidate.set("attachment_folder", &obs["attachmentFolderPath"]);
        if let Ok(d) = settings::validate(&candidate) {
            if cfg["writable"].yes()&&cfg["settings"].truth(){
                let spaces=lectaria::writer::protected(&cfg);
                let result=lectaria::disk::lock(&vault,&spaces)
                    .map_err(lectaria::writer::failure)
                    .and_then(|_guard|lectaria::preferences::persist(&cfg,&data,&d,&settings::digest(&data)));
                if let Err((_,msg))=result{eprintln!("notes-app: WARNING: could not store attachment folder: {}",msg["error"].s())}
            }
            data=d
        }
    }
    let count=lectaria::disk::leftovers(&vault.root);
    if count>0{eprintln!("notes-app: WARNING: {count} leftover temporary files in vault (kept)")}
    let cache=cfg["cache_dir"].s();
    if !cache.is_empty()&&let Ok(entries)=std::fs::read_dir(cache){
        let count=entries.flatten().filter(|e|e.file_name().as_encoded_bytes().starts_with(b".tmp-")).count();
        if count>0{eprintln!("notes-app: WARNING: {count} leftover .tmp- files in cache (kept)")}
    }
    cfg.set("reading_settings",&data);

    let port = u16::try_from(cfg["port"].i()).map_err(|_| "invalid port")?;
    let host = cfg["host"].s().to_owned();
    let origins =
        env::var("NOTES_APP_LAUNCHER_ORIGINS").unwrap_or_else(|_|
                http::DEFAULT_ORIGINS.into());
    let log = env::var("NOTES_APP_LOG").as_deref() != Ok("0");
    let ignore =
        cfg["ignore"].arr().iter().map(|s|
                    settings::repr(s.s())).collect::<Vec<_>>();
    let mode = if cfg["writable"].yes() { "EDITABLE" } else { "read-only" };
    let ignoring =
        if ignore.is_empty() {
            "nothing".into()
        } else { format!("[{}]",ignore.join(", ")) };
    let msg =
        format!("notes-app: serving {} ({mode}, ignoring {ignoring}) on http://{host}:",cfg["vault"].s());
    let app = Arc::new(App::new(cfg, vault, root, &origins, log));

    if env::args().nth(1).as_deref()==Some("mcp"){
        return lectaria::mcp::serve(&app).map_err(|_|"MCP stream closed".into())
    }
    let listener =
        TcpListener::bind((if host.is_empty() { "0.0.0.0" } else { &host },
                        port)).map_err(|e| format!("could not bind: {e}"))?;
    messages(&app.vault, &data, &app.cfg);
    println!("{msg}{}/",listener.local_addr().map_err(|e|e.to_string())?.port());
    lectaria::slides::Worker::start(&app);
    wire::serve(listener, app).map_err(|e| e.to_string())
}
fn main() -> ExitCode {
    match start() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => { eprintln!("{e}"); ExitCode::from(2) }
    }
}
