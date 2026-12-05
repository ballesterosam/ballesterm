//! Campo de texto de una línea sobre el modelo de `bt-input`, con soporte de IME.

use std::ops::Range;

use bt_input::LineBuffer;
use gpui::{
    actions, div, fill, point, prelude::*, px, relative, rgb, size, App, Bounds, ClipboardItem, Context,
    CursorStyle, ElementId, ElementInputHandler, Entity, EntityInputHandler, EventEmitter, FocusHandle,
    Focusable, GlobalElementId, Hsla, KeyBinding, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, PaintQuad, Pixels, Point, ShapedLine, SharedString, Style, TextRun, UTF16Selection,
    UnderlineStyle, Window,
};

use crate::theme;

actions!(
    text_input,
    [Backspace, Delete, Left, Right, SelectLeft, SelectRight, SelectAll, Home, End, Paste, Cut, Copy, Undo, Redo, Submit, Cancel]
);

const CONTEXT: &str = "TextInput";

pub fn bind_keys(cx: &mut App) {
    let c = Some(CONTEXT);
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, c),
        KeyBinding::new("delete", Delete, c),
        KeyBinding::new("left", Left, c),
        KeyBinding::new("right", Right, c),
        KeyBinding::new("shift-left", SelectLeft, c),
        KeyBinding::new("shift-right", SelectRight, c),
        KeyBinding::new("cmd-a", SelectAll, c),
        KeyBinding::new("cmd-v", Paste, c),
        KeyBinding::new("cmd-c", Copy, c),
        KeyBinding::new("cmd-x", Cut, c),
        KeyBinding::new("cmd-z", Undo, c),
        KeyBinding::new("cmd-shift-z", Redo, c),
        KeyBinding::new("home", Home, c),
        KeyBinding::new("cmd-left", Home, c),
        KeyBinding::new("end", End, c),
        KeyBinding::new("cmd-right", End, c),
        KeyBinding::new("enter", Submit, c),
        KeyBinding::new("escape", Cancel, c),
    ]);
}

pub enum InputEvent {
    Submit(String),
    Cancel,
    /// El texto cambió (no el cursor ni la selección).
    Changed,
}

pub struct TextInput {
    focus: FocusHandle,
    buf: LineBuffer,
    placeholder: SharedString,
    last_layout: Option<ShapedLine>,
    last_bounds: Option<Bounds<Pixels>>,
    selecting: bool,
}

impl EventEmitter<InputEvent> for TextInput {}

impl TextInput {
    pub fn new(placeholder: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle(),
            buf: LineBuffer::new(),
            placeholder: placeholder.into(),
            last_layout: None,
            last_bounds: None,
            selecting: false,
        }
    }

    pub fn text(&self) -> &str {
        self.buf.text()
    }

    /// Sustituye el contenido y lo deja seleccionado (renombrar).
    pub fn set_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.buf.take();
        self.buf.replace(None, text);
        self.buf.select_all();
        cx.notify();
    }

    fn cancel(&mut self, _: &Cancel, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(InputEvent::Cancel);
    }

    fn edit(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut LineBuffer)) {
        let before = self.buf.text().len();
        let before_text = (before <= 4096).then(|| self.buf.text().to_owned());
        f(&mut self.buf);
        let changed = match before_text {
            Some(t) => t != self.buf.text(),
            None => true,
        };
        if changed {
            cx.emit(InputEvent::Changed);
        }
        cx.notify();
    }

    fn backspace(&mut self, _: &Backspace, _: &mut Window, cx: &mut Context<Self>) {
        self.edit(cx, LineBuffer::backspace)
    }
    fn delete(&mut self, _: &Delete, _: &mut Window, cx: &mut Context<Self>) {
        self.edit(cx, LineBuffer::delete)
    }
    fn left(&mut self, _: &Left, _: &mut Window, cx: &mut Context<Self>) {
        self.edit(cx, LineBuffer::left)
    }
    fn right(&mut self, _: &Right, _: &mut Window, cx: &mut Context<Self>) {
        self.edit(cx, LineBuffer::right)
    }
    fn select_left(&mut self, _: &SelectLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.edit(cx, LineBuffer::select_left)
    }
    fn select_right(&mut self, _: &SelectRight, _: &mut Window, cx: &mut Context<Self>) {
        self.edit(cx, LineBuffer::select_right)
    }
    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.edit(cx, LineBuffer::select_all)
    }
    fn home(&mut self, _: &Home, _: &mut Window, cx: &mut Context<Self>) {
        self.edit(cx, |b| b.move_to(0))
    }
    fn end(&mut self, _: &End, _: &mut Window, cx: &mut Context<Self>) {
        self.edit(cx, |b| b.move_to(usize::MAX))
    }
    fn undo(&mut self, _: &Undo, _: &mut Window, cx: &mut Context<Self>) {
        self.edit(cx, LineBuffer::undo)
    }
    fn redo(&mut self, _: &Redo, _: &mut Window, cx: &mut Context<Self>) {
        self.edit(cx, LineBuffer::redo)
    }
    fn paste(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
            self.edit(cx, |b| b.replace(None, &text.replace('\n', " ")));
        }
    }
    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if !self.buf.selection().is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(self.buf.selected_text().to_owned()));
        }
    }
    fn cut(&mut self, _: &Cut, w: &mut Window, cx: &mut Context<Self>) {
        self.copy(&Copy, w, cx);
        self.edit(cx, |b| b.replace(None, ""));
    }
    fn submit(&mut self, _: &Submit, _: &mut Window, cx: &mut Context<Self>) {
        let text = self.buf.take();
        cx.emit(InputEvent::Submit(text));
        cx.notify();
    }

    fn index_for_mouse(&self, pos: Point<Pixels>) -> usize {
        let (Some(b), Some(line)) = (self.last_bounds, self.last_layout.as_ref()) else { return 0 };
        if self.buf.text().is_empty() || pos.y < b.top() {
            return 0;
        }
        if pos.y > b.bottom() {
            return self.buf.text().len();
        }
        line.closest_index_for_x(pos.x - b.left())
    }

    fn on_mouse_down(&mut self, ev: &MouseDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        w.focus(&self.focus);
        self.selecting = true;
        let i = self.index_for_mouse(ev.position);
        self.edit(cx, |b| if ev.modifiers.shift { b.select_to(i) } else { b.move_to(i) });
    }
    fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.selecting = false;
    }
    fn on_mouse_move(&mut self, ev: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.selecting {
            let i = self.index_for_mouse(ev.position);
            self.edit(cx, |b| b.select_to(i));
        }
    }

    fn utf16_range(&self, r: &Range<usize>) -> Range<usize> {
        self.buf.offset_to_utf16(r.start)..self.buf.offset_to_utf16(r.end)
    }
    fn utf8_range(&self, r: &Range<usize>) -> Range<usize> {
        self.buf.offset_from_utf16(r.start)..self.buf.offset_from_utf16(r.end)
    }
}

impl EntityInputHandler for TextInput {
    fn text_for_range(&mut self, r: Range<usize>, actual: &mut Option<Range<usize>>, _: &mut Window, _: &mut Context<Self>) -> Option<String> {
        let r = self.utf8_range(&r);
        actual.replace(self.utf16_range(&r));
        Some(self.buf.text()[r].to_owned())
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        Some(UTF16Selection { range: self.utf16_range(&self.buf.selection()), reversed: self.buf.is_reversed() })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.buf.marked().map(|r| self.utf16_range(&r))
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.buf.unmark();
    }

    fn replace_text_in_range(&mut self, r: Option<Range<usize>>, text: &str, _: &mut Window, cx: &mut Context<Self>) {
        let r = r.map(|r| self.utf8_range(&r));
        self.edit(cx, |b| b.replace(r, text));
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        r: Option<Range<usize>>,
        text: &str,
        sel: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let r = r.map(|r| self.utf8_range(&r));
        // `sel` es UTF-16 relativo al texto nuevo.
        let sel = sel.map(|s| {
            let to8 = |u: usize| text.char_indices().scan(0, |n, (i, c)| { let cur = *n; *n += c.len_utf16(); Some((i, cur)) })
                .find(|&(_, u16)| u16 >= u).map_or(text.len(), |(i, _)| i);
            to8(s.start)..to8(s.end)
        });
        self.edit(cx, |b| b.replace_and_mark(r, text, sel));
    }

    fn bounds_for_range(&mut self, r: Range<usize>, bounds: Bounds<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        let line = self.last_layout.as_ref()?;
        let r = self.utf8_range(&r);
        Some(Bounds::from_corners(
            point(bounds.left() + line.x_for_index(r.start), bounds.top()),
            point(bounds.left() + line.x_for_index(r.end), bounds.bottom()),
        ))
    }

    fn character_index_for_point(&mut self, p: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        let local = self.last_bounds?.localize(&p)?;
        let i = self.last_layout.as_ref()?.index_for_x(local.x)?;
        Some(self.buf.offset_to_utf16(i))
    }
}

impl Focusable for TextInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for TextInput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus.is_focused(window);
        let th = theme::current(cx);
        div()
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::redo))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::submit))
            .on_action(cx.listener(Self::cancel))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .w_full()
            .px_2()
            .py_1()
            .rounded_md()
            .bg(rgb(th.surface))
            .border_1()
            .border_color(rgb(if focused { th.accent } else { th.border }))
            .child(TextElement { input: cx.entity() })
    }
}

struct TextElement {
    input: Entity<TextInput>,
}

struct Prepaint {
    line: Option<ShapedLine>,
    cursor: Option<PaintQuad>,
    selection: Option<PaintQuad>,
}

impl IntoElement for TextElement {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}

impl Element for TextElement {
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
        style.size.height = window.line_height().into();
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
        let input = self.input.read(cx);
        let th = theme::current(cx);
        let style = window.text_style();
        let (text, color): (SharedString, Hsla) = if input.buf.text().is_empty() {
            (input.placeholder.clone(), rgb(th.muted).into())
        } else {
            (input.buf.text().to_owned().into(), style.color)
        };
        let base = TextRun { len: text.len(), font: style.font(), color, background_color: None, underline: None, strikethrough: None };
        let runs = match input.buf.marked() {
            Some(m) => [
                TextRun { len: m.start, ..base.clone() },
                TextRun { len: m.end - m.start, underline: Some(UnderlineStyle { color: Some(color), thickness: px(1.), wavy: false }), ..base.clone() },
                TextRun { len: text.len() - m.end, ..base },
            ]
            .into_iter()
            .filter(|r| r.len > 0)
            .collect(),
            None => vec![base],
        };
        let fs = style.font_size.to_pixels(window.rem_size());
        let line = window.text_system().shape_line(text, fs, &runs, None);
        let sel = input.buf.selection();
        let (selection, cursor) = if sel.is_empty() {
            let x = line.x_for_index(input.buf.cursor());
            (None, Some(fill(Bounds::new(point(bounds.left() + x, bounds.top()), size(px(2.), bounds.size.height)), rgb(th.cursor))))
        } else {
            let a = point(bounds.left() + line.x_for_index(sel.start), bounds.top());
            let b = point(bounds.left() + line.x_for_index(sel.end), bounds.bottom());
            (Some(fill(Bounds::from_corners(a, b), Hsla::from(rgb(th.accent)).opacity(0.35))), None)
        };
        Prepaint { line: Some(line), cursor, selection }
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
        let focus = self.input.read(cx).focus.clone();
        window.handle_input(&focus, ElementInputHandler::new(bounds, self.input.clone()), cx);
        if let Some(s) = pp.selection.take() {
            window.paint_quad(s);
        }
        let line = pp.line.take().unwrap();
        let _ = line.paint(bounds.origin, window.line_height(), window, cx);
        if focus.is_focused(window)
            && let Some(c) = pp.cursor.take() {
                window.paint_quad(c);
            }
        self.input.update(cx, |i, _| {
            i.last_layout = Some(line);
            i.last_bounds = Some(bounds);
        });
    }
}
