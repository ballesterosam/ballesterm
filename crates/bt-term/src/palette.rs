//! Colores con los que la sesión responde a las consultas de las apps (OSC 4/10/11/12) y que la UI
//! usa para resolver los colores indexados. Valores `0xRRGGBB`.

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Palette {
    pub ansi: [u32; 16],
    pub fg: u32,
    pub bg: u32,
    pub cursor: u32,
}

impl Default for Palette {
    /// Catppuccin Mocha (tema fijo hasta la fase 2).
    fn default() -> Self {
        Self {
            ansi: [
                0x45475a, 0xf38ba8, 0xa6e3a1, 0xf9e2af, 0x89b4fa, 0xf5c2e7, 0x94e2d5, 0xbac2de, //
                0x585b70, 0xf38ba8, 0xa6e3a1, 0xf9e2af, 0x89b4fa, 0xf5c2e7, 0x94e2d5, 0xa6adc8,
            ],
            fg: 0xcdd6f4,
            bg: 0x1e1e2e,
            cursor: 0xf5e0dc,
        }
    }
}

impl Palette {
    /// Color de la paleta xterm de 256 colores.
    pub fn indexed(&self, i: u8) -> u32 {
        match i {
            0..=15 => self.ansi[i as usize],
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

    /// Índice de `Term` (0–255, 256 = texto, 257 = fondo, 258 = cursor).
    pub fn by_index(&self, index: usize) -> Option<u32> {
        match index {
            0..=255 => Some(self.indexed(index as u8)),
            256 => Some(self.fg),
            257 => Some(self.bg),
            258 => Some(self.cursor),
            _ => None,
        }
    }
}
