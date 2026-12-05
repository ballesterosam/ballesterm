//! Rutas del IPC.

use std::path::PathBuf;

/// Variable que sustituye la ruta de `hooks.sock` (pruebas y entornos raros).
pub const HOOK_SOCK_ENV: &str = "BALLESTERM_HOOK_SOCK";

/// `$TMPDIR/ballesterm-$UID/` (o `/tmp` si no hay `TMPDIR`).
pub fn runtime_dir() -> PathBuf {
    let tmp = std::env::var_os("TMPDIR").filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/tmp"));
    // SAFETY: getuid no tiene precondiciones.
    let uid = unsafe { libc::getuid() };
    tmp.join(format!("ballesterm-{uid}"))
}

/// Socket al que escriben los hooks (§6.1).
pub fn hooks_socket_path() -> PathBuf {
    match std::env::var_os(HOOK_SOCK_ENV).filter(|v| !v.is_empty()) {
        Some(p) => PathBuf::from(p),
        None => runtime_dir().join("hooks.sock"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_path_is_under_a_per_user_dir() {
        let p = runtime_dir();
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        assert!(name.starts_with("ballesterm-"), "{name}");
        assert!(name["ballesterm-".len()..].chars().all(|c| c.is_ascii_digit()), "{name}");
    }
}
