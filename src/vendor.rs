use std::{fs, path::Path};
pub fn problems(root: &Path) -> Result<Vec<String>, String> {
    let lock =
        fs::read_to_string(root.join("scripts/vendor.lock")).map_err(|e|
                    e.to_string())?;
    let mut out = vec![];
    for line in
        lock.lines().filter(|s| !s.trim().is_empty() && !s.starts_with('#')) {
        let fields: Vec<_> = line.split_whitespace().collect();
        let [served, want, _, _] =
            fields[..] else { return Err("bad vendor.lock".into()) };
        let rel = format!("static/vendor/{served}");
        let p = root.join(&rel);
        if !p.is_file() {
            out.push(format!("missing: {rel}"))
        } else {
            let mut f = fs::File::open(p).map_err(|e| e.to_string())?;
            let mut h = ring::digest::Context::new(&ring::digest::SHA256);
            let mut buf = [0; 32768];
            loop {
                let n =
                    std::io::Read::read(&mut f,
                                &mut buf).map_err(|e| e.to_string())?;
                if n == 0 { break }
                h.update(&buf[..n])
            }
            if h.finish().as_ref().iter().map(|v|
                                format!("{v:02x}")).collect::<String>() != want {
                out.push(format!("sha256 mismatch: {rel}"))
            }
        }
    }
    Ok(out)
}
