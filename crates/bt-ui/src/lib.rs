//! Capa de vistas GPUI. Es el único crate (junto al binario) que depende de GPUI (§6.2).

pub mod activity;
pub mod a11y;
pub mod agents;
pub mod toasts;
pub mod complete;
pub mod history;
pub mod images;
pub mod keymap;
pub mod layout;
pub mod note;
pub mod note_editor;
pub mod pane_tree;
pub mod preview;
pub mod saved_sessions;
pub mod session;
pub mod settings;
pub mod terminal;
pub mod theme;
pub mod widgets;
pub mod workspace;

pub use note::RunPrompt;
pub use workspace::Workspace;

/// Instala la configuración (y con ella tema, idioma y atajos). `path = None`: valores dados, sin
/// temas de usuario ni recarga en caliente (bench).
pub fn init(cx: &mut gpui::App, config: bt_config::Config, path: Option<std::path::PathBuf>) {
    settings::init(cx, config, path);
}
