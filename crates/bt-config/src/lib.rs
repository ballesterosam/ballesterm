//! Configuración (`~/.config/ballesterm/config.toml`, §6.13). Sin dependencias de GPUI (§6.2).
//!
//! Las claves desconocidas o de fases futuras se ignoran. `Config::load` nunca falla (valores por
//! defecto + aviso en el log); `Config::try_load_from` devuelve el error para la recarga en
//! caliente, que conserva la última configuración válida.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Deserialize;

pub mod layout;
pub mod saved_sessions;
pub mod session;
pub mod theme;
pub mod watch;

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct Config {
    pub language: String,
    pub window: Window,
    pub appearance: Appearance,
    pub terminal: Terminal,
    pub shell: Shell,
    pub input: Input,
    pub history: History,
    pub agents: Agents,
    pub ports: Ports,
    pub wiki: Wiki,
    pub privacy: Privacy,
    pub editor: Editor,
    /// `"accion.id" = "cmd-shift-a"`; vacío = atajos por defecto.
    pub keybindings: BTreeMap<String, String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            language: "system".into(),
            window: Window::default(),
            appearance: Appearance::default(),
            terminal: Terminal::default(),
            shell: Shell::default(),
            input: Input::default(),
            history: History::default(),
            agents: Agents::default(),
            ports: Ports::default(),
            wiki: Wiki::default(),
            privacy: Privacy::default(),
            editor: Editor::default(),
            keybindings: BTreeMap::new(),
        }
    }
}

/// `[editor]`: cómo se abren las rutas con ⌘+clic (§3.8).
#[derive(Debug, Clone, PartialEq, Deserialize, Default)]
#[serde(default)]
pub struct Editor {
    /// Plantilla con `{path}`, `{line}` y `{col}`, p. ej. `code -g {path}:{line}`. Vacío = app por defecto.
    pub open_command: String,
}

/// `[privacy]`.
#[derive(Debug, Clone, PartialEq, Deserialize, Default)]
#[serde(default)]
pub struct Privacy {
    /// Secure Keyboard Entry de macOS (F63). Apagado por defecto: rompe algunos gestores de texto.
    pub secure_keyboard_entry: bool,
}

/// `[agents]` (§3.5, §6.13).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct Agents {
    /// Notificación del sistema cuando un agente espera (o necesita permiso) y la ventana no tiene el foco.
    pub notify_waiting: bool,
    /// Notificación del sistema cuando un agente termina y la ventana no tiene el foco.
    pub notify_done: bool,
    /// Insignia del Dock con el número de agentes esperando.
    pub dock_badge: bool,
    /// Adaptadores activos (`claude`, `codex`, `opencode`, `grok`, `antigravity`, `generic`).
    pub enabled: Vec<String>,
}

impl Default for Agents {
    fn default() -> Self {
        Self {
            notify_waiting: true,
            notify_done: true,
            dock_badge: true,
            enabled: ["claude", "codex", "opencode", "grok", "antigravity", "generic"].map(String::from).to_vec(),
        }
    }
}

/// `[ports]` (§3.6, §6.10).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct Ports {
    pub scan_interval_ms: u32,
    pub probe_timeout_ms: u32,
}

impl Default for Ports {
    fn default() -> Self {
        Self { scan_interval_ms: 2000, probe_timeout_ms: 200 }
    }
}

impl Ports {
    /// Valores usables: un escaneo más rápido que 500 ms o una sonda de más de 2 s no tienen sentido.
    pub fn sanitized(&self) -> Ports {
        Ports { scan_interval_ms: self.scan_interval_ms.clamp(500, 60_000), probe_timeout_ms: self.probe_timeout_ms.clamp(20, 2000) }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OpenIn {
    SplitRight,
    SplitDown,
    Replace,
}

/// `[wiki]` (§3.7, §6.13).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct Wiki {
    /// Carpeta de la wiki global; vacía = `~/.config/ballesterm/wiki`. Admite `~/`.
    pub global_dir: String,
    /// Carpeta de la wiki de proyecto, relativa a la raíz del proyecto.
    pub project_dir: String,
    /// Dónde se abre una nota: `split_right`, `split_down` o `replace` (sustituye el panel activo).
    pub open_in: OpenIn,
    /// Espera tras la última pulsación antes de guardar la nota (ms).
    pub autosave_ms: u32,
}

impl Default for Wiki {
    fn default() -> Self {
        Self { global_dir: String::new(), project_dir: ".ballesterm/wiki".into(), open_in: OpenIn::SplitRight, autosave_ms: 500 }
    }
}

impl Wiki {
    /// Carpeta global resuelta (`home` = `$HOME`). `None` si no se puede determinar.
    pub fn global_root(&self, home: Option<&Path>) -> Option<PathBuf> {
        let dir = self.global_dir.trim();
        if dir.is_empty() {
            return Some(home?.join(".config/ballesterm/wiki"));
        }
        if dir == "~" {
            return Some(home?.to_path_buf());
        }
        match dir.strip_prefix("~/") {
            Some(rest) => Some(home?.join(rest)),
            None => Some(PathBuf::from(dir)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NewTabCwd {
    Current,
    Home,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct Window {
    pub restore_session: bool,
    pub new_tab_cwd: NewTabCwd,
    pub confirm_close_running: bool,
    pub left_sidebar_width: f32,
    pub right_sidebar_width: f32,
}

impl Default for Window {
    fn default() -> Self {
        Self {
            restore_session: true,
            new_tab_cwd: NewTabCwd::Current,
            confirm_close_running: true,
            left_sidebar_width: 240.0,
            right_sidebar_width: 320.0,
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

/// `system` | `on` | `off`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReduceMotion {
    System,
    On,
    Off,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct Appearance {
    /// Nombre de tema o `system` (usa `theme_light`/`theme_dark` según el aspecto del sistema).
    pub theme: String,
    pub theme_light: String,
    pub theme_dark: String,
    pub font_family: String,
    pub font_size: f32,
    pub line_height: f32,
    pub ligatures: bool,
    pub padding: f32,
    pub cursor_style: CursorStyle,
    /// `theme` o `#RRGGBB`.
    pub cursor_color: String,
    pub cursor_blink: bool,
    pub background_opacity: f32,
    pub background_blur: bool,
    pub reduce_motion: ReduceMotion,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            theme: "system".into(),
            theme_light: "Catppuccin Latte".into(),
            theme_dark: "Catppuccin Mocha".into(),
            font_family: "Hack".into(),
            font_size: 15.0,
            line_height: 1.05,
            ligatures: false,
            padding: 16.0,
            cursor_style: CursorStyle::Bar,
            cursor_color: "theme".into(),
            cursor_blink: false,
            background_opacity: 1.0,
            background_blur: false,
            reduce_motion: ReduceMotion::System,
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
    pub dim_inactive_panes: bool,
    pub bell: String,
    /// Shell en reserva para que la pestaña nueva abra al instante (§6.5).
    pub prewarm: bool,
    pub confirm_multiline_paste: bool,
    pub osc52_clipboard: bool,
    /// Kitty keyboard protocol: los programas lo activan con `CSI > u`; sin eso no cambia nada.
    pub kitty_keyboard: bool,
}

impl Default for Terminal {
    fn default() -> Self {
        Self {
            scrollback_lines: 5000,
            option_as_alt: OptionAsAlt::None,
            copy_on_select: true,
            dim_inactive_panes: true,
            bell: "visual".into(),
            prewarm: true,
            confirm_multiline_paste: true,
            osc52_clipboard: false,
            kitty_keyboard: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct Shell {
    /// Vacío = `$SHELL`.
    pub program: String,
    pub args: Vec<String>,
    /// Inyecta la integración (bloques, historial, editor) sin tocar los dotfiles (§6.6).
    pub integration: bool,
}

impl Default for Shell {
    fn default() -> Self {
        Self { program: String::new(), args: Vec::new(), integration: true }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum InputMode {
    /// Editor de entrada propio (§3.4).
    Ballesterm,
    /// Entrada directa al PTY (zle del usuario).
    Shell,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct Input {
    pub mode: InputMode,
    pub history_on_up: bool,
    pub suggestions: bool,
    pub completions: bool,
}

impl Default for Input {
    fn default() -> Self {
        Self { mode: InputMode::Ballesterm, history_on_up: true, suggestions: true, completions: true }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct History {
    pub max_entries: usize,
    /// Patrones `*glob*` (sin distinguir mayúsculas) de comandos que no se guardan.
    pub ignore: Vec<String>,
}

impl Default for History {
    fn default() -> Self {
        Self { max_entries: 100_000, ignore: vec!["*password*".into(), "*TOKEN=*".into()] }
    }
}

/// `~/Library/Application Support/ballesterm`: sesión, historial y scripts de integración.
pub fn support_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support/ballesterm"))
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
        Self::try_load_from(path).unwrap_or_else(|e| {
            tracing::warn!("{}: {e}", path.display());
            Self::default()
        })
    }

    /// Como [`Config::load_from`] pero devuelve el error (un fichero ausente es válido = defaults).
    /// Lo usa la recarga en caliente para conservar la última configuración válida.
    pub fn try_load_from(path: &Path) -> Result<Self, String> {
        match std::fs::read_to_string(path) {
            Ok(s) => Self::parse(&s).map_err(|e| e.to_string()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.to_string()),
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
        a.background_opacity = a.background_opacity.clamp(0.1, 1.0);
        let w = &mut self.window;
        w.left_sidebar_width = w.left_sidebar_width.clamp(layout::LEFT_RANGE.0, layout::LEFT_RANGE.1);
        w.right_sidebar_width = w.right_sidebar_width.clamp(layout::RIGHT_RANGE.0, layout::RIGHT_RANGE.1);
        self.terminal.scrollback_lines = self.terminal.scrollback_lines.min(MAX_SCROLLBACK);
        self.history.max_entries = self.history.max_entries.clamp(1_000, 10_000_000);
        self.wiki.autosave_ms = self.wiki.autosave_ms.clamp(100, 10_000);
        // Debe ser una ruta relativa y sin `..`: la wiki de proyecto no puede salirse del proyecto.
        let pd = self.wiki.project_dir.trim().trim_matches('/');
        let ok = !pd.is_empty() && !Path::new(pd).components().any(|c| !matches!(c, std::path::Component::Normal(_)));
        self.wiki.project_dir = if ok { pd.to_owned() } else { Wiki::default().project_dir };
    }

    /// Programa del shell: `None` = `$SHELL` como login shell.
    pub fn shell_program(&self) -> Option<String> {
        Some(self.shell.program.trim()).filter(|p| !p.is_empty()).map(str::to_owned)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn editor_open_command() {
        assert!(super::Config::default().editor.open_command.is_empty());
        let c = super::Config::parse("[editor]\nopen_command = \"code -g {path}:{line}\"\n").unwrap();
        assert_eq!(c.editor.open_command, "code -g {path}:{line}");
    }

    #[test]
    fn privacy_secure_keyboard_entry() {
        assert!(!super::Config::default().privacy.secure_keyboard_entry);
        let c = super::Config::parse("[privacy]\nsecure_keyboard_entry = true\n").unwrap();
        assert!(c.privacy.secure_keyboard_entry);
    }

    use super::*;

    #[test]
    fn input_and_history_sections() {
        let c = Config::parse("[input]\nmode = \"shell\"\nsuggestions = false\n[history]\nmax_entries = 10\nignore = [\"*x*\"]\n").unwrap();
        assert_eq!(c.input.mode, InputMode::Shell);
        assert!(!c.input.suggestions && c.input.history_on_up && c.input.completions);
        assert_eq!(c.history.max_entries, 1_000);
        assert_eq!(c.history.ignore, ["*x*"]);
        assert_eq!(Config::default().input.mode, InputMode::Ballesterm);
        assert_eq!(Config::default().history.max_entries, 100_000);
    }

    #[test]
    fn wiki_section() {
        let d = Config::default();
        assert_eq!((d.wiki.autosave_ms, d.wiki.global_dir.as_str()), (500, ""));
        let home = Path::new("/h");
        assert_eq!(d.wiki.global_root(Some(home)), Some(PathBuf::from("/h/.config/ballesterm/wiki")));
        assert_eq!(d.wiki.global_root(None), None);
        let c = Config::parse("[wiki]\nglobal_dir = \"~/notas\"\nautosave_ms = 1\n").unwrap();
        assert_eq!(c.wiki.autosave_ms, 100);
        assert_eq!(c.wiki.global_root(Some(home)), Some(PathBuf::from("/h/notas")));
        assert_eq!((d.wiki.project_dir.as_str(), d.wiki.open_in), (".ballesterm/wiki", OpenIn::SplitRight));
        let c = Config::parse("[wiki]\nproject_dir = \"../fuera\"\nopen_in = \"replace\"\n").unwrap();
        assert_eq!((c.wiki.project_dir.as_str(), c.wiki.open_in), (".ballesterm/wiki", OpenIn::Replace));
        assert_eq!(Config::parse("[wiki]\nproject_dir = \"docs/wiki/\"\n").unwrap().wiki.project_dir, "docs/wiki");
        assert!(Config::parse("[wiki]\nopen_in = \"x\"\n").is_err());
        let c = Config::parse("[wiki]\nglobal_dir = \"/abs/vault\"\n").unwrap();
        assert_eq!(c.wiki.global_root(None), Some(PathBuf::from("/abs/vault")));
    }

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
        assert_eq!(c.appearance.font_family, "Hack");
        assert_eq!(c.terminal.option_as_alt, OptionAsAlt::Left);
        assert_eq!(c.terminal.scrollback_lines, 5000);
        assert!(c.terminal.copy_on_select);
    }

    #[test]
    fn unknown_keys_and_future_sections_are_ignored() {
        let c = Config::parse(
            r#"
            [history]
            max_entries = 5
            [agents]
            enabled = ["claude"]
            [terminal]
            scrollback_lines = 100
            "#,
        )
        .unwrap();
        assert_eq!(c.terminal.scrollback_lines, 100);
    }

    #[test]
    fn agents_and_ports_sections() {
        let d = Config::default();
        assert!(d.agents.notify_waiting && d.agents.dock_badge);
        assert!(d.agents.enabled.iter().any(|a| a == "antigravity"));
        assert_eq!((d.ports.scan_interval_ms, d.ports.probe_timeout_ms), (2000, 200));
        let c = Config::parse(
            r#"
            [agents]
            notify_done = false
            enabled = ["claude"]
            [ports]
            scan_interval_ms = 1
            probe_timeout_ms = 99999
            "#,
        )
        .unwrap();
        assert!(!c.agents.notify_done && c.agents.notify_waiting);
        assert_eq!(c.agents.enabled, ["claude"]);
        let p = c.ports.sanitized();
        assert_eq!((p.scan_interval_ms, p.probe_timeout_ms), (500, 2000));
    }

    #[test]
    fn phase2_sections() {
        let c = Config::parse(
            r#"
            [window]
            new_tab_cwd = "home"
            left_sidebar_width = 10
            [appearance]
            theme = "Tokyo Night"
            background_opacity = 5
            reduce_motion = "on"
            [terminal]
            prewarm = false
            [keybindings]
            "pane.split_right" = "cmd-d"
            "#,
        )
        .unwrap();
        assert_eq!(c.window.new_tab_cwd, NewTabCwd::Home);
        assert_eq!(c.window.left_sidebar_width, 120.0);
        assert_eq!(c.appearance.theme, "Tokyo Night");
        assert_eq!(c.appearance.background_opacity, 1.0);
        assert_eq!(c.appearance.reduce_motion, ReduceMotion::On);
        assert!(!c.terminal.prewarm);
        assert_eq!(c.keybindings["pane.split_right"], "cmd-d");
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
    fn try_load_reports_errors() {
        let dir = std::env::temp_dir().join(format!("bt-config-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("config.toml");
        std::fs::write(&p, "[appearance]\nfont_size = \"x\"").unwrap();
        assert!(Config::try_load_from(&p).is_err());
        assert!(Config::try_load_from(&dir.join("nope.toml")).is_ok());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn shell_program() {
        assert_eq!(Config::default().shell_program(), None);
        let c = Config::parse("[shell]\nprogram = \"/bin/bash\"").unwrap();
        assert_eq!(c.shell_program().as_deref(), Some("/bin/bash"));
    }
}
