//! Recarga en caliente (§6.13): vigila el directorio de configuración (config.toml y `themes/`).
//!
//! El watcher de FSEvents aporta un único hilo propio y no consume CPU en reposo. Solo avisa
//! («algo cambió»); la lectura, el parseo y la comparación los hace quien recibe el aviso fuera del
//! hilo de UI. Se vigila el directorio y no el fichero porque los editores guardan con
//! renombrado atómico.

use std::path::{Path, PathBuf};

use notify::{EventKind, RecursiveMode, Watcher};

/// Mantiene vivo el watcher; al soltarlo se detiene.
pub struct ConfigWatcher {
    _inner: notify::RecommendedWatcher,
}

/// Vigila `dir` (recursivo). `on_change` se llama desde el hilo del watcher: debe ser barato
/// (p. ej. enviar por un canal). Crea `dir` si no existe, para poder vigilar un config.toml futuro.
pub fn watch(dir: &Path, on_change: impl Fn() + Send + 'static) -> notify::Result<ConfigWatcher> {
    let _ = std::fs::create_dir_all(dir);
    let mut w = notify::recommended_watcher(move |ev: notify::Result<notify::Event>| {
        if let Ok(ev) = ev {
            // Los accesos (lecturas) no son cambios.
            if !matches!(ev.kind, EventKind::Access(_)) {
                on_change();
            }
        }
    })?;
    w.watch(dir, RecursiveMode::Recursive)?;
    Ok(ConfigWatcher { _inner: w })
}

/// Como [`watch`] pero sin crear `dir` (si no existe, `Err`) y pasando las rutas afectadas
/// (la wiki necesita saber qué nota cambió). Se llama desde el hilo del watcher.
pub fn watch_paths(dir: &Path, on_change: impl Fn(Vec<PathBuf>) + Send + 'static) -> notify::Result<ConfigWatcher> {
    let mut w = notify::recommended_watcher(move |ev: notify::Result<notify::Event>| {
        if let Ok(ev) = ev
            && !matches!(ev.kind, EventKind::Access(_))
            && !ev.paths.is_empty()
        {
            on_change(ev.paths);
        }
    })?;
    w.watch(dir, RecursiveMode::Recursive)?;
    Ok(ConfigWatcher { _inner: w })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn notifies_on_write() {
        let dir = std::env::temp_dir().join(format!("bt-watch-{}", std::process::id()));
        let (tx, rx) = mpsc::channel();
        let _w = watch(&dir, move || {
            let _ = tx.send(());
        })
        .unwrap();
        std::thread::sleep(Duration::from_millis(300));
        std::fs::write(dir.join("config.toml"), "language = \"es\"").unwrap();
        assert!(rx.recv_timeout(Duration::from_secs(5)).is_ok(), "sin aviso del watcher");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn paths_report_which_file_changed_quickly() {
        let dir = std::env::temp_dir().join(format!("bt-watchp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let dir = dir.canonicalize().unwrap();
        let (tx, rx) = mpsc::channel();
        let _w = watch_paths(&dir, move |p| {
            let _ = tx.send(p);
        })
        .unwrap();
        std::thread::sleep(Duration::from_millis(300));
        let t0 = std::time::Instant::now();
        std::fs::write(dir.join("nota.md"), "# hola").unwrap();
        let mut seen = false;
        while let Ok(paths) = rx.recv_timeout(Duration::from_secs(5)) {
            if paths.iter().any(|p| p.ends_with("nota.md")) {
                seen = true;
                break;
            }
        }
        // Criterio de la fase 5: los cambios externos llegan en < 500 ms (el resto lo pone la UI).
        assert!(seen && t0.elapsed() < Duration::from_millis(500), "{:?}", t0.elapsed());
        assert!(watch_paths(&dir.join("no-existe"), |_| {}).is_err());
        std::fs::remove_dir_all(&dir).ok();
    }
}
