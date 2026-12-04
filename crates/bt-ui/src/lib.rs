//! Capa de vistas GPUI. Es el único crate (junto al binario) que depende de GPUI (§6.2).

pub mod markdown;
pub mod terminal;
pub mod theme;
pub mod widgets;
pub mod workspace;

pub use workspace::Workspace;

pub fn init(cx: &mut gpui::App) {
    widgets::input::bind_keys(cx);
    cx.bind_keys([
        gpui::KeyBinding::new("cmd-v", terminal::Paste, Some("Terminal")),
        gpui::KeyBinding::new("cmd-c", terminal::Copy, Some("Terminal")),
        gpui::KeyBinding::new("cmd-a", terminal::SelectAll, Some("Terminal")),
    ]);
}
