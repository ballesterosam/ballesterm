//! Operaciones de ficheros de la wiki (crear, renombrar, mover). La Papelera y «revelar en
//! Finder» viven en `bt-platform`. Nada aquí pisa un fichero existente.

use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};

const MAX_NAME: usize = 200;

fn err(kind: ErrorKind, msg: &str) -> io::Error {
    io::Error::new(kind, msg.to_owned())
}

/// Nombre válido para un fichero o carpeta de la wiki: sin `/`, sin NUL, sin ser `.`/`..` ni
/// empezar por `.` (el árbol oculta lo oculto).
pub fn clean_name(name: &str) -> io::Result<&str> {
    let n = name.trim();
    if n.is_empty() || n.len() > MAX_NAME || n.contains(['/', '\0']) || n.starts_with('.') {
        return Err(err(ErrorKind::InvalidInput, "nombre no válido"));
    }
    Ok(n)
}

fn note_file_name(name: &str) -> io::Result<String> {
    let n = clean_name(name)?;
    let stem = if n.len() > 3 && n[n.len() - 3..].eq_ignore_ascii_case(".md") { &n[..n.len() - 3] } else { n };
    clean_name(stem)?;
    Ok(format!("{stem}.md"))
}

/// Crea `dir/<nombre>.md` con un título inicial. Crea `dir` si falta. Falla si ya existe.
pub fn create_note(dir: &Path, name: &str) -> io::Result<PathBuf> {
    let file = note_file_name(name)?;
    std::fs::create_dir_all(dir)?;
    let path = dir.join(&file);
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(&path)?;
    f.write_all(format!("# {}\n\n", &file[..file.len() - 3]).as_bytes())?;
    Ok(path)
}

pub fn create_folder(dir: &Path, name: &str) -> io::Result<PathBuf> {
    let n = clean_name(name)?;
    std::fs::create_dir_all(dir)?;
    let path = dir.join(n);
    std::fs::create_dir(&path)?;
    Ok(path)
}

/// Cambia el nombre conservando la carpeta. En las notas añade `.md` si falta.
pub fn rename(path: &Path, new_name: &str) -> io::Result<PathBuf> {
    let parent = path.parent().ok_or_else(|| err(ErrorKind::InvalidInput, "sin carpeta"))?;
    let file = if path.is_dir() { clean_name(new_name)?.to_owned() } else { note_file_name(new_name)? };
    let to = parent.join(file);
    move_checked(path, &to)?;
    Ok(to)
}

/// Mueve `path` dentro de la carpeta `dest_dir`, conservando el nombre.
pub fn move_into(path: &Path, dest_dir: &Path) -> io::Result<PathBuf> {
    let name = path.file_name().ok_or_else(|| err(ErrorKind::InvalidInput, "sin nombre"))?;
    if !dest_dir.is_dir() {
        return Err(err(ErrorKind::NotFound, "destino inexistente"));
    }
    if path.is_dir() && dest_dir.starts_with(path) {
        return Err(err(ErrorKind::InvalidInput, "no se puede mover una carpeta dentro de sí misma"));
    }
    let to = dest_dir.join(name);
    if to == path {
        return Ok(to);
    }
    move_checked(path, &to)?;
    Ok(to)
}

fn move_checked(from: &Path, to: &Path) -> io::Result<()> {
    if from == to {
        return Ok(());
    }
    // En un sistema de ficheros que no distingue mayúsculas, `a.md` → `A.md` «existe» pero es el mismo.
    let same_name_other_case = from.parent() == to.parent() && from.file_name().map(|n| n.to_string_lossy().to_lowercase()) == to.file_name().map(|n| n.to_string_lossy().to_lowercase());
    if to.exists() && !same_name_other_case {
        return Err(err(ErrorKind::AlreadyExists, "ya existe"));
    }
    match std::fs::rename(from, to) {
        // Entre volúmenes distintos (p. ej. un proyecto en otro disco): copiar y borrar el original.
        Err(e) if e.kind() == ErrorKind::CrossesDevices => {
            copy_all(from, to)?;
            if from.is_dir() { std::fs::remove_dir_all(from) } else { std::fs::remove_file(from) }
        }
        r => r,
    }
}

fn copy_all(from: &Path, to: &Path) -> io::Result<()> {
    if from.is_dir() {
        std::fs::create_dir_all(to)?;
        for e in std::fs::read_dir(from)? {
            let e = e?;
            copy_all(&e.path(), &to.join(e.file_name()))?;
        }
        Ok(())
    } else {
        std::fs::copy(from, to).map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nombres() {
        for bad in ["", "  ", "a/b", ".oculta", "..", "x\0y"] {
            assert!(clean_name(bad).is_err(), "{bad:?}");
        }
        assert_eq!(clean_name("  Mi nota ").unwrap(), "Mi nota");
        assert!(clean_name(&"x".repeat(300)).is_err());
        assert_eq!(note_file_name("a.MD").unwrap(), "a.md");
        assert_eq!(note_file_name("a").unwrap(), "a.md");
        assert_eq!(note_file_name("v1.2").unwrap(), "v1.2.md");
        assert!(note_file_name(".md").is_err());
    }

    #[test]
    fn crear_nota_y_carpeta() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().join("wiki/ops");
        let n = create_note(&dir, "Deploy").unwrap();
        assert_eq!(n, dir.join("Deploy.md"));
        assert_eq!(std::fs::read_to_string(&n).unwrap(), "# Deploy\n\n");
        assert_eq!(create_note(&dir, "Deploy.md").unwrap_err().kind(), ErrorKind::AlreadyExists);
        let f = create_folder(&dir, "sub").unwrap();
        assert!(f.is_dir());
        assert_eq!(create_folder(&dir, "sub").unwrap_err().kind(), ErrorKind::AlreadyExists);
        assert!(create_note(&dir, "../fuga").is_err());
    }

    #[test]
    fn renombrar() {
        let t = tempfile::tempdir().unwrap();
        let a = create_note(t.path(), "a").unwrap();
        let b = create_note(t.path(), "b").unwrap();
        assert_eq!(rename(&a, "c").unwrap(), t.path().join("c.md"));
        assert_eq!(rename(&t.path().join("c.md"), "b").unwrap_err().kind(), ErrorKind::AlreadyExists);
        assert!(b.exists());
        // Solo cambiar mayúsculas es válido.
        assert_eq!(rename(&b, "B").unwrap(), t.path().join("B.md"));
        let d = create_folder(t.path(), "carp").unwrap();
        assert_eq!(rename(&d, "otra").unwrap(), t.path().join("otra"));
    }

    #[test]
    fn mover() {
        let t = tempfile::tempdir().unwrap();
        let n = create_note(t.path(), "n").unwrap();
        let d = create_folder(t.path(), "d").unwrap();
        let e = create_folder(&d, "e").unwrap();
        assert_eq!(move_into(&n, &d).unwrap(), d.join("n.md"));
        assert!(!n.exists());
        // Una carpeta no cabe dentro de sí misma ni de sus hijas.
        assert!(move_into(&d, &d).is_err());
        assert!(move_into(&d, &e).is_err());
        // Mover a su propia carpeta no hace nada.
        assert_eq!(move_into(&d.join("n.md"), &d).unwrap(), d.join("n.md"));
        // Conflicto de nombre.
        let n2 = create_note(t.path(), "n").unwrap();
        assert_eq!(move_into(&n2, &d).unwrap_err().kind(), ErrorKind::AlreadyExists);
        assert!(n2.exists());
        assert_eq!(move_into(&n2, &t.path().join("nope")).unwrap_err().kind(), ErrorKind::NotFound);
    }
}
