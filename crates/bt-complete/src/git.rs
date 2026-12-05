//! Git: ramas, etiquetas y remotos leyendo `.git` (sin lanzar procesos).

use std::path::{Path, PathBuf};

use crate::{Candidate, Env, Kind};

/// Directorio común del repositorio que contiene `cwd` (worktrees: sigue `commondir`).
fn git_dir(cwd: &Path) -> Option<PathBuf> {
    let mut d = Some(cwd);
    while let Some(p) = d {
        let g = p.join(".git");
        if g.is_dir() {
            return Some(g);
        }
        if g.is_file() {
            let txt = std::fs::read_to_string(&g).ok()?;
            let target = txt.trim().strip_prefix("gitdir:")?.trim();
            let t = if Path::new(target).is_absolute() { PathBuf::from(target) } else { p.join(target) };
            return Some(match std::fs::read_to_string(t.join("commondir")) {
                Ok(c) => t.join(c.trim()),
                Err(_) => t,
            });
        }
        d = p.parent();
    }
    None
}

pub fn refs(env: &Env, out: &mut Vec<Candidate>) {
    let Some(g) = git_dir(&env.cwd) else { return };
    let mut push = |name: String, desc: &str, w: u32| {
        out.push(Candidate { insert: crate::commands::escape(&name), display: name, kind: Kind::GitRef, desc: Some(desc.into()), score: w });
    };
    let walk = |sub: &str, strip: &str, desc: &str, w: u32, push: &mut dyn FnMut(String, &str, u32)| {
        let base = g.join(sub);
        let mut stack = vec![base.clone()];
        while let Some(d) = stack.pop() {
            let Ok(rd) = std::fs::read_dir(&d) else { continue };
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                } else if let Ok(rel) = p.strip_prefix(&base) {
                    let n = rel.to_string_lossy().into_owned();
                    if !n.ends_with("/HEAD") && n != "HEAD" {
                        push(format!("{strip}{n}"), desc, w);
                    }
                }
            }
        }
    };
    walk("refs/heads", "", "branch", 5, &mut push);
    walk("refs/remotes", "", "remote branch", 3, &mut push);
    walk("refs/tags", "", "tag", 2, &mut push);
    // packed-refs: `<sha> refs/heads/x`
    if let Ok(txt) = std::fs::read_to_string(g.join("packed-refs")) {
        for l in txt.lines().filter(|l| !l.starts_with(['#', '^'])) {
            let Some((_, r)) = l.split_once(' ') else { continue };
            if let Some(n) = r.strip_prefix("refs/heads/") {
                push(n.to_owned(), "branch", 5);
            } else if let Some(n) = r.strip_prefix("refs/remotes/") {
                if !n.ends_with("/HEAD") {
                    push(n.to_owned(), "remote branch", 3);
                }
            } else if let Some(n) = r.strip_prefix("refs/tags/") {
                push(n.to_owned(), "tag", 2);
            }
        }
    }
    push("HEAD".into(), "current commit", 1);
}
