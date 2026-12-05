//! Rama git leída de `.git/HEAD` sin lanzar procesos (§6.6).

use std::path::{Path, PathBuf};

/// Rama (o `abc1234` si HEAD está suelto) del repositorio que contiene `start`.
/// Hace E/S: no llamar desde el hilo de UI.
pub fn head_branch(start: &Path) -> Option<String> {
    for dir in start.ancestors() {
        let dot_git = dir.join(".git");
        let git_dir = if dot_git.is_dir() {
            dot_git
        } else if dot_git.is_file() {
            // Worktrees y submódulos: `gitdir: ruta`.
            let text = std::fs::read_to_string(&dot_git).ok()?;
            let target = text.strip_prefix("gitdir:")?.trim();
            let p = PathBuf::from(target);
            if p.is_absolute() { p } else { dir.join(p) }
        } else {
            continue;
        };
        let head = std::fs::read_to_string(git_dir.join("HEAD")).ok()?;
        let head = head.trim();
        return Some(match head.strip_prefix("ref: ") {
            Some(r) => r.strip_prefix("refs/heads/").unwrap_or(r).to_owned(),
            None => head.chars().take(7).collect(),
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("bt-git-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn rama_normal_y_subdirectorio() {
        let d = tmp("normal");
        std::fs::create_dir_all(d.join(".git")).unwrap();
        std::fs::write(d.join(".git/HEAD"), "ref: refs/heads/feature/x\n").unwrap();
        std::fs::create_dir_all(d.join("a/b")).unwrap();
        assert_eq!(head_branch(&d.join("a/b")).as_deref(), Some("feature/x"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn head_suelto() {
        let d = tmp("detached");
        std::fs::create_dir_all(d.join(".git")).unwrap();
        std::fs::write(d.join(".git/HEAD"), "0123456789abcdef\n").unwrap();
        assert_eq!(head_branch(&d).as_deref(), Some("0123456"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn worktree_con_archivo_gitdir() {
        let d = tmp("worktree");
        std::fs::create_dir_all(d.join("real")).unwrap();
        std::fs::write(d.join("real/HEAD"), "ref: refs/heads/wt\n").unwrap();
        std::fs::create_dir_all(d.join("wt")).unwrap();
        std::fs::write(d.join("wt/.git"), format!("gitdir: {}\n", d.join("real").display())).unwrap();
        assert_eq!(head_branch(&d.join("wt")).as_deref(), Some("wt"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn sin_repositorio() {
        let d = tmp("none");
        assert_eq!(head_branch(&d), None);
        let _ = std::fs::remove_dir_all(&d);
    }
}
