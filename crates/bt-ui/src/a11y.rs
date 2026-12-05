//! VoiceOver (§8): expone la ventana con foco como un área de texto de solo lectura con el texto
//! visible del terminal activo. Ver `bt_platform::a11y` para el alcance.

use gpui::App;

use crate::workspace::Workspace;

/// Registra el proveedor de accesibilidad. Llamar una vez, con la primera ventana ya creada.
pub fn install(cx: &mut App) {
    let app = cx.to_async();
    let ok = bt_platform::a11y::install(Box::new(move || app.update(describe).ok().flatten()));
    if !ok {
        tracing::warn!("accesibilidad: no se encontró la vista de ventana de GPUI; VoiceOver no verá el terminal");
    }
}

fn describe(cx: &mut App) -> Option<(String, String)> {
    let window = cx.active_window()?.downcast::<Workspace>()?;
    let ws = window.read(cx).ok()?;
    ws.a11y_snapshot(cx)
}
