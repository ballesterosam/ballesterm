//! Herramientas de línea de órdenes (§6.3): enlaces en `~/.local/bin` y resolución del destino
//! de `ballesterm open`. Sin GPUI.

use std::io;
use std::path::{Path, PathBuf};

/// Binarios que se enlazan: el principal (con `open`) y el hook de los agentes.
pub const TOOLS: [&str; 2] = ["ballesterm", "ballesterm-hook"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    pub name: &'static str,
    pub target: PathBuf,
    pub dest: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Created,
    Updated,
    Unchanged,
    /// No se toca: hay algo que no es un enlace nuestro.
    Skipped(String),
}

/// Enlaces a crear: `~/.local/bin/<nombre>` → `<carpeta del ejecutable>/<nombre>`.
pub fn links(exe_dir: &Path, home: &Path) -> Vec<Link> {
    TOOLS.iter().map(|&name| Link { name, target: exe_dir.join(name), dest: home.join(".local/bin").join(name) }).filter(|l| l.target.is_file()).collect()
}

/// Crea o actualiza un enlace. Nunca pisa un fichero normal ni un enlace a otro programa que
/// no sea un ballesterm (se reconoce por el nombre del destino).
pub fn install(link: &Link) -> io::Result<Outcome> {
    if let Some(dir) = link.dest.parent() {
        std::fs::create_dir_all(dir)?;
    }
    match std::fs::symlink_metadata(&link.dest) {
        Ok(m) if m.file_type().is_symlink() => {
            let current = std::fs::read_link(&link.dest)?;
            if current == link.target {
                return Ok(Outcome::Unchanged);
            }
            if current.file_name().and_then(|n| n.to_str()) != Some(link.name) {
                return Ok(Outcome::Skipped(format!("{} apunta a {}", link.dest.display(), current.display())));
            }
            std::fs::remove_file(&link.dest)?;
            std::os::unix::fs::symlink(&link.target, &link.dest)?;
            Ok(Outcome::Updated)
        }
        Ok(_) => Ok(Outcome::Skipped(format!("{} ya existe y no es un enlace", link.dest.display()))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            std::os::unix::fs::symlink(&link.target, &link.dest)?;
            Ok(Outcome::Created)
        }
        Err(e) => Err(e),
    }
}

/// ¿`dir` está en el `PATH` dado?
pub fn on_path(dir: &Path, path_env: &str) -> bool {
    path_env.split(':').any(|p| Path::new(p) == dir)
}

/// Carpeta que abre `ballesterm open <arg>`: la ruta (relativa al directorio actual), o su
/// carpeta si es un fichero. Sin argumento, el directorio actual.
pub fn open_target(arg: Option<&str>, cwd: &Path) -> Result<PathBuf, String> {
    let raw = match arg {
        Some(a) if a.contains('\0') => return Err("ruta no válida".into()),
        Some(a) => cwd.join(a),
        None => cwd.to_path_buf(),
    };
    let path = std::fs::canonicalize(&raw).map_err(|e| format!("{}: {e}", raw.display()))?;
    if path.is_dir() {
        Ok(path)
    } else {
        path.parent().map(Path::to_path_buf).ok_or_else(|| format!("{}: sin carpeta", path.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("bt-cli-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn creates_updates_and_never_overwrites_foreign_files() {
        let d = tmp("links");
        let exe = d.join("app");
        std::fs::create_dir_all(&exe).unwrap();
        std::fs::write(exe.join("ballesterm"), "").unwrap();
        let home = d.join("home");
        let l = links(&exe, &home);
        assert_eq!(l.len(), 1, "solo se enlaza lo que existe");
        assert_eq!(install(&l[0]).unwrap(), Outcome::Created);
        assert_eq!(install(&l[0]).unwrap(), Outcome::Unchanged);
        // Un enlace antiguo a otra copia de ballesterm se actualiza.
        let old = Link { target: d.join("old/ballesterm"), ..l[0].clone() };
        std::fs::remove_file(&l[0].dest).unwrap();
        std::os::unix::fs::symlink(&old.target, &old.dest).unwrap();
        assert_eq!(install(&l[0]).unwrap(), Outcome::Updated);
        assert_eq!(std::fs::read_link(&l[0].dest).unwrap(), l[0].target);
        // Un enlace a otro programa y un fichero normal se respetan.
        std::fs::remove_file(&l[0].dest).unwrap();
        std::os::unix::fs::symlink("/usr/bin/true", &l[0].dest).unwrap();
        assert!(matches!(install(&l[0]).unwrap(), Outcome::Skipped(_)));
        std::fs::remove_file(&l[0].dest).unwrap();
        std::fs::write(&l[0].dest, "mío").unwrap();
        assert!(matches!(install(&l[0]).unwrap(), Outcome::Skipped(_)));
        assert_eq!(std::fs::read_to_string(&l[0].dest).unwrap(), "mío");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn path_membership_is_exact() {
        assert!(on_path(Path::new("/a/b"), "/x:/a/b:/y"));
        assert!(!on_path(Path::new("/a/b"), "/x:/a/bc:/y"));
    }

    #[test]
    fn open_target_resolves_dirs_files_and_errors() {
        let d = tmp("open");
        let d = std::fs::canonicalize(d).unwrap();
        std::fs::create_dir_all(d.join("sub")).unwrap();
        std::fs::write(d.join("sub/f.txt"), "").unwrap();
        assert_eq!(open_target(None, &d).unwrap(), d);
        assert_eq!(open_target(Some("sub"), &d).unwrap(), d.join("sub"));
        assert_eq!(open_target(Some("sub/f.txt"), &d).unwrap(), d.join("sub"));
        assert_eq!(open_target(Some("sub/.."), &d).unwrap(), d);
        assert!(open_target(Some("nope"), &d).is_err());
        assert!(open_target(Some("a\0b"), &d).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }
}
