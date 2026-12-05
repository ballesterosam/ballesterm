//! Sesión restaurable (`session.json`, §6.14): ventanas, pestañas, árbol de paneles y cwd.
//! No guarda scrollback ni procesos. Sin GPUI; el árbol se describe con tipos propios.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const VERSION: u32 = 1;
const MAX_WINDOWS: usize = 16;
const MAX_TABS: usize = 64;
const MAX_DEPTH: usize = 12;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Session {
    pub version: u32,
    pub windows: Vec<WindowState>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WindowState {
    /// `[x, y, ancho, alto]` en puntos.
    pub bounds: Option<[f32; 4]>,
    pub active_tab: usize,
    pub tabs: Vec<TabState>,
    /// La barra izquierda muestra la wiki (en vez de la lista de pestañas).
    #[serde(default)]
    pub left_wiki: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TabState {
    pub name: Option<String>,
    /// Índice del panel activo en el orden de las hojas.
    pub active_pane: usize,
    pub root: NodeState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SplitAxis {
    /// Paneles lado a lado.
    Horizontal,
    /// Paneles apilados.
    Vertical,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum NodeState {
    Leaf { cwd: Option<String> },
    /// Panel de Nota (§3.7).
    Note { path: String },
    Split { axis: SplitAxis, ratio: f32, a: Box<NodeState>, b: Box<NodeState> },
}

impl NodeState {
    pub fn leaf_count(&self) -> usize {
        match self {
            NodeState::Leaf { .. } | NodeState::Note { .. } => 1,
            NodeState::Split { a, b, .. } => a.leaf_count() + b.leaf_count(),
        }
    }

    /// Paneles de terminal (una pestaña siempre tiene al menos uno; las notas no cuentan).
    pub fn terminal_count(&self) -> usize {
        match self {
            NodeState::Leaf { .. } => 1,
            NodeState::Note { .. } => 0,
            NodeState::Split { a, b, .. } => a.terminal_count() + b.terminal_count(),
        }
    }

    fn depth(&self) -> usize {
        match self {
            NodeState::Leaf { .. } | NodeState::Note { .. } => 1,
            NodeState::Split { a, b, .. } => 1 + a.depth().max(b.depth()),
        }
    }

    fn clamp_ratios(&mut self) {
        if let NodeState::Split { ratio, a, b, .. } = self {
            *ratio = if ratio.is_finite() { ratio.clamp(0.1, 0.9) } else { 0.5 };
            a.clamp_ratios();
            b.clamp_ratios();
        }
    }
}

impl Session {
    pub fn new(windows: Vec<WindowState>) -> Self {
        Self { version: VERSION, windows }
    }

    /// `~/Library/Application Support/ballesterm/session.json`.
    pub fn default_path() -> Option<PathBuf> {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support/ballesterm/session.json"))
    }

    /// Lee y valida la sesión. Un fichero ausente, ilegible, de otra versión o corrupto = `None`
    /// (se arranca de cero); nunca falla.
    pub fn load(path: &Path) -> Option<Self> {
        let text = std::fs::read_to_string(path).ok()?;
        match serde_json::from_str::<Self>(&text) {
            Ok(s) if s.version == VERSION => s.sanitized(),
            Ok(s) => {
                tracing::warn!("{}: versión de sesión {} no soportada", path.display(), s.version);
                None
            }
            Err(e) => {
                tracing::warn!("{}: sesión ilegible: {e}", path.display());
                None
            }
        }
    }

    /// Descarta lo absurdo (límites, árboles demasiado profundos) y ajusta índices y proporciones.
    pub fn sanitized(mut self) -> Option<Self> {
        self.windows.truncate(MAX_WINDOWS);
        for w in &mut self.windows {
            w.tabs.truncate(MAX_TABS);
            // Una pestaña sin terminal (solo notas) no se puede restaurar.
            w.tabs.retain(|t| t.root.depth() <= MAX_DEPTH && t.root.terminal_count() > 0);
            for t in &mut w.tabs {
                t.root.clamp_ratios();
                t.active_pane = t.active_pane.min(t.root.leaf_count() - 1);
            }
            w.active_tab = w.active_tab.min(w.tabs.len().saturating_sub(1));
            if w.bounds.is_some_and(|b| b.iter().any(|v| !v.is_finite()) || b[2] < 200.0 || b[3] < 120.0) {
                w.bounds = None;
            }
        }
        self.windows.retain(|w| !w.tabs.is_empty());
        (!self.windows.is_empty()).then_some(self)
    }

    /// Escritura atómica (fichero temporal + renombrar). Una sesión sin ventanas borra el fichero.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if self.windows.is_empty() {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn leaf(c: &str) -> NodeState {
        NodeState::Leaf { cwd: Some(c.into()) }
    }

    fn sample() -> Session {
        Session::new(vec![WindowState {
            bounds: Some([10.0, 20.0, 1280.0, 800.0]),
            active_tab: 1,
            tabs: vec![
                TabState { name: None, active_pane: 0, root: leaf("/tmp") },
                TabState {
                    name: Some("build".into()),
                    active_pane: 1,
                    root: NodeState::Split { axis: SplitAxis::Horizontal, ratio: 0.3, a: Box::new(leaf("/a")), b: Box::new(leaf("/b")) },
                },
            ],
            left_wiki: true,
        }])
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("bt-session-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d.join("session.json")
    }

    #[test]
    fn roundtrip() {
        let p = tmp("rt");
        let s = sample();
        s.save(&p).unwrap();
        assert_eq!(Session::load(&p), Some(s));
        std::fs::remove_dir_all(p.parent().unwrap()).ok();
    }

    #[test]
    fn missing_corrupt_or_other_version_is_none() {
        let p = tmp("bad");
        assert_eq!(Session::load(&p), None);
        std::fs::write(&p, "{ no es json").unwrap();
        assert_eq!(Session::load(&p), None);
        std::fs::write(&p, r#"{"version":99,"windows":[]}"#).unwrap();
        assert_eq!(Session::load(&p), None);
        std::fs::remove_dir_all(p.parent().unwrap()).ok();
    }

    #[test]
    fn empty_session_removes_file() {
        let p = tmp("empty");
        sample().save(&p).unwrap();
        assert!(p.exists());
        Session::new(vec![]).save(&p).unwrap();
        assert!(!p.exists());
        Session::new(vec![]).save(&p).unwrap(); // sin fichero: sin error
        std::fs::remove_dir_all(p.parent().unwrap()).ok();
    }

    #[test]
    fn sanitize_clamps_and_drops() {
        let mut s = sample();
        s.windows[0].active_tab = 9;
        s.windows[0].bounds = Some([0.0, 0.0, 5.0, 5.0]);
        s.windows[0].tabs[1].active_pane = 40;
        if let NodeState::Split { ratio, .. } = &mut s.windows[0].tabs[1].root {
            *ratio = 7.0;
        }
        s.windows.push(WindowState { bounds: None, active_tab: 0, tabs: vec![], left_wiki: false });
        let s = s.sanitized().unwrap();
        assert_eq!(s.windows.len(), 1, "las ventanas sin pestañas se descartan");
        let w = &s.windows[0];
        assert_eq!((w.active_tab, w.bounds, w.tabs[1].active_pane), (1, None, 1));
        assert!(matches!(w.tabs[1].root, NodeState::Split { ratio, .. } if (ratio - 0.9).abs() < 1e-6));
        assert_eq!(Session::new(vec![]).sanitized(), None);
    }

    #[test]
    fn too_deep_tree_is_dropped() {
        let mut n = leaf("/");
        for _ in 0..20 {
            n = NodeState::Split { axis: SplitAxis::Vertical, ratio: 0.5, a: Box::new(n), b: Box::new(leaf("/")) };
        }
        let s = Session::new(vec![WindowState { bounds: None, active_tab: 0, tabs: vec![TabState { name: None, active_pane: 0, root: n }], left_wiki: false }]);
        assert_eq!(s.sanitized(), None);
    }

    #[test]
    fn note_panes_roundtrip_and_tabs_need_a_terminal() {
        let note = || NodeState::Note { path: "/w/a.md".into() };
        let ok = NodeState::Split { axis: SplitAxis::Horizontal, ratio: 0.5, a: Box::new(leaf("/a")), b: Box::new(note()) };
        let only_notes = NodeState::Split { axis: SplitAxis::Vertical, ratio: 0.5, a: Box::new(note()), b: Box::new(note()) };
        let tab = |root| TabState { name: None, active_pane: 1, root };
        let s = Session::new(vec![WindowState { bounds: None, active_tab: 0, tabs: vec![tab(ok.clone()), tab(only_notes)], left_wiki: false }]);
        let json = serde_json::to_string(&s).unwrap();
        assert!(json.contains(r#""kind":"note""#));
        let back: Session = serde_json::from_str(&json).unwrap();
        assert_eq!(back, s);
        let s = back.sanitized().unwrap();
        assert_eq!(s.windows[0].tabs.len(), 1, "la pestaña de solo notas se descarta");
        assert_eq!((s.windows[0].tabs[0].root.leaf_count(), s.windows[0].tabs[0].root.terminal_count()), (2, 1));
    }
}
