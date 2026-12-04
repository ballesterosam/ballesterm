//! Dibujo de cajas, bloques y separadores de powerline con primitivas propias (§3.3).
//!
//! Con la fuente, las líneas dejan huecos entre celdas en cuanto el interlineado no es 1,0. Pintadas
//! a mano llenan la celda y quedan continuas (tmux, htop, p10k). Geometría pura, sin GPUI.

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Prim {
    /// Rectángulo relativo al origen de la celda, con opacidad (sombreados).
    Rect { x: f32, y: f32, w: f32, h: f32, alpha: f32 },
    /// Triángulo relleno (powerline).
    Tri([(f32, f32); 3]),
}

/// Brazos (arriba, derecha, abajo, izquierda) de U+2500–U+257F: 0 nada, 1 fino, 2 grueso, 3 doble.
/// Los discontinuos se pintan continuos y las esquinas redondeadas, en ángulo recto.
const LINES: [&str; 128] = [
    "0101", "0202", "1010", "2020", "0101", "0202", "1010", "2020", // 2500
    "0101", "0202", "1010", "2020", "0110", "0210", "0120", "0220", // 2508
    "0011", "0012", "0021", "0022", "1100", "1200", "2100", "2200", // 2510
    "1001", "1002", "2001", "2002", "1110", "1210", "2110", "1120", // 2518
    "2120", "2210", "1220", "2220", "1011", "1012", "2011", "1021", // 2520
    "2021", "2012", "1022", "2022", "0111", "0112", "0211", "0212", // 2528
    "0121", "0122", "0221", "0222", "1101", "1102", "1201", "1202", // 2530
    "2101", "2102", "2201", "2202", "1111", "1112", "1211", "1212", // 2538
    "2111", "1121", "2121", "2112", "2211", "1122", "1221", "2212", // 2540
    "1222", "2122", "2221", "2222", "0101", "0202", "1010", "2020", // 2548
    "0303", "3030", "0310", "0130", "0330", "0013", "0031", "0033", // 2550
    "1300", "3100", "3300", "1003", "3001", "3003", "1310", "3130", // 2558
    "3330", "1013", "3031", "3033", "0313", "0131", "0333", "1303", // 2560
    "3101", "3303", "1313", "3131", "3333", "0110", "0011", "1001", // 2568
    "1100", "", "", "", "0001", "1000", "0100", "0010", // 2570 (2571–2573: diagonales, con la fuente)
    "0002", "2000", "0200", "0020", "0201", "1020", "0102", "2010", // 2578
];

pub fn supported(c: char) -> bool {
    match c as u32 {
        0x2500..=0x257f => !LINES[(c as u32 - 0x2500) as usize].is_empty(),
        0x2580..=0x259f => true,
        0xe0b0 | 0xe0b2 => true,
        _ => false,
    }
}

/// Primitivas para `c` en una celda de `w`×`h` px. `light` es el grosor de una línea fina en px.
pub fn prims(c: char, w: f32, h: f32, light: f32, out: &mut Vec<Prim>) {
    let code = c as u32;
    match code {
        0x2500..=0x257f => lines(LINES[(code - 0x2500) as usize].as_bytes(), w, h, light, out),
        0x2580..=0x259f => blocks(code, w, h, out),
        0xe0b0 => out.push(Prim::Tri([(0., 0.), (w, h / 2.), (0., h)])),
        0xe0b2 => out.push(Prim::Tri([(w, 0.), (0., h / 2.), (w, h)])),
        _ => {}
    }
}

fn rect(out: &mut Vec<Prim>, x: f32, y: f32, w: f32, h: f32) {
    if w > 0. && h > 0. {
        out.push(Prim::Rect { x, y, w, h, alpha: 1. });
    }
}

fn lines(arms: &[u8], w: f32, h: f32, light: f32, out: &mut Vec<Prim>) {
    if arms.len() != 4 {
        return;
    }
    let heavy = (light * 2.).round().max(light + 1.);
    let thick = |k: u8| match k {
        b'2' => heavy,
        _ => light,
    };
    // Centro alineado a píxel para que las líneas finas sean nítidas.
    let cx = ((w - light) / 2.).round();
    let cy = ((h - light) / 2.).round();
    let [up, right, down, left] = [arms[0], arms[1], arms[2], arms[3]];
    // Alcance de los brazos horizontales y verticales hacia el centro: cubren el cruce entero.
    let vmax = [up, down].iter().map(|&k| if k == b'3' { light * 3. } else { thick(k) }).fold(0., f32::max);
    let hmax = [left, right].iter().map(|&k| if k == b'3' { light * 3. } else { thick(k) }).fold(0., f32::max);
    let hline = |out: &mut Vec<Prim>, k: u8, x0: f32, x1: f32| match k {
        b'0' => {}
        b'3' => {
            rect(out, x0, cy - light, x1 - x0, light);
            rect(out, x0, cy + light, x1 - x0, light);
        }
        k => {
            let t = thick(k);
            let y = cy - ((t - light) / 2.).round();
            rect(out, x0, y, x1 - x0, t);
        }
    };
    let vline = |out: &mut Vec<Prim>, k: u8, y0: f32, y1: f32| match k {
        b'0' => {}
        b'3' => {
            rect(out, cx - light, y0, light, y1 - y0);
            rect(out, cx + light, y0, light, y1 - y0);
        }
        k => {
            let t = thick(k);
            let x = cx - ((t - light) / 2.).round();
            rect(out, x, y0, t, y1 - y0);
        }
    };
    let center_l = cx - (vmax / 2.).floor();
    let center_r = cx + light + (vmax / 2.).floor();
    let center_t = cy - (hmax / 2.).floor();
    let center_b = cy + light + (hmax / 2.).floor();
    hline(out, left, 0., if up == b'0' && down == b'0' { cx + light } else { center_r });
    hline(out, right, if up == b'0' && down == b'0' { cx } else { center_l }, w);
    vline(out, up, 0., if left == b'0' && right == b'0' { cy + light } else { center_b });
    vline(out, down, if left == b'0' && right == b'0' { cy } else { center_t }, h);
}

fn blocks(code: u32, w: f32, h: f32, out: &mut Vec<Prim>) {
    let (hw, hh) = ((w / 2.).round(), (h / 2.).round());
    let eighth_h = |k: f32| (h * k / 8.).round();
    let eighth_w = |k: f32| (w * k / 8.).round();
    match code {
        0x2580 => rect(out, 0., 0., w, hh),
        0x2581..=0x2587 => {
            let k = eighth_h((code - 0x2580) as f32);
            rect(out, 0., h - k, w, k);
        }
        0x2588 => rect(out, 0., 0., w, h),
        0x2589..=0x258f => rect(out, 0., 0., eighth_w((0x2590 - code) as f32), h),
        0x2590 => rect(out, hw, 0., w - hw, h),
        0x2591..=0x2593 => out.push(Prim::Rect { x: 0., y: 0., w, h, alpha: (code - 0x2590) as f32 * 0.25 }),
        0x2594 => rect(out, 0., 0., w, eighth_h(1.)),
        0x2595 => {
            let k = eighth_w(1.);
            rect(out, w - k, 0., k, h);
        }
        0x2596..=0x259f => {
            // Bits: arriba-izquierda, arriba-derecha, abajo-izquierda, abajo-derecha.
            let q: u8 = match code {
                0x2596 => 0b0010,
                0x2597 => 0b0001,
                0x2598 => 0b1000,
                0x2599 => 0b1011,
                0x259a => 0b1001,
                0x259b => 0b1110,
                0x259c => 0b1101,
                0x259d => 0b0100,
                0x259e => 0b0110,
                _ => 0b0111,
            };
            if q & 0b1000 != 0 {
                rect(out, 0., 0., hw, hh);
            }
            if q & 0b0100 != 0 {
                rect(out, hw, 0., w - hw, hh);
            }
            if q & 0b0010 != 0 {
                rect(out, 0., hh, hw, h - hh);
            }
            if q & 0b0001 != 0 {
                rect(out, hw, hh, w - hw, h - hh);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn covered(prims: &[Prim], x: f32, y: f32) -> bool {
        prims.iter().any(|p| match *p {
            Prim::Rect { x: rx, y: ry, w, h, .. } => x >= rx && x < rx + w && y >= ry && y < ry + h,
            Prim::Tri(_) => false,
        })
    }

    #[test]
    fn horizontal_spans_full_width() {
        let mut out = Vec::new();
        prims('─', 9., 18., 1., &mut out);
        assert!(covered(&out, 0., 9.5));
        assert!(out.iter().all(|p| matches!(p, Prim::Rect { x, w, .. } if *x == 0. || *x + *w == 9.)));
    }

    #[test]
    fn corners_and_crosses_connect() {
        for c in ['┌', '┐', '└', '┘', '├', '┤', '┬', '┴', '┼', '╋', '═', '║', '╬'] {
            let mut out = Vec::new();
            prims(c, 9., 18., 1., &mut out);
            assert!(!out.is_empty(), "{c}");
        }
        let mut out = Vec::new();
        prims('┼', 9., 18., 1., &mut out);
        // Los cuatro bordes tocados (centro alineado a píxel: x = 4, y = 9).
        assert!(covered(&out, 0., 9.5));
        assert!(covered(&out, 8.9, 9.5));
        assert!(covered(&out, 4.5, 0.));
        assert!(covered(&out, 4.5, 17.9));
    }

    #[test]
    fn table_is_complete() {
        assert_eq!(LINES.len(), 128);
        for (i, s) in LINES.iter().enumerate() {
            assert!(s.is_empty() || s.len() == 4, "U+{:04X}", 0x2500 + i);
        }
        assert!(!supported('╱'));
        assert!(supported('█'));
        assert!(supported('\u{e0b0}'));
    }

    #[test]
    fn blocks_geometry() {
        let mut out = Vec::new();
        prims('▀', 10., 20., 1., &mut out);
        assert_eq!(out, vec![Prim::Rect { x: 0., y: 0., w: 10., h: 10., alpha: 1. }]);
        out.clear();
        prims('▟', 10., 20., 1., &mut out);
        assert_eq!(out.len(), 3);
        out.clear();
        prims('▒', 10., 20., 1., &mut out);
        assert!(matches!(out[0], Prim::Rect { alpha, .. } if alpha == 0.5));
    }
}
