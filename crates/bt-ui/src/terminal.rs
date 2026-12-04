//! Vista y elemento de terminal (§6.12).
//!
//! `prepaint` copia bajo el lock solo las celdas visibles a un snapshot propio. La conformación
//! del texto trabaja después, sin el lock, con una caché por fila indexada por el hash de la fila.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use bt_term::alacritty_terminal::grid::{Dimensions, Scroll};
use bt_term::alacritty_terminal::term::cell::Flags;
use bt_term::alacritty_terminal::term::color::Colors;
use bt_term::alacritty_terminal::term::TermMode;
use bt_term::alacritty_terminal::vte::ansi::{Color, CursorShape, NamedColor};
use bt_term::{marks, Reactor, SessionConfig, SessionEvent, SpawnOptions, TermSession, TermSize};
use futures::StreamExt;
use gpui::{
    fill, font, point, prelude::*, px, rgb, size, App, Bounds, ClipboardItem, Context, ElementId, Entity,
    EventEmitter, FocusHandle, Focusable, Font, FontStyle, FontWeight, GlobalElementId, Hsla, KeyDownEvent,
    LayoutId, Pixels, ScrollWheelEvent, ShapedLine, SharedString, Style, TextRun, UnderlineStyle, Window,
    StrikethroughStyle, div, relative, actions,
};

use crate::theme;

actions!(terminal, [Paste, Copy]);

pub const FONT_FAMILY: &str = "Menlo";
pub const FONT_SIZE: f32 = 15.0;
const LINE_HEIGHT: f32 = 1.05;
const PADDING: f32 = 8.0;

const BOLD: u8 = 1;
const ITALIC: u8 = 2;
const UNDERLINE: u8 = 4;
const STRIKE: u8 = 8;

#[derive(Clone, Copy, PartialEq, Eq)]
struct CellSnap {
    c: char,
    fg: u32,
    bg: u32,
    attrs: u8,
}

/// Una muestra de latencia en ns, relativa a la escritura en el PTY.
#[derive(Clone, Copy, Debug)]
pub struct LatencySample {
    pub echo_ns: u64,
    pub paint_ns: u64,
}

/// Contadores de frames para `ballesterm-bench`.
#[derive(Default)]
pub struct FrameStats {
    pub frames: AtomicU64,
    pub first_content_paint_ns: AtomicU64,
    pub last_paint_ns: AtomicU64,
    pub max_frame_gap_ns: AtomicU64,
    pub samples: Mutex<Vec<LatencySample>>,
}

pub enum TerminalEvent {
    TitleChanged,
    Exited,
}

#[derive(Clone, Copy, PartialEq)]
struct Metrics {
    cell_width: Pixels,
    line_height: Pixels,
}

#[derive(Default)]
struct FrameBufs {
    lines: Vec<ShapedLine>,
    bgs: Vec<(Bounds<Pixels>, u32)>,
}

pub struct TerminalView {
    session: TermSession,
    focus: FocusHandle,
    pub stats: Arc<FrameStats>,
    title: SharedString,
    exited: Option<Option<i32>>,
    // Estado de render reutilizado entre frames.
    cells: Vec<CellSnap>,
    row_hashes: Vec<u64>,
    cols: usize,
    rows: usize,
    mode: TermMode,
    cursor: Option<(usize, usize, CursorShape)>,
    cache: HashMap<u64, ShapedLine>,
    prev_cache: HashMap<u64, ShapedLine>,
    size: Option<TermSize>,
    metrics: Option<Metrics>,
    bufs: FrameBufs,
    fonts: [Font; 4],
    scroll_accum: f32,
}

impl EventEmitter<TerminalEvent> for TerminalView {}

impl TerminalView {
    /// Lanza el PTY y crea la vista. El spawn va fuera de `cx.new` para poder devolver el error.
    pub fn spawn<V: 'static>(reactor: &Reactor, spawn: SpawnOptions, window: &mut Window, cx: &mut Context<V>) -> std::io::Result<Entity<Self>> {
        let (tx, rx) = futures::channel::mpsc::unbounded::<SessionEvent>();
        let notifier: bt_term::Notifier = Arc::new(move |_, ev| {
            let _ = tx.unbounded_send(ev);
        });
        let initial = TermSize { cols: 80, rows: 24, cell_width: 9, cell_height: 18 };
        let session = TermSession::spawn(reactor, 1, SessionConfig { spawn, size: initial, scrollback: 5000 }, notifier)?;
        Ok(cx.new(|cx| Self::new(session, rx, window, cx)))
    }

    fn new(
        session: TermSession,
        mut rx: futures::channel::mpsc::UnboundedReceiver<SessionEvent>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.spawn_in(window, async move |this, cx| {
            while let Some(ev) = rx.next().await {
                let r = this.update_in(cx, |view, window, cx| match ev {
                    SessionEvent::Redraw => cx.notify(),
                    SessionEvent::Title(t) => {
                        view.title = t.into();
                        window.set_window_title(&view.title);
                        cx.emit(TerminalEvent::TitleChanged);
                    }
                    SessionEvent::ResetTitle => {
                        view.title = "".into();
                        cx.emit(TerminalEvent::TitleChanged);
                    }
                    SessionEvent::Bell => {}
                    SessionEvent::Exited(code) => {
                        view.exited = Some(code);
                        cx.emit(TerminalEvent::Exited);
                        cx.notify();
                    }
                });
                if r.is_err() {
                    break;
                }
            }
        })
        .detach();

        let base = font(FONT_FAMILY);
        let fonts = [
            base.clone(),
            Font { weight: FontWeight::BOLD, ..base.clone() },
            Font { style: FontStyle::Italic, ..base.clone() },
            Font { weight: FontWeight::BOLD, style: FontStyle::Italic, ..base },
        ];

        Self {
            session,
            focus: cx.focus_handle(),
            stats: Default::default(),
            title: "".into(),
            exited: None,
            cells: Vec::new(),
            row_hashes: Vec::new(),
            cols: 0,
            rows: 0,
            mode: TermMode::empty(),
            cursor: None,
            cache: HashMap::new(),
            prev_cache: HashMap::new(),
            size: None,
            metrics: None,
            bufs: FrameBufs::default(),
            fonts,
            scroll_accum: 0.0,
        }
    }

    pub fn session(&self) -> &TermSession {
        &self.session
    }

    pub fn title(&self) -> &SharedString {
        &self.title
    }

    fn metrics(&mut self, window: &mut Window) -> Metrics {
        if let Some(m) = self.metrics {
            return m;
        }
        let ts = window.text_system();
        let id = ts.resolve_font(&self.fonts[0]);
        let fs = px(FONT_SIZE);
        let cell_width = ts.advance(id, fs, 'm').map(|s| s.width).unwrap_or(px(FONT_SIZE * 0.6));
        let line_height = ((ts.ascent(id, fs) + ts.descent(id, fs).abs()) * LINE_HEIGHT).ceil();
        let m = Metrics { cell_width, line_height };
        self.metrics = Some(m);
        m
    }

    /// Copia las celdas visibles bajo el lock. Devuelve el `processed_seq` visto.
    fn snapshot(&mut self) -> u64 {
        self.session.begin_frame();
        let term = self.session.term().lock();
        let seq = self.session.marks().processed_seq.load(Ordering::Acquire);
        let cols = term.columns();
        let rows = term.screen_lines();
        self.cols = cols;
        self.rows = rows;
        self.mode = *term.mode();
        self.cells.clear();
        self.cells.resize(cols * rows, CellSnap { c: ' ', fg: theme::FG, bg: theme::BG, attrs: 0 });
        let content = term.renderable_content();
        let offset = content.display_offset as i32;
        let colors = content.colors;
        for item in content.display_iter {
            let line = (item.point.line.0 + offset) as usize;
            let col = item.point.column.0;
            if line >= rows || col >= cols {
                continue;
            }
            let cell = &*item;
            let flags = cell.flags;
            let mut fg = resolve(colors, cell.fg, flags, true);
            let mut bg = resolve(colors, cell.bg, flags, false);
            if flags.contains(Flags::INVERSE) {
                std::mem::swap(&mut fg, &mut bg);
            }
            let mut attrs = 0;
            if flags.intersects(Flags::BOLD) {
                attrs |= BOLD;
            }
            if flags.intersects(Flags::ITALIC) {
                attrs |= ITALIC;
            }
            if flags.intersects(Flags::ALL_UNDERLINES) {
                attrs |= UNDERLINE;
            }
            if flags.contains(Flags::STRIKEOUT) {
                attrs |= STRIKE;
            }
            let c = if flags.intersects(Flags::HIDDEN | Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) || cell.c == '\0' {
                ' '
            } else {
                cell.c
            };
            self.cells[line * cols + col] = CellSnap { c, fg, bg, attrs };
        }
        let cur = content.cursor;
        let cur_line = cur.point.line.0 + offset;
        self.cursor = (cur.shape != CursorShape::Hidden && cur_line >= 0 && (cur_line as usize) < rows)
            .then_some((cur_line as usize, cur.point.column.0, cur.shape));
        drop(term);

        self.row_hashes.clear();
        for r in 0..rows {
            self.row_hashes.push(hash_row(&self.cells[r * cols..(r + 1) * cols]));
        }
        seq
    }

    fn shape_rows(&mut self, m: Metrics, window: &mut Window) {
        std::mem::swap(&mut self.cache, &mut self.prev_cache);
        self.cache.clear();
        self.bufs.lines.clear();
        let fs = px(FONT_SIZE);
        let mut text = String::new();
        let mut runs: Vec<TextRun> = Vec::new();
        for r in 0..self.rows {
            let h = self.row_hashes[r];
            let line = match self.cache.get(&h).or_else(|| self.prev_cache.get(&h)) {
                Some(l) => l.clone(),
                None => {
                    let row = &self.cells[r * self.cols..(r + 1) * self.cols];
                    text.clear();
                    runs.clear();
                    for cell in row {
                        let start = text.len();
                        text.push(cell.c);
                        let len = text.len() - start;
                        match runs.last_mut() {
                            Some(run) if same_style(run, cell, &self.fonts) => run.len += len,
                            _ => runs.push(self.run_for(cell, len)),
                        }
                    }
                    window.text_system().shape_line(text.clone().into(), fs, &runs, Some(m.cell_width))
                }
            };
            self.cache.insert(h, line.clone());
            self.bufs.lines.push(line);
        }
    }

    fn run_for(&self, cell: &CellSnap, len: usize) -> TextRun {
        let color: Hsla = rgb(cell.fg).into();
        TextRun {
            len,
            font: self.fonts[(cell.attrs & (BOLD | ITALIC)) as usize].clone(),
            color,
            background_color: None,
            underline: (cell.attrs & UNDERLINE != 0).then(|| UnderlineStyle { color: Some(color), thickness: px(1.), wavy: false }),
            strikethrough: (cell.attrs & STRIKE != 0).then(|| StrikethroughStyle { color: Some(color), thickness: px(1.) }),
        }
    }

    fn layout_bgs(&mut self, origin: gpui::Point<Pixels>, m: Metrics) {
        self.bufs.bgs.clear();
        for r in 0..self.rows {
            let row = &self.cells[r * self.cols..(r + 1) * self.cols];
            let mut c = 0;
            while c < row.len() {
                let bg = row[c].bg;
                let start = c;
                while c < row.len() && row[c].bg == bg {
                    c += 1;
                }
                if bg != theme::BG {
                    let o = point(origin.x + m.cell_width * start as f32, origin.y + m.line_height * r as f32);
                    self.bufs.bgs.push((Bounds::new(o, size(m.cell_width * (c - start) as f32, m.line_height)), bg));
                }
            }
        }
    }

    fn on_key_down(&mut self, ev: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.exited.is_some() {
            return;
        }
        let app_cursor = self.mode.contains(TermMode::APP_CURSOR);
        if let Some(bytes) = key_to_bytes(&ev.keystroke, app_cursor) {
            self.scroll_to_bottom();
            self.session.write(&bytes);
            cx.stop_propagation();
        }
    }

    fn scroll_to_bottom(&mut self) {
        let mut term = self.session.term().lock();
        if term.grid().display_offset() != 0 {
            term.scroll_display(Scroll::Bottom);
        }
    }

    fn on_scroll(&mut self, ev: &ScrollWheelEvent, window: &mut Window, cx: &mut Context<Self>) {
        let m = self.metrics(window);
        self.scroll_accum += f32::from(ev.delta.pixel_delta(m.line_height).y) / f32::from(m.line_height);
        let lines = self.scroll_accum.trunc() as i32;
        if lines != 0 {
            self.scroll_accum -= lines as f32;
            self.session.term().lock().scroll_display(Scroll::Delta(lines));
            cx.notify();
        }
    }

    fn paste(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) else { return };
        if self.mode.contains(TermMode::BRACKETED_PASTE) {
            let clean = text.replace('\x1b', "");
            self.session.write(format!("\x1b[200~{clean}\x1b[201~").as_bytes());
        } else {
            self.session.write(text.replace("\r\n", "\r").replace('\n', "\r").as_bytes());
        }
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        // Selección con ratón: fase 1. De momento copia la pantalla visible.
        let text: String = (0..self.rows)
            .map(|r| self.cells[r * self.cols..(r + 1) * self.cols].iter().map(|c| c.c).collect::<String>().trim_end().to_owned())
            .collect::<Vec<_>>()
            .join("\n");
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }
}

impl Focusable for TerminalView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for TerminalView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("terminal")
            .key_context("Terminal")
            .track_focus(&self.focus)
            .size_full()
            .bg(rgb(theme::BG))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_scroll_wheel(cx.listener(Self::on_scroll))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::copy))
            .child(TerminalElement { view: cx.entity() })
            .when_some(self.exited, |d, code| {
                d.child(
                    div()
                        .absolute()
                        .bottom_2()
                        .left_2()
                        .text_color(rgb(theme::MUTED))
                        .child(format!("[Process exited {}]", code.map_or("?".into(), |c| c.to_string()))),
                )
            })
    }
}

struct TerminalElement {
    view: Entity<TerminalView>,
}

pub struct Prepaint {
    origin: gpui::Point<Pixels>,
    metrics: Metrics,
    seq: u64,
    bufs: FrameBufs,
    cursor: Option<(usize, usize, CursorShape)>,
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

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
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
        self.view.update(cx, |view, _| {
            let m = view.metrics(window);
            let pad = px(PADDING);
            let cols = (((bounds.size.width - pad * 2.) / m.cell_width).floor() as u16).max(2);
            let rows = (((bounds.size.height - pad * 2.) / m.line_height).floor() as u16).max(1);
            let new_size = TermSize {
                cols,
                rows,
                cell_width: f32::from(m.cell_width) as u16,
                cell_height: f32::from(m.line_height) as u16,
            };
            if view.size != Some(new_size) {
                view.size = Some(new_size);
                view.session.resize(new_size);
            }
            let seq = view.snapshot();
            let origin = point(bounds.origin.x + pad, bounds.origin.y + pad);
            view.shape_rows(m, window);
            view.layout_bgs(origin, m);
            Prepaint { origin, metrics: m, seq, bufs: std::mem::take(&mut view.bufs), cursor: view.cursor }
        })
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _: &mut (),
        pp: &mut Prepaint,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focused = self.view.read(cx).focus.is_focused(window);
        let m = pp.metrics;
        for (b, color) in &pp.bufs.bgs {
            window.paint_quad(fill(*b, rgb(*color)));
        }
        for (r, line) in pp.bufs.lines.iter().enumerate() {
            let o = point(pp.origin.x, pp.origin.y + m.line_height * r as f32);
            let _ = line.paint(o, m.line_height, window, cx);
        }
        if let Some((r, c, shape)) = pp.cursor {
            let o = point(pp.origin.x + m.cell_width * c as f32, pp.origin.y + m.line_height * r as f32);
            let color: Hsla = rgb(theme::CURSOR).into();
            let cell = Bounds::new(o, size(m.cell_width, m.line_height));
            let quad = match (shape, focused) {
                (CursorShape::Underline, _) => fill(Bounds::new(point(o.x, o.y + m.line_height - px(2.)), size(m.cell_width, px(2.))), color),
                (CursorShape::HollowBlock, _) | (CursorShape::Block, false) => gpui::outline(cell, color, gpui::BorderStyle::Solid),
                (CursorShape::Block, true) => fill(cell, color.opacity(0.6)),
                _ => fill(Bounds::new(o, size(px(2.), m.line_height)), color),
            };
            window.paint_quad(quad);
        }

        let bufs = std::mem::take(&mut pp.bufs);
        let seq = pp.seq;
        self.view.update(cx, |view, _| {
            view.bufs = bufs;
            if marks::enabled() {
                record_frame(view, seq);
            }
        });
    }
}

fn record_frame(view: &TerminalView, seq: u64) {
    let now = marks::now_ns();
    let s = &view.stats;
    s.frames.fetch_add(1, Ordering::Relaxed);
    let last = s.last_paint_ns.swap(now, Ordering::Relaxed);
    if last != 0 {
        s.max_frame_gap_ns.fetch_max(now - last, Ordering::Relaxed);
    }
    if seq > 0 && s.first_content_paint_ns.load(Ordering::Relaxed) == 0 {
        s.first_content_paint_ns.store(now, Ordering::Relaxed);
    }
    let mk = view.session.marks();
    let write_ns = mk.write_ns.load(Ordering::Relaxed);
    if write_ns != 0 && seq > mk.write_seq.load(Ordering::Relaxed) {
        mk.write_ns.store(0, Ordering::Relaxed);
        let echo = mk.echo_ns.load(Ordering::Relaxed).saturating_sub(write_ns);
        s.samples.lock().unwrap().push(LatencySample { echo_ns: echo, paint_ns: now - write_ns });
    }
}

fn same_style(run: &TextRun, cell: &CellSnap, fonts: &[Font; 4]) -> bool {
    run.color == rgb(cell.fg).into()
        && run.font == fonts[(cell.attrs & (BOLD | ITALIC)) as usize]
        && run.underline.is_some() == (cell.attrs & UNDERLINE != 0)
        && run.strikethrough.is_some() == (cell.attrs & STRIKE != 0)
}

fn hash_row(row: &[CellSnap]) -> u64 {
    // FxHash: suficiente para indexar la caché; las colisiones solo afectarían a una fila.
    const K: u64 = 0x517c_c1b7_2722_0a95;
    let mut h: u64 = row.len() as u64;
    for c in row {
        for v in [c.c as u64, c.fg as u64 | (c.attrs as u64) << 32, c.bg as u64] {
            h = (h.rotate_left(5) ^ v).wrapping_mul(K);
        }
    }
    h
}

fn resolve(colors: &Colors, color: Color, flags: Flags, fg: bool) -> u32 {
    let from_rgb = |c: bt_term::alacritty_terminal::vte::ansi::Rgb| (c.r as u32) << 16 | (c.g as u32) << 8 | c.b as u32;
    match color {
        Color::Spec(c) => from_rgb(c),
        Color::Indexed(i) => {
            let i = if fg && i < 8 && flags.contains(Flags::BOLD) { i + 8 } else { i };
            colors[i as usize].map(from_rgb).unwrap_or_else(|| theme::indexed(i))
        }
        Color::Named(n) => {
            if let Some(c) = colors[n] {
                return from_rgb(c);
            }
            match n {
                NamedColor::Foreground | NamedColor::BrightForeground => theme::FG,
                NamedColor::Background => theme::BG,
                NamedColor::Cursor => theme::CURSOR,
                NamedColor::DimForeground => theme::MUTED,
                n if (n as usize) < 16 => {
                    let i = n as usize;
                    theme::ANSI[if fg && i < 8 && flags.contains(Flags::BOLD) { i + 8 } else { i }]
                }
                n => {
                    // Dim*: versión normal del color.
                    let i = (n as usize).saturating_sub(NamedColor::DimBlack as usize);
                    theme::ANSI[i.min(7)]
                }
            }
        }
    }
}

/// Teclas → bytes (xterm). Las combinaciones con ⌘ se dejan a las acciones.
fn key_to_bytes(k: &gpui::Keystroke, app_cursor: bool) -> Option<Vec<u8>> {
    let m = k.modifiers;
    if m.platform {
        return None;
    }
    let csi = |final_: &str, app: &str| -> Vec<u8> {
        let mods = 1 + m.shift as u8 + 2 * m.alt as u8 + 4 * m.control as u8;
        if mods > 1 {
            format!("\x1b[1;{mods}{final_}").into_bytes()
        } else if app_cursor {
            format!("\x1bO{app}").into_bytes()
        } else {
            format!("\x1b[{final_}").into_bytes()
        }
    };
    let tilde = |n: u8| format!("\x1b[{n}~").into_bytes();
    let bytes = match k.key.as_str() {
        "enter" => b"\r".to_vec(),
        "backspace" if m.alt => b"\x1b\x7f".to_vec(),
        "backspace" => b"\x7f".to_vec(),
        "tab" if m.shift => b"\x1b[Z".to_vec(),
        "tab" => b"\t".to_vec(),
        "escape" => b"\x1b".to_vec(),
        "up" => csi("A", "A"),
        "down" => csi("B", "B"),
        "right" => csi("C", "C"),
        "left" => csi("D", "D"),
        "home" => csi("H", "H"),
        "end" => csi("F", "F"),
        "pageup" => tilde(5),
        "pagedown" => tilde(6),
        "delete" => tilde(3),
        "insert" => tilde(2),
        "f1" => b"\x1bOP".to_vec(),
        "f2" => b"\x1bOQ".to_vec(),
        "f3" => b"\x1bOR".to_vec(),
        "f4" => b"\x1bOS".to_vec(),
        "f5" => tilde(15),
        "f6" => tilde(17),
        "f7" => tilde(18),
        "f8" => tilde(19),
        "f9" => tilde(20),
        "f10" => tilde(21),
        "f11" => tilde(23),
        "f12" => tilde(24),
        "space" if m.control => vec![0],
        key if m.control && key.len() == 1 => {
            let b = key.as_bytes()[0].to_ascii_lowercase();
            let c = match b {
                b'a'..=b'z' => b & 0x1f,
                b'[' => 0x1b,
                b'\\' => 0x1c,
                b']' => 0x1d,
                b'^' | b'6' => 0x1e,
                b'_' | b'-' => 0x1f,
                b'@' | b'2' => 0,
                _ => return None,
            };
            if m.alt { vec![0x1b, c] } else { vec![c] }
        }
        "space" => b" ".to_vec(),
        _ => k.key_char.as_ref()?.as_bytes().to_vec(),
    };
    Some(bytes)
}
