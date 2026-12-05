//! SSH: hosts de `~/.ssh/config` (sin comodines) y `known_hosts` (sin hashear).

use crate::{Candidate, Env, Kind};

pub fn hosts(env: &Env, out: &mut Vec<Candidate>) {
    let Some(home) = &env.home else { return };
    if let Ok(cfg) = std::fs::read_to_string(home.join(".ssh/config")) {
        for l in cfg.lines() {
            let l = l.trim();
            let Some(rest) = l.strip_prefix("Host ").or_else(|| l.strip_prefix("Host\t")) else { continue };
            for h in rest.split_whitespace().filter(|h| !h.contains(['*', '?', '!'])) {
                out.push(Candidate { insert: h.to_owned(), display: h.to_owned(), kind: Kind::Host, desc: Some("ssh config".into()), score: 5 });
            }
        }
    }
    if let Ok(kh) = std::fs::read_to_string(home.join(".ssh/known_hosts")) {
        for l in kh.lines() {
            let Some(first) = l.split_whitespace().next() else { continue };
            if first.starts_with('|') {
                continue; // hosts hasheados
            }
            for h in first.split(',') {
                let h = h.trim_start_matches('[').split(']').next().unwrap_or(h);
                if !h.is_empty() && !h.contains(['*', '?']) {
                    out.push(Candidate { insert: h.to_owned(), display: h.to_owned(), kind: Kind::Host, desc: Some("known_hosts".into()), score: 2 });
                }
            }
        }
    }
}
