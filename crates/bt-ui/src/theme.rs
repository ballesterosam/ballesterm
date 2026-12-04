//! Tema activo (§6.13). Los temas viven en `bt-config` (sin GPUI); aquí se guarda el activo como
//! global de GPUI y se convierte a la paleta de la terminal.

use std::sync::{Arc, OnceLock};

use gpui::{App, Global, WindowAppearance};

pub use bt_config::theme::Theme;

struct Current(Arc<Theme>);

impl Global for Current {}

fn default_theme() -> Arc<Theme> {
    static DEFAULT: OnceLock<Arc<Theme>> = OnceLock::new();
    DEFAULT
        .get_or_init(|| {
            let all = bt_config::theme::builtin();
            Arc::new(all.into_iter().find(|t| t.name == "Catppuccin Mocha").expect("tema por defecto"))
        })
        .clone()
}

/// Tema activo (Catppuccin Mocha mientras no se haya instalado ninguno).
pub fn current(cx: &App) -> Arc<Theme> {
    cx.try_global::<Current>().map_or_else(default_theme, |c| c.0.clone())
}

pub fn set(cx: &mut App, theme: Arc<Theme>) {
    cx.set_global(Current(theme));
}

/// Colores de la terminal (ANSI, texto, fondo y cursor) del tema.
pub fn palette(t: &Theme) -> bt_term::Palette {
    bt_term::Palette { ansi: t.ansi, fg: t.fg, bg: t.bg, cursor: t.cursor }
}

/// `true` si el sistema está en modo oscuro.
pub fn is_dark(a: WindowAppearance) -> bool {
    matches!(a, WindowAppearance::Dark | WindowAppearance::VibrantDark)
}
