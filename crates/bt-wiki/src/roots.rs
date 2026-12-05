//! Raíces de la wiki (§3.7): global y de proyecto.

use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RootKind {
    Project,
    Global,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Root {
    pub kind: RootKind,
    /// Nombre visible: el del proyecto, o `Global`.
    pub name: String,
    /// Carpeta con las notas.
    pub dir: PathBuf,
    /// Raíz del proyecto (donde está la carpeta de la wiki); `None` en la global.
    pub project_dir: Option<PathBuf>,
}

const MAX_CLIMB: usize = 64;

/// Busca `<project_dir>` (por defecto `.ballesterm/wiki`) subiendo desde `cwd` hasta la raíz git
/// (inclusive) o `$HOME` (inclusive). Devuelve la raíz del proyecto, o `None` si no hay.
pub fn find_project(cwd: &Path, home: Option<&Path>, project_dir: &str) -> Option<Root> {
    for dir in cwd.ancestors().take(MAX_CLIMB) {
        let wiki = dir.join(project_dir);
        if wiki.is_dir() {
            let name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "/".into());
            return Some(Root { kind: RootKind::Project, name, dir: wiki, project_dir: Some(dir.to_path_buf()) });
        }
        if dir.join(".git").exists() || home == Some(dir) {
            return None;
        }
    }
    None
}

/// Dónde se crearía la wiki de proyecto para `cwd`: la raíz git más cercana (hacia arriba) o, si no
/// hay, el propio `cwd`. Nunca `$HOME` ni la raíz del disco.
pub fn project_candidate(cwd: &Path, home: Option<&Path>) -> Option<PathBuf> {
    let dir = cwd.ancestors().take(MAX_CLIMB).take_while(|d| home != Some(*d)).find(|d| d.join(".git").exists()).unwrap_or(cwd);
    (home != Some(dir) && dir.parent().is_some()).then(|| dir.to_path_buf())
}

pub fn global(dir: PathBuf) -> Root {
    Root { kind: RootKind::Global, name: "Global".into(), dir, project_dir: None }
}

#[cfg(test)]
mod tests {
    use super::*;

    const D: &str = ".ballesterm/wiki";

    fn mk(p: &Path) {
        std::fs::create_dir_all(p).unwrap();
    }

    #[test]
    fn candidato_de_proyecto() {
        let t = tempfile::tempdir().unwrap();
        let home = t.path().join("home");
        mk(&home.join("app/.git"));
        mk(&home.join("app/src"));
        mk(&home.join("suelto/x"));
        assert_eq!(project_candidate(&home.join("app/src"), Some(&home)), Some(home.join("app")));
        assert_eq!(project_candidate(&home.join("suelto/x"), Some(&home)), Some(home.join("suelto/x")));
        assert_eq!(project_candidate(&home, Some(&home)), None);
    }

    #[test]
    fn sube_hasta_encontrar_la_wiki() {
        let t = tempfile::tempdir().unwrap();
        let proj = t.path().join("home/app");
        mk(&proj.join(".git"));
        mk(&proj.join(".ballesterm/wiki"));
        mk(&proj.join("src/deep"));
        let home = t.path().join("home");
        let r = find_project(&proj.join("src/deep"), Some(&home), D).unwrap();
        assert_eq!((r.kind, r.name.as_str()), (RootKind::Project, "app"));
        assert_eq!(r.dir, proj.join(".ballesterm/wiki"));
        assert_eq!(r.project_dir.as_deref(), Some(proj.as_path()));
    }

    #[test]
    fn se_detiene_en_la_raiz_git_y_en_home() {
        let t = tempfile::tempdir().unwrap();
        // Wiki por encima de la raíz git: no se ve desde dentro del repo.
        let outer = t.path().join("outer");
        mk(&outer.join(".ballesterm/wiki"));
        mk(&outer.join("repo/.git"));
        mk(&outer.join("repo/sub"));
        assert!(find_project(&outer.join("repo/sub"), None, D).is_none());
        // Sin git, `$HOME` es el tope.
        let home = t.path().join("h");
        mk(&home.join("a/b"));
        mk(&t.path().join(".ballesterm/wiki"));
        assert!(find_project(&home.join("a/b"), Some(&home), D).is_none());
        // La wiki en la propia raíz git o en `$HOME` sí cuenta.
        mk(&home.join(".ballesterm/wiki"));
        assert_eq!(find_project(&home.join("a/b"), Some(&home), D).unwrap().name, "h");
    }

    #[test]
    fn carpeta_de_proyecto_configurable() {
        let t = tempfile::tempdir().unwrap();
        mk(&t.path().join("p/.git"));
        mk(&t.path().join("p/docs/wiki"));
        let r = find_project(&t.path().join("p"), None, "docs/wiki").unwrap();
        assert_eq!(r.dir, t.path().join("p/docs/wiki"));
        assert!(find_project(&t.path().join("p"), None, D).is_none());
    }

    #[test]
    fn global_tiene_nombre_fijo() {
        let g = global("/x/wiki".into());
        assert_eq!((g.kind, g.name.as_str(), g.project_dir), (RootKind::Global, "Global", None));
    }
}
