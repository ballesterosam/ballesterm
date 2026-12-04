//! Recarga en caliente (§6.13): vigila el directorio de configuración (config.toml y `themes/`).
//!
//! El watcher de FSEvents aporta un único hilo propio y no consume CPU en reposo. Solo avisa
//! («algo cambió»); la lectura, el parseo y la comparación los hace quien recibe el aviso fuera del
//! hilo de UI. Se vigila el directorio y no el fichero porque los editores guardan con
//! renombrado atómico.

use std::path::Path;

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
}
