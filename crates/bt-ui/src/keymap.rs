//! Atajos: une los ids de acción de `bt-input::actions` con las acciones de GPUI (§3.11, §4).
//! Los atajos por defecto y su validación están en `bt-input`; aquí solo se registran.

use std::collections::BTreeMap;

use bt_input::actions;
use gpui::{App, KeyBinding, Keystroke};

use crate::{terminal, workspace};

/// Una sola tabla `id → acción de GPUI` para registrar atajos y para lanzar acciones desde la
/// paleta (§3.11). Un id sin entrada aún no tiene acción implementada: su atajo no se registra y la
/// tecla llega al terminal en vez de quedar tragada.
macro_rules! action_table {
    ($($id:literal => $act:expr,)*) => {
        fn binding(id: &str, keys: &str, ctx: Option<&str>) -> Option<KeyBinding> {
            #[allow(unused_imports)]
            use workspace::*;
            Some(match id {
                $($id => KeyBinding::new(keys, $act, ctx),)*
                _ => return None,
            })
        }

        /// La acción de GPUI de un id, lista para `dispatch_action`.
        pub fn action_by_id(id: &str) -> Option<Box<dyn gpui::Action>> {
            #[allow(unused_imports)]
            use workspace::*;
            Some(match id {
                $($id => Box::new($act) as Box<dyn gpui::Action>,)*
                _ => return None,
            })
        }
    };
}

action_table! {
    "app.quit" => Quit,
    "sidebar.toggle_left" => ToggleSidebar,
    "sidebar.agents" => ToggleAgents,
    "app.activity" => ToggleActivity,
    "sidebar.ports" => TogglePorts,
    "agent.jump_waiting" => JumpWaiting,
    "sidebar.wiki" => ToggleWiki,
    "wiki.new_note" => WikiNewNote,
    "wiki.new_folder" => WikiNewFolder,
    "wiki.open" => WikiOpen,
    "wiki.search" => WikiSearch,
    "agents.install" => AgentsInstall,
    "agents.uninstall" => AgentsUninstall,
    "window.new" => NewWindow,
    "tab.new" => NewTab,
    "tab.close" => CloseTab,
    "tab.next" => NextTab,
    "tab.prev" => PrevTab,
    "tab.move_up" => MoveTabUp,
    "tab.move_down" => MoveTabDown,
    "tab.goto_1" => GotoTab1,
    "tab.goto_2" => GotoTab2,
    "tab.goto_3" => GotoTab3,
    "tab.goto_4" => GotoTab4,
    "tab.goto_5" => GotoTab5,
    "tab.goto_6" => GotoTab6,
    "tab.goto_7" => GotoTab7,
    "tab.goto_8" => GotoTab8,
    "tab.goto_9" => GotoTab9,
    "pane.split_right" => SplitRight,
    "pane.split_down" => SplitDown,
    "pane.focus_left" => FocusPaneLeft,
    "pane.focus_right" => FocusPaneRight,
    "pane.focus_up" => FocusPaneUp,
    "pane.focus_down" => FocusPaneDown,
    "pane.resize_left" => ResizePaneLeft,
    "pane.resize_right" => ResizePaneRight,
    "pane.resize_up" => ResizePaneUp,
    "pane.resize_down" => ResizePaneDown,
    "pane.zoom" => ZoomPane,
    "pane.close" => ClosePane,
    "font.increase" => FontIncrease,
    "font.decrease" => FontDecrease,
    "font.reset" => FontReset,
    "edit.copy" => terminal::Copy,
    "edit.paste" => terminal::Paste,
    "edit.select_all" => terminal::SelectAll,
    "block.prev" => terminal::BlockPrev,
    "block.next" => terminal::BlockNext,
    "block.copy_output" => terminal::BlockCopyOutput,
    "block.copy_command" => terminal::BlockCopyCommand,
    "block.copy_both" => terminal::BlockCopyBoth,
    "block.rerun" => terminal::BlockRerun,
    "block.toggle_fold" => terminal::BlockToggleFold,
    "block.share" => terminal::BlockShare,
    "block.save_to_wiki" => terminal::BlockSaveToWiki,
    "panel.clear" => terminal::ClearPanel,
    "find.open" => terminal::FindOpen,
    "find.next" => terminal::FindNext,
    "find.prev" => terminal::FindPrev,
    "find.toggle_case" => terminal::FindToggleCase,
    "find.toggle_regex" => terminal::FindToggleRegex,
    "input.toggle_mode" => terminal::InputToggleMode,
    "app.palette" => OpenPalette,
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
        if let Some(kb) = menu_hint(b.action, &b.keys) {
            out.push(kb);
        }
    }
    cx.bind_keys(out);
    warnings
}

/// Contexto que ningún elemento declara: un atajo con él nunca se dispara.
const MENU_HINT_CONTEXT: &str = "BtMenuHint";

/// Las entradas del menú «Ver» muestran el atajo de su acción equivalente. GPUI enseña en el menú
/// la primera combinación de la acción aunque su contexto no encaje, así que se registra la misma
/// tecla en un contexto muerto: el menú la muestra y el teclado sigue con la acción de siempre.
fn menu_hint(id: &str, keys: &str) -> Option<KeyBinding> {
    let ctx = Some(MENU_HINT_CONTEXT);
    Some(match id {
        "sidebar.toggle_left" => KeyBinding::new(keys, workspace::PanelTabs, ctx),
        "sidebar.wiki" => KeyBinding::new(keys, workspace::PanelWiki, ctx),
        "sidebar.ports" => KeyBinding::new(keys, workspace::PanelPorts, ctx),
        "sidebar.agents" => KeyBinding::new(keys, workspace::PanelAgents, ctx),
        _ => return None,
    })
}
