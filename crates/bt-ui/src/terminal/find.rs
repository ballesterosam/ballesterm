//! Búsqueda en el panel (§3.6): texto o regex, mayúsculas opcionales, sobre todo el scrollback.
//!
//! El escaneo copia las filas por trozos (el lock del emulador se suelta entre trozos para no
//! frenar al PTY) y busca fuera del lock, en un hilo de fondo. Una coincidencia vive en una sola
//! fila: las líneas que el shell envuelve se buscan por filas.

use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};

use bt_term::alacritty_terminal::grid::Dimensions;
use bt_term::alacritty_terminal::index::{Column, Line};
use bt_term::alacritty_terminal::term::cell::Flags;
use bt_term::SharedTerm;
use regex::{Regex, RegexBuilder};

/// Tope de coincidencias (una búsqueda de «e» en 100 000 filas no debe agotar la memoria).
pub const MAX_MATCHES: usize = 20_000;
/// Filas copiadas por cada toma del lock.
const CHUNK: usize = 400;

/// Coincidencia: fila absoluta (§6.6), columna de inicio y ancho en celdas.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Match {
    pub abs: u64,
    pub col: u32,
    pub width: u32,
}

pub struct Matcher(Regex);

impl Matcher {
    /// `None` con consulta vacía; error si la regex no compila (o es desproporcionada).
    pub fn new(query: &str, regex: bool, case_sensitive: bool) -> Result<Option<Self>, regex::Error> {
        if query.is_empty() {
            return Ok(None);
        }
        let pattern = if regex { query.to_owned() } else { regex::escape(query) };
        RegexBuilder::new(&pattern).case_insensitive(!case_sensitive).size_limit(1 << 20).build().map(|r| Some(Self(r)))
    }

    /// Coincidencias (rangos de bytes) en `hay`, sin solapes y sin vacías.
    pub fn find_in(&self, hay: &str, out: &mut Vec<Range<usize>>) {
        out.clear();
        out.extend(self.0.find_iter(hay).filter(|m| !m.is_empty()).map(|m| m.range()));
    }
}

/// Texto de una fila y, por carácter, su columna. Recorta los espacios finales y salta los
/// espaciadores de caracteres anchos.
pub fn row_text<'a>(cells: impl Iterator<Item = (char, Flags)>, text: &mut String, cols: &mut Vec<(usize, u32)>) {
    text.clear();
    cols.clear();
    let mut col = 0u32;
    for (c, flags) in cells {
        if flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
            col += 1;
            continue;
        }
        cols.push((text.len(), col));
        text.push(if c == '\0' { ' ' } else { c });
        // El espaciador que sigue a un carácter ancho suma la segunda celda.
        col += 1;
    }
    let trimmed = text.trim_end_matches(' ').len();
    text.truncate(trimmed);
    cols.retain(|(b, _)| *b < trimmed);
}

/// (columna, ancho) de un rango de bytes del texto de la fila.
fn span(range: &Range<usize>, text: &str, cols: &[(usize, u32)]) -> (u32, u32) {
    let at = |b: usize| match cols.binary_search_by_key(&b, |(o, _)| *o) {
        Ok(i) => cols[i].1,
        Err(i) => cols.get(i).map_or_else(|| cols.last().map_or(0, |(_, c)| *c + 1), |(_, c)| *c),
    };
    let start = at(range.start);
    let end = if range.end >= text.len() {
        cols.last().map_or(start, |(o, c)| *c + if text[*o..].chars().next().is_some_and(|ch| unicode_width_2(ch)) { 2 } else { 1 })
    } else {
        at(range.end)
    };
    (start, end.saturating_sub(start).max(1))
}

/// Aproximación de ancho doble para el último carácter (CJK y emoji).
fn unicode_width_2(c: char) -> bool {
    matches!(c as u32, 0x1100..=0x115F | 0x2E80..=0xA4CF | 0xAC00..=0xD7A3 | 0xF900..=0xFAFF | 0xFE30..=0xFE6F | 0xFF00..=0xFF60 | 0xFFE0..=0xFFE6 | 0x1F300..=0x1FAFF | 0x20000..=0x3FFFD)
}

/// Busca en todo el historial y la pantalla. Se interrumpe si `latest` deja de ser `my_gen`
/// (llegó otra búsqueda). Devuelve las coincidencias ordenadas por (fila, columna).
pub fn scan(term: &SharedTerm, matcher: &Matcher, latest: &AtomicU64, my_gen: u64) -> Vec<Match> {
    let mut out = Vec::new();
    let mut next: i64 = i64::MIN;
    let (mut text, mut cols, mut ranges) = (String::new(), Vec::new(), Vec::new());
    loop {
        if latest.load(Ordering::Relaxed) != my_gen {
            return out;
        }
        // Copia un trozo bajo el lock…
        let mut chunk: Vec<(u64, String, Vec<(usize, u32)>)> = Vec::with_capacity(CHUNK);
        let done = {
            let t = term.lock();
            let top = -(t.history_size() as i64);
            let bottom = t.screen_lines() as i64;
            let scrolled = t.grid().total_scrolled();
            let start = next.max(top);
            let end = (start + CHUNK as i64).min(bottom);
            for l in start..end {
                let row = &t.grid()[Line(l as i32)];
                row_text((0..t.columns()).map(|c| (row[Column(c)].c, row[Column(c)].flags)), &mut text, &mut cols);
                if !text.is_empty() {
                    chunk.push(((scrolled as i64 + l) as u64, text.clone(), cols.clone()));
                }
            }
            next = end;
            end >= bottom
        };
        // …y busca sin él.
        for (abs, text, cols) in &chunk {
            matcher.find_in(text, &mut ranges);
            for r in &ranges {
                let (col, width) = span(r, text, cols);
                out.push(Match { abs: *abs, col, width });
                if out.len() >= MAX_MATCHES {
                    return out;
                }
            }
        }
        if done {
            return out;
        }
    }
}

/// Índice de la primera coincidencia con `(abs, col)` posterior a `from`, con vuelta al principio.
pub fn next_after(matches: &[Match], from: Option<Match>) -> Option<usize> {
    if matches.is_empty() {
        return None;
    }
    let Some(f) = from else { return Some(0) };
    Some(matches.partition_point(|m| *m <= f)).map(|i| if i >= matches.len() { 0 } else { i })
}

/// Índice de la última coincidencia anterior a `from`, con vuelta al final.
pub fn prev_before(matches: &[Match], from: Option<Match>) -> Option<usize> {
    if matches.is_empty() {
        return None;
    }
    let Some(f) = from else { return Some(matches.len() - 1) };
    let i = matches.partition_point(|m| *m < f);
    Some(if i == 0 { matches.len() - 1 } else { i - 1 })
}

/// Tramo de `matches` que toca las filas absolutas `[first, last]` (para pintar solo lo visible).
pub fn visible(matches: &[Match], first: u64, last: u64) -> Range<usize> {
    matches.partition_point(|m| m.abs < first)..matches.partition_point(|m| m.abs <= last)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(s: &str) -> (String, Vec<(usize, u32)>) {
        let (mut t, mut c) = (String::new(), Vec::new());
        row_text(s.chars().map(|ch| (ch, Flags::empty())), &mut t, &mut c);
        (t, c)
    }

    fn m(q: &str, regex: bool, cs: bool) -> Matcher {
        Matcher::new(q, regex, cs).unwrap().unwrap()
    }

    #[test]
    fn literal_ignora_mayusculas_por_defecto() {
        let (t, _) = row("Error: error ERROR");
        let mut r = Vec::new();
        m("error", false, false).find_in(&t, &mut r);
        assert_eq!(r, [0..5, 7..12, 13..18]);
        m("error", false, true).find_in(&t, &mut r);
        assert_eq!(r, [7..12]);
    }

    #[test]
    fn literal_escapa_la_regex() {
        let (t, _) = row("a.b axb a+b");
        let mut r = Vec::new();
        m("a.b", false, true).find_in(&t, &mut r);
        assert_eq!(r.len(), 1);
        m("a.b", true, true).find_in(&t, &mut r);
        assert_eq!(r.len(), 3, "con regex, `.` casa con cualquier carácter");
        m("a+b", false, true).find_in(&t, &mut r);
        assert_eq!(r, [8..11]);
    }

    #[test]
    fn regex_invalida_y_vacia() {
        assert!(Matcher::new("(", true, false).is_err());
        assert!(Matcher::new("", true, false).unwrap().is_none());
        // Una regex desproporcionada se rechaza en vez de colgar la búsqueda.
        assert!(Matcher::new("(a{1000}){1000}", true, false).is_err());
    }

    #[test]
    fn columnas_con_caracteres_anchos() {
        let cells = [('日', Flags::WIDE_CHAR), (' ', Flags::WIDE_CHAR_SPACER), ('a', Flags::empty()), ('b', Flags::empty()), (' ', Flags::empty())];
        let (mut t, mut c) = (String::new(), Vec::new());
        row_text(cells.into_iter(), &mut t, &mut c);
        assert_eq!(t, "日ab");
        let mut r = Vec::new();
        m("ab", false, true).find_in(&t, &mut r);
        assert_eq!(span(&r[0], &t, &c), (2, 2));
        m("日", false, true).find_in(&t, &mut r);
        assert_eq!(span(&r[0], &t, &c), (0, 2));
    }

    #[test]
    fn recorta_espacios_finales() {
        let (t, c) = row("hola   ");
        assert_eq!(t, "hola");
        assert_eq!(c.len(), 4);
        let mut r = Vec::new();
        m("a$", true, true).find_in(&t, &mut r);
        assert_eq!(r, [3..4]);
    }

    fn mk(v: &[(u64, u32)]) -> Vec<Match> {
        v.iter().map(|&(abs, col)| Match { abs, col, width: 1 }).collect()
    }

    #[test]
    fn navegacion_circular() {
        let ms = mk(&[(1, 0), (1, 5), (4, 2)]);
        assert_eq!(next_after(&ms, None), Some(0));
        assert_eq!(next_after(&ms, Some(ms[0])), Some(1));
        assert_eq!(next_after(&ms, Some(ms[2])), Some(0), "vuelve al principio");
        assert_eq!(prev_before(&ms, None), Some(2));
        assert_eq!(prev_before(&ms, Some(ms[1])), Some(0));
        assert_eq!(prev_before(&ms, Some(ms[0])), Some(2), "vuelve al final");
        assert_eq!(next_after(&[], None), None);
        // Desde una posición que ya no coincide (el texto cambió) se toma la siguiente.
        assert_eq!(next_after(&ms, Some(Match { abs: 1, col: 3, width: 1 })), Some(1));
    }

    #[test]
    fn visibles_por_rango() {
        let ms = mk(&[(1, 0), (2, 0), (2, 4), (9, 0)]);
        assert_eq!(visible(&ms, 2, 5), 1..3);
        assert_eq!(visible(&ms, 3, 8).len(), 0);
        assert_eq!(visible(&ms, 0, 100), 0..4);
    }
}
