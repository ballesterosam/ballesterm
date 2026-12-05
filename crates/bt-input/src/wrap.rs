//! Reparto del texto del editor en filas de la rejilla (ajuste por celdas, ancho de grafemas).

use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

/// Una fila visual: bytes `[start, end)` del texto y columna donde empieza a pintarse.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VisualRow {
    pub start: usize,
    pub end: usize,
    pub col0: usize,
}

/// Posición del cursor en la rejilla del editor: fila visual y columna.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CursorPos {
    pub row: usize,
    pub col: usize,
}

/// Anchura en celdas de un grafema (mínimo 1 salvo los de ancho cero).
fn width(g: &str) -> usize {
    g.width().min(2)
}

/// Reparte `text` en filas de `cols` celdas. La primera fila empieza en `first_col` (justo tras el
/// prompt); las demás, en la columna 0. `\n` fuerza una fila nueva. Devuelve la posición del
/// cursor (`cursor` en bytes); si cae al final de una fila llena pasa a la siguiente.
pub fn layout(text: &str, cursor: usize, first_col: usize, cols: usize, out: &mut Vec<VisualRow>) -> CursorPos {
    out.clear();
    let cols = cols.max(2);
    let mut col = first_col.min(cols - 1);
    let (mut y, mut start, mut col0) = (0, 0, col);
    let mut cur = None;
    for (i, g) in text.grapheme_indices(true) {
        if g == "\n" || g == "\r\n" {
            if cur.is_none() && i >= cursor {
                cur = Some((y, col));
            }
            out.push(VisualRow { start, end: i, col0 });
            y += 1;
            start = i + g.len();
            col = 0;
            col0 = 0;
            continue;
        }
        let w = width(g);
        if col + w > cols && col > 0 {
            out.push(VisualRow { start, end: i, col0 });
            y += 1;
            start = i;
            col = 0;
            col0 = 0;
        }
        if cur.is_none() && i >= cursor {
            cur = Some((y, col));
        }
        col += w;
    }
    let (mut cy, mut cc) = cur.unwrap_or((y, col));
    out.push(VisualRow { start, end: text.len(), col0 });
    if cc >= cols {
        cy += 1;
        cc = 0;
    }
    while out.len() <= cy {
        out.push(VisualRow { start: text.len(), end: text.len(), col0: 0 });
    }
    CursorPos { row: cy, col: cc }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(text: &str, cursor: usize, first: usize, cols: usize) -> (Vec<(usize, usize, usize)>, CursorPos) {
        let mut v = Vec::new();
        let c = layout(text, cursor, first, cols, &mut v);
        (v.iter().map(|r| (r.start, r.end, r.col0)).collect(), c)
    }

    #[test]
    fn una_fila_con_prompt() {
        let (r, c) = rows("hola", 4, 10, 80);
        assert_eq!(r, [(0, 4, 10)]);
        assert_eq!(c, CursorPos { row: 0, col: 14 });
        let (_, c) = rows("hola", 1, 10, 80);
        assert_eq!(c, CursorPos { row: 0, col: 11 });
    }

    #[test]
    fn salto_de_linea_y_ajuste() {
        let (r, c) = rows("ab\ncd", 5, 2, 80);
        assert_eq!(r, [(0, 2, 2), (3, 5, 0)]);
        assert_eq!(c, CursorPos { row: 1, col: 2 });
        // Ajuste: 5 celdas, prompt de 2 → caben 3 en la primera fila.
        let (r, c) = rows("abcdefg", 7, 2, 5);
        assert_eq!(r, [(0, 3, 2), (3, 7, 0)]);
        assert_eq!(c, CursorPos { row: 1, col: 4 });
    }

    #[test]
    fn cursor_al_final_de_fila_llena_pasa_a_la_siguiente() {
        let (r, c) = rows("abc", 3, 2, 5);
        assert_eq!(c, CursorPos { row: 1, col: 0 });
        assert_eq!(r.len(), 2);
    }

    #[test]
    fn ancho_doble() {
        // "日" ocupa 2 celdas.
        let (_, c) = rows("日本", 6, 0, 80);
        assert_eq!(c, CursorPos { row: 0, col: 4 });
        let (r, _) = rows("日本語", 9, 0, 5);
        assert_eq!(r.len(), 2);
    }

    #[test]
    fn cursor_en_linea_vacia_tras_salto() {
        let (r, c) = rows("a\n", 2, 0, 80);
        assert_eq!(r.len(), 2);
        assert_eq!(c, CursorPos { row: 1, col: 0 });
    }

    #[test]
    fn vacio() {
        let (r, c) = rows("", 0, 7, 80);
        assert_eq!(r, [(0, 0, 7)]);
        assert_eq!(c, CursorPos { row: 0, col: 7 });
    }
}
