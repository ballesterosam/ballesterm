//! Integración con el shell sin tocar los dotfiles del usuario (§6.6).
//!
//! Los scripts van embebidos y se extraen a `<support>/shell/<versión>/` (solo se reescribe lo que
//! difiere). `prepare` devuelve los argumentos y variables que hay que añadir al lanzar el shell.

pub mod git;

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

const ZSH_FILES: [(&str, &str); 5] = [
    (".zshenv", include_str!("../scripts/zsh/.zshenv")),
    (".zprofile", include_str!("../scripts/zsh/.zprofile")),
    (".zshrc", include_str!("../scripts/zsh/.zshrc")),
    ("ballesterm.zsh", include_str!("../scripts/zsh/ballesterm.zsh")),
    // .zlogin no hace falta: al final de .zshrc ZDOTDIR vuelve a ser el del usuario.
    ("README", "Scripts de integración de ballesterm. Se regeneran en cada versión.\n"),
];
const BASH_FILES: [(&str, &str); 2] = [
    ("bash.rc", include_str!("../scripts/bash.rc")),
    ("ballesterm.bash", include_str!("../scripts/ballesterm.bash")),
];
const FISH_FILE: (&str, &str) = (
    "fish-data/fish/vendor_conf.d/ballesterm.fish",
    include_str!("../scripts/fish-data/fish/vendor_conf.d/ballesterm.fish"),
);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShellKind {
    Zsh,
    Bash,
    Fish,
}

impl ShellKind {
    pub fn detect(shell_path: &str) -> Option<Self> {
        match Path::new(shell_path).file_name()?.to_str()? {
            "zsh" => Some(Self::Zsh),
            "bash" => Some(Self::Bash),
            "fish" => Some(Self::Fish),
            _ => None,
        }
    }
}

/// Lo que hay que añadir al lanzar el shell.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Injection {
    pub args: Vec<String>,
    /// `argv[0]` distinto del habitual (bash se lanza como no-login y emula el login en su rcfile).
    pub argv0: Option<String>,
    pub env: Vec<(String, String)>,
}

/// Carpeta de scripts de esta versión dentro de `support_dir`.
pub fn scripts_dir(support_dir: &Path) -> PathBuf {
    support_dir.join("shell").join(env!("CARGO_PKG_VERSION"))
}

fn write_if_changed(path: &Path, content: &str) -> io::Result<()> {
    if std::fs::read_to_string(path).is_ok_and(|c| c == content) {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, content)?;
    std::fs::rename(&tmp, path)
}

/// Extrae los scripts (una sola vez por proceso y carpeta). Devuelve la carpeta.
pub fn ensure_scripts(support_dir: &Path) -> io::Result<PathBuf> {
    static DONE: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
    let dir = scripts_dir(support_dir);
    let mut done = DONE.lock().unwrap_or_else(|e| e.into_inner());
    // Solo se da por hecha si la carpeta sigue existiendo (en uso normal siempre es una).
    if done.contains(&dir) && dir.join("bash.rc").exists() {
        return Ok(dir);
    }
    let zsh = dir.join("zsh");
    for (n, c) in ZSH_FILES {
        write_if_changed(&zsh.join(n), c)?;
    }
    for (n, c) in BASH_FILES {
        write_if_changed(&dir.join(n), c)?;
    }
    write_if_changed(&dir.join(FISH_FILE.0), FISH_FILE.1)?;
    if !done.contains(&dir) {
        done.push(dir.clone());
    }
    Ok(dir)
}

/// Prepara la inyección para `shell_path` (`None` si el shell no está soportado).
/// `current_env` consulta variables del entorno heredado (para `ZDOTDIR` y `XDG_DATA_DIRS`).
pub fn prepare(
    shell_path: &str,
    support_dir: &Path,
    current_env: impl Fn(&str) -> Option<String>,
) -> io::Result<Option<Injection>> {
    let Some(kind) = ShellKind::detect(shell_path) else { return Ok(None) };
    let dir = ensure_scripts(support_dir)?;
    let s = |p: PathBuf| p.to_string_lossy().into_owned();
    let mut inj = Injection::default();
    inj.env.push(("BALLESTERM_SHELL_INTEGRATION".into(), "1".into()));
    match kind {
        ShellKind::Zsh => {
            let zdir = s(dir.join("zsh"));
            if let Some(orig) = current_env("ZDOTDIR").filter(|v| !v.is_empty()) {
                inj.env.push(("BALLESTERM_ORIG_ZDOTDIR".into(), orig));
            }
            inj.env.push(("BALLESTERM_ZDOTDIR".into(), zdir.clone()));
            inj.env.push(("ZDOTDIR".into(), zdir));
        }
        ShellKind::Bash => {
            inj.args = vec!["--rcfile".into(), s(dir.join("bash.rc")), "-i".into()];
            inj.argv0 = Some("bash".into());
            inj.env.push(("BALLESTERM_SCRIPTS".into(), s(dir)));
        }
        ShellKind::Fish => {
            let data = s(dir.join("fish-data"));
            let base = current_env("XDG_DATA_DIRS")
                .filter(|v| !v.is_empty())
                .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
            inj.env.push(("XDG_DATA_DIRS".into(), format!("{data}:{base}")));
        }
    }
    Ok(Some(inj))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detecta_shells() {
        assert_eq!(ShellKind::detect("/bin/zsh"), Some(ShellKind::Zsh));
        assert_eq!(ShellKind::detect("/opt/homebrew/bin/fish"), Some(ShellKind::Fish));
        assert_eq!(ShellKind::detect("/bin/sh"), None);
    }
}
