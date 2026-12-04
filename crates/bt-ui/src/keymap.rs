//! Atajos: une los ids de acción de `bt-input::actions` con las acciones de GPUI (§3.11, §4).
//! Los atajos por defecto y su validación están en `bt-input`; aquí solo se registran.

use std::collections::BTreeMap;

use bt_input::actions;
use gpui::{App, KeyBinding, Keystroke};

use crate::{terminal, workspace};

/// Crea el `KeyBinding` de GPUI de un id de acción. `None` = el id aún no tiene acción
/// implementada (las fases siguientes las añaden): su atajo no se registra y la tecla llega al
/// terminal en vez de quedar tragada.
fn binding(id: &str, keys: &str, ctx: Option<&str>) -> Option<KeyBinding> {
    use workspace::*;
    Some(match id {
        "app.quit" => KeyBinding::new(keys, Quit, ctx),
        "sidebar.toggle_left" => KeyBinding::new(keys, ToggleSidebar, ctx),
        "pane.close" => KeyBinding::new(keys, ClosePane, ctx),
        "font.increase" => KeyBinding::new(keys, FontIncrease, ctx),
        "font.decrease" => KeyBinding::new(keys, FontDecrease, ctx),
        "font.reset" => KeyBinding::new(keys, FontReset, ctx),
        "edit.copy" => KeyBinding::new(keys, terminal::Copy, ctx),
        "edit.paste" => KeyBinding::new(keys, terminal::Paste, ctx),
        "edit.select_all" => KeyBinding::new(keys, terminal::SelectAll, ctx),
        _ => return None,
    })
}

/// Sustituye todos los atajos: los de fábrica con las sustituciones de `[keybindings]`.
/// Devuelve los avisos (id desconocido, atajo inválido o en conflicto).
pub fn bind_all(cx: &mut App, overrides: &BTreeMap<String, String>) -> Vec<String> {
    let resolved = actions::resolve(overrides);
    let mut warnings = resolved.warnings;
    cx.clear_key_bindings();
    crate::widgets::input::bind_keys(cx);
    let mut out = Vec::new();
    for b in &resolved.bindings {
        if !b.keys.split_whitespace().all(|s| Keystroke::parse(s).is_ok()) {
            warnings.push(format!("keybindings: GPUI no entiende «{}» ({})", b.keys, b.action));
            continue;
        }
        if let Some(kb) = binding(b.action, &b.keys, b.context) {
            out.push(kb);
        }
    }
    cx.bind_keys(out);
    warnings
}
