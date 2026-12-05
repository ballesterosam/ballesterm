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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyEvent {
    Press,
    Repeat,
    Release,
}

/// Codificación del Kitty keyboard protocol (CSI u). Devuelve `None` si la tecla debe seguir el
/// camino heredado (`key_to_bytes` o el IME): sin modo activo, texto sin modificadores, etc.
///
/// Alcance: `DISAMBIGUATE_ESC_CODES`, `REPORT_EVENT_TYPES` (pulsar, repetir, soltar),
/// `REPORT_ALTERNATE_KEYS` (solo la tecla con ⇧), `REPORT_ALL_KEYS_AS_ESC` y
/// `REPORT_ASSOCIATED_TEXT`. Las teclas de solo modificador no se informan (GPUI no las emite).
pub fn kitty_key(key: &str, key_char: Option<&str>, m: Mods, mode: TermMode, meta: bool, ev: KeyEvent) -> Option<Vec<u8>> {
    let all = mode.contains(TermMode::REPORT_ALL_KEYS_AS_ESC);
    if m.platform || !(all || mode.contains(TermMode::DISAMBIGUATE_ESC_CODES)) {
        return None;
    }
    let types = mode.contains(TermMode::REPORT_EVENT_TYPES);
    if ev == KeyEvent::Release && !types {
        return None;
    }
    let alt = m.alt && meta;
    let mods = 1 + m.shift as u8 + 2 * alt as u8 + 4 * m.control as u8;
    let event = match ev {
        KeyEvent::Press => 1,
        KeyEvent::Repeat if types => 2,
        KeyEvent::Repeat => 1,
        KeyEvent::Release => 3,
    };
    // `;mods[:evento]` (vacío si no hace falta).
    let mod_field = |text: bool| -> String {
        if mods == 1 && event == 1 {
            if text { ";".into() } else { String::new() }
        } else if event == 1 {
            format!(";{mods}")
        } else {
            format!(";{mods}:{event}")
        }
    };
    // Teclas funcionales con codificación heredada: solo cambian para repetir/soltar.
    let functional = |num: u8, final_: &str| -> Option<Vec<u8>> {
        if event == 1 {
            return None;
        }
        let tail = format!(";{mods}:{event}");
        Some(if final_ == "~" { format!("\x1b[{num}{tail}~") } else { format!("\x1b[1{tail}{final_}") }.into_bytes())
    };
    let csi_u = |cp: u32, shifted: Option<u32>, text: Option<&str>| -> Vec<u8> {
        let mut s = format!("\x1b[{cp}");
        if let Some(sh) = shifted {
            s.push_str(&format!(":{sh}"));
        }
        s.push_str(&mod_field(text.is_some()));
        if let Some(t) = text {
            s.push(';');
            s.push_str(&t.chars().map(|c| (c as u32).to_string()).collect::<Vec<_>>().join(":"));
        }
        s.push('u');
        s.into_bytes()
    };
    let out = match key {
        "up" => return functional(1, "A"),
        "down" => return functional(1, "B"),
        "right" => return functional(1, "C"),
        "left" => return functional(1, "D"),
        "home" => return functional(1, "H"),
        "end" => return functional(1, "F"),
        "pageup" => return functional(5, "~"),
        "pagedown" => return functional(6, "~"),
        "delete" => return functional(3, "~"),
        "insert" => return functional(2, "~"),
        "f1" => return functional(1, "P"),
        "f2" => return functional(1, "Q"),
        "f3" => return functional(13, "~"),
        "f4" => return functional(1, "S"),
        "f5" => return functional(15, "~"),
        "f6" => return functional(17, "~"),
        "f7" => return functional(18, "~"),
        "f8" => return functional(19, "~"),
        "f9" => return functional(20, "~"),
        "f10" => return functional(21, "~"),
        "f11" => return functional(23, "~"),
        "f12" => return functional(24, "~"),
        // Enter, Tab y Backspace conservan su byte salvo con modificadores o "todas las teclas".
        "enter" | "tab" | "backspace" => {
            if !all && (mods == 1 || ev == KeyEvent::Release) {
                return None;
            }
            let cp = match key {
                "enter" => 13,
                "tab" => 9,
                _ => 127,
            };
            csi_u(cp, None, None)
        }
        "escape" => csi_u(27, None, None),
        _ => {
            let cp = if key == "space" {
                32
            } else {
                let mut it = key.chars();
                match (it.next(), it.next()) {
                    (Some(c), None) => c.to_lowercase().next().map_or(c as u32, |l| l as u32),
                    _ => return None,
                }
            };
            // Sin ⌥ como Meta, ⌥+tecla es texto compuesto: lo resuelve el IME salvo en "todas".
            if m.alt && !meta && !all {
                return None;
            }
            // Texto normal (con ⇧ como mucho): lo inserta el IME salvo en "todas las teclas".
            if !all && !(alt || m.control) {
                return None;
            }
            let shifted = (mode.contains(TermMode::REPORT_ALTERNATE_KEYS) && m.shift)
                .then(|| key_char.and_then(|t| (t.chars().count() == 1).then(|| t.chars().next().unwrap() as u32)))
                .flatten()
                .filter(|&sh| sh != cp);
            let text = (all && mode.contains(TermMode::REPORT_ASSOCIATED_TEXT) && ev != KeyEvent::Release && !m.control && !alt)
                .then_some(key_char)
                .flatten()
                .filter(|t| !t.is_empty());
            csi_u(cp, shifted, text)
        }
    };
    Some(out)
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

    fn kk(key: &str, m: Mods, mode: TermMode, ev: KeyEvent) -> Option<Vec<u8>> {
        kitty_key(key, None, m, mode, true, ev)
    }

    #[test]
    fn kitty_disambiguate() {
        let d = TermMode::DISAMBIGUATE_ESC_CODES;
        let ctrl = Mods { control: true, ..Default::default() };
        let shift = Mods { shift: true, ..Default::default() };
        // Sin modo activo no hay nada que hacer.
        assert_eq!(kk("a", ctrl, TermMode::empty(), KeyEvent::Press), None);
        assert_eq!(kk("escape", Mods::default(), d, KeyEvent::Press).unwrap(), b"\x1b[27u");
        assert_eq!(kk("c", ctrl, d, KeyEvent::Press).unwrap(), b"\x1b[99;5u");
        assert_eq!(kk("i", Mods { control: true, shift: true, ..Default::default() }, d, KeyEvent::Press).unwrap(), b"\x1b[105;6u");
        // Texto sin modificadores o con ⇧: IME. Enter/Tab/Backspace heredados.
        assert_eq!(kk("a", Mods::default(), d, KeyEvent::Press), None);
        assert_eq!(kk("a", shift, d, KeyEvent::Press), None);
        assert_eq!(kk("enter", Mods::default(), d, KeyEvent::Press), None);
        assert_eq!(kk("enter", shift, d, KeyEvent::Press).unwrap(), b"\x1b[13;2u");
        // Flechas: heredadas al pulsar.
        assert_eq!(kk("up", Mods::default(), d, KeyEvent::Press), None);
        // ⌘ nunca.
        assert_eq!(kk("c", Mods { platform: true, ..Default::default() }, d, KeyEvent::Press), None);
    }

    #[test]
    fn kitty_event_types_and_all_keys() {
        let t = TermMode::DISAMBIGUATE_ESC_CODES | TermMode::REPORT_EVENT_TYPES;
        let ctrl = Mods { control: true, ..Default::default() };
        assert_eq!(kk("c", ctrl, t, KeyEvent::Release).unwrap(), b"\x1b[99;5:3u");
        assert_eq!(kk("c", ctrl, t, KeyEvent::Repeat).unwrap(), b"\x1b[99;5:2u");
        assert_eq!(kk("up", Mods::default(), t, KeyEvent::Release).unwrap(), b"\x1b[1;1:3A");
        assert_eq!(kk("escape", Mods::default(), t, KeyEvent::Release).unwrap(), b"\x1b[27;1:3u");
        // Sin REPORT_EVENT_TYPES no se informa de soltar.
        assert_eq!(kk("c", ctrl, TermMode::DISAMBIGUATE_ESC_CODES, KeyEvent::Release), None);
        // Texto soltado no se informa sin "todas las teclas".
        assert_eq!(kk("a", Mods::default(), t, KeyEvent::Release), None);
        let all = TermMode::DISAMBIGUATE_ESC_CODES | TermMode::REPORT_ALL_KEYS_AS_ESC | TermMode::REPORT_EVENT_TYPES;
        assert_eq!(kk("a", Mods::default(), all, KeyEvent::Press).unwrap(), b"\x1b[97u");
        assert_eq!(kk("a", Mods::default(), all, KeyEvent::Release).unwrap(), b"\x1b[97;1:3u");
        assert_eq!(kk("enter", Mods::default(), all, KeyEvent::Press).unwrap(), b"\x1b[13u");
        assert_eq!(kk("space", Mods::default(), all, KeyEvent::Press).unwrap(), b"\x1b[32u");
    }

    #[test]
    fn kitty_alternate_keys_and_text() {
        let mode = TermMode::DISAMBIGUATE_ESC_CODES | TermMode::REPORT_ALL_KEYS_AS_ESC | TermMode::REPORT_ALTERNATE_KEYS | TermMode::REPORT_ASSOCIATED_TEXT;
        let shift = Mods { shift: true, ..Default::default() };
        assert_eq!(kitty_key("a", Some("A"), shift, mode, false, KeyEvent::Press).unwrap(), b"\x1b[97:65;2;65u");
        assert_eq!(kitty_key("a", Some("a"), Mods::default(), mode, false, KeyEvent::Press).unwrap(), b"\x1b[97;;97u");
    }
}
