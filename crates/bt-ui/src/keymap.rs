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
        "sidebar.agents" => KeyBinding::new(keys, ToggleAgents, ctx),
        "app.activity" => KeyBinding::new(keys, ToggleActivity, ctx),
        "sidebar.ports" => KeyBinding::new(keys, TogglePorts, ctx),
        "agent.jump_waiting" => KeyBinding::new(keys, JumpWaiting, ctx),
        "sidebar.wiki" => KeyBinding::new(keys, ToggleWiki, ctx),
        "wiki.new_note" => KeyBinding::new(keys, WikiNewNote, ctx),
        "wiki.new_folder" => KeyBinding::new(keys, WikiNewFolder, ctx),
        "wiki.open" => KeyBinding::new(keys, WikiOpen, ctx),
        "wiki.search" => KeyBinding::new(keys, WikiSearch, ctx),
        "agents.install" => KeyBinding::new(keys, AgentsInstall, ctx),
        "agents.uninstall" => KeyBinding::new(keys, AgentsUninstall, ctx),
        "window.new" => KeyBinding::new(keys, NewWindow, ctx),
        "tab.new" => KeyBinding::new(keys, NewTab, ctx),
        "tab.close" => KeyBinding::new(keys, CloseTab, ctx),
        "tab.next" => KeyBinding::new(keys, NextTab, ctx),
        "tab.prev" => KeyBinding::new(keys, PrevTab, ctx),
        "tab.move_up" => KeyBinding::new(keys, MoveTabUp, ctx),
        "tab.move_down" => KeyBinding::new(keys, MoveTabDown, ctx),
        "tab.goto_1" => KeyBinding::new(keys, GotoTab1, ctx),
        "tab.goto_2" => KeyBinding::new(keys, GotoTab2, ctx),
        "tab.goto_3" => KeyBinding::new(keys, GotoTab3, ctx),
        "tab.goto_4" => KeyBinding::new(keys, GotoTab4, ctx),
        "tab.goto_5" => KeyBinding::new(keys, GotoTab5, ctx),
        "tab.goto_6" => KeyBinding::new(keys, GotoTab6, ctx),
        "tab.goto_7" => KeyBinding::new(keys, GotoTab7, ctx),
        "tab.goto_8" => KeyBinding::new(keys, GotoTab8, ctx),
        "tab.goto_9" => KeyBinding::new(keys, GotoTab9, ctx),
        "pane.split_right" => KeyBinding::new(keys, SplitRight, ctx),
        "pane.split_down" => KeyBinding::new(keys, SplitDown, ctx),
        "pane.focus_left" => KeyBinding::new(keys, FocusPaneLeft, ctx),
        "pane.focus_right" => KeyBinding::new(keys, FocusPaneRight, ctx),
        "pane.focus_up" => KeyBinding::new(keys, FocusPaneUp, ctx),
        "pane.focus_down" => KeyBinding::new(keys, FocusPaneDown, ctx),
        "pane.resize_left" => KeyBinding::new(keys, ResizePaneLeft, ctx),
        "pane.resize_right" => KeyBinding::new(keys, ResizePaneRight, ctx),
        "pane.resize_up" => KeyBinding::new(keys, ResizePaneUp, ctx),
        "pane.resize_down" => KeyBinding::new(keys, ResizePaneDown, ctx),
        "pane.zoom" => KeyBinding::new(keys, ZoomPane, ctx),
        "pane.close" => KeyBinding::new(keys, ClosePane, ctx),
        "font.increase" => KeyBinding::new(keys, FontIncrease, ctx),
        "font.decrease" => KeyBinding::new(keys, FontDecrease, ctx),
        "font.reset" => KeyBinding::new(keys, FontReset, ctx),
        "edit.copy" => KeyBinding::new(keys, terminal::Copy, ctx),
        "edit.paste" => KeyBinding::new(keys, terminal::Paste, ctx),
        "edit.select_all" => KeyBinding::new(keys, terminal::SelectAll, ctx),
        "block.prev" => KeyBinding::new(keys, terminal::BlockPrev, ctx),
        "block.next" => KeyBinding::new(keys, terminal::BlockNext, ctx),
        "block.copy_output" => KeyBinding::new(keys, terminal::BlockCopyOutput, ctx),
        "block.copy_command" => KeyBinding::new(keys, terminal::BlockCopyCommand, ctx),
        "block.copy_both" => KeyBinding::new(keys, terminal::BlockCopyBoth, ctx),
        "block.rerun" => KeyBinding::new(keys, terminal::BlockRerun, ctx),
        "block.toggle_fold" => KeyBinding::new(keys, terminal::BlockToggleFold, ctx),
        "block.share" => KeyBinding::new(keys, terminal::BlockShare, ctx),
        "block.save_to_wiki" => KeyBinding::new(keys, terminal::BlockSaveToWiki, ctx),
        "panel.clear" => KeyBinding::new(keys, terminal::ClearPanel, ctx),
        "find.open" => KeyBinding::new(keys, terminal::FindOpen, ctx),
        "find.next" => KeyBinding::new(keys, terminal::FindNext, ctx),
        "find.prev" => KeyBinding::new(keys, terminal::FindPrev, ctx),
        "find.toggle_case" => KeyBinding::new(keys, terminal::FindToggleCase, ctx),
        "find.toggle_regex" => KeyBinding::new(keys, terminal::FindToggleRegex, ctx),
        "input.toggle_mode" => KeyBinding::new(keys, terminal::InputToggleMode, ctx),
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
    crate::note_editor::bind_keys(cx);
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
