//! Editor de texto multilínea de las notas (§3.7): texto plano con resaltado markdown, sin
//! funciones de IDE (decisión del SPEC §0/§11: «widgets propios, alcance mínimo»).
//!
//! Modelo: `bt_input::editor::Editor` (selección, palabras, undo, IME). Aquí solo está la vista:
//! ajuste de línea por píxeles con `shape_text`, cursor, selección, ratón, IME y desplazamiento.
//! El texto se forma una vez por (revisión, ancho): el resto de frames reutiliza el diseño. No hay
//! cursor parpadeante (ningún frame en reposo).

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

use bt_config::theme::Theme;
use bt_input::editor::Editor;
use bt_wiki::editing::{self, Md};
use gpui::{
    actions, fill, point, prelude::*, px, relative, rgb, size, AvailableSpace, Bounds, ClipboardItem, Context, CursorStyle, Element, ElementId, ElementInputHandler,
    Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable, Font, FontFeatures, FontStyle, FontWeight, GlobalElementId, Hsla, IntoElement, KeyBinding,
    LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, ScrollHandle, SharedString, Style, TextRun, UTF16Selection,
    UnderlineStyle, Window, WrappedLine, App, div,
};

use crate::settings::Settings;

actions!(
    note_editor,
    [
        Backspace, Delete, Left, Right, Up, Down, SelectLeft, SelectRight, SelectUp, SelectDown, WordLeft, WordRight, SelectWordLeft, SelectWordRight, LineStart,
        LineEnd, SelectLineStart, SelectLineEnd, DocStart, DocEnd, SelectDocStart, SelectDocEnd, PageUp, PageDown, SelectAll, Copy, Cut, Paste, Undo, Redo, Enter,
        Indent, Dedent, Save, ToggleEdit, ExitEdit, RunBlock
    ]
);

const CONTEXT: &str = "NoteEditor";
const FONT_SIZE: f32 = 13.;
const LINE_HEIGHT: f32 = 20.;
const MAX_WIDTH: f32 = 900.;

pub fn bind_keys(cx: &mut App) {
    let c = Some(CONTEXT);
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, c),
        KeyBinding::new("delete", Delete, c),
        KeyBinding::new("left", Left, c),
        KeyBinding::new("right", Right, c),
        KeyBinding::new("up", Up, c),
        KeyBinding::new("down", Down, c),
        KeyBinding::new("shift-left", SelectLeft, c),
        KeyBinding::new("shift-right", SelectRight, c),
        KeyBinding::new("shift-up", SelectUp, c),
        KeyBinding::new("shift-down", SelectDown, c),
        KeyBinding::new("alt-left", WordLeft, c),
        KeyBinding::new("alt-right", WordRight, c),
        KeyBinding::new("alt-shift-left", SelectWordLeft, c),
        KeyBinding::new("alt-shift-right", SelectWordRight, c),
        KeyBinding::new("home", LineStart, c),
        KeyBinding::new("cmd-left", LineStart, c),
        KeyBinding::new("ctrl-a", LineStart, c),
        KeyBinding::new("end", LineEnd, c),
        KeyBinding::new("cmd-right", LineEnd, c),
        KeyBinding::new("ctrl-e", LineEnd, c),
        KeyBinding::new("cmd-shift-left", SelectLineStart, c),
        KeyBinding::new("cmd-shift-right", SelectLineEnd, c),
        KeyBinding::new("cmd-up", DocStart, c),
        KeyBinding::new("cmd-down", DocEnd, c),
        KeyBinding::new("cmd-shift-up", SelectDocStart, c),
        KeyBinding::new("cmd-shift-down", SelectDocEnd, c),
        KeyBinding::new("pageup", PageUp, c),
        KeyBinding::new("pagedown", PageDown, c),
        KeyBinding::new("cmd-a", SelectAll, c),
        KeyBinding::new("cmd-c", Copy, c),
        KeyBinding::new("cmd-x", Cut, c),
        KeyBinding::new("cmd-v", Paste, c),
        KeyBinding::new("cmd-z", Undo, c),
        KeyBinding::new("cmd-shift-z", Redo, c),
        KeyBinding::new("enter", Enter, c),
        KeyBinding::new("tab", Indent, c),
        KeyBinding::new("shift-tab", Dedent, c),
        KeyBinding::new("cmd-s", Save, c),
        KeyBinding::new("escape", ExitEdit, c),
        KeyBinding::new("cmd-e", ToggleEdit, c),
        KeyBinding::new("cmd-enter", RunBlock, c),
    ]);
    cx.bind_keys([KeyBinding::new("cmd-e", ToggleEdit, Some("Note"))]);
}

pub enum EditorEvent {
    /// El texto cambió.
    Changed,
    /// `⌘S`: guardar ya.
    Save,
}

type MdRuns = Rc<Vec<(Range<usize>, Md)>>;

/// Diseño del texto para un ancho: una `WrappedLine` por línea lógica.
struct Laid {
    lines: Vec<WrappedLine>,
    /// Desplazamiento (bytes) donde empieza cada línea lógica.
    starts: Vec<usize>,
    /// Y del borde superior de cada línea lógica.
    tops: Vec<Pixels>,
    height: Pixels,
    width: Pixels,
}

struct LayoutKey {
    rev: u64,
    width: Pixels,
    marked: Option<Range<usize>>,
    laid: Rc<Laid>,
}

pub struct NoteEditor {
    focus: FocusHandle,
    ed: Editor,
    scroll: ScrollHandle,
    rev: u64,
    selecting: bool,
    /// Mantener el cursor a la vista en el próximo pintado.
    reveal: bool,
    /// Columna (x) que se conserva al subir y bajar por líneas de distinta longitud.
    sticky_x: Option<Pixels>,
    runs: Option<(u64, MdRuns)>,
    laid: Option<LayoutKey>,
    bounds: Option<Bounds<Pixels>>,
}

impl EventEmitter<EditorEvent> for NoteEditor {}

impl Focusable for NoteEditor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

fn mono(cx: &App) -> SharedString {
    Settings::get(cx).config.appearance.font_family.clone().into()
}

impl NoteEditor {
    pub fn new(text: &str, cx: &mut Context<Self>) -> Self {
        let mut ed = Editor::new();
        ed.set_text(text);
        ed.buffer_mut().move_to(0);
        Self { focus: cx.focus_handle(), ed, scroll: ScrollHandle::new(), rev: 0, selecting: false, reveal: false, sticky_x: None, runs: None, laid: None, bounds: None }
    }

    pub fn text(&self) -> &str {
        self.ed.text()
    }

    /// Sustituye todo el texto (recarga desde disco) conservando el cursor lo más cerca posible.
    pub fn set_text(&mut self, text: &str, cx: &mut Context<Self>) {
        let cursor = self.ed.cursor().min(text.len());
        self.ed.set_text(text);
        let mut c = cursor;
        while !text.is_char_boundary(c) {
            c -= 1;
        }
        self.ed.buffer_mut().move_to(c);
        self.rev += 1;
        cx.notify();
    }

    /// Inserta texto en el cursor como si se tecleara (bench y pruebas).
    pub fn type_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.edit(cx, |e| e.buffer_mut().replace(None, text));
    }

    pub fn cursor(&self) -> usize {
        self.ed.cursor()
    }

    pub fn focus(&self) -> &FocusHandle {
        &self.focus
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        self.rev += 1;
        self.reveal = true;
        self.sticky_x = None;
        cx.emit(EditorEvent::Changed);
        cx.notify();
    }

    fn moved(&mut self, keep_x: bool, cx: &mut Context<Self>) {
        self.reveal = true;
        if !keep_x {
            self.sticky_x = None;
        }
        cx.notify();
    }

    // --- Diseño ---------------------------------------------------------------------------------

    fn md_runs(&mut self) -> Rc<Vec<(Range<usize>, Md)>> {
        if let Some((rev, r)) = &self.runs
            && *rev == self.rev
        {
            return r.clone();
        }
        let r = Rc::new(editing::markdown_runs(self.ed.text()));
        self.runs = Some((self.rev, r.clone()));
        r
    }

    fn text_runs(&mut self, font_family: &SharedString, th: &Theme) -> Vec<TextRun> {
        let md = self.md_runs();
        let text = self.ed.text();
        let marked = self.ed.buffer().marked();
        let mut cuts = vec![0, text.len()];
        for (r, _) in md.iter() {
            cuts.extend([r.start, r.end]);
        }
        if let Some(m) = &marked {
            cuts.extend([m.start, m.end]);
        }
        cuts.sort_unstable();
        cuts.dedup();
        let font = |weight, style| Font { family: font_family.clone(), features: FontFeatures::default(), fallbacks: None, weight, style };
        let color = |c: u32| Hsla::from(rgb(c));
        let mut out = Vec::with_capacity(cuts.len());
        for w in cuts.windows(2) {
            let (a, b) = (w[0], w[1]);
            if a == b || b > text.len() {
                continue;
            }
            let kind = {
                let i = md.partition_point(|(r, _)| r.end <= a);
                md.get(i).filter(|(r, _)| r.start <= a && b <= r.end).map(|(_, k)| *k)
            };
            let mut run = TextRun { len: b - a, font: font(FontWeight::NORMAL, FontStyle::Normal), color: color(th.fg), background_color: None, underline: None, strikethrough: None };
            match kind {
                Some(Md::Meta) | Some(Md::Fence) | Some(Md::Rule) => run.color = color(th.muted),
                Some(Md::Heading) => {
                    run.color = color(th.accent);
                    run.font = font(FontWeight::BOLD, FontStyle::Normal);
                }
                Some(Md::Code) => run.background_color = Some(color(th.code_bg)),
                Some(Md::Quote) => {
                    run.color = color(th.muted);
                    run.font = font(FontWeight::NORMAL, FontStyle::Italic);
                }
                Some(Md::ListMarker) => {
                    run.color = color(th.accent);
                    run.font = font(FontWeight::BOLD, FontStyle::Normal);
                }
                Some(Md::InlineCode) => {
                    run.color = color(th.warning);
                    run.background_color = Some(color(th.code_bg));
                }
                Some(Md::Link) => run.color = color(th.accent),
                Some(Md::Param) => {
                    run.color = color(th.accent);
                    run.background_color = Some(color(th.surface_hover));
                    run.font = font(FontWeight::BOLD, FontStyle::Normal);
                }
                None => {}
            }
            if marked.as_ref().is_some_and(|m| a >= m.start && b <= m.end) {
                run.underline = Some(UnderlineStyle { color: Some(run.color), thickness: px(1.), wavy: false });
            }
            out.push(run);
        }
        out
    }

    /// Diseño del texto para `width` (se reutiliza mientras no cambien texto, ancho ni IME).
    fn layout_for(&mut self, width: Pixels, window: &mut Window, cx: &App) -> Rc<Laid> {
        let marked = self.ed.buffer().marked();
        if let Some(k) = &self.laid
            && k.rev == self.rev
            && k.width == width
            && k.marked == marked
        {
            return k.laid.clone();
        }
        let th = Settings::get(cx).theme.clone();
        let family = mono(cx);
        let runs = self.text_runs(&family, &th);
        let line_h = px(LINE_HEIGHT);
        let text: SharedString = self.ed.text().to_owned().into();
        let lines = window.text_system().shape_text(text, px(FONT_SIZE), &runs, Some(width), None).map(|l| l.into_vec()).unwrap_or_default();
        let (mut starts, mut tops, mut y, mut at) = (Vec::with_capacity(lines.len()), Vec::with_capacity(lines.len()), px(0.), 0usize);
        for l in &lines {
            starts.push(at);
            tops.push(y);
            at += l.len() + 1;
            y += l.size(line_h).height;
        }
        let laid = Rc::new(Laid { lines, starts, tops, height: y.max(line_h), width });
        self.laid = Some(LayoutKey { rev: self.rev, width, marked, laid: laid.clone() });
        laid
    }

    fn line_h() -> Pixels {
        px(LINE_HEIGHT)
    }

    /// Posición del desplazamiento `index` relativa al origen del texto.
    fn point_for(laid: &Laid, index: usize) -> Point<Pixels> {
        let ix = laid.starts.partition_point(|s| *s <= index).saturating_sub(1);
        let Some(line) = laid.lines.get(ix) else { return point(px(0.), px(0.)) };
        let p = line.position_for_index(index - laid.starts[ix], Self::line_h()).unwrap_or_default();
        point(p.x, laid.tops[ix] + p.y)
    }

    /// Desplazamiento más cercano a `p` (relativa al origen del texto).
    fn index_for(laid: &Laid, p: Point<Pixels>) -> usize {
        if laid.lines.is_empty() {
            return 0;
        }
        let ix = laid.tops.partition_point(|t| *t <= p.y).saturating_sub(1);
        let local = point(p.x, (p.y - laid.tops[ix]).max(px(0.)));
        let i = match laid.lines[ix].closest_index_for_position(local, Self::line_h()) {
            Ok(i) | Err(i) => i,
        };
        laid.starts[ix] + i.min(laid.lines[ix].len())
    }

    fn laid_now(&self) -> Option<Rc<Laid>> {
        self.laid.as_ref().map(|k| k.laid.clone())
    }

    // --- Acciones -------------------------------------------------------------------------------

    fn edit(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Editor)) {
        f(&mut self.ed);
        self.changed(cx);
    }

    fn nav(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Editor)) {
        f(&mut self.ed);
        self.moved(false, cx);
    }

    fn vertical(&mut self, lines: f32, select: bool, cx: &mut Context<Self>) {
        let Some(laid) = self.laid_now() else { return };
        let cur = Self::point_for(&laid, self.ed.cursor());
        let x = *self.sticky_x.get_or_insert(cur.x);
        let target = Self::index_for(&laid, point(x, cur.y + Self::line_h() * lines + Self::line_h() * 0.5));
        let at_edge = (lines < 0.0 && cur.y < Self::line_h()) || (lines > 0.0 && cur.y + Self::line_h() >= laid.height);
        let to = if at_edge { if lines < 0.0 { 0 } else { self.ed.text().len() } } else { target };
        if select {
            self.ed.buffer_mut().select_to(to);
        } else {
            self.ed.buffer_mut().move_to(to);
        }
        self.moved(true, cx);
    }

    fn do_enter(&mut self, _: &Enter, _: &mut Window, cx: &mut Context<Self>) {
        // Con selección, primero se borra; después se continúa la lista si procede.
        if !self.ed.buffer().selection().is_empty() {
            self.ed.buffer_mut().replace(None, "");
        }
        let e = editing::enter(self.ed.text(), self.ed.cursor());
        self.ed.buffer_mut().replace(Some(e.range), &e.insert);
        self.ed.buffer_mut().move_to(e.cursor);
        self.changed(cx);
    }

    fn do_indent(&mut self, _: &Indent, _: &mut Window, cx: &mut Context<Self>) {
        let e = editing::indent(self.ed.text(), self.ed.buffer().selection());
        self.ed.buffer_mut().replace(Some(e.range), &e.insert);
        self.ed.buffer_mut().move_to(e.cursor);
        self.changed(cx);
    }

    fn do_dedent(&mut self, _: &Dedent, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(e) = editing::dedent(self.ed.text(), self.ed.buffer().selection()) {
            self.ed.buffer_mut().replace(Some(e.range), &e.insert);
            self.ed.buffer_mut().move_to(e.cursor);
            self.changed(cx);
        }
    }

    fn do_copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if !self.ed.buffer().selection().is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(self.ed.buffer().selected_text().to_owned()));
        }
    }

    fn do_cut(&mut self, a: &Copy, w: &mut Window, cx: &mut Context<Self>) {
        self.do_copy(a, w, cx);
        if !self.ed.buffer().selection().is_empty() {
            self.edit(cx, |e| e.buffer_mut().replace(None, ""));
        }
    }

    fn do_paste(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
            let text = text.replace("\r\n", "\n").replace('\r', "\n");
            self.edit(cx, |e| e.buffer_mut().replace(None, &text));
        }
    }

    fn page(&mut self, down: bool, select: bool, cx: &mut Context<Self>) {
        let h = f32::from(self.scroll.bounds().size.height).max(200.);
        let lines = (h / LINE_HEIGHT - 1.).floor().max(1.);
        self.vertical(if down { lines } else { -lines }, select, cx);
    }

    // --- Ratón ----------------------------------------------------------------------------------

    fn index_at(&self, pos: Point<Pixels>) -> usize {
        let (Some(b), Some(laid)) = (self.bounds, self.laid_now()) else { return 0 };
        Self::index_for(&laid, pos - b.origin)
    }

    fn on_mouse_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus);
        self.selecting = true;
        let i = self.index_at(ev.position);
        let text = self.ed.text();
        match ev.click_count {
            2 => {
                // Palabra bajo el cursor.
                let is_word = |c: char| c.is_alphanumeric() || c == '_';
                let a = text[..i].char_indices().rev().take_while(|(_, c)| is_word(*c)).last().map_or(i, |(k, _)| k);
                let b = text[i..].char_indices().take_while(|(_, c)| is_word(*c)).last().map_or(i, |(k, c)| i + k + c.len_utf8());
                self.ed.buffer_mut().move_to(a);
                self.ed.buffer_mut().select_to(b);
            }
            n if n >= 3 => {
                let a = text[..i].rfind('\n').map_or(0, |k| k + 1);
                let b = text[i..].find('\n').map_or(text.len(), |k| i + k);
                self.ed.buffer_mut().move_to(a);
                self.ed.buffer_mut().select_to(b);
            }
            _ if ev.modifiers.shift => self.ed.buffer_mut().select_to(i),
            _ => self.ed.buffer_mut().move_to(i),
        }
        self.moved(false, cx);
    }

    fn on_mouse_move(&mut self, ev: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.selecting {
            let i = self.index_at(ev.position);
            self.ed.buffer_mut().select_to(i);
            self.moved(false, cx);
        }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.selecting = false;
    }

    fn utf16(&self, r: &Range<usize>) -> Range<usize> {
        self.ed.buffer().offset_to_utf16(r.start)..self.ed.buffer().offset_to_utf16(r.end)
    }

    fn utf8(&self, r: &Range<usize>) -> Range<usize> {
        self.ed.buffer().offset_from_utf16(r.start)..self.ed.buffer().offset_from_utf16(r.end)
    }
}

impl EntityInputHandler for NoteEditor {
    fn text_for_range(&mut self, r: Range<usize>, actual: &mut Option<Range<usize>>, _: &mut Window, _: &mut Context<Self>) -> Option<String> {
        let r = self.utf8(&r);
        actual.replace(self.utf16(&r));
        Some(self.ed.text()[r].to_owned())
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        Some(UTF16Selection { range: self.utf16(&self.ed.buffer().selection()), reversed: self.ed.buffer().is_reversed() })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.ed.buffer().marked().map(|r| self.utf16(&r))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.ed.buffer_mut().unmark();
        cx.notify();
    }

    fn replace_text_in_range(&mut self, r: Option<Range<usize>>, text: &str, _: &mut Window, cx: &mut Context<Self>) {
        let r = r.map(|r| self.utf8(&r));
        self.edit(cx, |e| e.buffer_mut().replace(r, text));
    }

    fn replace_and_mark_text_in_range(&mut self, r: Option<Range<usize>>, text: &str, sel: Option<Range<usize>>, _: &mut Window, cx: &mut Context<Self>) {
        let r = r.map(|r| self.utf8(&r));
        // `sel` es UTF-16 relativo al texto nuevo.
        let sel = sel.map(|s| {
            let to8 = |u: usize| {
                text.char_indices()
                    .scan(0, |n, (i, c)| {
                        let cur = *n;
                        *n += c.len_utf16();
                        Some((i, cur))
                    })
                    .find(|&(_, u16)| u16 >= u)
                    .map_or(text.len(), |(i, _)| i)
            };
            to8(s.start)..to8(s.end)
        });
        self.edit(cx, |e| e.buffer_mut().replace_and_mark(r, text, sel));
    }

    fn bounds_for_range(&mut self, r: Range<usize>, bounds: Bounds<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        let laid = self.laid_now()?;
        let r = self.utf8(&r);
        let (a, b) = (Self::point_for(&laid, r.start), Self::point_for(&laid, r.end));
        Some(Bounds::from_corners(bounds.origin + a, bounds.origin + point(b.x.max(a.x + px(1.)), b.y + Self::line_h())))
    }

    fn character_index_for_point(&mut self, p: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        let i = self.index_at(p);
        Some(self.ed.buffer().offset_to_utf16(i))
    }
}

impl Render for NoteEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let th = Settings::get(cx).theme.clone();
        let _ = window;
        div()
            .id("note-editor")
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .cursor(CursorStyle::IBeam)
            .size_full()
            .bg(rgb(th.bg))
            .on_action(cx.listener(|e, _: &Backspace, _, cx| e.edit(cx, |ed| ed.backspace())))
            .on_action(cx.listener(|e, _: &Delete, _, cx| e.edit(cx, |ed| ed.delete())))
            .on_action(cx.listener(|e, _: &Left, _, cx| e.nav(cx, |ed| ed.left())))
            .on_action(cx.listener(|e, _: &Right, _, cx| e.nav(cx, |ed| ed.right())))
            .on_action(cx.listener(|e, _: &SelectLeft, _, cx| e.nav(cx, |ed| ed.select_left())))
            .on_action(cx.listener(|e, _: &SelectRight, _, cx| e.nav(cx, |ed| ed.select_right())))
            .on_action(cx.listener(|e, _: &Up, _, cx| e.vertical(-1., false, cx)))
            .on_action(cx.listener(|e, _: &Down, _, cx| e.vertical(1., false, cx)))
            .on_action(cx.listener(|e, _: &SelectUp, _, cx| e.vertical(-1., true, cx)))
            .on_action(cx.listener(|e, _: &SelectDown, _, cx| e.vertical(1., true, cx)))
            .on_action(cx.listener(|e, _: &WordLeft, _, cx| e.nav(cx, |ed| ed.word_left())))
            .on_action(cx.listener(|e, _: &WordRight, _, cx| e.nav(cx, |ed| ed.word_right())))
            .on_action(cx.listener(|e, _: &SelectWordLeft, _, cx| e.nav(cx, |ed| ed.select_word_left())))
            .on_action(cx.listener(|e, _: &SelectWordRight, _, cx| e.nav(cx, |ed| ed.select_word_right())))
            .on_action(cx.listener(|e, _: &LineStart, _, cx| e.nav(cx, |ed| ed.home())))
            .on_action(cx.listener(|e, _: &LineEnd, _, cx| e.nav(cx, |ed| ed.end())))
            .on_action(cx.listener(|e, _: &SelectLineStart, _, cx| e.nav(cx, |ed| ed.select_home())))
            .on_action(cx.listener(|e, _: &SelectLineEnd, _, cx| e.nav(cx, |ed| ed.select_end())))
            .on_action(cx.listener(|e, _: &DocStart, _, cx| e.nav(cx, |ed| ed.buffer_mut().move_to(0))))
            .on_action(cx.listener(|e, _: &DocEnd, _, cx| e.nav(cx, |ed| ed.buffer_mut().move_to(usize::MAX))))
            .on_action(cx.listener(|e, _: &SelectDocStart, _, cx| e.nav(cx, |ed| ed.buffer_mut().select_to(0))))
            .on_action(cx.listener(|e, _: &SelectDocEnd, _, cx| e.nav(cx, |ed| ed.buffer_mut().select_to(usize::MAX))))
            .on_action(cx.listener(|e, _: &PageUp, _, cx| e.page(false, false, cx)))
            .on_action(cx.listener(|e, _: &PageDown, _, cx| e.page(true, false, cx)))
            .on_action(cx.listener(|e, _: &SelectAll, _, cx| e.nav(cx, |ed| ed.select_all())))
            .on_action(cx.listener(Self::do_copy))
            .on_action(cx.listener(|e, _: &Cut, w, cx| e.do_cut(&Copy, w, cx)))
            .on_action(cx.listener(Self::do_paste))
            .on_action(cx.listener(|e, _: &Undo, _, cx| e.edit(cx, |ed| ed.undo())))
            .on_action(cx.listener(|e, _: &Redo, _, cx| e.edit(cx, |ed| ed.redo())))
            .on_action(cx.listener(Self::do_enter))
            .on_action(cx.listener(Self::do_indent))
            .on_action(cx.listener(Self::do_dedent))
            .on_action(cx.listener(|_, _: &Save, _, cx| cx.emit(EditorEvent::Save)))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .child(
                div()
                    .id("note-editor-scroll")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .child(div().w_full().max_w(px(MAX_WIDTH)).mx_auto().px_4().py_3().child(AreaElement { ed: cx.entity() })),
            )
    }
}

// --- Elemento ---------------------------------------------------------------------------------------

struct AreaElement {
    ed: Entity<NoteEditor>,
}

struct Prepaint {
    laid: Rc<Laid>,
    selection: Vec<gpui::PaintQuad>,
    cursor: Option<gpui::PaintQuad>,
}

impl IntoElement for AreaElement {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}

impl Element for AreaElement {
    type RequestLayoutState = Rc<RefCell<Option<Rc<Laid>>>>;
    type PrepaintState = Prepaint;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&gpui::InspectorElementId>, window: &mut Window, _cx: &mut App) -> (LayoutId, Self::RequestLayoutState) {
        let slot: Rc<RefCell<Option<Rc<Laid>>>> = Rc::default();
        let (ed, out) = (self.ed.clone(), slot.clone());
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        let id = window.request_measured_layout(style, move |known, available, window, cx| {
            let width = known.width.or(match available.width {
                AvailableSpace::Definite(w) => Some(w),
                _ => None,
            });
            let width = width.unwrap_or(px(600.));
            let laid = ed.update(cx, |e, cx| e.layout_for(width, window, cx));
            let h = laid.height;
            *out.borrow_mut() = Some(laid);
            size(width, h)
        });
        (id, slot)
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&gpui::InspectorElementId>, bounds: Bounds<Pixels>, slot: &mut Self::RequestLayoutState, window: &mut Window, cx: &mut App) -> Prepaint {
        let th = Settings::get(cx).theme.clone();
        let laid = match slot.borrow().clone() {
            Some(l) if l.width == bounds.size.width => l,
            // El ancho final puede diferir del medido (p. ej. barra de desplazamiento): se rehace.
            _ => self.ed.update(cx, |e, cx| e.layout_for(bounds.size.width, window, cx)),
        };
        let line_h = NoteEditor::line_h();
        let (sel, cursor_ix, reveal, focused) = {
            let e = self.ed.read(cx);
            (e.ed.buffer().selection(), e.ed.cursor(), e.reveal, e.focus.is_focused(window))
        };
        // Selección: un rectángulo por fila visual.
        let mut quads = Vec::new();
        if !sel.is_empty() {
            let color = Hsla::from(rgb(th.accent)).opacity(0.35);
            for (i, line) in laid.lines.iter().enumerate() {
                let (start, end) = (laid.starts[i], laid.starts[i] + line.len());
                if sel.end < start || sel.start > end {
                    continue;
                }
                let (a, b) = (sel.start.max(start) - start, sel.end.min(end) - start);
                let rows = row_ranges(line);
                for (r, range) in rows.iter().enumerate() {
                    let last = r + 1 == rows.len();
                    let (ra, rb) = (a.max(range.start), b.min(range.end));
                    // La fila contiene parte de la selección (o el salto de línea final está seleccionado).
                    let newline_selected = last && sel.end > end;
                    if ra > rb || (ra == rb && !newline_selected) || (ra == rb && ra < range.start) {
                        continue;
                    }
                    let y = laid.tops[i] + line_h * r as f32;
                    let x0 = line.position_for_index(ra, line_h).map_or(px(0.), |p| p.x);
                    let x1 = if newline_selected { laid.width } else { line.position_for_index(rb, line_h).map_or(px(0.), |p| p.x) };
                    let x1 = if newline_selected { x1 } else { x1.max(x0) };
                    if x1 > x0 || newline_selected {
                        quads.push(fill(Bounds::new(bounds.origin + point(x0, y), size((x1 - x0).max(px(4.)), line_h)), color));
                    }
                }
            }
        }
        let cur_pt = NoteEditor::point_for(&laid, cursor_ix);
        let cursor = (sel.is_empty() && focused).then(|| fill(Bounds::new(bounds.origin + cur_pt, size(px(2.), line_h)), rgb(th.cursor)));
        // Mantener el cursor a la vista: se ajusta el desplazamiento y se pide otro frame.
        if reveal {
            let (scroll, view) = self.ed.read_with(cx, |e, _| (e.scroll.clone(), e.scroll.bounds()));
            let top = bounds.origin.y + cur_pt.y;
            let bottom = top + line_h;
            let margin = px(24.);
            let mut off = scroll.offset();
            if top < view.top() + margin {
                off.y += view.top() + margin - top;
            } else if bottom > view.bottom() - margin {
                off.y -= bottom - (view.bottom() - margin);
            }
            let changed = off != scroll.offset();
            if changed {
                scroll.set_offset(off);
            }
            self.ed.update(cx, |e, cx| {
                e.reveal = false;
                if changed {
                    cx.notify();
                }
            });
        }
        Prepaint { laid, selection: quads, cursor }
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&gpui::InspectorElementId>, bounds: Bounds<Pixels>, _: &mut Self::RequestLayoutState, pp: &mut Prepaint, window: &mut Window, cx: &mut App) {
        let focus = self.ed.read(cx).focus.clone();
        window.handle_input(&focus, ElementInputHandler::new(bounds, self.ed.clone()), cx);
        for q in pp.selection.drain(..) {
            window.paint_quad(q);
        }
        let line_h = NoteEditor::line_h();
        for (i, line) in pp.laid.lines.iter().enumerate() {
            let origin = bounds.origin + point(px(0.), pp.laid.tops[i]);
            // Los fondos (código) van detrás del texto.
            let _ = line.paint_background(origin, line_h, gpui::TextAlign::Left, Some(bounds), window, cx);
            let _ = line.paint(origin, line_h, gpui::TextAlign::Left, Some(bounds), window, cx);
        }
        if let Some(c) = pp.cursor.take() {
            window.paint_quad(c);
        }
        self.ed.update(cx, |e, _| e.bounds = Some(bounds));
    }
}

/// Rango de desplazamientos (dentro de la línea) de cada fila visual de una línea ajustada.
fn row_ranges(line: &WrappedLine) -> Vec<Range<usize>> {
    let mut starts = vec![0];
    for b in line.wrap_boundaries() {
        if let Some(g) = line.runs().get(b.run_ix).and_then(|r| r.glyphs.get(b.glyph_ix)) {
            starts.push(g.index);
        }
    }
    let mut out = Vec::with_capacity(starts.len());
    for (i, s) in starts.iter().enumerate() {
        out.push(*s..starts.get(i + 1).copied().unwrap_or(line.len()));
    }
    out
}
