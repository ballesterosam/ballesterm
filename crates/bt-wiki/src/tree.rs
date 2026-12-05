//! Árbol de carpetas y notas `.md` de una raíz.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Dir,
    Note,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// Nombre del fichero o carpeta.
    pub name: String,
    pub path: PathBuf,
    pub kind: Kind,
    pub children: Vec<Entry>,
}

const MAX_DEPTH: usize = 12;
const MAX_ENTRIES: usize = 20_000;

pub fn is_note(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("md"))
}

/// Lee el árbol: carpetas primero, luego notas, cada grupo en orden alfabético sin distinguir
/// mayúsculas. Ignora lo oculto (`.x`), no sigue enlaces simbólicos a carpetas y tiene topes de
/// profundidad y de número de entradas.
pub fn scan(root: &Path) -> Vec<Entry> {
    let mut budget = MAX_ENTRIES;
    scan_dir(root, 0, &mut budget)
}

fn scan_dir(dir: &Path, depth: usize, budget: &mut usize) -> Vec<Entry> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut out = Vec::new();
    for e in rd.flatten() {
        if *budget == 0 {
            break;
        }
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let path = e.path();
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_dir() {
            *budget -= 1;
            let children = if depth < MAX_DEPTH { scan_dir(&path, depth + 1, budget) } else { Vec::new() };
            out.push(Entry { name, path, kind: Kind::Dir, children });
        } else if (ft.is_file() || (ft.is_symlink() && path.is_file())) && is_note(&path) {
            *budget -= 1;
            out.push(Entry { name, path, kind: Kind::Note, children: Vec::new() });
        }
    }
    out.sort_by(|a, b| (a.kind != Kind::Dir).cmp(&(b.kind != Kind::Dir)).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())).then_with(|| a.name.cmp(&b.name)));
    out
}

/// Fila visible del árbol (para pintar una lista plana).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row<'a> {
    pub depth: usize,
    pub entry: &'a Entry,
    pub expanded: bool,
}

/// Aplana el árbol dejando fuera los hijos de las carpetas plegadas (`collapsed` = rutas).
pub fn flatten<'a>(entries: &'a [Entry], collapsed: &HashSet<PathBuf>) -> Vec<Row<'a>> {
    fn go<'a>(entries: &'a [Entry], depth: usize, collapsed: &HashSet<PathBuf>, out: &mut Vec<Row<'a>>) {
        for e in entries {
            let expanded = e.kind == Kind::Dir && !collapsed.contains(&e.path);
            out.push(Row { depth, entry: e, expanded });
            if expanded {
                go(&e.children, depth + 1, collapsed, out);
            }
        }
    }
    let mut out = Vec::new();
    go(entries, 0, collapsed, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touch(p: &Path) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, "x").unwrap();
    }

    #[test]
    fn orden_filtro_y_ocultos() {
        let t = tempfile::tempdir().unwrap();
        let r = t.path();
        for f in ["b.md", "A.md", "z/uno.md", "z/sub/dos.MD", "notas.txt", ".oculta.md", ".git/x.md", "Y/n.md"] {
            touch(&r.join(f));
        }
        let tree = scan(r);
        let names: Vec<_> = tree.iter().map(|e| (e.name.as_str(), e.kind)).collect();
        assert_eq!(names, [("Y", Kind::Dir), ("z", Kind::Dir), ("A.md", Kind::Note), ("b.md", Kind::Note)]);
        let z = &tree[1];
        assert_eq!(z.children.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["sub", "uno.md"]);
        assert_eq!(z.children[0].children[0].name, "dos.MD");
    }

    #[test]
    fn aplanado_con_plegado() {
        let t = tempfile::tempdir().unwrap();
        for f in ["d/a.md", "d/e/b.md", "c.md"] {
            touch(&t.path().join(f));
        }
        let tree = scan(t.path());
        let all = flatten(&tree, &HashSet::new());
        assert_eq!(all.iter().map(|r| (r.depth, r.entry.name.as_str())).collect::<Vec<_>>(), [(0, "d"), (1, "e"), (2, "b.md"), (1, "a.md"), (0, "c.md")]);
        let collapsed: HashSet<_> = [t.path().join("d")].into();
        let rows = flatten(&tree, &collapsed);
        assert_eq!(rows.iter().map(|r| r.entry.name.as_str()).collect::<Vec<_>>(), ["d", "c.md"]);
        assert!(!rows[0].expanded);
    }

    #[test]
    fn no_sigue_enlaces_a_carpetas() {
        let t = tempfile::tempdir().unwrap();
        touch(&t.path().join("real/a.md"));
        std::os::unix::fs::symlink(t.path(), t.path().join("real/bucle")).unwrap();
        let tree = scan(t.path());
        assert_eq!(tree.len(), 1);
        assert_eq!(tree[0].children.len(), 1);
    }

    #[test]
    fn raiz_inexistente_es_vacia() {
        assert!(scan(Path::new("/no/existe/ballesterm")).is_empty());
    }
}
