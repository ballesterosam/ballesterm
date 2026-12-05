//! Índice en memoria de las ejecuciones recientes: `↑`, sugerencias y `⌃R` nunca tocan SQLite.

use std::collections::{HashMap, HashSet, VecDeque};

use crate::store::Entry;

/// Ejecuciones que se mantienen en memoria (las más recientes).
pub const MAX_INDEX: usize = 20_000;

#[derive(Clone, Debug)]
pub struct Exec {
    pub command: Box<str>,
    pub cwd: Box<str>,
    pub started_at: i64,
    pub exit_code: Option<i32>,
}

/// Un comando único con sus estadísticas, para la búsqueda difusa.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unique<'a> {
    pub command: &'a str,
    /// cwd de la última ejecución.
    pub cwd: &'a str,
    pub last_started_at: i64,
    pub last_exit: Option<i32>,
    pub count: usize,
}

#[derive(Default)]
pub struct Index {
    execs: VecDeque<Exec>,
}

impl Index {
    pub fn len(&self) -> usize {
        self.execs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.execs.is_empty()
    }

    pub fn push(&mut self, e: &Entry) {
        self.execs.push_back(Exec { command: e.command.as_str().into(), cwd: e.cwd.as_str().into(), started_at: e.started_at, exit_code: e.exit_code });
        while self.execs.len() > MAX_INDEX {
            self.execs.pop_front();
        }
    }

    /// Antepone entradas más antiguas (de la más antigua a la más reciente), p. ej. las cargadas de
    /// SQLite mientras ya se estaban registrando comandos nuevos.
    pub fn prepend(&mut self, older: &[Entry]) {
        let room = MAX_INDEX.saturating_sub(self.execs.len());
        let skip = older.len().saturating_sub(room);
        for e in older[skip..].iter().rev() {
            self.execs.push_front(Exec { command: e.command.as_str().into(), cwd: e.cwd.as_str().into(), started_at: e.started_at, exit_code: e.exit_code });
        }
    }

    pub fn clear(&mut self) {
        self.execs.clear();
    }

    /// Comandos únicos para recorrer con `↑`: primero los ejecutados en `cwd` (recientes primero) y
    /// después el resto. Con `prefix` solo los que empiezan por él.
    pub fn walk(&self, cwd: &str, prefix: &str) -> Vec<&str> {
        let mut seen: HashSet<&str> = HashSet::new();
        let mut out = Vec::new();
        for same in [true, false] {
            for e in self.execs.iter().rev() {
                if (&*e.cwd == cwd) != same || !e.command.starts_with(prefix) {
                    continue;
                }
                if seen.insert(&e.command) {
                    out.push(&*e.command);
                }
            }
        }
        out
    }

    /// Mejor texto fantasma para `prefix`: el más reciente que lo continúa, mejor si fue en `cwd`.
    pub fn suggest(&self, prefix: &str, cwd: &str) -> Option<&str> {
        if prefix.is_empty() {
            return None;
        }
        let mut other = None;
        for e in self.execs.iter().rev() {
            if e.command.len() > prefix.len() && e.command.starts_with(prefix) && !e.command.contains('\n') {
                if &*e.cwd == cwd {
                    return Some(&e.command);
                }
                other.get_or_insert(&*e.command);
            }
        }
        other
    }

    /// Comandos únicos, el más reciente primero, con recuento y última ejecución.
    pub fn unique(&self) -> Vec<Unique<'_>> {
        let mut pos: HashMap<&str, usize> = HashMap::new();
        let mut out: Vec<Unique<'_>> = Vec::new();
        for e in self.execs.iter().rev() {
            match pos.get(&*e.command) {
                Some(&i) => out[i].count += 1,
                None => {
                    pos.insert(&e.command, out.len());
                    out.push(Unique { command: &e.command, cwd: &e.cwd, last_started_at: e.started_at, last_exit: e.exit_code, count: 1 });
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(cmd: &str, cwd: &str, t: i64) -> Entry {
        Entry { command: cmd.into(), cwd: cwd.into(), exit_code: Some(0), started_at: t, duration_ms: 0, pane_id: String::new(), shell: String::new() }
    }

    fn idx() -> Index {
        let mut i = Index::default();
        for (c, d, t) in [("ls", "/a", 1), ("git status", "/b", 2), ("git commit", "/a", 3), ("ls", "/b", 4), ("git push", "/b", 5)] {
            i.push(&e(c, d, t));
        }
        i
    }

    #[test]
    fn up_prioriza_el_cwd_y_deduplica() {
        let i = idx();
        assert_eq!(i.walk("/a", ""), ["git commit", "ls", "git push", "git status"]);
        assert_eq!(i.walk("/b", ""), ["git push", "ls", "git status", "git commit"]);
    }

    #[test]
    fn up_filtra_por_prefijo() {
        let i = idx();
        assert_eq!(i.walk("/a", "git"), ["git commit", "git push", "git status"]);
        assert!(i.walk("/a", "zzz").is_empty());
    }

    #[test]
    fn sugerencia() {
        let i = idx();
        assert_eq!(i.suggest("git", "/a"), Some("git commit"));
        assert_eq!(i.suggest("git", "/b"), Some("git push"));
        assert_eq!(i.suggest("git push", "/b"), None);
        assert_eq!(i.suggest("", "/b"), None);
        assert_eq!(i.suggest("git s", "/zzz"), Some("git status"));
    }

    #[test]
    fn unicos_con_recuento() {
        let i = idx();
        let u = i.unique();
        assert_eq!(u.len(), 4);
        assert_eq!((u[1].command, u[1].count, u[1].cwd), ("ls", 2, "/b"));
    }

    #[test]
    fn tope_y_prepend() {
        let mut i = Index::default();
        for n in 0..(MAX_INDEX + 5) {
            i.push(&e(&format!("c{n}"), "/", n as i64));
        }
        assert_eq!(i.len(), MAX_INDEX);
        let mut j = Index::default();
        j.push(&e("nuevo", "/", 100));
        j.prepend(&[e("viejo1", "/", 1), e("viejo2", "/", 2)]);
        assert_eq!(j.walk("/", ""), ["nuevo", "viejo2", "viejo1"]);
    }
}
