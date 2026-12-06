//! `TerminalElement` (§6.12): conforma las filas del snapshot con una caché por hash y pinta
//! fondos, selección, texto, cajas, subrayados, cursor, texto del IME y la campana.
//!
//! Todo el estado por frame vive en búferes que se reutilizan (`clear()` sin liberar): en régimen
//! estable el frame no asigna memoria salvo al conformar filas nuevas.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::Ordering;

use bt_term::alacritty_terminal::vte::ansi::CursorShape;
use bt_term::{marks, TermSize};
use gpui::{
    fill, point, prelude::*, px, rgb, size, App, Bounds, ContentMask, ElementId, ElementInputHandler, Entity,
    GlobalElementId, Hsla, LayoutId, MouseMoveEvent, MouseUpEvent, PathBuilder, Pixels, ShapedLine, SharedString, Style,
    TextRun, UnderlineStyle, Window, relative,
};

use super::blocks::{self, BlockDeco};
use super::boxdraw::{self, Prim};
use super::grid::{CellSnap, Underline, BOLD, BOX, COMBINING, ITALIC, SPACER, STRIKE, WIDE};
use super::{Layout, Metrics, TerminalView};

/// Fila conformada: tramos `(columna inicial, línea)`.
#[derive(Default)]
pub(crate) struct RowShape {
    segs: Vec<(u16, ShapedLine)>,
}

/// Caché de filas conformadas por hash de contenido. Conserva las visibles y las de las últimas
/// pantallas recorridas (scroll sin reconformar), con un tope de entradas (§5.1: ≤ 8 MB).
#[derive(Default)]
pub(crate) struct RowCache {
    map: HashMap<u64, (Rc<RowShape>, u64)>,
    frame: u64,
    /// Búferes de trabajo para conformar una fila.
    text: String,
    runs: Vec<TextRun>,
}

impl RowCache {
    fn begin(&mut self, rows: usize) {
        self.frame += 1;
        // Visibles + 2 pantallas, con suelo para terminales pequeñas.
        let cap = (rows * 3).max(96);
        if self.map.len() > cap * 2 {
            let frame = self.frame;
            let mut ages: Vec<u64> = self.map.values().map(|(_, f)| frame - f).collect();
            ages.sort_unstable();
            let keep_age = ages[cap.min(ages.len() - 1)];
            self.map.retain(|_, (_, f)| frame - *f < keep_age.max(1));
        }
    }
}

/// Texto de cápsulas y rótulos de bloques ya conformado: `(bloque, tipo)` → `(huella, línea)`.
/// Se rehace solo si cambia la huella; se poda a los bloques visibles.
#[derive(Default)]
pub(crate) struct ChipCache {
    map: HashMap<(bt_term::BlockId, u8), (u64, ShapedLine)>,
}

/// Cápsula (o rótulo de bloque plegado) lista para pintar.
struct ChipPaint {
    bg: Option<Bounds<Pixels>>,
    /// Mezcla del fondo con el color de acento (0 = cápsula normal; botones: más al pasar el ratón).
    tint: f32,
    origin: gpui::Point<Pixels>,
    line: ShapedLine,
}

const CHIP_STATUS: u8 = 0;
const CHIP_FOLD: u8 = 1;
const CHIP_COPY: u8 = 2;
const CHIP_NOTE: u8 = 3;

#[derive(Clone, Copy)]
struct Deco {
    x: Pixels,
    y: Pixels,
    w: Pixels,
    color: u32,
    kind: Underline,
    strike: bool,
}

/// Búferes del frame, reutilizados entre frames.
#[derive(Default)]
pub(crate) struct FrameBufs {
    rows: Vec<Rc<RowShape>>,
    top: Option<Rc<RowShape>>,
    bgs: Vec<(Bounds<Pixels>, u32)>,
    sel: Vec<Bounds<Pixels>>,
    boxes: Vec<(f32, f32, Prim, u32)>,
    decos: Vec<Deco>,
    prims: Vec<Prim>,
    /// Bloques: tintes bajo el texto, tapas de salida plegada, filetes/bordes sobre el texto y
    /// cápsulas.
    block_fills: Vec<(Bounds<Pixels>, u32, f32)>,
    block_covers: Vec<Bounds<Pixels>>,
    block_lines: Vec<(Bounds<Pixels>, u32, f32)>,
    block_outline: Option<Bounds<Pixels>>,
    chips: Vec<ChipPaint>,
}

pub(crate) struct TerminalElement {
    view: Entity<TerminalView>,
}

impl TerminalElement {
    pub fn new(view: Entity<TerminalView>) -> Self {
        Self { view }
    }
}

pub struct Prepaint {
    origin: gpui::Point<Pixels>,
    grid: Bounds<Pixels>,
    metrics: Metrics,
    seq: u64,
    bufs: FrameBufs,
    cursor: Option<CursorPaint>,
    marked: Option<ShapedLine>,
    editor: Option<EditorPaint>,
    /// Coincidencias de ⌘F visibles: (rectángulo, ¿actual?).
    finds: Vec<(Bounds<Pixels>, bool)>,
}

/// Overlay del editor de entrada: fondo opaco por fila, selección, texto y cursor.
struct EditorPaint {
    covers: Vec<Bounds<Pixels>>,
    sels: Vec<Bounds<Pixels>>,
    lines: Vec<(ShapedLine, gpui::Point<Pixels>)>,
    cursor: Option<Bounds<Pixels>>,
}

struct CursorPaint {
    bounds: Bounds<Pixels>,
    shape: CursorShape,
    /// Carácter bajo un cursor de bloque, con el color invertido.
    glyph: Option<ShapedLine>,
}

impl IntoElement for TerminalElement {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}

impl Element for TerminalElement {
    type RequestLayoutState = ();
    type PrepaintState = Prepaint;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&gpui::InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = relative(1.).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Prepaint {
        self.view.update(cx, |view, cx| {
            let m = view.metrics(window);
            let pad = px(view.settings().padding);
            let cols = (((bounds.size.width - pad * 2.) / m.cell_width).floor() as u16).max(2);
            let rows = (((bounds.size.height - pad * 2.) / m.line_height).floor() as u16).max(1);
            view.set_size(
                TermSize { cols, rows, cell_width: f32::from(m.cell_width) as u16, cell_height: f32::from(m.line_height) as u16 },
                cx,
            );
            let origin = point(bounds.origin.x + pad, bounds.origin.y + pad);
            let grid = Bounds::new(origin, size(m.cell_width * cols as f32, m.line_height * rows as f32));
            view.layout = Some(Layout { origin, bounds, metrics: m });

            // Snapshot bajo el lock: solo las filas dañadas.
            view.session().begin_frame();
            let force_full = std::mem::take(&mut view.force_full);
            let want_top = view.scroll_px > 0.;
            let (info, seq) = {
                let term_arc = view.session().term().clone();
                let mut term = term_arc.lock();
                let seq = view.session().marks().processed_seq.load(Ordering::Acquire);
                let palette = view.palette.clone();
                let info = view.snap.update(&mut term, &palette, force_full, want_top);
                (info, seq)
            };
            if info.display_offset == 0 && !view.snap.has_top {
                view.scroll_px = 0.;
            }
            view.info = Some(info);
            view.stats.rows_copied.fetch_add(info.copied_rows as u64, Ordering::Relaxed);

            let mut bufs = std::mem::take(view.bufs_slot());
            let y0 = origin.y + px(view.scroll_px);
            shape_rows(view, &mut bufs, m, window);
            layout_cells(view, &mut bufs, point(origin.x, y0), m);
            layout_selection(view, &mut bufs, point(origin.x, y0), m);
            layout_blocks(view, &mut bufs, bounds, point(origin.x, y0), grid, m, window);
            let cursor = layout_cursor(view, point(origin.x, y0), m, window);
            let editor = layout_editor(view, point(origin.x, y0), m, window);
            let mut finds = Vec::new();
            if view.find.is_some() {
                let mut rects = Vec::new();
                view.find_rects(&mut rects);
                finds.extend(rects.into_iter().map(|(row, col, w, cur)| {
                    let o = point(origin.x + m.cell_width * col as f32, y0 + m.line_height * row as f32);
                    (Bounds::new(o, size(m.cell_width * w as f32, m.line_height)), cur)
                }));
            }
            let marked = view.marked.as_ref().map(|t| {
                let run = TextRun {
                    len: t.len(),
                    font: view.fonts[0].clone(),
                    color: rgb(view.palette.fg).into(),
                    background_color: Some(rgb(view.theme.surface_hover).into()),
                    underline: Some(UnderlineStyle { thickness: px(1.), color: Some(rgb(view.palette.fg).into()), wavy: false }),
                    strikethrough: None,
                };
                window.text_system().shape_line(SharedString::from(t.clone()), px(view.settings().font_size), &[run], None)
            });
            Prepaint { origin: point(origin.x, y0), grid, metrics: m, seq, bufs, cursor, marked, editor, finds }
        })
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        pp: &mut Prepaint,
        window: &mut Window,
        cx: &mut App,
    ) {
        let m = pp.metrics;
        let (focused, bell, palette_bg, theme_c) = {
            let v = self.view.read(cx);
            let t = &v.theme;
            let cursor_color = v.settings().cursor_color.unwrap_or(t.cursor);
            (
                v.focus_handle_ref().is_focused(window),
                v.bell_flash,
                v.palette.bg,
                PaintColors { selection: t.selection, cursor_color, fg: t.fg, accent: t.accent, chip_bg: t.surface_hover, warning: t.warning },
            )
        };
        let focus = self.view.read(cx).focus_handle_ref().clone();
        window.handle_input(&focus, ElementInputHandler::new(bounds, self.view.clone()), cx);

        // Ratón en toda la ventana: arrastres que salen del elemento y liberaciones fuera.
        let view = self.view.clone();
        window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
            if phase == gpui::DispatchPhase::Bubble {
                view.update(cx, |v, cx| v.on_mouse_move(ev, cx));
            }
        });
        let view = self.view.clone();
        window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
            if phase == gpui::DispatchPhase::Bubble {
                view.update(cx, |v, cx| v.on_mouse_up(ev, cx));
            }
        });

        // El scroll suave deja ver media fila por encima: se recorta a la rejilla.
        let mask = ContentMask { bounds: Bounds::new(pp.grid.origin, size(pp.grid.size.width, pp.grid.size.height + m.line_height)) };
        window.with_content_mask(Some(mask), |window| {
            for (b, color) in &pp.bufs.bgs {
                window.paint_quad(fill(*b, rgb(*color)));
            }
            let sel: Hsla = rgb(theme_c.selection).into();
            for b in &pp.bufs.sel {
                window.paint_quad(fill(*b, sel.opacity(0.35)));
            }
            for (b, color, alpha) in &pp.bufs.block_fills {
                window.paint_quad(fill(*b, Hsla::from(rgb(*color)).opacity(*alpha)));
            }
            if let Some(top) = &pp.bufs.top {
                paint_row(top, point(pp.origin.x, pp.origin.y - m.line_height), m, window, cx);
            }
            for (r, row) in pp.bufs.rows.iter().enumerate() {
                paint_row(row, point(pp.origin.x, pp.origin.y + m.line_height * r as f32), m, window, cx);
            }
            for b in &pp.bufs.block_covers {
                window.paint_quad(fill(*b, rgb(palette_bg)));
            }
            for c in &pp.bufs.chips {
                if let Some(bg) = c.bg {
                    let base = if c.tint > 0.0 { bt_config::theme::mix(theme_c.chip_bg, theme_c.accent, c.tint) } else { theme_c.chip_bg };
                    window.paint_quad(fill(bg, rgb(base)));
                }
                let _ = c.line.paint(c.origin, m.line_height, window, cx);
            }
            for &(x, y, prim, color) in &pp.bufs.boxes {
                paint_prim(prim, x, y, color, window);
            }
            for d in &pp.bufs.decos {
                paint_deco(d, m, window);
            }
            if let Some(c) = &pp.cursor {
                let color: Hsla = rgb(theme_c.cursor_color).into();
                let cell = c.bounds;
                let quad = match (c.shape, focused) {
                    // Sin foco, cualquier forma se dibuja hueca: así se ve qué panel está activo.
                    (_, false) => gpui::outline(cell, color, gpui::BorderStyle::Solid),
                    (CursorShape::Underline, _) => {
                        fill(Bounds::new(point(cell.origin.x, cell.origin.y + cell.size.height - px(2.)), size(cell.size.width, px(2.))), color)
                    }
                    (CursorShape::HollowBlock, _) => gpui::outline(cell, color, gpui::BorderStyle::Solid),
                    (CursorShape::Block, true) => fill(cell, color),
                    _ => fill(Bounds::new(cell.origin, size(px(2.), cell.size.height)), color),
                };
                window.paint_quad(quad);
                if let (Some(g), CursorShape::Block, true) = (&c.glyph, c.shape, focused) {
                    let _ = g.paint(cell.origin, m.line_height, window, cx);
                }
            }
            for (b, current) in &pp.finds {
                let (c, a) = if *current { (theme_c.accent, 0.55) } else { (theme_c.warning, 0.35) };
                window.paint_quad(fill(*b, Hsla::from(rgb(c)).opacity(a)));
                if *current {
                    window.paint_quad(gpui::outline(*b, Hsla::from(rgb(theme_c.accent)), gpui::BorderStyle::Solid));
                }
            }
            if let Some(ed) = &pp.editor {
                for b in &ed.covers {
                    window.paint_quad(fill(*b, rgb(palette_bg)));
                }
                let sel: Hsla = rgb(theme_c.selection).into();
                for b in &ed.sels {
                    window.paint_quad(fill(*b, sel.opacity(0.5)));
                }
                for (line, o) in &ed.lines {
                    let _ = line.paint(*o, m.line_height, window, cx);
                }
                if let Some(c) = ed.cursor {
                    let color: Hsla = rgb(theme_c.cursor_color).into();
                    if focused {
                        window.paint_quad(fill(Bounds::new(c.origin, size(px(2.), c.size.height)), color));
                    } else {
                        window.paint_quad(gpui::outline(c, color, gpui::BorderStyle::Solid));
                    }
                }
            }
            if let (Some(line), Some(c)) = (&pp.marked, &pp.cursor) {
                let b = Bounds::new(c.bounds.origin, size(line.width, m.line_height));
                window.paint_quad(fill(b, rgb(palette_bg)));
                let _ = line.paint(c.bounds.origin, m.line_height, window, cx);
            }
        });
        // Filetes, bordes laterales y selección de bloque: también sobre el relleno (padding).
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            for (b, color, alpha) in &pp.bufs.block_lines {
                window.paint_quad(fill(*b, Hsla::from(rgb(*color)).opacity(*alpha)));
            }
            if let Some(b) = pp.bufs.block_outline {
                window.paint_quad(gpui::outline(b, Hsla::from(rgb(theme_c.accent)), gpui::BorderStyle::Solid));
            }
        });
        if bell {
            let c: Hsla = rgb(theme_c.fg).into();
            window.paint_quad(fill(bounds, c.opacity(0.06)));
        }

        let bufs = std::mem::take(&mut pp.bufs);
        let seq = pp.seq;
        self.view.update(cx, |view, cx| {
            *view.bufs_slot() = bufs;
            view.maybe_prewarm(seq, cx);
            if marks::enabled() {
                view.record_frame(seq);
            }
        });
    }
}

impl TerminalView {
    /// Búferes del frame guardados en la vista entre frames.
    pub(crate) fn bufs_slot(&mut self) -> &mut FrameBufs {
        &mut self.frame_bufs
    }
}

fn paint_row(row: &RowShape, origin: gpui::Point<Pixels>, m: Metrics, window: &mut Window, cx: &mut App) {
    for (col, line) in &row.segs {
        let _ = line.paint(point(origin.x + m.cell_width * *col as f32, origin.y), m.line_height, window, cx);
    }
}

fn paint_prim(prim: Prim, x: f32, y: f32, color: u32, window: &mut Window) {
    let c: Hsla = rgb(color).into();
    match prim {
        Prim::Rect { x: rx, y: ry, w, h, alpha } => {
            window.paint_quad(fill(Bounds::new(point(px(x + rx), px(y + ry)), size(px(w), px(h))), c.opacity(alpha)));
        }
        Prim::Tri(pts) => {
            let mut b = PathBuilder::fill();
            b.move_to(point(px(x + pts[0].0), px(y + pts[0].1)));
            b.line_to(point(px(x + pts[1].0), px(y + pts[1].1)));
            b.line_to(point(px(x + pts[2].0), px(y + pts[2].1)));
            b.close();
            if let Ok(path) = b.build() {
                window.paint_path(path, c);
            }
        }
    }
}

fn paint_deco(d: &Deco, m: Metrics, window: &mut Window) {
    let c: Hsla = rgb(d.color).into();
    if d.strike {
        let y = d.y + (m.line_height / 2.).round();
        window.paint_quad(fill(Bounds::new(point(d.x, y), size(d.w, px(1.))), c));
        return;
    }
    let base = d.y + m.line_height - px(2.);
    match d.kind {
        Underline::None => {}
        Underline::Single => window.paint_quad(fill(Bounds::new(point(d.x, base), size(d.w, px(1.))), c)),
        Underline::Double => {
            window.paint_quad(fill(Bounds::new(point(d.x, base - px(2.)), size(d.w, px(1.))), c));
            window.paint_quad(fill(Bounds::new(point(d.x, base), size(d.w, px(1.))), c));
        }
        Underline::Curly => {
            let style = UnderlineStyle { thickness: px(1.), color: Some(c), wavy: true };
            window.paint_underline(point(d.x, base - px(2.)), d.w, &style);
        }
        Underline::Dotted | Underline::Dashed => {
            let (on, off) = if d.kind == Underline::Dotted { (px(1.), px(1.)) } else { (px(3.), px(2.)) };
            let mut x = d.x;
            while x < d.x + d.w {
                let w = on.min(d.x + d.w - x);
                window.paint_quad(fill(Bounds::new(point(x, base), size(w, px(1.))), c));
                x += on + off;
            }
        }
    }
}

/// Conforma (o toma de la caché) cada fila visible.
fn shape_rows(view: &mut TerminalView, bufs: &mut FrameBufs, m: Metrics, window: &mut Window) {
    let rows = view.snap.rows;
    view.cache.begin(rows);
    bufs.rows.clear();
    let fs = px(view.settings().font_size);
    let mut shaped = 0;
    for r in 0..rows {
        let h = view.snap.row_hashes[r];
        let row = shaped_row(view, h, Row::Visible(r), fs, m, window, &mut shaped);
        bufs.rows.push(row);
    }
    bufs.top = view.snap.has_top.then(|| {
        let h = view.snap.top_hash;
        shaped_row(view, h, Row::Top, fs, m, window, &mut shaped)
    });
    view.stats.rows_shaped.fetch_add(shaped, Ordering::Relaxed);
}

#[derive(Clone, Copy)]
enum Row {
    Visible(usize),
    Top,
}

fn shaped_row(view: &mut TerminalView, h: u64, which: Row, fs: Pixels, m: Metrics, window: &mut Window, shaped: &mut u64) -> Rc<RowShape> {
    let frame = view.cache.frame;
    if let Some((row, used)) = view.cache.map.get_mut(&h) {
        *used = frame;
        return row.clone();
    }
    *shaped += 1;
    let mut out = RowShape::default();
    let cells: &[CellSnap] = match which {
        Row::Visible(r) => view.snap.row(r),
        Row::Top => &view.snap.top,
    };
    let mut text = std::mem::take(&mut view.cache.text);
    let mut runs = std::mem::take(&mut view.cache.runs);
    let mut seg_start: Option<usize> = None;
    let flush = |text: &mut String, runs: &mut Vec<TextRun>, start: Option<usize>, out: &mut RowShape, force: Option<Pixels>| {
        if let Some(start) = start {
            let trimmed = text.trim_end_matches(' ').len();
            if trimmed > 0 {
                // Recorta los tramos al texto sin espacios finales.
                let mut left = trimmed;
                let mut n = 0;
                for run in runs.iter_mut() {
                    if left == 0 {
                        break;
                    }
                    run.len = run.len.min(left);
                    left -= run.len;
                    n += 1;
                }
                runs.truncate(n);
                text.truncate(trimmed);
                let line = window.text_system().shape_line(SharedString::from(text.clone()), fs, runs, force);
                out.segs.push((start as u16, line));
            }
        }
        text.clear();
        runs.clear();
    };
    for (c, cell) in cells.iter().enumerate() {
        let special = cell.has(WIDE) || cell.has(COMBINING);
        if cell.has(SPACER) {
            continue;
        }
        if special {
            // Carácter ancho o con combinantes: tramo propio en su columna, sin forzar avance.
            flush(&mut text, &mut runs, seg_start.take(), &mut out, Some(m.cell_width));
            text.push(cell.c);
            if let Row::Visible(r) = which
                && let Some(e) = view.snap.extra(r, c) {
                    text.push_str(e);
                }
            runs.push(run_for(view, cell, text.len()));
            flush(&mut text, &mut runs, Some(c), &mut out, None);
            continue;
        }
        if seg_start.is_none() {
            seg_start = Some(c);
        }
        let ch = if cell.has(BOX) { ' ' } else { cell.c };
        let start = text.len();
        text.push(ch);
        let len = text.len() - start;
        match runs.last_mut() {
            Some(run) if same_style(view, run, cell) || ch == ' ' => run.len += len,
            _ => runs.push(run_for(view, cell, len)),
        }
    }
    flush(&mut text, &mut runs, seg_start.take(), &mut out, Some(m.cell_width));
    view.cache.text = text;
    view.cache.runs = runs;
    let row = Rc::new(out);
    view.cache.map.insert(h, (row.clone(), frame));
    row
}

fn run_for(view: &TerminalView, cell: &CellSnap, len: usize) -> TextRun {
    TextRun {
        len,
        font: view.fonts[(cell.attrs & (BOLD | ITALIC)) as usize].clone(),
        color: rgb(cell.fg).into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    }
}

fn same_style(view: &TerminalView, run: &TextRun, cell: &CellSnap) -> bool {
    run.color == rgb(cell.fg).into() && run.font == view.fonts[(cell.attrs & (BOLD | ITALIC)) as usize]
}

/// Fondos agrupados, cajas y subrayados de las filas visibles.
fn layout_cells(view: &TerminalView, bufs: &mut FrameBufs, origin: gpui::Point<Pixels>, m: Metrics) {
    bufs.bgs.clear();
    bufs.boxes.clear();
    bufs.decos.clear();
    let bg_default = view.palette.bg;
    let cw = f32::from(m.cell_width);
    let lh = f32::from(m.line_height);
    let light = (cw / 8.).round().max(1.);
    let snap = &view.snap;
    let mut prims = std::mem::take(&mut bufs.prims);
    let mut row_fn = |cells: &[CellSnap], y: Pixels, bufs: &mut FrameBufs| {
        let mut c = 0;
        while c < cells.len() {
            let bg = cells[c].bg;
            let start = c;
            while c < cells.len() && cells[c].bg == bg {
                c += 1;
            }
            if bg != bg_default {
                let o = point(origin.x + m.cell_width * start as f32, y);
                bufs.bgs.push((Bounds::new(o, size(m.cell_width * (c - start) as f32, m.line_height)), bg));
            }
        }
        let mut c = 0;
        while c < cells.len() {
            let cell = cells[c];
            if cell.has(BOX) {
                prims.clear();
                let w = if cell.has(WIDE) { cw * 2. } else { cw };
                boxdraw::prims(cell.c, w, lh, light, &mut prims);
                let x = f32::from(origin.x) + cw * c as f32;
                for p in &prims {
                    bufs.boxes.push((x, f32::from(y), *p, cell.fg));
                }
            }
            let ul = cell.underline();
            let strike = cell.has(STRIKE);
            if ul != Underline::None || strike {
                let start = c;
                while c + 1 < cells.len() && cells[c + 1].underline() == ul && cells[c + 1].has(STRIKE) == strike && cells[c + 1].ul == cell.ul {
                    c += 1;
                }
                let x = origin.x + m.cell_width * start as f32;
                let w = m.cell_width * (c + 1 - start) as f32;
                if ul != Underline::None {
                    bufs.decos.push(Deco { x, y, w, color: cell.ul, kind: ul, strike: false });
                }
                if strike {
                    bufs.decos.push(Deco { x, y, w, color: cell.fg, kind: Underline::None, strike: true });
                }
            }
            c += 1;
        }
    };
    if snap.has_top {
        row_fn(&snap.top, origin.y - m.line_height, bufs);
    }
    for r in 0..snap.rows {
        row_fn(snap.row(r), origin.y + m.line_height * r as f32, bufs);
    }
    bufs.prims = prims;
    if let Some(link) = &view.hover_link {
        let x = origin.x + m.cell_width * link.c0 as f32;
        let y = origin.y + m.line_height * link.row as f32;
        bufs.decos.push(Deco { x, y, w: m.cell_width * (link.c1 + 1 - link.c0) as f32, color: view.theme.accent, kind: Underline::Single, strike: false });
    }
}

/// Colores del tema que usa `paint`, copiados antes de entrar en las closures.
struct PaintColors {
    selection: u32,
    cursor_color: u32,
    fg: u32,
    accent: u32,
    chip_bg: u32,
    warning: u32,
}

fn layout_selection(view: &TerminalView, bufs: &mut FrameBufs, origin: gpui::Point<Pixels>, m: Metrics) {
    bufs.sel.clear();
    let Some(info) = view.info else { return };
    let Some(sel) = info.selection else { return };
    let cols = view.snap.cols;
    let rows = view.snap.rows as i32;
    let off = info.display_offset as i32;
    let (s_row, e_row) = (sel.start.line.0 + off, sel.end.line.0 + off);
    for r in s_row.max(0)..=e_row.min(rows - 1) {
        let (c0, c1) = if sel.is_block {
            (sel.start.column.0, sel.end.column.0)
        } else {
            let c0 = if r == s_row { sel.start.column.0 } else { 0 };
            let c1 = if r == e_row { sel.end.column.0 } else { cols - 1 };
            (c0, c1)
        };
        if c1 < c0 {
            continue;
        }
        let o = point(origin.x + m.cell_width * c0 as f32, origin.y + m.line_height * r as f32);
        bufs.sel.push(Bounds::new(o, size(m.cell_width * (c1 + 1 - c0) as f32, m.line_height)));
    }
}

/// Decoración de bloques (§3.3): tinte y borde de los fallidos, filetes, selección, cápsula con
/// rama/estado/duración y rótulo de las salidas plegadas. No toca el layout de filas.
fn layout_blocks(
    view: &mut TerminalView,
    bufs: &mut FrameBufs,
    bounds: Bounds<Pixels>,
    origin: gpui::Point<Pixels>,
    grid: Bounds<Pixels>,
    m: Metrics,
    window: &mut Window,
) {
    bufs.block_fills.clear();
    bufs.block_covers.clear();
    bufs.block_lines.clear();
    bufs.block_outline = None;
    bufs.chips.clear();
    view.block_hits.clear();
    view.block_btns.clear();
    let Some(info) = view.info else { return };
    // Pantalla alternativa (vim, htop): sin decoración. La rejilla alterna tiene su propio contador.
    if info.mode.contains(bt_term::alacritty_terminal::term::TermMode::ALT_SCREEN) {
        return;
    }
    let mut decos = std::mem::take(&mut view.block_decos);
    let rows = view.snap.rows;
    let (scrolled, offset) = (info.scrolled, info.display_offset);
    view.session().with_blocks(|s| blocks::layout(s.blocks(), scrolled, offset, rows, &mut decos));
    let theme = view.theme.clone();
    let lh = m.line_height;
    let rows_i = rows as i32;
    let row_y = |r: i32| origin.y + lh * r as f32;
    let left = grid.origin.x;
    let right = grid.origin.x + grid.size.width;
    let selected = view.selected_block;
    for (i, d) in decos.iter().enumerate() {
        let top = d.header.max(0);
        let bottom = d.end.min(rows_i);
        if bottom <= top {
            continue;
        }
        let rect = Bounds::new(point(left, row_y(top)), size(grid.size.width, lh * (bottom - top) as f32));
        if d.failed {
            bufs.block_fills.push((rect, theme.error, 0.08));
            bufs.block_lines.push((Bounds::new(point(bounds.origin.x, rect.origin.y), size(px(3.), rect.size.height)), theme.error, 1.0));
        }
        // Filete de 1 px sobre la cabecera (no sobre el primero de la pantalla).
        if d.header > 0 && i > 0 {
            bufs.block_lines.push((Bounds::new(point(left, row_y(d.header)), size(grid.size.width, px(1.))), theme.border, 0.8));
        }
        if selected == Some(d.id) {
            bufs.block_outline = Some(rect);
        }
        // Salida plegada: se tapa con el fondo y un rótulo.
        if d.collapsed && d.out_rows() > 0 && !d.running {
            let c0 = d.out_first.max(0);
            if c0 < bottom {
                bufs.block_covers.push(Bounds::new(point(left, row_y(c0)), size(grid.size.width, lh * (bottom - c0) as f32)));
                let sig = d.out_rows() as u64;
                let line = chip_line(view, d.id, CHIP_FOLD, sig, theme.muted, window, |_| {
                    bt_i18n::t!("block-collapsed", lines = d.out_rows() as i64)
                });
                bufs.chips.push(ChipPaint { bg: None, tint: 0.0, origin: point(left + m.cell_width, row_y(c0)), line });
            }
        }
        // Cápsula de estado a la derecha de la cabecera (fija arriba si la cabecera salió).
        if !d.running {
            let color = if d.failed { theme.error } else { theme.success };
            let line = chip_line(view, d.id, CHIP_STATUS, d.sig, color, window, |v| chip_text(v, d));
            let w = line.width + px(10.);
            let x = (right - w - px(4.)).max(left);
            let cb = Bounds::new(point(x, row_y(top)), size(w, lh));
            bufs.chips.push(ChipPaint { bg: Some(cb), tint: 0.0, origin: point(x + px(5.), row_y(top)), line });
            view.block_hits.push((cb, d.id));
        }
        // Botones para el ratón en el bloque seleccionado: copiar el bloque entero y guardarlo como nota.
        if selected == Some(d.id) {
            let mut x = if d.running { right - px(4.) } else { view.block_hits.last().map_or(right - px(4.), |(b, _)| b.origin.x) - px(6.) };
            for (kind, btn, key) in [(CHIP_NOTE, super::BlockBtn::Note, "block-btn-note"), (CHIP_COPY, super::BlockBtn::Copy, "block-btn-copy")] {
                let line = chip_line(view, d.id, kind, 0, theme.fg, window, |_| bt_i18n::t!(key));
                let w = line.width + px(10.);
                x = (x - w).max(left);
                let cb = Bounds::new(point(x, row_y(top)), size(w, lh));
                let tint = if view.hover_btn == Some(btn) { 0.55 } else { 0.18 };
                bufs.chips.push(ChipPaint { bg: Some(cb), tint, origin: point(x + px(5.), row_y(top)), line });
                view.block_btns.push((cb, btn));
                x -= px(4.);
            }
        }
    }
    // Poda: solo los bloques visibles conservan texto conformado.
    if view.chips.map.len() > 256 {
        let ids: std::collections::HashSet<_> = decos.iter().map(|d| d.id).collect();
        view.chips.map.retain(|(id, _), _| ids.contains(id));
    }
    if view.block_btns.is_empty() {
        view.hover_btn = None;
    }
    view.block_decos = decos;
}

/// Texto de la cápsula: rama, estado y duración.
fn chip_text(view: &TerminalView, d: &BlockDeco) -> String {
    let branch = view.session().with_blocks(|s| s.blocks().iter().find(|b| b.id == d.id).and_then(|b| b.git_branch.clone()));
    let mut out = String::new();
    if let Some(b) = branch {
        out.push_str("⎇ ");
        out.push_str(&b);
        out.push_str("  ");
    }
    match d.exit_code {
        Some(0) => out.push('✓'),
        Some(c) => out.push_str(&bt_i18n::t!("block-exit", code = c as i64)),
        None => out.push('✓'),
    }
    if let Some(dur) = d.duration {
        out.push_str("  ");
        out.push_str(&blocks::format_duration(dur));
    }
    out
}

/// Línea conformada de la caché (se rehace si cambia la huella).
fn chip_line(
    view: &mut TerminalView,
    id: bt_term::BlockId,
    kind: u8,
    sig: u64,
    color: u32,
    window: &mut Window,
    text: impl FnOnce(&TerminalView) -> String,
) -> ShapedLine {
    if let Some((s, line)) = view.chips.map.get(&(id, kind))
        && *s == sig
    {
        return line.clone();
    }
    let text = text(view);
    let run = TextRun {
        len: text.len(),
        font: view.fonts[0].clone(),
        color: rgb(color).into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let line = window.text_system().shape_line(SharedString::from(text), px(view.settings().font_size * 0.85), &[run], None);
    view.chips.map.insert((id, kind), (sig, line.clone()));
    line
}

fn layout_cursor(view: &mut TerminalView, origin: gpui::Point<Pixels>, m: Metrics, window: &mut Window) -> Option<CursorPaint> {
    let info = view.info?;
    if view.exited_code().is_some() {
        return None;
    }
    if view.editor_visible() {
        return None; // el cursor lo pinta el editor
    }
    let (row, col, shape, wide) = info.cursor?;
    // Con scroll en el historial el cursor queda fuera de la vista; con parpadeo, oculto a ratos.
    if view.blink_running() && !view.blink_on {
        return None;
    }
    let w = if wide { m.cell_width * 2. } else { m.cell_width };
    let bounds = Bounds::new(point(origin.x + m.cell_width * col as f32, origin.y + m.line_height * row as f32), size(w, m.line_height));
    let glyph = (shape == CursorShape::Block)
        .then(|| {
            let cell = view.snap.row(row).get(col).copied()?;
            if cell.c == ' ' || cell.has(BOX) {
                return None;
            }
            let run = TextRun {
                len: cell.c.len_utf8(),
                font: view.fonts[(cell.attrs & (BOLD | ITALIC)) as usize].clone(),
                color: rgb(cell.bg).into(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let mut buf = [0u8; 4];
            let s: &str = cell.c.encode_utf8(&mut buf);
            Some(window.text_system().shape_line(SharedString::from(s.to_owned()), px(view.settings().font_size), &[run], None))
        })
        .flatten();
    Some(CursorPaint { bounds, shape, glyph })
}

/// Pinta el texto del editor sobre la rejilla, desde la posición del cursor del PTY (tras el prompt).
fn layout_editor(view: &mut TerminalView, origin: gpui::Point<Pixels>, m: Metrics, window: &mut Window) -> Option<EditorPaint> {
    use unicode_width::UnicodeWidthStr;
    if !view.editor_visible() {
        view.ed.anchor = None;
        view.ed.cursor_cell = None;
        return None;
    }
    let active = view.editor_active();
    if active || view.ed.anchor.is_none() {
        let (r, c, _, _) = view.info?.cursor?;
        view.ed.anchor = Some((r, c));
    }
    let (row0, col0) = view.ed.anchor?;
    let cols = view.snap.cols;
    let mut rows = std::mem::take(&mut view.ed.rows);
    let text = view.ed.editor.text();
    let pos = bt_input::wrap::layout(text, view.ed.editor.cursor(), col0, cols, &mut rows);
    let sel = view.ed.editor.selection();
    // La sugerencia va bastante más tenue que el texto escrito (y que `muted`, que cumple AA):
    // debe notarse que no es texto ya introducido.
    let (fg, muted) = (rgb(view.palette.fg), rgb(bt_config::theme::mix(view.palette.fg, view.palette.bg, 0.6)));
    let font = view.fonts[0].clone();
    let fs = px(view.settings().font_size);
    let mut out = EditorPaint { covers: Vec::new(), sels: Vec::new(), lines: Vec::new(), cursor: None };
    let n = rows.len();
    for (i, r) in rows.iter().enumerate() {
        let y = origin.y + m.line_height * (row0 + i) as f32;
        let x = origin.x + m.cell_width * r.col0 as f32;
        out.covers.push(Bounds::new(point(x, y), size(m.cell_width * cols.saturating_sub(r.col0) as f32, m.line_height)));
        let seg = &text[r.start..r.end];
        if !seg.is_empty() {
            let mut runs: [Option<TextRun>; 3] = [None, None, None];
            let mk = |len: usize, color: gpui::Rgba| TextRun { len, font: font.clone(), color: color.into(), background_color: None, underline: None, strikethrough: None };
            match &view.ed.first_token {
                Some((tok, hl)) if tok.start >= r.start && tok.start < r.end && *hl != bt_complete::Highlight::Pending => {
                    let color = if *hl == bt_complete::Highlight::Valid { rgb(view.theme.success) } else { rgb(view.theme.error) };
                    let (a, b) = (tok.start - r.start, tok.end.min(r.end) - r.start);
                    if a > 0 {
                        runs[0] = Some(mk(a, fg));
                    }
                    runs[1] = Some(mk(b - a, color));
                    if b < seg.len() {
                        runs[2] = Some(mk(seg.len() - b, fg));
                    }
                }
                _ => runs[0] = Some(mk(seg.len(), fg)),
            }
            let runs: Vec<TextRun> = runs.into_iter().flatten().collect();
            out.lines.push((window.text_system().shape_line(SharedString::from(seg.to_owned()), fs, &runs, None), point(x, y)));
        }
        let (a, b) = (sel.start.max(r.start), sel.end.min(r.end));
        if a < b {
            let xa = x + m.cell_width * text[r.start..a].width() as f32;
            let xb = x + m.cell_width * text[r.start..b].width() as f32;
            out.sels.push(Bounds::new(point(xa, y), size(xb - xa, m.line_height)));
        }
        if i + 1 == n && active && view.ed.editor.at_end() {
            if let Some(g) = view.ed.ghost.as_deref().and_then(|g| g.lines().next()).filter(|g| !g.is_empty()) {
                let gx = x + m.cell_width * seg.width() as f32;
                let run = TextRun { len: g.len(), font: font.clone(), color: muted.into(), background_color: None, underline: None, strikethrough: None };
                out.lines.push((window.text_system().shape_line(SharedString::from(g.to_owned()), fs, &[run], None), point(gx, y)));
            }
        }
    }
    let (cr, cc) = (row0 + pos.row, pos.col);
    view.ed.cursor_cell = Some((cr, cc));
    if active && !(view.blink_running() && !view.blink_on) {
        out.cursor = Some(Bounds::new(point(origin.x + m.cell_width * cc as f32, origin.y + m.line_height * cr as f32), size(m.cell_width, m.line_height)));
    }
    view.ed.rows = rows;
    Some(out)
}
