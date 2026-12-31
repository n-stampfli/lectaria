//! Starts the built program on a copy of the demo vault and asks it a few things over HTTP.
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::TcpStream,
    path::Path,
    process::{Command, Stdio},
};

fn copy(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy(&entry.path(), &target)
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

fn get(address: &str, path: &str) -> String {
    let mut stream = TcpStream::connect(address).unwrap();
    write!(stream, "GET {path} HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\n\r\n").unwrap();
    let mut reply = Vec::new();
    stream.read_to_end(&mut reply).unwrap();
    String::from_utf8_lossy(&reply).into_owned()
}

#[test]
fn serves_the_demo_vault_read_only_with_ai_off() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let vault = std::env::temp_dir().join(format!("lectaria-smoke-{}", std::process::id()));
    copy(&root.join("example-vault"), &vault);
    let mut server = Command::new(env!("CARGO_BIN_EXE_lectaria"))
        .current_dir(root)
        .env_clear()
        .env("VAULT_DIR", &vault)
        .env("NOTES_APP_PORT", "0")
        .env("NOTES_APP_SETTINGS", "")
        .env("NOTES_APP_CACHE_DIR", "")
        .env("NOTES_APP_SLIDE_TEXT", "0")
        .env("NOTES_APP_LOG", "0")
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(server.stdout.take().unwrap()).read_line(&mut line).unwrap();
    let address = line.trim().rsplit_once("http://").map(|(_, a)| a.trim_end_matches('/').to_owned());
    let replies = address.map(|a| [get(&a, "/"), get(&a, "/api/tree"), get(&a, "/api/ai-provider")]);
    server.kill().unwrap();
    server.wait().unwrap();
    fs::remove_dir_all(&vault).unwrap();
    let [page, tree, ai] = replies.expect("the server did not print its address");
    assert!(page.contains(" 200 OK\r\n") && page.contains("<title>Lectaria</title>"), "{page}");
    assert!(tree.contains("Lecture 01 Membranes"), "{tree}");
    assert!(ai.contains("\"on\": false") || ai.contains("\"on\":false"), "{ai}");
}
