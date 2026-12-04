//! Tema fijo de la fase 0 (Catppuccin Mocha). Los temas configurables llegan en la fase 2.

pub const BG: u32 = 0x1e1e2e;
pub const FG: u32 = 0xcdd6f4;
pub const CURSOR: u32 = 0xf5e0dc;
pub const SURFACE: u32 = 0x181825;
pub const SURFACE_HOVER: u32 = 0x313244;
pub const BORDER: u32 = 0x313244;
pub const MUTED: u32 = 0x7f849c;
pub const ACCENT: u32 = 0x89b4fa;
pub const CODE_BG: u32 = 0x11111b;

/// 16 colores ANSI.
pub const ANSI: [u32; 16] = [
    0x45475a, 0xf38ba8, 0xa6e3a1, 0xf9e2af, 0x89b4fa, 0xf5c2e7, 0x94e2d5, 0xbac2de,
    0x585b70, 0xf38ba8, 0xa6e3a1, 0xf9e2af, 0x89b4fa, 0xf5c2e7, 0x94e2d5, 0xa6adc8,
];

/// Color de la paleta xterm de 256 colores.
pub fn indexed(i: u8) -> u32 {
    match i {
        0..=15 => ANSI[i as usize],
        16..=231 => {
            let i = i - 16;
            let level = |v: u8| if v == 0 { 0 } else { 55 + v as u32 * 40 };
            (level(i / 36) << 16) | (level((i / 6) % 6) << 8) | level(i % 6)
        }
        232..=255 => {
            let v = 8 + (i as u32 - 232) * 10;
            (v << 16) | (v << 8) | v
        }
    }
}
