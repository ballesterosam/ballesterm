//! Scripts del proyecto: `package.json`, `Makefile`, `justfile` y `Cargo.toml`.

use std::path::{Path, PathBuf};

use crate::{Candidate, Env, Kind};

/// Primer fichero `name` subiendo desde `cwd`.
fn find_up(cwd: &Path, names: &[&str]) -> Option<PathBuf> {
    let mut d = Some(cwd);
    while let Some(p) = d {
        for n in names {
            let f = p.join(n);
            if f.is_file() {
                return Some(f);
            }
        }
        d = p.parent();
    }
    None
}

fn script(name: &str, desc: Option<String>) -> Candidate {
    Candidate { insert: crate::commands::escape(name), display: name.to_owned(), kind: Kind::Script, desc, score: 5 }
}

pub fn npm(env: &Env, out: &mut Vec<Candidate>) {
    let Some(f) = find_up(&env.cwd, &["package.json"]) else { return };
    let Ok(txt) = std::fs::read_to_string(f) else { return };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&txt) else { return };
    let Some(scripts) = v.get("scripts").and_then(|s| s.as_object()) else { return };
    for (k, cmd) in scripts {
        out.push(script(k, cmd.as_str().map(str::to_owned)));
    }
}

pub fn make(env: &Env, out: &mut Vec<Candidate>) {
    let Some(f) = find_up(&env.cwd, &["GNUmakefile", "makefile", "Makefile"]) else { return };
    let Ok(txt) = std::fs::read_to_string(f) else { return };
    for l in txt.lines() {
        if l.starts_with(['\t', ' ', '#', '.']) {
            continue;
        }
        let Some((targets, rest)) = l.split_once(':') else { continue };
        if rest.starts_with('=') || targets.contains(['=', '$', '%']) {
            continue;
        }
        for t in targets.split_whitespace() {
            out.push(script(t, None));
        }
    }
}

pub fn just(env: &Env, out: &mut Vec<Candidate>) {
    let Some(f) = find_up(&env.cwd, &["justfile", "Justfile", ".justfile"]) else { return };
    let Ok(txt) = std::fs::read_to_string(f) else { return };
    let mut doc: Option<String> = None;
    for l in txt.lines() {
        if let Some(c) = l.strip_prefix('#') {
            doc = Some(c.trim().to_owned());
            continue;
        }
        let d = doc.take();
        if l.starts_with([' ', '\t']) || !l.contains(':') || l.contains(":=") {
            continue;
        }
        let head = l.split(':').next().unwrap_or("");
        let name = head.trim_start_matches('@').split_whitespace().next().unwrap_or("");
        if !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
            out.push(script(name, d));
        }
    }
}

/// Destinos de `cargo run/build/test`: binarios, ejemplos y tests según el flag previo.
pub fn cargo(env: &Env, prev: Option<&str>, out: &mut Vec<Candidate>) {
    let Some(f) = find_up(&env.cwd, &["Cargo.toml"]) else { return };
    let dir = f.parent().unwrap_or(&env.cwd).to_path_buf();
    let list = |sub: &str, out: &mut Vec<Candidate>| {
        let Ok(rd) = std::fs::read_dir(dir.join(sub)) else { return };
        for e in rd.flatten() {
            let p = e.path();
            let name = if p.is_dir() { p.file_name().and_then(|n| n.to_str()).map(str::to_owned) } else { p.file_stem().and_then(|n| n.to_str()).map(str::to_owned) };
            if let Some(n) = name {
                out.push(script(&n, Some(sub.into())));
            }
        }
    };
    match prev {
        Some("--example") => list("examples", out),
        Some("--test") => list("tests", out),
        Some("--bench") => list("benches", out),
        _ => {
            list("src/bin", out);
            if let Ok(txt) = std::fs::read_to_string(&f) {
                if let Some(n) = txt.lines().filter_map(|l| l.trim().strip_prefix("name")).find_map(|l| l.split('"').nth(1)) {
                    out.push(script(n, Some("package".into())));
                }
            }
        }
    }
}
