//! Arranque del proceso auxiliar (§6.1). Vive junto al ejecutable principal (en el `.app`, en
//! `Contents/MacOS/`; en desarrollo, en `target/<perfil>/`).

use bt_ipc::{Event, Helper, Options};
use std::path::PathBuf;

/// Ruta del auxiliar: el hermano `ballesterm-helper` del ejecutable actual.
pub fn locate() -> Option<PathBuf> {
    // Se resuelven los enlaces: `~/.local/bin/ballesterm` apunta al ejecutable del `.app`.
    let exe = std::fs::canonicalize(std::env::current_exe().ok()?).ok()?;
    let path = exe.parent()?.join("ballesterm-helper");
    path.is_file().then_some(path)
}

/// Lanza y supervisa el auxiliar. `None` si no se encuentra el binario (la terminal funciona
/// igual; solo faltan Agentes y Puertos) o no se pudo crear el hilo supervisor.
pub fn start(tx: bt_ui::agents::EventSender) -> Option<Helper> {
    let Some(path) = locate() else {
        tracing::warn!("no se encuentra ballesterm-helper junto al ejecutable: Agentes y Puertos no estarán disponibles");
        return None;
    };
    let opts = Options::new(path);
    match Helper::start(opts, move |e| {
        log(&e);
        tx.send(e);
    }) {
        Ok(h) => Some(h),
        Err(e) => {
            tracing::warn!("no se pudo arrancar el supervisor del auxiliar: {e}");
            None
        }
    }
}

fn log(event: &Event) {
    match event {
        Event::Up { pid } => tracing::info!(pid, "auxiliar listo"),
        Event::Down { restart_in } => tracing::warn!(restart_in = ?restart_in, "el auxiliar ha caído; se relanzará"),
        Event::Message(bt_ipc::FromHelper::Error { msg }) => tracing::warn!(msg = %msg, "error del auxiliar"),
        // Agentes, señales y puertos los consume la UI.
        Event::Message(_) => {}
    }
}
