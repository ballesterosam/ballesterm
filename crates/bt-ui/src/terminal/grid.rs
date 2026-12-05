//! Snapshot de la rejilla visible (§5.1, §6.12), sin tipos de GPUI.
//!
//! Bajo el lock de `Term` solo se copian las filas dañadas desde el frame anterior (damage tracking
//! de alacritty). Los colores se resuelven aquí, así el resto del frame trabaja sin el lock.

use bt_term::alacritty_terminal::event::EventListener;
use bt_term::alacritty_terminal::grid::Dimensions;
use bt_term::alacritty_terminal::index::{Column, Line, Point};
use bt_term::alacritty_terminal::selection::SelectionRange;
use bt_term::alacritty_terminal::term::cell::{Cell, Flags};
use bt_term::alacritty_terminal::term::color::Colors;
use bt_term::alacritty_terminal::term::{Term, TermDamage, TermMode};
use bt_term::alacritty_terminal::vte::ansi::{Color, CursorShape, NamedColor};
use bt_term::Palette;

pub const BOLD: u16 = 1;
pub const ITALIC: u16 = 2;
pub const STRIKE: u16 = 4;
/// Primera celda de un carácter de ancho doble.
pub const WIDE: u16 = 8;
/// Segunda celda de un carácter ancho (o hueco al final de línea): no se pinta texto.
pub const SPACER: u16 = 16;
/// La celda lleva caracteres combinantes (en `extras`).
pub const COMBINING: u16 = 32;
/// Carácter de dibujo de cajas o bloques: se pinta con quads, no con la fuente.
pub const BOX: u16 = 64;
const UL_SHIFT: u16 = 8;
const UL_MASK: u16 = 0b111 << UL_SHIFT;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Underline {
    None,
    Single,
    Double,
    Curly,
    Dotted,
    Dashed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CellSnap {
    pub c: char,
    pub fg: u32,
    pub bg: u32,
    /// Color del subrayado (igual a `fg` si no se definió con SGR 58).
    pub ul: u32,
    pub attrs: u16,
}

impl CellSnap {
    pub fn blank(fg: u32, bg: u32) -> Self {
        Self { c: ' ', fg, bg, ul: fg, attrs: 0 }
    }

    pub fn underline(&self) -> Underline {
        match (self.attrs & UL_MASK) >> UL_SHIFT {
            1 => Underline::Single,
            2 => Underline::Double,
            3 => Underline::Curly,
            4 => Underline::Dotted,
            5 => Underline::Dashed,
            _ => Underline::None,
        }
    }

    pub fn has(&self, flag: u16) -> bool {
        self.attrs & flag != 0
    }
}

/// Estado no ligado a celdas que se lee en cada frame.
#[derive(Clone, Copy, Debug)]
pub struct FrameInfo {
    pub mode: TermMode,
    pub display_offset: usize,
    pub history: usize,
    /// Líneas desplazadas desde el inicio (`Grid::total_scrolled`): base de las líneas absolutas.
    pub scrolled: u64,
    /// (fila visible, columna, forma, ancho doble).
    pub cursor: Option<(usize, usize, CursorShape, bool)>,
    pub selection: Option<SelectionRange>,
    /// Filas copiadas en este frame (para métricas y tests).
    pub copied_rows: usize,
}

#[derive(Default)]
pub struct GridSnapshot {
    pub cols: usize,
    pub rows: usize,
    pub cells: Vec<CellSnap>,
    pub row_hashes: Vec<u64>,
    /// Caracteres combinantes por índice de celda, ordenados.
    pub extras: Vec<(u32, String)>,
    /// Fila inmediatamente encima del viewport (scroll suave), si se pidió y existe.
    pub top: Vec<CellSnap>,
    pub top_hash: u64,
    pub has_top: bool,
}

impl GridSnapshot {
    /// Actualiza el snapshot. `force_full` obliga a copiar todo (tema o tamaño nuevos).
    pub fn update<L: EventListener>(&mut self, term: &mut Term<L>, palette: &Palette, force_full: bool, want_top: bool) -> FrameInfo {
        let cols = term.columns();
        let rows = term.screen_lines();
        let resized = cols != self.cols || rows != self.rows;
        if resized {
            self.cols = cols;
            self.rows = rows;
            self.cells.clear();
            self.cells.resize(cols * rows, CellSnap::blank(palette.fg, palette.bg));
            self.row_hashes.clear();
            self.row_hashes.resize(rows, 0);
            self.extras.clear();
        }
        let display_offset = term.grid().display_offset();
        let mut copied_rows = 0;
        // El iterador de daños toma prestado `term`: se copian los límites antes de leer la rejilla.
        // `damage()` se llama una sola vez por frame (actualiza la posición previa del cursor).
        let mut damaged = [(0usize, 0usize, 0usize); 64];
        let mut n = 0;
        let mut full = force_full || resized;
        // Se llama siempre (también si se fuerza el frame completo): `damage()` actualiza la
        // posición previa del cursor que usa el frame siguiente.
        match term.damage() {
            TermDamage::Full => full = true,
            TermDamage::Partial(_) if full => {}
            TermDamage::Partial(iter) => {
                for d in iter {
                    if n == damaged.len() {
                        full = true;
                        break;
                    }
                    damaged[n] = (d.line, d.left, d.right);
                    n += 1;
                }
            }
        }
        if full {
            self.extras.clear();
            for r in 0..rows {
                self.copy_row(term, palette, r, 0, cols - 1, display_offset);
            }
            copied_rows = rows;
        } else {
            for &(line, left, right) in &damaged[..n] {
                if line < rows && left <= right {
                    self.copy_row(term, palette, line, left.min(cols - 1), right.min(cols - 1), display_offset);
                    copied_rows += 1;
                }
            }
        }
        term.reset_damage();

        let history = term.total_lines() - rows;
        self.has_top = want_top && display_offset < history;
        if self.has_top {
            let line = Line(-(display_offset as i32) - 1);
            self.top.clear();
            let row = &term.grid()[line];
            let colors = term.colors();
            for c in 0..cols {
                self.top.push(snap_cell(&row[Column(c)], colors, palette).0);
            }
            self.top_hash = hash_row(&self.top, &[], 0);
        }

        let content = term.renderable_content();
        let cur = content.cursor;
        let cur_line = cur.point.line.0 + display_offset as i32;
        let cursor = (cur.shape != CursorShape::Hidden && cur_line >= 0 && (cur_line as usize) < rows).then(|| {
            let wide = term.grid()[cur.point].flags.contains(Flags::WIDE_CHAR);
            (cur_line as usize, cur.point.column.0, cur.shape, wide)
        });
        FrameInfo { mode: *term.mode(), display_offset, history, scrolled: term.grid().total_scrolled(), cursor, selection: content.selection, copied_rows }
    }

    fn copy_row<L>(&mut self, term: &Term<L>, palette: &Palette, r: usize, left: usize, right: usize, display_offset: usize) {
        let cols = self.cols;
        let line = Line(r as i32 - display_offset as i32);
        let grid_row = &term.grid()[line];
        let colors = term.colors();
        let base = r * cols;
        // Los combinantes de la fila se reconstruyen enteros.
        let lo = base as u32;
        let hi = (base + cols) as u32;
        let had_extras = self.extras.iter().any(|(i, _)| (lo..hi).contains(i));
        let (left, right) = if had_extras { (0, cols - 1) } else { (left, right) };
        if had_extras {
            self.extras.retain(|(i, _)| !(lo..hi).contains(i));
        }
        for c in left..=right {
            let cell = &grid_row[Column(c)];
            let (snap, zw) = snap_cell(cell, colors, palette);
            self.cells[base + c] = snap;
            if let Some(zw) = zw {
                let idx = (base + c) as u32;
                let pos = self.extras.partition_point(|(i, _)| *i < idx);
                self.extras.insert(pos, (idx, zw.iter().collect()));
            }
        }
        self.row_hashes[r] = hash_row(&self.cells[base..base + cols], &self.extras, base as u32);
    }

    pub fn row(&self, r: usize) -> &[CellSnap] {
        &self.cells[r * self.cols..(r + 1) * self.cols]
    }

    /// Combinantes de la celda `(r, c)`.
    pub fn extra(&self, r: usize, c: usize) -> Option<&str> {
        let idx = (r * self.cols + c) as u32;
        self.extras.binary_search_by_key(&idx, |(i, _)| *i).ok().map(|i| self.extras[i].1.as_str())
    }

    /// Texto de la fila (para copiar sin selección y para tests).
    pub fn row_text(&self, r: usize) -> String {
        let mut s = String::new();
        for (c, cell) in self.row(r).iter().enumerate() {
            if cell.has(SPACER) {
                continue;
            }
            s.push(cell.c);
            if let Some(e) = self.extra(r, c) {
                s.push_str(e);
            }
        }
        s.truncate(s.trim_end().len());
        s
    }
}

/// Celda → snapshot. Devuelve también los combinantes si los hay.
fn snap_cell<'a>(cell: &'a Cell, colors: &Colors, palette: &Palette) -> (CellSnap, Option<&'a [char]>) {
    let flags = cell.flags;
    let mut fg = resolve(colors, palette, cell.fg, flags, true);
    let mut bg = resolve(colors, palette, cell.bg, flags, false);
    if flags.contains(Flags::INVERSE) {
        std::mem::swap(&mut fg, &mut bg);
    }
    if flags.contains(Flags::DIM) {
        fg = mix(fg, bg, 0.34);
    }
    let mut attrs = 0;
    if flags.contains(Flags::BOLD) {
        attrs |= BOLD;
    }
    if flags.contains(Flags::ITALIC) {
        attrs |= ITALIC;
    }
    if flags.contains(Flags::STRIKEOUT) {
        attrs |= STRIKE;
    }
    let ul = if flags.contains(Flags::DOUBLE_UNDERLINE) {
        2
    } else if flags.contains(Flags::UNDERCURL) {
        3
    } else if flags.contains(Flags::DOTTED_UNDERLINE) {
        4
    } else if flags.contains(Flags::DASHED_UNDERLINE) {
        5
    } else if flags.contains(Flags::UNDERLINE) {
        1
    } else {
        0
    };
    attrs |= ul << UL_SHIFT;
    let ul_color = cell.underline_color().map(|c| resolve(colors, palette, c, flags, true)).unwrap_or(fg);
    let mut c = cell.c;
    if flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
        attrs |= SPACER;
        c = ' ';
    } else if flags.contains(Flags::HIDDEN) || c == '\0' || c == '\t' {
        c = ' ';
    } else {
        if flags.contains(Flags::WIDE_CHAR) {
            attrs |= WIDE;
        }
        if crate::terminal::boxdraw::supported(c) {
            attrs |= BOX;
        }
    }
    let zw = if flags.contains(Flags::HIDDEN) { None } else { cell.zerowidth().filter(|z| !z.is_empty()) };
    if zw.is_some() {
        attrs |= COMBINING;
    }
    (CellSnap { c, fg, bg, ul: ul_color, attrs }, zw)
}

fn mix(a: u32, b: u32, t: f32) -> u32 {
    let ch = |s: u32| {
        let x = ((a >> s) & 0xff) as f32;
        let y = ((b >> s) & 0xff) as f32;
        ((x + (y - x) * t).round() as u32) << s
    };
    ch(16) | ch(8) | ch(0)
}

pub fn resolve(colors: &Colors, palette: &Palette, color: Color, flags: Flags, fg: bool) -> u32 {
    let from_rgb = |c: bt_term::alacritty_terminal::vte::ansi::Rgb| (c.r as u32) << 16 | (c.g as u32) << 8 | c.b as u32;
    let bright = |i: usize| if fg && i < 8 && flags.contains(Flags::BOLD) { i + 8 } else { i };
    match color {
        Color::Spec(c) => from_rgb(c),
        Color::Indexed(i) => {
            let i = bright(i as usize);
            colors[i].map(from_rgb).unwrap_or_else(|| palette.indexed(i as u8))
        }
        Color::Named(n) => {
            let idx = match n as usize {
                i if i < 16 => bright(i),
                i => i,
            };
            if let Some(c) = colors[idx] {
                return from_rgb(c);
            }
            match n {
                NamedColor::Foreground | NamedColor::BrightForeground => palette.fg,
                NamedColor::Background => palette.bg,
                NamedColor::Cursor => palette.cursor,
                NamedColor::DimForeground => mix(palette.fg, palette.bg, 0.34),
                n if (n as usize) < 16 => palette.ansi[idx],
                n => {
                    // Dim*: versión atenuada del color normal.
                    let i = (n as usize).saturating_sub(NamedColor::DimBlack as usize).min(7);
                    mix(palette.ansi[i], palette.bg, 0.34)
                }
            }
        }
    }
}

/// FxHash de la fila (celdas + combinantes): clave de la caché de filas conformadas.
pub fn hash_row(row: &[CellSnap], extras: &[(u32, String)], base: u32) -> u64 {
    const K: u64 = 0x517c_c1b7_2722_0a95;
    let mut h: u64 = row.len() as u64;
    let mut mix = |v: u64| h = (h.rotate_left(5) ^ v).wrapping_mul(K);
    for c in row {
        mix(c.c as u64 | (c.attrs as u64) << 32);
        mix(c.fg as u64 | (c.bg as u64) << 32);
        mix(c.ul as u64);
    }
    if row.iter().any(|c| c.has(COMBINING)) {
        let end = base + row.len() as u32;
        for (i, s) in extras.iter().filter(|(i, _)| (base..end).contains(i)) {
            mix(*i as u64);
            for ch in s.chars() {
                mix(ch as u64);
            }
        }
    }
    h
}

/// Punto de la rejilla (con historial) para una fila visible.
pub fn viewport_point(display_offset: usize, row: usize, col: usize) -> Point {
    Point::new(Line(row as i32 - display_offset as i32), Column(col))
}

#[cfg(test)]
mod tests {
    use super::*;
    use bt_term::alacritty_terminal::event::VoidListener;
    use bt_term::alacritty_terminal::term::Config;
    use bt_term::alacritty_terminal::vte::ansi::Processor;

    struct Size(usize, usize);
    impl Dimensions for Size {
        fn total_lines(&self) -> usize {
            self.1
        }
        fn screen_lines(&self) -> usize {
            self.1
        }
        fn columns(&self) -> usize {
            self.0
        }
    }

    fn term(cols: usize, rows: usize) -> Term<VoidListener> {
        Term::new(Config::default(), &Size(cols, rows), VoidListener)
    }

    fn feed(t: &mut Term<VoidListener>, p: &mut Processor, s: &str) {
        p.advance(t, s.as_bytes());
    }

    #[test]
    fn copies_only_damaged_rows() {
        let mut t = term(20, 5);
        let mut p = Processor::new();
        let pal = Palette::default();
        let mut s = GridSnapshot::default();
        let info = s.update(&mut t, &pal, false, false);
        assert_eq!(info.copied_rows, 5);
        feed(&mut t, &mut p, "hola");
        let info = s.update(&mut t, &pal, false, false);
        assert_eq!(info.copied_rows, 1);
        assert_eq!(s.row_text(0), "hola");
        // Solo la fila del cursor (alacritty la marca siempre).
        let info = s.update(&mut t, &pal, false, false);
        assert_eq!(info.copied_rows, 1);
        assert_eq!(s.row_text(0), "hola");
    }

    #[test]
    fn wide_combining_and_attrs() {
        let mut t = term(20, 3);
        let mut p = Processor::new();
        let pal = Palette::default();
        let mut s = GridSnapshot::default();
        feed(&mut t, &mut p, "a界b e\u{301}\r\n\x1b[1;4:3;31mX\x1b[0m\x1b[2mY\x1b[0m");
        s.update(&mut t, &pal, false, false);
        let r = s.row(0);
        assert!(r[1].has(WIDE));
        assert!(r[2].has(SPACER));
        assert_eq!(r[3].c, 'b');
        assert!(r[5].has(COMBINING));
        assert_eq!(s.extra(0, 5), Some("\u{301}"));
        assert_eq!(s.row_text(0), "a界b e\u{301}");
        let r = s.row(1);
        assert!(r[0].has(BOLD));
        assert_eq!(r[0].underline(), Underline::Curly);
        // Negrita + rojo = rojo brillante.
        assert_eq!(r[0].fg, pal.ansi[9]);
        assert_ne!(r[1].fg, pal.fg, "dim atenúa el color");
    }

    #[test]
    fn combining_row_rewritten_partially() {
        let mut t = term(10, 2);
        let mut p = Processor::new();
        let pal = Palette::default();
        let mut s = GridSnapshot::default();
        feed(&mut t, &mut p, "e\u{301}");
        s.update(&mut t, &pal, false, false);
        let h1 = s.row_hashes[0];
        feed(&mut t, &mut p, "\rx");
        s.update(&mut t, &pal, false, false);
        assert_eq!(s.extra(0, 0), None);
        assert_eq!(s.row_text(0), "x");
        assert_ne!(h1, s.row_hashes[0]);
    }

    #[test]
    fn box_drawing_flagged() {
        let mut t = term(10, 1);
        let mut p = Processor::new();
        let mut s = GridSnapshot::default();
        feed(&mut t, &mut p, "─│a");
        s.update(&mut t, &Palette::default(), false, false);
        assert!(s.row(0)[0].has(BOX));
        assert!(s.row(0)[1].has(BOX));
        assert!(!s.row(0)[2].has(BOX));
    }

    #[test]
    fn top_row_for_smooth_scroll() {
        let mut t = term(10, 2);
        let mut p = Processor::new();
        let pal = Palette::default();
        let mut s = GridSnapshot::default();
        feed(&mut t, &mut p, "1\r\n2\r\n3\r\n4");
        s.update(&mut t, &pal, false, true);
        assert!(s.has_top);
        assert_eq!(s.top[0].c, '2');
        assert_eq!(s.row_text(0), "3");
    }
}
