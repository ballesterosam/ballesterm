//! Ranking: coincidencia difusa (`nucleo`) × peso del tipo de candidato.

use nucleo_matcher::pattern::{AtomKind, CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};

use crate::{Candidate, MAX_ITEMS};

/// Deduplica, puntúa contra `word` (su último componente de ruta), descarta lo que no encaja y ordena.
pub fn finish(word: &str, items: &mut Vec<Candidate>) {
    let needle = word.rsplit('/').next().unwrap_or("");
    let mut seen = std::collections::HashSet::new();
    items.retain(|c| seen.insert((c.insert.clone(), c.kind)));
    if !needle.is_empty() {
        let mut matcher = Matcher::new(Config::DEFAULT);
        let pattern = Pattern::new(needle, CaseMatching::Smart, Normalization::Smart, AtomKind::Fuzzy);
        let lower = needle.to_lowercase();
        let mut buf = Vec::new();
        items.retain_mut(|c| {
            let name = c.display.trim_end_matches('/');
            let Some(s) = pattern.score(Utf32Str::new(name, &mut buf), &mut matcher) else { return false };
            let prefix = if name.to_lowercase().starts_with(&lower) { 10_000 } else { 0 };
            c.score = c.score.saturating_mul(10).saturating_add(s + prefix);
            true
        });
    }
    items.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.display.len().cmp(&b.display.len())).then_with(|| a.display.cmp(&b.display)));
    items.truncate(MAX_ITEMS);
}
