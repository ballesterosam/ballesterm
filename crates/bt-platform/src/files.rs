//! Operaciones de ficheros de macOS para la wiki (§3.7): mover a la Papelera y revelar en Finder.
//!
//! La Papelera usa `NSFileManager.trashItemAtURL` (deja «Poner de nuevo» y no pide el permiso de
//! automatización de Finder que exigiría `osascript`). Revelar usa `open -R`.

use std::io;
use std::path::Path;
use std::process::{Command, Stdio};

/// Mueve `path` a la Papelera del usuario.
#[cfg(target_os = "macos")]
pub fn trash(path: &Path) -> io::Result<()> {
    use objc2_foundation::{NSFileManager, NSString, NSURL};
    let s = path.to_str().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "ruta no UTF-8"))?;
    if !path.exists() {
        return Err(io::Error::from(io::ErrorKind::NotFound));
    }
    let url = NSURL::fileURLWithPath(&NSString::from_str(s));
    NSFileManager::defaultManager()
        .trashItemAtURL_resultingItemURL_error(&url, None)
        .map_err(|e| io::Error::other(e.localizedDescription().to_string()))
}

#[cfg(not(target_os = "macos"))]
pub fn trash(path: &Path) -> io::Result<()> {
    // Sin Papelera del sistema: no se borra nada (la app solo se soporta en macOS).
    let _ = path;
    Err(io::Error::new(io::ErrorKind::Unsupported, "sin Papelera"))
}

/// Argumentos de `open` para revelar `path` en Finder (separado para poder probarlo).
pub fn reveal_args(path: &Path) -> Vec<std::ffi::OsString> {
    // `--` evita que una ruta que empiece por `-` se tome por una opción.
    vec!["-R".into(), "--".into(), path.as_os_str().to_owned()]
}

/// Revela `path` en Finder sin esperar. Falla en silencio.
pub fn reveal(path: &Path) {
    let Ok(mut child) = Command::new("/usr/bin/open").args(reveal_args(path)).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() else {
        return;
    };
    let _ = std::thread::Builder::new().name("reveal-wait".into()).spawn(move || {
        let _ = child.wait();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reveal_no_confunde_la_ruta_con_una_opcion() {
        let a = reveal_args(Path::new("-x/nota.md"));
        assert_eq!(a, ["-R", "--", "-x/nota.md"]);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn trash_mueve_el_fichero_fuera_de_su_sitio() {
        let dir = std::env::temp_dir().join(format!("bt-trash-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("borrame.md");
        std::fs::write(&f, "x").unwrap();
        trash(&f).unwrap();
        assert!(!f.exists());
        assert_eq!(trash(&f).unwrap_err().kind(), io::ErrorKind::NotFound);
        std::fs::remove_dir_all(&dir).ok();
    }
}
