//! Motor de completado global del proceso (§3.5): un índice de `$PATH` compartido por todos los paneles.

use std::sync::{Arc, OnceLock};

use bt_complete::Engine;

static ENGINE: OnceLock<Arc<Engine>> = OnceLock::new();

/// Motor del proceso; la primera llamada carga las especificaciones (embebidas y del usuario).
pub fn global() -> Arc<Engine> {
    ENGINE
        .get_or_init(|| {
            let user = std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".config/ballesterm/completions/specs"));
            Arc::new(Engine::with_spec_dir(user.as_deref()))
        })
        .clone()
}

static WARMED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Indexa `$PATH` en un hilo aparte la primera vez que un panel muestra un prompt.
pub fn warm_once() {
    if WARMED.swap(true, std::sync::atomic::Ordering::AcqRel) {
        return;
    }
    let engine = global();
    let _ = std::thread::Builder::new().name("complete-warm".into()).spawn(move || {
        engine.warm(&bt_complete::Env::from_process(std::env::current_dir().unwrap_or_default(), Vec::new()));
    });
}
