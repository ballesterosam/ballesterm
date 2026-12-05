//! Temas (§6.13): 12 incluidos + personalizados en `~/.config/ballesterm/themes/*.toml`.
//! Colores `0xRRGGBB`. Sin dependencias de GPUI.

use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::Appearance;

#[derive(Debug, Clone, PartialEq)]
pub struct Theme {
    pub name: String,
    pub dark: bool,
    pub ansi: [u32; 16],
    pub fg: u32,
    pub bg: u32,
    pub cursor: u32,
    pub selection: u32,
    pub accent: u32,
    pub error: u32,
    pub warning: u32,
    pub success: u32,
    /// Superficies de la UI (barras laterales, título).
    pub surface: u32,
    pub surface_hover: u32,
    pub border: u32,
    pub muted: u32,
    pub code_bg: u32,
}

/// Mezcla lineal `a*(1-t) + b*t` por canal.
pub fn mix(a: u32, b: u32, t: f32) -> u32 {
    let ch = |s: u32| {
        let (x, y) = (((a >> s) & 0xff) as f32, ((b >> s) & 0xff) as f32);
        (x + (y - x) * t).round() as u32
    };
    (ch(16) << 16) | (ch(8) << 8) | ch(0)
}

fn luminance(c: u32) -> f32 {
    let lin = |s: u32| {
        let v = ((c >> s) & 0xff) as f32 / 255.0;
        if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * lin(16) + 0.7152 * lin(8) + 0.0722 * lin(0)
}

/// Contraste WCAG entre dos colores (1–21).
pub fn contrast(a: u32, b: u32) -> f32 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// Acerca `c` a `toward` en pasos del 4 % hasta que el contraste con todos los `against` llegue a
/// `min`. Si el propio `toward` no llega, devuelve el último intento (el más cercano).
fn ensure_contrast(c: u32, against: &[u32], min: f32, toward: u32) -> u32 {
    let ok = |x: u32| against.iter().all(|&a| contrast(x, a) >= min);
    let mut t = 0.0f32;
    let mut out = c;
    while !ok(out) && t < 1.0 {
        t += 0.04;
        out = mix(c, toward, t.min(1.0));
    }
    out
}

impl Theme {
    /// Construye un tema a partir de lo imprescindible; el resto se deriva.
    pub fn derived(name: &str, dark: bool, bg: u32, fg: u32, cursor: u32, ansi: [u32; 16]) -> Self {
        let (black, white) = (0x000000, 0xffffff);
        let surface = if dark { mix(bg, black, 0.18) } else { mix(bg, white, 0.35) };
        // Fondos de hover y de código: si el tinte quita legibilidad al texto, se aclara el tinte.
        let tinted = |toward: u32, mut tint: f32| {
            while tint > 0.02 && contrast(fg, mix(bg, toward, tint)) < 4.5 {
                tint -= 0.01;
            }
            if contrast(fg, mix(bg, toward, tint)) >= 4.5 {
                return mix(bg, toward, tint);
            }
            // Ni siquiera un tinte mínimo conserva 4,5:1 (fondo y texto muy justos): se tinta en el
            // sentido contrario, que aleja el fondo del texto.
            let away = if luminance(fg) < luminance(bg) { white } else { black };
            mix(bg, away, 0.3)
        };
        let surface_hover = if dark { tinted(white, 0.10) } else { tinted(black, 0.09) };
        let code_bg = if dark { tinted(black, 0.32) } else { tinted(black, 0.06) };
        // Accesibilidad (§8): el texto atenuado cumple AA (4,5:1) sobre todas las superficies; los
        // colores de acento y de estado, 3:1 (componentes de interfaz) sobre el fondo y la superficie.
        // Solo se corrigen los colores derivados: la paleta ANSI del tema no se toca.
        let grounds = [bg, surface, surface_hover, code_bg];
        let ui = |c: u32| ensure_contrast(c, &[bg, surface], 3.0, fg);
        Self {
            name: name.into(),
            dark,
            ansi,
            fg,
            bg,
            cursor,
            selection: ansi[4],
            accent: ui(ansi[4]),
            error: ui(ansi[1]),
            warning: ui(ansi[3]),
            success: ui(ansi[2]),
            surface,
            surface_hover,
            border: if dark { mix(bg, white, 0.10) } else { mix(bg, black, 0.12) },
            muted: ensure_contrast(mix(fg, bg, 0.42), &grounds, 4.5, fg),
            code_bg,
        }
    }
}

type Row = (&'static str, bool, u32, u32, u32, [u32; 16]);

const BUILTIN: &[Row] = &[
    ("Catppuccin Latte", false, 0xeff1f5, 0x4c4f69, 0xdc8a78, [
        0x5c5f77, 0xd20f39, 0x40a02b, 0xdf8e1d, 0x1e66f5, 0xea76cb, 0x179299, 0xacb0be, //
        0x6c6f85, 0xd20f39, 0x40a02b, 0xdf8e1d, 0x1e66f5, 0xea76cb, 0x179299, 0xbcc0cc,
    ]),
    ("Catppuccin Frappé", true, 0x303446, 0xc6d0f5, 0xf2d5cf, [
        0x51576d, 0xe78284, 0xa6d189, 0xe5c890, 0x8caaee, 0xf4b8e4, 0x81c8be, 0xb5bfe2, //
        0x626880, 0xe78284, 0xa6d189, 0xe5c890, 0x8caaee, 0xf4b8e4, 0x81c8be, 0xa5adce,
    ]),
    ("Catppuccin Macchiato", true, 0x24273a, 0xcad3f5, 0xf4dbd6, [
        0x494d64, 0xed8796, 0xa6da95, 0xeed49f, 0x8aadf4, 0xf5bde6, 0x8bd5ca, 0xb8c0e0, //
        0x5b6078, 0xed8796, 0xa6da95, 0xeed49f, 0x8aadf4, 0xf5bde6, 0x8bd5ca, 0xa5adcb,
    ]),
    ("Catppuccin Mocha", true, 0x1e1e2e, 0xcdd6f4, 0xf5e0dc, [
        0x45475a, 0xf38ba8, 0xa6e3a1, 0xf9e2af, 0x89b4fa, 0xf5c2e7, 0x94e2d5, 0xbac2de, //
        0x585b70, 0xf38ba8, 0xa6e3a1, 0xf9e2af, 0x89b4fa, 0xf5c2e7, 0x94e2d5, 0xa6adc8,
    ]),
    ("Tokyo Night Day", false, 0xe1e2e7, 0x3760bf, 0x3760bf, [
        0xe9e9ed, 0xf52a65, 0x587539, 0x8c6c3e, 0x2e7de9, 0x9854f1, 0x007197, 0x6172b0, //
        0xa1a6c5, 0xf52a65, 0x587539, 0x8c6c3e, 0x2e7de9, 0x9854f1, 0x007197, 0x3760bf,
    ]),
    ("Tokyo Night", true, 0x1a1b26, 0xc0caf5, 0xc0caf5, [
        0x15161e, 0xf7768e, 0x9ece6a, 0xe0af68, 0x7aa2f7, 0xbb9af7, 0x7dcfff, 0xa9b1d6, //
        0x414868, 0xf7768e, 0x9ece6a, 0xe0af68, 0x7aa2f7, 0xbb9af7, 0x7dcfff, 0xc0caf5,
    ]),
    ("One Light", false, 0xfafafa, 0x383a42, 0x526fff, [
        0x383a42, 0xe45649, 0x50a14f, 0xc18401, 0x4078f2, 0xa626a4, 0x0184bc, 0xa0a1a7, //
        0x4f525e, 0xe45649, 0x50a14f, 0xc18401, 0x4078f2, 0xa626a4, 0x0184bc, 0xffffff,
    ]),
    ("One Dark", true, 0x282c34, 0xabb2bf, 0x528bff, [
        0x3f4451, 0xe06c75, 0x98c379, 0xe5c07b, 0x61afef, 0xc678dd, 0x56b6c2, 0xabb2bf, //
        0x4f5666, 0xe06c75, 0x98c379, 0xe5c07b, 0x61afef, 0xc678dd, 0x56b6c2, 0xffffff,
    ]),
    ("Solarized Light", false, 0xfdf6e3, 0x586e75, 0x586e75, [
        0x073642, 0xdc322f, 0x859900, 0xb58900, 0x268bd2, 0xd33682, 0x2aa198, 0xeee8d5, //
        0x002b36, 0xcb4b16, 0x586e75, 0x657b83, 0x839496, 0x6c71c4, 0x93a1a1, 0xfdf6e3,
    ]),
    ("Solarized Dark", true, 0x002b36, 0x93a1a1, 0x93a1a1, [
        0x073642, 0xdc322f, 0x859900, 0xb58900, 0x268bd2, 0xd33682, 0x2aa198, 0xeee8d5, //
        0x002b36, 0xcb4b16, 0x586e75, 0x657b83, 0x839496, 0x6c71c4, 0x93a1a1, 0xfdf6e3,
    ]),
    ("GitHub Light", false, 0xffffff, 0x1f2328, 0x0969da, [
        0x24292f, 0xcf222e, 0x116329, 0x4d2d00, 0x0969da, 0x8250df, 0x1b7c83, 0x6e7781, //
        0x57606a, 0xa40e26, 0x1a7f37, 0x633c01, 0x218bff, 0xa475f9, 0x3192aa, 0x8c959f,
    ]),
    ("GitHub Dark", true, 0x0d1117, 0xe6edf3, 0x2f81f7, [
        0x484f58, 0xff7b72, 0x3fb950, 0xd29922, 0x58a6ff, 0xbc8cff, 0x39c5cf, 0xb1bac4, //
        0x6e7681, 0xffa198, 0x56d364, 0xe3b341, 0x79c0ff, 0xd2a8ff, 0x56d4dd, 0xffffff,
    ]),
];

pub fn builtin() -> Vec<Theme> {
    BUILTIN.iter().map(|&(n, d, bg, fg, cur, ansi)| Theme::derived(n, d, bg, fg, cur, ansi)).collect()
}

/// Tema por defecto del modo oscuro/claro si el nombre no existe.
const FALLBACK_DARK: &str = "Catppuccin Mocha";
const FALLBACK_LIGHT: &str = "Catppuccin Latte";

// --- Temas personalizados ---------------------------------------------------------------------

#[derive(Deserialize)]
struct Raw {
    name: Option<String>,
    dark: Option<bool>,
    background: String,
    foreground: String,
    cursor: Option<String>,
    selection: Option<String>,
    accent: Option<String>,
    error: Option<String>,
    warning: Option<String>,
    success: Option<String>,
    surface: Option<String>,
    surface_hover: Option<String>,
    border: Option<String>,
    muted: Option<String>,
    ansi: Vec<String>,
}

pub fn parse_hex(s: &str) -> Option<u32> {
    let h = s.trim().strip_prefix('#')?;
    (h.len() == 6).then(|| u32::from_str_radix(h, 16).ok()).flatten()
}

impl Theme {
    /// Parsea un tema personalizado. `default_name` (nombre del fichero) se usa si falta `name`.
    pub fn parse(src: &str, default_name: &str) -> Result<Self, String> {
        let r: Raw = toml::from_str(src).map_err(|e| e.to_string())?;
        let hex = |label: &str, s: &str| parse_hex(s).ok_or_else(|| format!("{label}: color inválido «{s}» (usa #RRGGBB)"));
        let opt = |label: &str, s: &Option<String>| s.as_deref().map(|s| hex(label, s)).transpose();
        if r.ansi.len() != 16 {
            return Err(format!("ansi: se esperaban 16 colores y hay {}", r.ansi.len()));
        }
        let mut ansi = [0u32; 16];
        for (i, s) in r.ansi.iter().enumerate() {
            ansi[i] = hex("ansi", s)?;
        }
        let (bg, fg) = (hex("background", &r.background)?, hex("foreground", &r.foreground)?);
        let dark = r.dark.unwrap_or_else(|| luminance(bg) < 0.4);
        let mut t = Theme::derived(r.name.as_deref().unwrap_or(default_name), dark, bg, fg, opt("cursor", &r.cursor)?.unwrap_or(fg), ansi);
        if let Some(c) = opt("selection", &r.selection)? { t.selection = c; }
        if let Some(c) = opt("accent", &r.accent)? { t.accent = c; }
        if let Some(c) = opt("error", &r.error)? { t.error = c; }
        if let Some(c) = opt("warning", &r.warning)? { t.warning = c; }
        if let Some(c) = opt("success", &r.success)? { t.success = c; }
        if let Some(c) = opt("surface", &r.surface)? { t.surface = c; }
        if let Some(c) = opt("surface_hover", &r.surface_hover)? { t.surface_hover = c; }
        if let Some(c) = opt("border", &r.border)? { t.border = c; }
        if let Some(c) = opt("muted", &r.muted)? { t.muted = c; }
        Ok(t)
    }
}

/// Directorio de temas junto al `config.toml`.
pub fn themes_dir(config_path: &Path) -> Option<PathBuf> {
    config_path.parent().map(|p| p.join("themes"))
}

/// Carga `*.toml` del directorio. Los inválidos se omiten con un aviso y se devuelven en `errors`.
pub fn load_custom(dir: &Path) -> (Vec<Theme>, Vec<String>) {
    let (mut themes, mut errors) = (Vec::new(), Vec::new());
    let Ok(rd) = std::fs::read_dir(dir) else { return (themes, errors) };
    let mut paths: Vec<_> = rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "toml")).collect();
    paths.sort();
    for p in paths {
        let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("custom");
        let res = std::fs::read_to_string(&p).map_err(|e| e.to_string()).and_then(|s| Theme::parse(&s, stem));
        match res {
            Ok(t) => themes.push(t),
            Err(e) => {
                tracing::warn!("{}: {e}", p.display());
                errors.push(format!("{}: {e}", p.display()));
            }
        }
    }
    (themes, errors)
}

/// Elige el tema según la configuración y el aspecto del sistema. Los personalizados tienen
/// prioridad sobre los incluidos con el mismo nombre. Nunca falla.
pub fn resolve(a: &Appearance, system_dark: bool, custom: &[Theme]) -> Theme {
    let wanted = if a.theme.eq_ignore_ascii_case("system") {
        if system_dark { &a.theme_dark } else { &a.theme_light }
    } else {
        &a.theme
    };
    let find = |n: &str| custom.iter().find(|t| t.name.eq_ignore_ascii_case(n)).cloned().or_else(|| builtin().into_iter().find(|t| t.name.eq_ignore_ascii_case(n)));
    find(wanted).unwrap_or_else(|| {
        tracing::warn!("tema «{wanted}» no encontrado");
        find(if system_dark { FALLBACK_DARK } else { FALLBACK_LIGHT }).expect("tema de reserva")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_builtin_themes_meet_aa() {
        let themes = builtin();
        assert_eq!(themes.len(), 12);
        for t in &themes {
            let c = contrast(t.fg, t.bg);
            assert!(c >= 4.5, "{}: texto/fondo {c:.2}:1 < 4.5", t.name);
            let c = contrast(t.fg, t.surface);
            assert!(c >= 4.5, "{}: texto/superficie {c:.2}:1 < 4.5", t.name);
            // Texto atenuado: AA sobre todas las superficies.
            for (name, ground) in [("fondo", t.bg), ("superficie", t.surface), ("hover", t.surface_hover), ("código", t.code_bg)] {
                let c = contrast(t.muted, ground);
                assert!(c >= 4.5, "{}: atenuado/{name} {c:.2}:1 < 4.5", t.name);
            }
            // Acento y estados: 3:1 sobre fondo y superficie.
            for (name, color) in [("acento", t.accent), ("error", t.error), ("aviso", t.warning), ("éxito", t.success)] {
                for ground in [t.bg, t.surface] {
                    let c = contrast(color, ground);
                    assert!(c >= 3.0, "{}: {name} {c:.2}:1 < 3", t.name);
                }
            }
        }
    }

    #[test]
    fn resolve_follows_system_and_falls_back() {
        let a = Appearance::default();
        assert_eq!(resolve(&a, true, &[]).name, "Catppuccin Mocha");
        assert_eq!(resolve(&a, false, &[]).name, "Catppuccin Latte");
        let b = Appearance { theme: "tokyo night".into(), ..Appearance::default() };
        assert_eq!(resolve(&b, false, &[]).name, "Tokyo Night");
        let c = Appearance { theme: "no existe".into(), ..Appearance::default() };
        assert_eq!(resolve(&c, true, &[]).name, "Catppuccin Mocha");
    }

    #[test]
    fn custom_theme_parse_and_priority() {
        let ansi: Vec<String> = (0..16).map(|i| format!("\"#{:02x}{:02x}{:02x}\"", i * 10, i * 10, i * 10)).collect();
        let src = format!("background = \"#101010\"\nforeground = \"#eeeeee\"\naccent = \"#ff0000\"\nansi = [{}]", ansi.join(","));
        let t = Theme::parse(&src, "mio").unwrap();
        assert_eq!((t.name.as_str(), t.dark, t.accent), ("mio", true, 0xff0000));
        let a = Appearance { theme: "MIO".into(), ..Appearance::default() };
        assert_eq!(resolve(&a, true, &[t]).accent, 0xff0000);
        assert!(Theme::parse("background = \"#101010\"\nforeground = \"rojo\"\nansi = []", "x").is_err());
    }
}
