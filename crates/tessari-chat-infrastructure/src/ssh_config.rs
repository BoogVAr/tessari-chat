//! Read-only `~/.ssh/config` parser producing validated import candidates (`SH1`).

use std::collections::BTreeSet;
use std::io::Read;
use std::path::Path;

use tessari_chat_types::{
    validate_port_u32, validate_ssh_host_draft, SshConfigCandidate, DEFAULT_SSH_PORT,
};

/// Parses `ssh_config` text into concrete validated host alias candidates.
pub fn parse_ssh_config_text(text: &str) -> Vec<SshConfigCandidate> {
    let mut out = Vec::new();
    let mut seen_aliases: BTreeSet<String> = BTreeSet::new();
    let mut cur_aliases: Vec<String> = Vec::new();
    let mut cur_host: Option<String> = None;
    let mut cur_port: Option<u16> = None;
    let mut cur_user: Option<String> = None;
    let mut cur_ident: Option<String> = None;
    let mut cur_bad = false;

    let flush = |out: &mut Vec<SshConfigCandidate>,
                 seen: &mut BTreeSet<String>,
                 aliases: &[String],
                 host: &Option<String>,
                 port: Option<u16>,
                 user: &Option<String>,
                 ident: &Option<String>,
                 bad: bool| {
        if bad {
            return;
        }
        for alias in aliases {
            if alias.contains('*') || alias.contains('?') || !seen.insert(alias.clone()) {
                continue;
            }
            let candidate = SshConfigCandidate {
                alias: alias.clone(),
                hostname: host.clone().unwrap_or_else(|| alias.clone()),
                port: port.unwrap_or(DEFAULT_SSH_PORT),
                username: user.clone().unwrap_or_default(),
                identity_file: ident.clone(),
            };
            if validate_ssh_host_draft(&candidate.to_draft()).is_ok() {
                out.push(candidate);
            }
        }
    };

    for raw in text.lines() {
        let line = strip_comment(raw).trim();
        if line.is_empty() {
            continue;
        }
        if let Some((key, val)) = parse_kv(line) {
            match key.as_str() {
                "host" => {
                    flush(
                        &mut out,
                        &mut seen_aliases,
                        &cur_aliases,
                        &cur_host,
                        cur_port,
                        &cur_user,
                        &cur_ident,
                        cur_bad,
                    );
                    cur_aliases = val.split_whitespace().map(str::to_string).collect();
                    cur_host = None;
                    cur_port = None;
                    cur_user = None;
                    cur_ident = None;
                    cur_bad = false;
                }
                "include" => continue,
                _ if cur_aliases.is_empty() => continue,
                "hostname" if cur_host.is_none() => cur_host = Some(val),
                "user" if cur_user.is_none() => cur_user = Some(val),
                "identityfile" if cur_ident.is_none() => cur_ident = Some(val),
                "port" if cur_port.is_none() => {
                    if let Some(p16) = val
                        .parse::<u32>()
                        .ok()
                        .and_then(|p| validate_port_u32(p).ok())
                    {
                        cur_port = Some(p16);
                    } else {
                        cur_bad = true;
                    }
                }
                _ => {}
            }
        }
    }
    flush(
        &mut out,
        &mut seen_aliases,
        &cur_aliases,
        &cur_host,
        cur_port,
        &cur_user,
        &cur_ident,
        cur_bad,
    );
    out
}

/// Reads one SSH config file read-only (missing file -> empty list, file never created).
pub fn read_ssh_config_hosts(path: &Path) -> std::io::Result<Vec<SshConfigCandidate>> {
    let mut file = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut text = String::new();
    file.read_to_string(&mut text)?;
    Ok(parse_ssh_config_text(&text))
}

fn strip_comment(line: &str) -> &str {
    let mut quote: Option<char> = None;
    for (idx, ch) in line.char_indices() {
        match quote {
            Some(q) if ch == q => quote = None,
            Some(_) => {}
            None if ch == '\'' || ch == '"' => quote = Some(ch),
            None if ch == '#' => return &line[..idx],
            None => {}
        }
    }
    line
}

fn parse_kv(trimmed: &str) -> Option<(String, String)> {
    let (key, raw_val) = match trimmed
        .char_indices()
        .find(|(_, c)| *c == '=' || c.is_whitespace())
    {
        Some((pos, _)) => {
            let rest = trimmed[pos..]
                .trim_start_matches(|c: char| c.is_whitespace() || c == '=')
                .trim();
            (&trimmed[..pos], rest)
        }
        None => (trimmed, ""),
    };
    let key_l = key.to_ascii_lowercase();
    if key_l.is_empty() {
        return None;
    }
    let bytes = raw_val.as_bytes();
    let val = if bytes.len() >= 2
        && ((bytes[0] == b'"' && bytes[bytes.len() - 1] == b'"')
            || (bytes[0] == b'\'' && bytes[bytes.len() - 1] == b'\''))
    {
        &raw_val[1..raw_val.len() - 1]
    } else {
        raw_val
    };
    Some((key_l, val.to_string()))
}

#[cfg(test)]
#[path = "ssh_config_tests.rs"]
mod ssh_config_tests;
