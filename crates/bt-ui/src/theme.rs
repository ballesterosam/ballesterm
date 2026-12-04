//! Tema fijo (Catppuccin Mocha). Los temas configurables llegan en la fase 2.

pub const BG: u32 = 0x1e1e2e;
pub const FG: u32 = 0xcdd6f4;
pub const CURSOR: u32 = 0xf5e0dc;
pub const SURFACE: u32 = 0x181825;
pub const SURFACE_HOVER: u32 = 0x313244;
pub const BORDER: u32 = 0x313244;
pub const MUTED: u32 = 0x7f849c;
pub const ACCENT: u32 = 0x89b4fa;
pub const CODE_BG: u32 = 0x11111b;

/// Colores de la terminal (ANSI, texto, fondo y cursor).
pub fn palette() -> bt_term::Palette {
    bt_term::Palette::default()
}
