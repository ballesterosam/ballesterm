//! Índice en memoria de las notas (⌘P y ⌘⇧F, §3.7), con actualización incremental.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use nucleo_matcher::pattern::{AtomKind, CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};

use crate::frontmatter;
use crate::tree;

/// Notas más grandes que esto no se indexan (un volcado de log no es una nota).
const MAX_NOTE_BYTES: u64 = 1024 * 1024;

#[derive(Clone, Debug)]
pub struct Doc {
    pub path: PathBuf,
    /// Posición de la raíz en la lista de raíces del índice.
    pub root: usize,
    /// Ruta relativa a la raíz, sin la extensión (`ops/deploy`).
    pub rel: String,
    pub title: String,
    pub tags: Vec<String>,
    text: String,
    text_lc: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub path: PathBuf,
    pub title: String,
    /// Línea (desde 1) del fichero completo.
    pub line: usize,
    pub snippet: String,
}

#[derive(Default)]
pub struct Index {
    roots: Vec<PathBuf>,
    docs: BTreeMap<PathBuf, Doc>,
}

impl Index {
    pub fn new(roots: Vec<PathBuf>) -> Index {
        Index { roots, docs: BTreeMap::new() }
    }

    pub fn len(&self) -> usize {
        self.docs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.docs.is_empty()
    }

    pub fn doc(&self, path: &Path) -> Option<&Doc> {
        self.docs.get(path)
    }

    pub fn docs(&self) -> impl Iterator<Item = &Doc> {
        self.docs.values()
    }

    /// Sustituye las raíces y reconstruye todo el índice leyendo el disco.
    pub fn rebuild(&mut self, roots: Vec<PathBuf>) {
        self.roots = roots;
        self.docs.clear();
        for i in 0..self.roots.len() {
            let dir = self.roots[i].clone();
            index_dir(self, &tree::scan(&dir));
        }
    }

    /// Reindexa un fichero tras un cambio externo (lo quita si ya no existe o no es una nota).
    pub fn refresh(&mut self, path: &Path) {
        if !tree::is_note(path) || !path.is_file() {
            self.remove(path);
            return;
        }
        if std::fs::metadata(path).map(|m| m.len() > MAX_NOTE_BYTES).unwrap_or(true) {
            self.remove(path);
            return;
        }
        match std::fs::read_to_string(path) {
            Ok(src) => self.upsert(path, &src),
            Err(_) => self.remove(path),
        }
    }

    /// Alta o actualización con el texto ya leído.
    pub fn upsert(&mut self, path: &Path, src: &str) {
        let Some((root, rel)) = self.locate(path) else { return };
        let (fm, _) = frontmatter::split(src);
        let title = fm.title.unwrap_or_else(|| path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default());
        let doc = Doc { path: path.to_path_buf(), root, rel, title, tags: fm.tags, text: src.to_owned(), text_lc: src.to_lowercase() };
        self.docs.insert(path.to_path_buf(), doc);
    }

    pub fn remove(&mut self, path: &Path) {
        self.docs.remove(path);
    }

    /// Quita todo lo que cuelga de `dir` (carpeta borrada o movida).
    pub fn remove_dir(&mut self, dir: &Path) {
        self.docs.retain(|p, _| !p.starts_with(dir));
    }

    fn locate(&self, path: &Path) -> Option<(usize, String)> {
        // La raíz más específica gana (una raíz de proyecto puede estar dentro de otra).
        let (i, root) = self.roots.iter().enumerate().filter(|(_, r)| path.starts_with(r)).max_by_key(|(_, r)| r.components().count())?;
        let rel = path.strip_prefix(root).ok()?.with_extension("");
        Some((i, rel.to_string_lossy().replace('\\', "/")))
    }

    /// ⌘P: notas por título, ruta y etiquetas (difuso). Sin consulta, por ruta.
    pub fn find_notes(&self, query: &str, limit: usize) -> Vec<&Doc> {
        if query.trim().is_empty() {
            return self.docs.values().take(limit).collect();
        }
        let mut matcher = Matcher::new(Config::DEFAULT);
        let pattern = Pattern::new(query, CaseMatching::Smart, Normalization::Smart, AtomKind::Fuzzy);
        let mut buf = Vec::new();
        let mut score = |s: &str, m: &mut Matcher| pattern.score(Utf32Str::new(s, &mut buf), m).unwrap_or(0);
        let mut scored: Vec<(u32, &Doc)> = self
            .docs
            .values()
            .filter_map(|d| {
                let tags = d.tags.join(" ");
                let s = (score(&d.title, &mut matcher) * 2).max(score(&d.rel, &mut matcher)).max(score(&tags, &mut matcher));
                (s > 0).then_some((s, d))
            })
            .collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.path.cmp(&b.1.path)));
        scored.into_iter().take(limit).map(|(_, d)| d).collect()
    }

    /// ⌘⇧F: texto completo. Todas las palabras de la consulta deben estar en la misma línea;
    /// distingue mayúsculas solo si la consulta lleva alguna.
    pub fn search_text(&self, query: &str, limit: usize) -> Vec<Hit> {
        let terms: Vec<&str> = query.split_whitespace().collect();
        if terms.is_empty() {
            return Vec::new();
        }
        let sensitive = query.chars().any(char::is_uppercase);
        let lowered: Vec<String> = terms.iter().map(|t| t.to_lowercase()).collect();
        let mut hits = Vec::new();
        'docs: for d in self.docs.values() {
            let (hay, needles): (&str, Vec<&str>) =
                if sensitive { (&d.text, terms.clone()) } else { (&d.text_lc, lowered.iter().map(String::as_str).collect()) };
            // `to_lowercase` no cambia el número de líneas, así que ambas versiones casan por posición.
            for (i, (line, orig)) in hay.lines().zip(d.text.lines()).enumerate() {
                if needles.iter().all(|n| line.contains(n)) {
                    hits.push(Hit { path: d.path.clone(), title: d.title.clone(), line: i + 1, snippet: snippet(orig) });
                    if hits.len() >= limit {
                        break 'docs;
                    }
                }
            }
        }
        hits
    }

    /// `[[nombre]]`: por título, nombre de fichero o ruta (`carpeta/nota`), sin distinguir
    /// mayúsculas y sin `#ancla`. Con varias, gana la de la misma raíz y luego la de ruta más corta.
    pub fn resolve_wikilink(&self, name: &str, from_root: usize) -> Option<&Doc> {
        let n = name.split('#').next().unwrap_or("").trim().trim_end_matches(".md").to_lowercase();
        if n.is_empty() {
            return None;
        }
        self.docs
            .values()
            .filter(|d| {
                let rel = d.rel.to_lowercase();
                let stem = rel.rsplit('/').next().unwrap_or(&rel);
                d.title.to_lowercase() == n || stem == n || rel == n || rel.ends_with(&format!("/{n}"))
            })
            .min_by_key(|d| (d.root != from_root, d.rel.len(), d.path.clone()))
    }
}

fn index_dir(idx: &mut Index, entries: &[tree::Entry]) {
    for e in entries {
        match e.kind {
            tree::Kind::Dir => index_dir(idx, &e.children),
            tree::Kind::Note => idx.refresh(&e.path),
        }
    }
}

fn snippet(line: &str) -> String {
    let t = line.trim();
    match t.char_indices().nth(160) {
        Some((i, _)) => format!("{}…", &t[..i]),
        None => t.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn w(root: &Path, rel: &str, body: &str) -> PathBuf {
        let p = root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, body).unwrap();
        p
    }

    fn fixture() -> (tempfile::TempDir, Index) {
        let t = tempfile::tempdir().unwrap();
        let g = t.path().join("global");
        let p = t.path().join("proj");
        w(&g, "deploy.md", "---\ntitle: Desplegar a staging\ntags: [aws, ci]\n---\n# Desplegar\nUsar kubectl apply.\n");
        w(&g, "ops/rollback.md", "Volver atrás con `kubectl rollout undo`.\n");
        w(&g, "ops/notas.txt", "kubectl no indexado");
        w(&p, "deploy.md", "# Deploy del proyecto\nSolo Kubectl en mayúscula.\n");
        let mut idx = Index::default();
        idx.rebuild(vec![p, g]);
        (t, idx)
    }

    #[test]
    fn reconstruye_ambas_raices() {
        let (_t, idx) = fixture();
        assert_eq!(idx.len(), 3);
        let titles: Vec<_> = idx.docs().map(|d| (d.root, d.rel.as_str(), d.title.as_str())).collect();
        assert!(titles.contains(&(0, "deploy", "deploy")));
        assert!(titles.contains(&(1, "deploy", "Desplegar a staging")));
        assert!(titles.contains(&(1, "ops/rollback", "rollback")));
    }

    #[test]
    fn fuzzy_por_titulo_ruta_y_tags() {
        let (_t, idx) = fixture();
        let r = |q: &str| idx.find_notes(q, 10).iter().map(|d| d.rel.clone()).collect::<Vec<_>>();
        assert!(r("despl").contains(&"deploy".to_owned()));
        assert_eq!(r("rollb"), ["ops/rollback"]);
        assert_eq!(r("aws"), ["deploy"]);
        assert!(r("zzzzq").is_empty());
        assert_eq!(idx.find_notes("", 2).len(), 2);
    }

    #[test]
    fn texto_completo_y_mayusculas() {
        let (_t, idx) = fixture();
        let hits = idx.search_text("kubectl", 50);
        assert_eq!(hits.len(), 3);
        assert!(hits.iter().any(|h| h.title == "rollback" && h.line == 1 && h.snippet.contains("rollout")));
        // Con mayúscula en la consulta distingue.
        let hits = idx.search_text("Kubectl", 50);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].line, 2);
        // Varias palabras: todas en la misma línea.
        assert_eq!(idx.search_text("kubectl undo", 50).len(), 1);
        assert!(idx.search_text("apply undo", 50).is_empty());
        assert!(idx.search_text("   ", 50).is_empty());
        assert_eq!(idx.search_text("kubectl", 2).len(), 2);
    }

    #[test]
    fn incremental() {
        let (t, mut idx) = fixture();
        let g = t.path().join("global");
        let nueva = w(&g, "nueva.md", "contenido único zorro\n");
        idx.refresh(&nueva);
        assert_eq!(idx.search_text("zorro", 5).len(), 1);
        std::fs::write(&nueva, "ahora otro texto\n").unwrap();
        idx.refresh(&nueva);
        assert!(idx.search_text("zorro", 5).is_empty());
        assert_eq!(idx.search_text("otro", 5).len(), 1);
        std::fs::remove_file(&nueva).unwrap();
        idx.refresh(&nueva);
        assert!(idx.doc(&nueva).is_none());
        idx.remove_dir(&g.join("ops"));
        assert_eq!(idx.len(), 2);
        // Un fichero fuera de las raíces no entra.
        idx.upsert(Path::new("/fuera/x.md"), "x");
        assert_eq!(idx.len(), 2);
    }

    #[test]
    fn wikilinks() {
        let (_t, idx) = fixture();
        // Misma raíz primero: desde el proyecto (0) gana el `deploy` del proyecto.
        assert_eq!(idx.resolve_wikilink("deploy", 0).unwrap().root, 0);
        assert_eq!(idx.resolve_wikilink("deploy", 1).unwrap().root, 1);
        assert_eq!(idx.resolve_wikilink("Desplegar a staging#paso", 0).unwrap().rel, "deploy");
        assert_eq!(idx.resolve_wikilink("ops/rollback", 0).unwrap().title, "rollback");
        assert_eq!(idx.resolve_wikilink("ROLLBACK.md", 0).unwrap().rel, "ops/rollback");
        assert!(idx.resolve_wikilink("nada", 0).is_none());
        assert!(idx.resolve_wikilink("#solo", 0).is_none());
    }

    #[test]
    fn rendimiento_con_mil_notas() {
        let t = tempfile::tempdir().unwrap();
        let mut idx = Index::new(vec![t.path().to_path_buf()]);
        for i in 0..1000 {
            let body = format!("# Nota {i}\n{}\n", "lorem ipsum dolor sit amet consectetur\n".repeat(20));
            idx.upsert(&t.path().join(format!("d{}/n{i}.md", i % 10)), &body);
        }
        let t0 = Instant::now();
        let a = idx.find_notes("n99", 20);
        let b = idx.search_text("dolor", 100);
        let dt = t0.elapsed();
        assert!(!a.is_empty() && b.len() == 100);
        assert!(dt.as_millis() < 250, "{dt:?}");
    }
}
