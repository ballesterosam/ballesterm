//! Búsqueda difusa (⌃R) sobre los comandos únicos del índice con `nucleo-matcher`.

use nucleo_matcher::pattern::{AtomKind, CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};

use crate::index::Unique;

/// Índices (sobre `items`) de los mejores `limit` resultados. Con consulta vacía, los más recientes
/// (`items` ya viene del más reciente al más antiguo). A igual puntuación gana el más reciente.
pub fn fuzzy(items: &[Unique<'_>], query: &str, limit: usize) -> Vec<usize> {
    if query.trim().is_empty() {
        return (0..items.len().min(limit)).collect();
    }
    let mut matcher = Matcher::new(Config::DEFAULT);
    let pattern = Pattern::new(query, CaseMatching::Smart, Normalization::Smart, AtomKind::Fuzzy);
    let mut buf = Vec::new();
    let mut scored: Vec<(u32, usize)> = items
        .iter()
        .enumerate()
        .filter_map(|(i, u)| pattern.score(Utf32Str::new(u.command, &mut buf), &mut matcher).map(|s| (s, i)))
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    scored.truncate(limit);
    scored.into_iter().map(|(_, i)| i).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(c: &str) -> Unique<'_> {
        Unique { command: c, cwd: "/", last_started_at: 0, last_exit: Some(0), count: 1 }
    }

    #[test]
    fn consulta_vacia_devuelve_los_recientes() {
        let items = [u("c"), u("b"), u("a")];
        assert_eq!(fuzzy(&items, "", 2), [0, 1]);
    }

    #[test]
    fn difusa_y_desempate() {
        let items = [u("cargo build"), u("git status"), u("git stash"), u("grep -r status .")];
        let r = fuzzy(&items, "gst", 10);
        assert!(r.contains(&1) && r.contains(&2));
        assert!(!r.contains(&0));
        let r = fuzzy(&items, "status", 10);
        assert_eq!(r[0], 1);
        assert_eq!(fuzzy(&items, "zzzz", 10), Vec::<usize>::new());
    }
}
