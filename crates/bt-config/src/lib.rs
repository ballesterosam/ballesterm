//! Configuración (`~/.config/ballesterm/config.toml`, §6.13). Sin dependencias de GPUI (§6.2).
//!
//! Fase 1: se carga una vez al arrancar. Las claves desconocidas o de fases futuras se ignoran y
//! un fichero inválido deja los valores por defecto con un aviso en el log.

use std::path::{Path, PathBuf};

use serde::Deserialize;

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct Config {
    pub language: String,
    pub appearance: Appearance,
    pub terminal: Terminal,
    pub shell: Shell,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            language: "system".into(),
            appearance: Appearance::default(),
            terminal: Terminal::default(),
            shell: Shell::default(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CursorStyle {
    Bar,
    Block,
    Underline,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct Appearance {
    pub font_family: String,
    pub font_size: f32,
    pub line_height: f32,
    pub padding: f32,
    pub cursor_style: CursorStyle,
    pub cursor_blink: bool,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            // Hack si está instalada (fase 2); hasta entonces, Menlo (ADR 0001).
            font_family: "Menlo".into(),
            font_size: 15.0,
            line_height: 1.05,
            padding: 8.0,
            cursor_style: CursorStyle::Bar,
            cursor_blink: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OptionAsAlt {
    None,
    Left,
    Right,
    Both,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct Terminal {
    pub scrollback_lines: usize,
    pub option_as_alt: OptionAsAlt,
    pub copy_on_select: bool,
    pub bell: String,
    pub confirm_multiline_paste: bool,
    pub osc52_clipboard: bool,
}

impl Default for Terminal {
    fn default() -> Self {
        Self {
            scrollback_lines: 5000,
            option_as_alt: OptionAsAlt::None,
            copy_on_select: true,
            bell: "visual".into(),
            confirm_multiline_paste: true,
            osc52_clipboard: false,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Shell {
    /// Vacío = `$SHELL`.
    pub program: String,
    pub args: Vec<String>,
    pub integration: bool,
}

/// Límites de seguridad para valores absurdos.
const MAX_SCROLLBACK: usize = 1_000_000;

impl Config {
    /// Ruta por defecto: `$XDG_CONFIG_HOME/ballesterm/config.toml` o `~/.config/ballesterm/config.toml`.
    pub fn default_path() -> Option<PathBuf> {
        if let Some(x) = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
            return Some(PathBuf::from(x).join("ballesterm/config.toml"));
        }
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config/ballesterm/config.toml"))
    }

    /// Carga la configuración por defecto. Nunca falla: ante un error avisa y devuelve los valores por defecto.
    pub fn load() -> Self {
        match Self::default_path() {
            Some(p) => Self::load_from(&p),
            None => Self::default(),
        }
    }

    pub fn load_from(path: &Path) -> Self {
        match std::fs::read_to_string(path) {
            Ok(s) => Self::parse(&s).unwrap_or_else(|e| {
                tracing::warn!("{}: {e}", path.display());
                Self::default()
            }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Self::default(),
            Err(e) => {
                tracing::warn!("{}: {e}", path.display());
                Self::default()
            }
        }
    }

    pub fn parse(s: &str) -> Result<Self, toml::de::Error> {
        let mut c: Self = toml::from_str(s)?;
        c.sanitize();
        Ok(c)
    }

    fn sanitize(&mut self) {
        let a = &mut self.appearance;
        if !(4.0..=96.0).contains(&a.font_size) {
            a.font_size = Appearance::default().font_size;
        }
        if !(0.5..=3.0).contains(&a.line_height) {
            a.line_height = Appearance::default().line_height;
        }
        a.padding = a.padding.clamp(0.0, 64.0);
        self.terminal.scrollback_lines = self.terminal.scrollback_lines.min(MAX_SCROLLBACK);
    }

    /// Programa del shell: `None` = `$SHELL` como login shell.
    pub fn shell_program(&self) -> Option<String> {
        Some(self.shell.program.trim()).filter(|p| !p.is_empty()).map(str::to_owned)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_is_default() {
        assert_eq!(Config::parse("").unwrap(), Config::default());
    }

    #[test]
    fn partial_merge() {
        let c = Config::parse(
            r#"
            [appearance]
            font_size = 13
            cursor_style = "block"
            [terminal]
            option_as_alt = "left"
            "#,
        )
        .unwrap();
        assert_eq!(c.appearance.font_size, 13.0);
        assert_eq!(c.appearance.cursor_style, CursorStyle::Block);
        assert_eq!(c.appearance.font_family, "Menlo");
        assert_eq!(c.terminal.option_as_alt, OptionAsAlt::Left);
        assert_eq!(c.terminal.scrollback_lines, 5000);
        assert!(c.terminal.copy_on_select);
    }

    #[test]
    fn unknown_keys_and_future_sections_are_ignored() {
        let c = Config::parse(
            r#"
            [window]
            restore_session = false
            [agents]
            enabled = ["claude"]
            [terminal]
            prewarm = false
            scrollback_lines = 100
            "#,
        )
        .unwrap();
        assert_eq!(c.terminal.scrollback_lines, 100);
    }

    #[test]
    fn invalid_values_are_errors_or_clamped() {
        assert!(Config::parse("[appearance]\ncursor_style = \"triangle\"").is_err());
        let c = Config::parse("[appearance]\nfont_size = 1000\npadding = -3\n[terminal]\nscrollback_lines = 99999999").unwrap();
        assert_eq!(c.appearance.font_size, 15.0);
        assert_eq!(c.appearance.padding, 0.0);
        assert_eq!(c.terminal.scrollback_lines, MAX_SCROLLBACK);
    }

    #[test]
    fn missing_file_is_default() {
        assert_eq!(Config::load_from(Path::new("/nonexistent/ballesterm.toml")), Config::default());
    }

    #[test]
    fn shell_program() {
        assert_eq!(Config::default().shell_program(), None);
        let c = Config::parse("[shell]\nprogram = \"/bin/bash\"").unwrap();
        assert_eq!(c.shell_program().as_deref(), Some("/bin/bash"));
    }
}
