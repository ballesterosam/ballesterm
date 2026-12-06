//! Sesiones guardadas con nombre (`sessions.json`): la disposición de una pestaña (árbol de
//! paneles, proporciones y cwd de cada uno) que el usuario graba y carga cuando quiere.
//! Independiente de `session.json` (restauración automática). Sin GPUI.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::session::{NodeState, TabState};

pub const VERSION: u32 = 1;
const MAX_SESSIONS: usize = 256;
const MAX_DEPTH: usize = 12;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedSession {
    pub name: String,
    pub tab: TabState,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedSessions {
    pub version: u32,
    pub items: Vec<SavedSession>,
}

impl Default for SavedSessions {
    fn default() -> Self {
        Self { version: VERSION, items: Vec::new() }
    }
}

/// Quita las notas (una sesión es terminales + cwd). `None` si no queda ningún terminal.
fn without_notes(node: &NodeState) -> Option<NodeState> {
    match node {
        NodeState::Leaf { .. } => Some(node.clone()),
        NodeState::Note { .. } => None,
        NodeState::Split { axis, ratio, a, b } => match (without_notes(a), without_notes(b)) {
            (Some(a), Some(b)) => Some(NodeState::Split { axis: *axis, ratio: *ratio, a: Box::new(a), b: Box::new(b) }),
            // Si desaparece una rama, la otra ocupa su sitio.
            (Some(x), None) | (None, Some(x)) => Some(x),
            (None, None) => None,
        },
    }
}

impl SavedSessions {
    /// `~/Library/Application Support/ballesterm/sessions.json`.
    pub fn default_path() -> Option<PathBuf> {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support/ballesterm/sessions.json"))
    }

    /// Lee y valida. Ausente, ilegible o de otra versión = vacío; nunca falla.
    pub fn load(path: &Path) -> Self {
        let Ok(text) = std::fs::read_to_string(path) else { return Self::default() };
        match serde_json::from_str::<Self>(&text) {
            Ok(s) if s.version == VERSION => s.sanitized(),
            Ok(s) => {
                tracing::warn!("{}: versión de sesiones guardadas {} no soportada", path.display(), s.version);
                Self::default()
            }
            Err(e) => {
                tracing::warn!("{}: sesiones guardadas ilegibles: {e}", path.display());
                Self::default()
            }
        }
    }

    pub fn sanitized(mut self) -> Self {
        self.items.truncate(MAX_SESSIONS);
        self.items.retain(|s| !s.name.trim().is_empty() && depth(&s.tab.root) <= MAX_DEPTH && s.tab.root.terminal_count() > 0);
        for s in &mut self.items {
            clamp_ratios(&mut s.tab.root);
            s.tab.active_pane = s.tab.active_pane.min(s.tab.root.leaf_count() - 1);
        }
        self
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.items.iter().map(|s| s.name.as_str())
    }

    pub fn get(&self, name: &str) -> Option<&TabState> {
        self.items.iter().find(|s| s.name == name).map(|s| &s.tab)
    }

    pub fn contains(&self, name: &str) -> bool {
        self.get(name).is_some()
    }

    /// Guarda o sobrescribe `name` con `tab` (sin notas). `false` si no queda ningún terminal
    /// o el nombre está vacío.
    pub fn upsert(&mut self, name: &str, tab: &TabState) -> bool {
        let name = name.trim();
        let Some(root) = without_notes(&tab.root) else { return false };
        if name.is_empty() {
            return false;
        }
        let tab = TabState {
            name: Some(name.to_string()),
            active_pane: tab.active_pane.min(root.leaf_count() - 1),
            root,
        };
        match self.items.iter_mut().find(|s| s.name == name) {
            Some(s) => s.tab = tab,
            None => self.items.push(SavedSession { name: name.to_string(), tab }),
        }
        true
    }

    pub fn remove(&mut self, name: &str) -> bool {
        let before = self.items.len();
        self.items.retain(|s| s.name != name);
        self.items.len() != before
    }

    /// Escritura atómica (fichero temporal + renombrar). Sin sesiones borra el fichero.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if self.items.is_empty() {
            return match std::fs::remove_file(path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            };
        }
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec(self).map_err(std::io::Error::other)?)?;
        std::fs::rename(tmp, path)
    }
}

fn depth(n: &NodeState) -> usize {
    match n {
        NodeState::Leaf { .. } | NodeState::Note { .. } => 1,
        NodeState::Split { a, b, .. } => 1 + depth(a).max(depth(b)),
    }
}

fn clamp_ratios(n: &mut NodeState) {
    if let NodeState::Split { ratio, a, b, .. } = n {
        *ratio = if ratio.is_finite() { ratio.clamp(0.1, 0.9) } else { 0.5 };
        clamp_ratios(a);
        clamp_ratios(b);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::SplitAxis;

    fn leaf(c: &str) -> NodeState {
        NodeState::Leaf { cwd: Some(c.into()) }
    }

    fn split(axis: SplitAxis, ratio: f32, a: NodeState, b: NodeState) -> NodeState {
        NodeState::Split { axis, ratio, a: Box::new(a), b: Box::new(b) }
    }

    /// El ejemplo de "La Palestra": 50 % a la izquierda y dos apilados al 50 % a la derecha.
    fn palestra() -> TabState {
        TabState {
            name: None,
            active_pane: 2,
            root: split(
                SplitAxis::Horizontal,
                0.5,
                leaf("/p/la-palestra"),
                split(SplitAxis::Vertical, 0.5, leaf("/p/la-palestra/app/backend"), leaf("/p/la-palestra/app")),
            ),
        }
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("bt-saved-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d.join("sessions.json")
    }

    #[test]
    fn roundtrip_and_name_becomes_tab_name() {
        let p = tmp("rt");
        let mut s = SavedSessions::default();
        assert!(s.upsert("La Palestra", &palestra()));
        s.save(&p).unwrap();
        let back = SavedSessions::load(&p);
        assert_eq!(back, s);
        let tab = back.get("La Palestra").unwrap();
        assert_eq!(tab.name.as_deref(), Some("La Palestra"));
        assert_eq!(tab.root, palestra().root);
        std::fs::remove_dir_all(p.parent().unwrap()).ok();
    }

    #[test]
    fn upsert_overwrites_and_remove_deletes() {
        let mut s = SavedSessions::default();
        s.upsert("a", &palestra());
        s.upsert("b", &palestra());
        s.upsert("a", &TabState { name: None, active_pane: 0, root: leaf("/x") });
        assert_eq!(s.names().collect::<Vec<_>>(), ["a", "b"]);
        assert_eq!(s.get("a").unwrap().root, leaf("/x"));
        assert!(s.remove("a"));
        assert!(!s.remove("a"));
        assert!(!s.contains("a"));
    }

    #[test]
    fn notes_are_dropped_and_empty_names_rejected() {
        let note = || NodeState::Note { path: "/n.md".into() };
        let mut s = SavedSessions::default();
        let tab = TabState { name: None, active_pane: 1, root: split(SplitAxis::Horizontal, 0.4, leaf("/a"), note()) };
        assert!(s.upsert("n", &tab));
        assert_eq!(s.get("n").unwrap().root, leaf("/a"), "la rama de nota desaparece");
        let only = TabState { name: None, active_pane: 0, root: note() };
        assert!(!s.upsert("solo-notas", &only));
        assert!(!s.upsert("   ", &palestra()));
    }

    #[test]
    fn missing_corrupt_or_other_version_is_empty() {
        let p = tmp("bad");
        assert!(SavedSessions::load(&p).items.is_empty());
        std::fs::write(&p, "{ no es json").unwrap();
        assert!(SavedSessions::load(&p).items.is_empty());
        std::fs::write(&p, r#"{"version":99,"items":[]}"#).unwrap();
        assert!(SavedSessions::load(&p).items.is_empty());
        std::fs::remove_dir_all(p.parent().unwrap()).ok();
    }

    #[test]
    fn empty_removes_file() {
        let p = tmp("empty");
        let mut s = SavedSessions::default();
        s.upsert("a", &palestra());
        s.save(&p).unwrap();
        assert!(p.exists());
        s.remove("a");
        s.save(&p).unwrap();
        assert!(!p.exists());
        s.save(&p).unwrap();
        std::fs::remove_dir_all(p.parent().unwrap()).ok();
    }

    #[test]
    fn sanitize_clamps_ratio_and_active_pane() {
        let mut s = SavedSessions::default();
        s.items.push(SavedSession {
            name: "x".into(),
            tab: TabState { name: None, active_pane: 40, root: split(SplitAxis::Horizontal, 7.0, leaf("/a"), leaf("/b")) },
        });
        let s = s.sanitized();
        let t = s.get("x").unwrap();
        assert_eq!(t.active_pane, 1);
        assert!(matches!(t.root, NodeState::Split { ratio, .. } if (ratio - 0.9).abs() < 1e-6));
    }
}
