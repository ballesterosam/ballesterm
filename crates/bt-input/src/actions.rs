//! Ids de acción estables y atajos por defecto (§3.11, §4). Sin GPUI: `bt-ui` asocia cada id a su
//! acción GPUI y registra los atajos que devuelve [`resolve`].

use std::collections::BTreeMap;

/// Una acción con sus atajos por defecto (sintaxis de GPUI: `cmd-shift-d`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActionDef {
    pub id: &'static str,
    pub keys: &'static [&'static str],
    /// Contexto de GPUI donde aplica (`None` = global).
    pub context: Option<&'static str>,
}

const fn a(id: &'static str, keys: &'static [&'static str]) -> ActionDef {
    ActionDef { id, keys, context: None }
}

const fn term(id: &'static str, keys: &'static [&'static str]) -> ActionDef {
    ActionDef { id, keys, context: Some("Terminal") }
}

pub const ACTIONS: &[ActionDef] = &[
    a("app.quit", &["cmd-q"]),
    a("window.new", &["cmd-n"]),
    a("tab.new", &["cmd-t"]),
    a("tab.close", &["cmd-shift-w"]),
    a("tab.next", &["cmd-shift-]", "ctrl-tab"]),
    a("tab.prev", &["cmd-shift-[", "ctrl-shift-tab"]),
    a("tab.move_up", &["cmd-alt-up"]),
    a("tab.move_down", &["cmd-alt-down"]),
    a("tab.goto_1", &["cmd-1"]),
    a("tab.goto_2", &["cmd-2"]),
    a("tab.goto_3", &["cmd-3"]),
    a("tab.goto_4", &["cmd-4"]),
    a("tab.goto_5", &["cmd-5"]),
    a("tab.goto_6", &["cmd-6"]),
    a("tab.goto_7", &["cmd-7"]),
    a("tab.goto_8", &["cmd-8"]),
    a("tab.goto_9", &["cmd-9"]),
    a("pane.close", &["cmd-w"]),
    a("pane.split_right", &["cmd-d"]),
    a("pane.split_down", &["cmd-shift-d"]),
    a("pane.focus_left", &["cmd-alt-left"]),
    a("pane.focus_right", &["cmd-alt-right"]),
    a("pane.focus_up", &["cmd-alt-up"]),
    a("pane.focus_down", &["cmd-alt-down"]),
    a("pane.resize_left", &["cmd-ctrl-left"]),
    a("pane.resize_right", &["cmd-ctrl-right"]),
    a("pane.resize_up", &["cmd-ctrl-up"]),
    a("pane.resize_down", &["cmd-ctrl-down"]),
    a("pane.zoom", &["cmd-shift-enter"]),
    a("sidebar.toggle_left", &["cmd-b"]),
    a("sidebar.agents", &["cmd-shift-a"]),
    a("app.activity", &["cmd-shift-m"]),
    a("sidebar.ports", &["cmd-shift-l"]),
    a("agent.jump_waiting", &["cmd-shift-j"]),
    // Wiki (§3.7): barra izquierda con el árbol de notas.
    a("sidebar.wiki", &["cmd-shift-e"]),
    a("wiki.new_note", &["cmd-alt-n"]),
    a("wiki.new_folder", &["cmd-alt-shift-n"]),
    // Paleta de comandos (§3.11).
    a("app.palette", &["cmd-k"]),
    a("wiki.open", &["cmd-p"]),
    a("wiki.search", &["cmd-shift-f"]),
    // Sin atajo por defecto: se lanzan desde el panel de Agentes (y la paleta, en la fase 5).
    a("agents.install", &[]),
    a("agents.uninstall", &[]),
    a("font.increase", &["cmd-=", "cmd-+"]),
    a("font.decrease", &["cmd--"]),
    a("font.reset", &["cmd-0"]),
    term("edit.copy", &["cmd-c"]),
    term("edit.paste", &["cmd-v"]),
    term("edit.select_all", &["cmd-a"]),
    // Bloques (§3.3). Los tres primeros son los de §4; el resto son atajos añadidos en la fase 3.
    term("block.prev", &["cmd-up"]),
    term("block.next", &["cmd-down"]),
    term("block.copy_output", &["cmd-shift-c"]),
    term("block.copy_command", &["cmd-alt-c"]),
    term("block.copy_both", &["cmd-alt-shift-c"]),
    term("block.rerun", &["cmd-shift-r"]),
    term("block.toggle_fold", &["cmd-alt-f"]),
    term("block.share", &["cmd-alt-s"]),
    term("block.save_to_wiki", &["cmd-alt-w"]),
    term("panel.clear", &["cmd-shift-backspace"]),
    term("input.toggle_mode", &["cmd-shift-i"]),
    term("find.open", &["cmd-f"]),
    term("find.next", &["cmd-g"]),
    term("find.prev", &["cmd-shift-g"]),
    term("find.toggle_case", &["cmd-alt-i"]),
    term("find.toggle_regex", &["cmd-alt-r"]),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binding {
    pub action: &'static str,
    pub keys: String,
    pub context: Option<&'static str>,
}

#[derive(Debug, Default)]
pub struct Resolved {
    pub bindings: Vec<Binding>,
    /// Problemas del `[keybindings]` del usuario (id desconocido, atajo inválido, conflicto).
    pub warnings: Vec<String>,
}

const MODIFIERS: &[&str] = &["cmd", "ctrl", "alt", "shift", "fn", "secondary", "control", "option", "super", "platform"];

/// Valida un atajo (o una secuencia separada por espacios): `cmd-shift-d`, `ctrl-tab`, `cmd-k cmd-s`.
pub fn valid_keystroke(s: &str) -> bool {
    let mut any = false;
    for stroke in s.split_whitespace() {
        any = true;
        // La tecla es lo último; «-» es una tecla válida («cmd--», «-»).
        let (mods, key) = if stroke == "-" {
            ("", "-")
        } else if let Some(m) = stroke.strip_suffix("--") {
            (m, "-")
        } else {
            match stroke.rsplit_once('-') {
                Some((m, k)) => (m, k),
                None => ("", stroke),
            }
        };
        if key.is_empty() || (!mods.is_empty() && !mods.split('-').all(|m| MODIFIERS.contains(&m))) {
            return false;
        }
    }
    any
}

/// Atajos efectivos: los por defecto con las sustituciones del usuario. `""` o `"none"` desactivan
/// la acción; un valor sustituye todos sus atajos por defecto.
pub fn resolve(overrides: &BTreeMap<String, String>) -> Resolved {
    let mut out = Resolved::default();
    for id in overrides.keys() {
        if !ACTIONS.iter().any(|d| d.id == id) {
            out.warnings.push(format!("keybindings: acción desconocida «{id}»"));
        }
    }
    for def in ACTIONS {
        let keys: Vec<String> = match overrides.get(def.id).map(|s| s.trim()) {
            None => def.keys.iter().map(|k| (*k).to_owned()).collect(),
            Some("") | Some("none") => Vec::new(),
            Some(k) if valid_keystroke(k) => vec![k.to_owned()],
            Some(k) => {
                out.warnings.push(format!("keybindings: atajo inválido «{k}» para {}", def.id));
                def.keys.iter().map(|k| (*k).to_owned()).collect()
            }
        };
        out.bindings.extend(keys.into_iter().map(|keys| Binding { action: def.id, keys, context: def.context }));
    }
    // Conflictos: el mismo atajo en el mismo contexto para acciones distintas. Los de fábrica que
    // comparten tecla (p. ej. `cmd-alt-up`: pestaña vs. panel) se resuelven en la UI por foco.
    for (i, b) in out.bindings.iter().enumerate() {
        if let Some(prev) = out.bindings[..i].iter().find(|p| p.keys == b.keys && p.context == b.context && p.action != b.action) {
            let user = overrides.contains_key(b.action) || overrides.contains_key(prev.action);
            if user {
                out.warnings.push(format!("keybindings: «{}» asignado a {} y {}", b.keys, prev.action, b.action));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique() {
        let mut ids: Vec<_> = ACTIONS.iter().map(|d| d.id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), ACTIONS.len());
    }

    #[test]
    fn all_default_keys_are_valid() {
        for d in ACTIONS {
            for k in d.keys {
                assert!(valid_keystroke(k), "{}: {k}", d.id);
            }
        }
    }

    #[test]
    fn keystroke_syntax() {
        assert!(valid_keystroke("cmd-shift-d"));
        assert!(valid_keystroke("cmd--"));
        assert!(valid_keystroke("cmd-k cmd-s"));
        assert!(valid_keystroke("enter"));
        assert!(!valid_keystroke(""));
        assert!(!valid_keystroke("cmd-"));
        assert!(!valid_keystroke("hyper-d"));
    }

    #[test]
    fn overrides_replace_disable_and_warn() {
        let mut o = BTreeMap::new();
        o.insert("pane.split_right".into(), "cmd-alt-d".into());
        o.insert("tab.new".into(), "none".into());
        o.insert("tab.close".into(), "???-".into());
        o.insert("no.existe".into(), "cmd-x".into());
        let r = resolve(&o);
        assert!(r.bindings.iter().any(|b| b.action == "pane.split_right" && b.keys == "cmd-alt-d"));
        assert!(!r.bindings.iter().any(|b| b.action == "pane.split_right" && b.keys == "cmd-d"));
        assert!(!r.bindings.iter().any(|b| b.action == "tab.new"));
        assert!(r.bindings.iter().any(|b| b.action == "tab.close" && b.keys == "cmd-shift-w"));
        assert_eq!(r.warnings.len(), 2);
    }

    #[test]
    fn user_conflict_is_reported() {
        let mut o = BTreeMap::new();
        o.insert("tab.new".into(), "cmd-d".into());
        assert!(resolve(&o).warnings.iter().any(|w| w.contains("cmd-d")));
        assert!(resolve(&BTreeMap::new()).warnings.is_empty());
    }
}
