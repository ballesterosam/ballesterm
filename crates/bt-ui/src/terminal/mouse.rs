//! Reporte de ratón a las apps (X10/normal, UTF-8 y SGR) según `TermMode`.

use bt_term::alacritty_terminal::term::TermMode;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Left,
    Middle,
    Right,
    WheelUp,
    WheelDown,
    /// Movimiento sin botón (modo 1003).
    None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Press,
    Release,
    /// Movimiento con botón pulsado (1002) o sin él (1003).
    Motion,
}

/// ¿La app quiere eventos de ratón?
pub fn reporting(mode: TermMode) -> bool {
    mode.intersects(TermMode::MOUSE_MODE)
}

/// ¿Se debe reportar este movimiento?
pub fn wants_motion(mode: TermMode, button_down: bool) -> bool {
    mode.contains(TermMode::MOUSE_MOTION) || (button_down && mode.contains(TermMode::MOUSE_DRAG))
}

/// Secuencia para el evento en la celda (`col`, `row`), base 0. `None` si no se puede codificar.
#[allow(clippy::too_many_arguments)]
pub fn encode(mode: TermMode, button: Button, kind: Kind, shift: bool, alt: bool, control: bool, col: usize, row: usize) -> Option<Vec<u8>> {
    let mut code: u32 = match button {
        Button::Left => 0,
        Button::Middle => 1,
        Button::Right => 2,
        Button::None => 3,
        Button::WheelUp => 64,
        Button::WheelDown => 65,
    };
    if kind == Kind::Motion {
        code += 32;
    }
    if shift {
        code += 4;
    }
    if alt {
        code += 8;
    }
    if control {
        code += 16;
    }
    let (x, y) = (col as u32 + 1, row as u32 + 1);
    if mode.contains(TermMode::SGR_MOUSE) {
        let end = if kind == Kind::Release { 'm' } else { 'M' };
        return Some(format!("\x1b[<{code};{x};{y}{end}").into_bytes());
    }
    // Formatos antiguos: la liberación no dice qué botón (3) y la rueda no se libera.
    if kind == Kind::Release {
        if matches!(button, Button::WheelUp | Button::WheelDown) {
            return None;
        }
        code = (code & !0b11) | 3;
    }
    let mut out = b"\x1b[M".to_vec();
    out.push((code + 32) as u8);
    if mode.contains(TermMode::UTF8_MOUSE) {
        for v in [x, y] {
            let c = char::from_u32(v + 32)?;
            let mut buf = [0; 4];
            out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
        }
    } else {
        for v in [x, y] {
            if v + 32 > 255 {
                return None;
            }
            out.push((v + 32) as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sgr() {
        let m = TermMode::MOUSE_REPORT_CLICK | TermMode::SGR_MOUSE;
        assert_eq!(encode(m, Button::Left, Kind::Press, false, false, false, 0, 0).unwrap(), b"\x1b[<0;1;1M");
        assert_eq!(encode(m, Button::Left, Kind::Release, false, false, false, 9, 4).unwrap(), b"\x1b[<0;10;5m");
        assert_eq!(encode(m, Button::WheelDown, Kind::Press, false, false, true, 0, 0).unwrap(), b"\x1b[<81;1;1M");
        assert_eq!(encode(m, Button::Left, Kind::Motion, false, false, false, 1, 1).unwrap(), b"\x1b[<32;2;2M");
    }

    #[test]
    fn normal_and_utf8() {
        let m = TermMode::MOUSE_REPORT_CLICK;
        assert_eq!(encode(m, Button::Right, Kind::Press, false, false, false, 0, 0).unwrap(), b"\x1b[M\x22\x21\x21");
        assert_eq!(encode(m, Button::Right, Kind::Release, false, false, false, 0, 0).unwrap(), b"\x1b[M\x23\x21\x21");
        assert_eq!(encode(m, Button::Left, Kind::Press, false, false, false, 300, 0), None);
        let u = m | TermMode::UTF8_MOUSE;
        let out = encode(u, Button::Left, Kind::Press, false, false, false, 300, 0).unwrap();
        assert_eq!(&out[..4], b"\x1b[M\x20");
        assert_eq!(std::str::from_utf8(&out[4..]).unwrap().chars().next().unwrap() as u32, 301 + 32);
    }

    #[test]
    fn modes() {
        assert!(!reporting(TermMode::empty()));
        assert!(wants_motion(TermMode::MOUSE_DRAG, true));
        assert!(!wants_motion(TermMode::MOUSE_DRAG, false));
        assert!(wants_motion(TermMode::MOUSE_MOTION, false));
    }
}
