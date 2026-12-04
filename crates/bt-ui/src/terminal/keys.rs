//! Teclas → bytes (xterm). Las combinaciones con ⌘ se dejan a las acciones y el texto normal al IME.

use bt_config::OptionAsAlt;
use bt_term::alacritty_terminal::term::TermMode;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods {
    pub shift: bool,
    pub alt: bool,
    pub control: bool,
    pub platform: bool,
}

/// ¿Esta pulsación de ⌥ actúa como Meta? GPUI no distingue ⌥ izquierda/derecha: se consulta el
/// estado del teclado con los bits dependientes del dispositivo.
pub fn alt_is_meta(setting: OptionAsAlt) -> bool {
    match setting {
        OptionAsAlt::None => false,
        OptionAsAlt::Both => true,
        side => {
            let (l, r) = alt_sides();
            match side {
                OptionAsAlt::Left => l,
                OptionAsAlt::Right => r,
                _ => false,
            }
        }
    }
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGEventSourceFlagsState(state: i32) -> u64;
}

/// (⌥ izquierda, ⌥ derecha) pulsadas ahora mismo.
fn alt_sides() -> (bool, bool) {
    const COMBINED_SESSION: i32 = 0;
    const NX_DEVICELALTKEYMASK: u64 = 0x20;
    const NX_DEVICERALTKEYMASK: u64 = 0x40;
    // SAFETY: función sin efectos secundarios de CoreGraphics.
    let f = unsafe { CGEventSourceFlagsState(COMBINED_SESSION) };
    (f & NX_DEVICELALTKEYMASK != 0, f & NX_DEVICERALTKEYMASK != 0)
}

/// Bytes para la tecla, o `None` si la tecla debe seguir su camino (acciones con ⌘ o texto al IME).
///
/// `meta`: ⌥ actúa como Meta (ESC + tecla) en esta pulsación.
pub fn key_to_bytes(key: &str, key_char: Option<&str>, m: Mods, mode: TermMode, meta: bool) -> Option<Vec<u8>> {
    if m.platform {
        return None;
    }
    let app_cursor = mode.contains(TermMode::APP_CURSOR);
    let alt = m.alt && meta;
    let mods = 1 + m.shift as u8 + 2 * m.alt as u8 + 4 * m.control as u8;
    let csi = |final_: &str| -> Vec<u8> {
        if mods > 1 {
            format!("\x1b[1;{mods}{final_}").into_bytes()
        } else if app_cursor {
            format!("\x1bO{final_}").into_bytes()
        } else {
            format!("\x1b[{final_}").into_bytes()
        }
    };
    let ss3 = |final_: &str| -> Vec<u8> {
        if mods > 1 { format!("\x1b[1;{mods}{final_}").into_bytes() } else { format!("\x1bO{final_}").into_bytes() }
    };
    let tilde = |n: u8| -> Vec<u8> {
        if mods > 1 { format!("\x1b[{n};{mods}~").into_bytes() } else { format!("\x1b[{n}~").into_bytes() }
    };
    let esc_prefixed = |mut v: Vec<u8>| {
        if alt {
            v.insert(0, 0x1b);
        }
        v
    };
    let bytes = match key {
        "enter" => esc_prefixed(b"\r".to_vec()),
        "backspace" if m.control => esc_prefixed(vec![0x08]),
        "backspace" => esc_prefixed(vec![0x7f]),
        "tab" if m.shift => b"\x1b[Z".to_vec(),
        "tab" => esc_prefixed(b"\t".to_vec()),
        "escape" => esc_prefixed(vec![0x1b]),
        "up" => csi("A"),
        "down" => csi("B"),
        "right" => csi("C"),
        "left" => csi("D"),
        "home" => csi("H"),
        "end" => csi("F"),
        "pageup" => tilde(5),
        "pagedown" => tilde(6),
        "delete" => tilde(3),
        "insert" => tilde(2),
        "f1" => ss3("P"),
        "f2" => ss3("Q"),
        "f3" => ss3("R"),
        "f4" => ss3("S"),
        "f5" => tilde(15),
        "f6" => tilde(17),
        "f7" => tilde(18),
        "f8" => tilde(19),
        "f9" => tilde(20),
        "f10" => tilde(21),
        "f11" => tilde(23),
        "f12" => tilde(24),
        "space" if m.control => esc_prefixed(vec![0]),
        k if m.control && k.chars().count() == 1 => {
            let b = k.as_bytes()[0].to_ascii_lowercase();
            let c = match b {
                b'a'..=b'z' => b & 0x1f,
                b'[' | b'3' => 0x1b,
                b'\\' | b'4' => 0x1c,
                b']' | b'5' => 0x1d,
                b'^' | b'6' => 0x1e,
                b'_' | b'-' | b'7' => 0x1f,
                b'@' | b'2' => 0,
                b'8' | b'?' => 0x7f,
                _ => return None,
            };
            esc_prefixed(vec![c])
        }
        // ⌥ como Meta: ESC + la tecla sin la transformación de ⌥ (⌥b → ESC b, no ∫).
        "space" if alt => b"\x1b ".to_vec(),
        k if alt && k.chars().count() == 1 => {
            let mut v = vec![0x1b];
            let s = if m.shift { k.to_uppercase() } else { k.to_owned() };
            v.extend_from_slice(s.as_bytes());
            v
        }
        // Texto normal: lo inserta el IME (acentos, teclas muertas, composición).
        _ => {
            let _ = key_char;
            return None;
        }
    };
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn k(key: &str, m: Mods) -> Option<Vec<u8>> {
        key_to_bytes(key, None, m, TermMode::empty(), false)
    }

    #[test]
    fn arrows_and_modes() {
        assert_eq!(k("up", Mods::default()).unwrap(), b"\x1b[A");
        assert_eq!(key_to_bytes("up", None, Mods::default(), TermMode::APP_CURSOR, false).unwrap(), b"\x1bOA");
        assert_eq!(k("left", Mods { control: true, ..Default::default() }).unwrap(), b"\x1b[1;5D");
        assert_eq!(k("delete", Mods { shift: true, ..Default::default() }).unwrap(), b"\x1b[3;2~");
        assert_eq!(k("f1", Mods::default()).unwrap(), b"\x1bOP");
    }

    #[test]
    fn control_and_meta() {
        let ctrl = Mods { control: true, ..Default::default() };
        assert_eq!(k("c", ctrl).unwrap(), vec![3]);
        assert_eq!(k("[", ctrl).unwrap(), vec![0x1b]);
        assert_eq!(k("space", ctrl).unwrap(), vec![0]);
        let alt = Mods { alt: true, ..Default::default() };
        // Sin meta, ⌥b es texto para el IME (∫).
        assert_eq!(k("b", alt), None);
        assert_eq!(key_to_bytes("b", Some("∫"), alt, TermMode::empty(), true).unwrap(), b"\x1bb");
        assert_eq!(key_to_bytes("backspace", None, alt, TermMode::empty(), true).unwrap(), b"\x1b\x7f");
    }

    #[test]
    fn text_goes_to_ime_and_cmd_to_actions() {
        assert_eq!(k("a", Mods::default()), None);
        assert_eq!(k("v", Mods { platform: true, ..Default::default() }), None);
        assert_eq!(k("enter", Mods::default()).unwrap(), b"\r");
    }
}
