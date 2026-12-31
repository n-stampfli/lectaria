//! A port of Python 3.13 urllib.parse.urlsplit (PSF license, see THIRD-PARTY.md).

/// The text of Python's ValueError.
pub type Fail = String;

const C0_OR_SPACE: fn(char) -> bool = |c| c <= ' ';
/// Characters whose NFKC form contains one of / ? # @ : (urllib's _checknetloc raises on them in a host).
const NFKC_SPECIAL: [u32; 19] = [
    0x2047, 0x2048, 0x2049, 0x2100, 0x2101, 0x2105, 0x2106, 0x2a74, 0xfe13, 0xfe16, 0xfe55, 0xfe56, 0xfe5f, 0xfe6b, 0xff03, 0xff0f,
    0xff1a, 0xff1f, 0xff20,
];

#[derive(Clone, Debug, Default)]
pub struct Split {
    pub scheme: String,
    pub netloc: String,
    pub path: String,
    pub query: String,
    pub fragment: String,
}

const INVALID_V6: &str = "Invalid IPv6 URL";

/// _check_bracketed_host(): the ValueError it raises, if any.
fn bracketed_host_check(host: &str) -> Result<(), Fail> {
    if bracketed_host_ok(host) {
        return Ok(());
    }
    if host.starts_with('v') {
        return Err("IPvFuture address is invalid".into());
    }
    if host.parse::<std::net::Ipv4Addr>().is_ok() {
        return Err("An IPv4 address cannot be in brackets".into());
    }
    Err(format!("'{host}' does not appear to be an IPv4 or IPv6 address"))
}

fn bracketed_host_ok(host: &str) -> bool {
    if let Some(rest) = host.strip_prefix('v') {
        // \Av[a-fA-F0-9]+\..+\Z  (no line break at the end: \Z)
        let digits = rest.chars().take_while(char::is_ascii_hexdigit).count();
        let after = &rest[digits..];
        return digits > 0 && after.starts_with('.') && after.len() > 1;
    }
    let address = match host.split_once('%') {
        Some((a, zone)) if !zone.is_empty() && !zone.contains('%') => a,
        Some(_) => return false,
        None => host,
    };
    address.contains(':') && address.parse::<std::net::Ipv6Addr>().is_ok()
}

fn check_bracketed_netloc(netloc: &str) -> Result<(), Fail> {
    let hostport = netloc.rsplit('@').next().unwrap_or("");
    let hostname = match hostport.split_once('[') {
        Some((before, bracketed)) => {
            if !before.is_empty() {
                return Err(INVALID_V6.into());
            }
            let (hostname, port) = bracketed.split_once(']').unwrap_or((bracketed, ""));
            if !port.is_empty() && !port.starts_with(':') {
                return Err(INVALID_V6.into());
            }
            hostname
        }
        None => hostport.split(':').next().unwrap_or(""),
    };
    bracketed_host_check(hostname)
}

fn check_netloc(netloc: &str) -> Result<(), Fail> {
    if netloc.is_ascii() {
        return Ok(());
    }
    if netloc.chars().any(|c| NFKC_SPECIAL.contains(&u32::from(c))) {
        Err(format!("netloc '{netloc}' contains invalid characters under NFKC normalization"))
    } else {
        Ok(())
    }
}

fn split_netloc(url: &str, start: usize) -> (&str, &str) {
    let delim = url[start..].find(['/', '?', '#']).map_or(url.len(), |i| start + i);
    (&url[start..delim], &url[delim..])
}

pub fn urlsplit(url: &str) -> Result<Split, Fail> {
    let url = url.trim_start_matches(C0_OR_SPACE);
    let cleaned: String;
    let mut url = if url.contains(['\t', '\r', '\n']) {
        cleaned = url.chars().filter(|c| !matches!(c, '\t' | '\r' | '\n')).collect();
        cleaned.as_str()
    } else {
        url
    };
    let mut out = Split::default();
    if let Some(i) = url.find(':').filter(|&i| i > 0) {
        let name = &url[..i];
        if name.starts_with(|c: char| c.is_ascii_alphabetic()) && name.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c)) {
            out.scheme = name.to_lowercase();
            url = &url[i + 1..];
        }
    }
    if url.starts_with("//") {
        let (netloc, rest) = split_netloc(url, 2);
        if (netloc.contains('[') && !netloc.contains(']')) || (netloc.contains(']') && !netloc.contains('[')) {
            return Err(INVALID_V6.into());
        }
        if netloc.contains('[') {
            check_bracketed_netloc(netloc)?;
        }
        out.netloc = netloc.to_string();
        url = rest;
    }
    if let Some((before, fragment)) = url.split_once('#') {
        out.fragment = fragment.to_string();
        url = before;
    }
    if let Some((before, query)) = url.split_once('?') {
        out.query = query.to_string();
        url = before;
    }
    check_netloc(&out.netloc)?;
    out.path = url.to_string();
    Ok(out)
}

