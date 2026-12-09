//! Disposición ajustada con el ratón (`layout.json`): anchura de las barras laterales. Sustituye a
//! `window.*_sidebar_width` del config mientras exista; sin GPUI.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const LEFT_RANGE: (f32, f32) = (120.0, 600.0);
pub const RIGHT_RANGE: (f32, f32) = (120.0, 800.0);

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Layout {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub left_sidebar_width: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub right_sidebar_width: Option<f32>,
}

fn clamp(v: Option<f32>, (lo, hi): (f32, f32)) -> Option<f32> {
    v.filter(|w| w.is_finite()).map(|w| w.clamp(lo, hi))
}

impl Layout {
    /// `~/Library/Application Support/ballesterm/layout.json`.
    pub fn default_path() -> Option<PathBuf> {
        crate::support_dir().map(|d| d.join("layout.json"))
    }

    /// Fichero ausente o corrupto = sin ajustes (valen los del config); nunca falla.
    pub fn load(path: &Path) -> Self {
        let Ok(text) = std::fs::read_to_string(path) else { return Self::default() };
        match serde_json::from_str::<Self>(&text) {
            Ok(l) => l.sanitized(),
            Err(e) => {
                tracing::warn!("{}: disposición ilegible: {e}", path.display());
                Self::default()
            }
        }
    }

    pub fn sanitized(self) -> Self {
        Self { left_sidebar_width: clamp(self.left_sidebar_width, LEFT_RANGE), right_sidebar_width: clamp(self.right_sidebar_width, RIGHT_RANGE) }
    }

    /// Sin ajustes borra el fichero; si no, escritura atómica.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if *self == Self::default() {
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

    #[test]
    fn roundtrip_and_clamp() {
        let dir = std::env::temp_dir().join(format!("bt-layout-{}", std::process::id()));
        let path = dir.join("layout.json");
        let l = Layout { left_sidebar_width: Some(10.0), right_sidebar_width: Some(f32::NAN) };
        l.save(&path).unwrap();
        let back = Layout::load(&path);
        assert_eq!(back, Layout { left_sidebar_width: Some(120.0), right_sidebar_width: None });
        Layout::default().save(&path).unwrap();
        assert!(!path.exists());
        assert_eq!(Layout::load(&path), Layout::default());
        let _ = std::fs::remove_dir_all(dir);
    }
}
