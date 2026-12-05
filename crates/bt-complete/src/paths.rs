//! Rutas: lista el directorio del token (con `~` y rutas relativas al cwd).

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use crate::commands::escape;
use crate::token::Context;
use crate::{Candidate, Env, Kind};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Only {
    Any,
    Dirs,
    Executables,
}

pub fn complete(ctx: &Context, env: &Env, only: Only, out: &mut Vec<Candidate>) {
    let word = ctx.current.as_str();
    let (dir_part, name_part) = match word.rfind('/') {
        Some(i) => (&word[..=i], &word[i + 1..]),
        None => ("", word),
    };
    let dir: PathBuf = if let Some(rest) = dir_part.strip_prefix('~') {
        match &env.home {
            Some(h) => h.join(rest.trim_start_matches('/')),
            None => return,
        }
    } else if dir_part.starts_with('/') {
        PathBuf::from(dir_part)
    } else if dir_part.is_empty() {
        env.cwd.clone()
    } else {
        env.cwd.join(dir_part)
    };
    // `~` solo (sin barra): propone `~/`.
    if word == "~" {
        out.push(Candidate { insert: "~/".into(), display: "~/".into(), kind: Kind::Dir, desc: None, score: 5 });
        return;
    }
    let Ok(rd) = std::fs::read_dir(&dir) else { return };
    let show_hidden = name_part.starts_with('.');
    let lower = name_part.to_lowercase();
    for e in rd.flatten() {
        let Some(name) = e.file_name().to_str().map(str::to_owned) else { continue };
        if !show_hidden && name.starts_with('.') {
            continue;
        }
        if !lower.is_empty() && !name.to_lowercase().contains(&lower) && !is_subsequence(&lower, &name.to_lowercase()) {
            continue;
        }
        let md = std::fs::metadata(e.path()).ok();
        let is_dir = md.as_ref().is_some_and(|m| m.is_dir());
        match only {
            Only::Dirs if !is_dir => continue,
            Only::Executables if !is_dir && !md.as_ref().is_some_and(|m| m.permissions().mode() & 0o111 != 0) => continue,
            _ => {}
        }
        let display = if is_dir { format!("{name}/") } else { name.clone() };
        // Si el token ya iba entre comillas, solo se escapa el cierre; el resto se escribe tal cual.
        let tail = if ctx.quote.is_some() { name.clone() } else { escape(&name) };
        let mut insert = format!("{}{}{}", dir_part_for_insert(dir_part, ctx.quote), tail, if is_dir { "/" } else { "" });
        if ctx.quote.is_some() && !is_dir {
            insert.push(ctx.quote.unwrap());
        }
        out.push(Candidate { insert, display, kind: if is_dir { Kind::Dir } else { Kind::File }, desc: None, score: if is_dir { 2 } else { 1 } });
    }
}

/// La parte de directorio ya escrita se reescribe escapada (el token de la línea tiene los escapes).
fn dir_part_for_insert(dir_part: &str, quote: Option<char>) -> String {
    if quote.is_some() {
        return dir_part.to_owned();
    }
    // `~` y `/` se conservan; el resto de metacaracteres se escapa.
    dir_part.split('/').map(|s| if s == "~" { s.to_owned() } else { escape(s) }).collect::<Vec<_>>().join("/")
}

fn is_subsequence(needle: &str, hay: &str) -> bool {
    let mut it = hay.chars();
    needle.chars().all(|c| it.any(|h| h == c))
}
