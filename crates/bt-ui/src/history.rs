//! Historial global del proceso (§6.8): se abre perezosamente con el primer panel con integración.

use std::sync::{Arc, OnceLock};

use bt_history::{History, HistoryOptions};

use crate::terminal::TerminalSettings;

static HISTORY: OnceLock<Arc<History>> = OnceLock::new();

/// Historial del proceso. La primera llamada lo abre (hilo propio, sin E/S en el llamador).
pub fn global(settings: &TerminalSettings) -> Arc<History> {
    HISTORY
        .get_or_init(|| {
            Arc::new(History::open(HistoryOptions {
                path: settings.support_dir.as_ref().map(|d| d.join("history.db")),
                max_entries: settings.history_max_entries,
                ignore: settings.history_ignore.clone(),
                home: std::env::var_os("HOME").map(Into::into),
            }))
        })
        .clone()
}

/// Ya abierto (sin abrirlo).
pub fn get() -> Option<Arc<History>> {
    HISTORY.get().cloned()
}
