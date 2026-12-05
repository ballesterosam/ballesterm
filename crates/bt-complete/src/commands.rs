//! Comandos: ejecutables de `$PATH` (índice con caché por mtime de cada directorio), alias/funciones
//! del shell (633;P) y builtins.

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::time::{Instant, SystemTime};

use crate::{Candidate, Env, Kind};

const BUILTINS: [&str; 27] = [
    "cd", "echo", "export", "alias", "unalias", "source", "exit", "type", "which", "history", "pwd", "set", "unset", "jobs", "fg", "bg", "test",
    "eval", "exec", "read", "printf", "kill", "wait", "ulimit", "umask", "pushd", "popd",
];

#[derive(Default)]
pub struct Index {
    stamps: Vec<(PathBuf, Option<SystemTime>)>,
    names: Vec<String>,
}

impl Index {
    /// Reescanea solo si algún directorio de `$PATH` cambió (un `stat` por directorio). Si se agota
    /// el presupuesto a medias, el índice parcial se usa pero no se da por bueno: se reintenta.
    pub fn refresh(&mut self, dirs: &[PathBuf], deadline: Instant) {
        let now: Vec<(PathBuf, Option<SystemTime>)> =
            dirs.iter().map(|d| (d.clone(), std::fs::metadata(d).and_then(|m| m.modified()).ok())).collect();
        if now == self.stamps && !self.stamps.is_empty() {
            return;
        }
        let mut names = Vec::with_capacity(self.names.len().max(2048));
        let mut complete = true;
        for d in dirs {
            if Instant::now() >= deadline {
                complete = false;
                break;
            }
            let Ok(rd) = std::fs::read_dir(d) else { continue };
            for e in rd.flatten() {
                let Ok(md) = std::fs::metadata(e.path()) else { continue };
                if md.is_file() && md.permissions().mode() & 0o111 != 0 {
                    if let Some(n) = e.file_name().to_str() {
                        names.push(n.to_owned());
                    }
                }
            }
        }
        names.sort_unstable();
        names.dedup();
        self.names = names;
        self.stamps = if complete { now } else { Vec::new() };
    }
}

impl Index {
    pub fn contains(&self, name: &str) -> bool {
        self.names.binary_search_by(|n| n.as_str().cmp(name)).is_ok()
    }

    pub fn has_prefix(&self, prefix: &str) -> bool {
        let i = self.names.partition_point(|n| n.as_str() < prefix);
        self.names.get(i).is_some_and(|n| n.starts_with(prefix))
    }

    pub fn is_empty(&self) -> bool {
        self.names.is_empty()
    }
}

pub const BUILTIN_NAMES: &[&str] = &BUILTINS;

/// Palabras reservadas del shell: válidas aunque no estén en `$PATH`.
pub const KEYWORDS: [&str; 20] =
    ["if", "then", "else", "elif", "fi", "for", "while", "until", "do", "done", "case", "esac", "function", "select", "time", "coproc", "{", "}", "[[", "!"];

pub fn complete(idx: &Index, env: &Env, word: &str, out: &mut Vec<Candidate>) {
    if word.is_empty() {
        return; // Tab sobre una línea vacía no vuelca todo el PATH
    }
    let lower = word.to_lowercase();
    let push = |out: &mut Vec<Candidate>, n: &str, kind: Kind, w: u32| {
        out.push(Candidate { insert: escape(n), display: n.to_owned(), kind, desc: None, score: w });
    };
    for a in &env.aliases {
        if a.to_lowercase().contains(&lower) {
            push(out, a, Kind::Alias, 6);
        }
    }
    for b in BUILTINS {
        if b.contains(word) {
            push(out, b, Kind::Command, 5);
        }
    }
    // Los nombres empiezan por el prefijo (búsqueda binaria) o lo contienen (recorrido lineal acotado).
    let start = idx.names.partition_point(|n| n.as_str() < word);
    let mut prefix_hits = 0;
    for n in &idx.names[start..] {
        if !n.starts_with(word) {
            break;
        }
        push(out, n, Kind::Command, 4);
        prefix_hits += 1;
    }
    if prefix_hits < 8 {
        for n in &idx.names {
            if !n.starts_with(word) && n.to_lowercase().contains(&lower) {
                push(out, n, Kind::Command, 3);
            }
        }
    }
}

/// Escapa lo que el shell interpretaría (espacios, comillas, metacaracteres).
pub fn escape(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        if " \t\\'\"()[]{}<>|&;*?$`!#".contains(c) {
            o.push('\\');
        }
        o.push(c);
    }
    o
}
