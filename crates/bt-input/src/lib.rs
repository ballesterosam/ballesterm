//! Modelo del editor de línea (sin GPUI). Offsets en bytes UTF-8, movimiento por grafemas.

pub mod actions;
pub mod editor;
pub mod wrap;

use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation;

const MAX_UNDO: usize = 100;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Snapshot {
    text: String,
    selection: Range<usize>,
}

#[derive(Debug, Default)]
pub struct LineBuffer {
    text: String,
    /// Selección; vacía = cursor en `selection.end` (o `start` si `reversed`).
    selection: Range<usize>,
    reversed: bool,
    /// Texto en composición (IME).
    marked: Option<Range<usize>>,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
}

impl LineBuffer {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn selection(&self) -> Range<usize> {
        self.selection.clone()
    }

    pub fn is_reversed(&self) -> bool {
        self.reversed
    }

    pub fn marked(&self) -> Option<Range<usize>> {
        self.marked.clone()
    }

    pub fn cursor(&self) -> usize {
        if self.reversed { self.selection.start } else { self.selection.end }
    }

    pub fn prev_boundary(&self, offset: usize) -> usize {
        self.text.grapheme_indices(true).rev().find_map(|(i, _)| (i < offset).then_some(i)).unwrap_or(0)
    }

    pub fn next_boundary(&self, offset: usize) -> usize {
        self.text.grapheme_indices(true).find_map(|(i, _)| (i > offset).then_some(i)).unwrap_or(self.text.len())
    }

    pub fn move_to(&mut self, offset: usize) {
        let o = offset.min(self.text.len());
        self.selection = o..o;
        self.reversed = false;
    }

    pub fn select_to(&mut self, offset: usize) {
        let o = offset.min(self.text.len());
        if self.reversed { self.selection.start = o } else { self.selection.end = o }
        if self.selection.end < self.selection.start {
            self.reversed = !self.reversed;
            self.selection = self.selection.end..self.selection.start;
        }
    }

    pub fn left(&mut self) {
        if self.selection.is_empty() { self.move_to(self.prev_boundary(self.cursor())) } else { self.move_to(self.selection.start) }
    }

    pub fn right(&mut self) {
        if self.selection.is_empty() { self.move_to(self.next_boundary(self.cursor())) } else { self.move_to(self.selection.end) }
    }

    pub fn select_left(&mut self) {
        self.select_to(self.prev_boundary(self.cursor()));
    }

    pub fn select_right(&mut self) {
        self.select_to(self.next_boundary(self.cursor()));
    }

    pub fn select_all(&mut self) {
        self.selection = 0..self.text.len();
        self.reversed = false;
    }

    pub fn selected_text(&self) -> &str {
        &self.text[self.selection.clone()]
    }

    pub fn backspace(&mut self) {
        if self.selection.is_empty() {
            self.select_to(self.prev_boundary(self.cursor()));
        }
        self.replace(None, "");
    }

    pub fn delete(&mut self) {
        if self.selection.is_empty() {
            self.select_to(self.next_boundary(self.cursor()));
        }
        self.replace(None, "");
    }

    fn push_undo(&mut self) {
        if self.undo.len() == MAX_UNDO {
            self.undo.remove(0);
        }
        self.undo.push(Snapshot { text: self.text.clone(), selection: self.selection.clone() });
        self.redo.clear();
    }

    /// Sustituye `range` (o lo marcado, o la selección) por `new` y deja el cursor detrás.
    pub fn replace(&mut self, range: Option<Range<usize>>, new: &str) {
        let range = range.or(self.marked.clone()).unwrap_or(self.selection.clone());
        if range.is_empty() && new.is_empty() {
            return;
        }
        if self.marked.is_none() {
            self.push_undo();
        }
        self.text.replace_range(range.clone(), new);
        let end = range.start + new.len();
        self.selection = end..end;
        self.reversed = false;
        self.marked = None;
    }

    /// Composición IME: sustituye y marca; `sel` es relativa al texto insertado.
    pub fn replace_and_mark(&mut self, range: Option<Range<usize>>, new: &str, sel: Option<Range<usize>>) {
        let range = range.or(self.marked.clone()).unwrap_or(self.selection.clone());
        if self.marked.is_none() {
            self.push_undo();
        }
        self.text.replace_range(range.clone(), new);
        self.marked = (!new.is_empty()).then(|| range.start..range.start + new.len());
        self.selection = sel
            .map(|s| range.start + s.start..range.start + s.end)
            .unwrap_or(range.start + new.len()..range.start + new.len());
        self.reversed = false;
    }

    pub fn unmark(&mut self) {
        self.marked = None;
    }

    pub fn undo(&mut self) {
        if let Some(s) = self.undo.pop() {
            self.redo.push(Snapshot { text: std::mem::take(&mut self.text), selection: self.selection.clone() });
            self.text = s.text;
            self.selection = s.selection;
            self.marked = None;
        }
    }

    pub fn redo(&mut self) {
        if let Some(s) = self.redo.pop() {
            self.undo.push(Snapshot { text: std::mem::take(&mut self.text), selection: self.selection.clone() });
            self.text = s.text;
            self.selection = s.selection;
            self.marked = None;
        }
    }

    /// Devuelve el texto y deja el buffer vacío (el historial de undo se descarta).
    pub fn take(&mut self) -> String {
        let t = std::mem::take(&mut self.text);
        *self = Self::default();
        t
    }

    pub fn offset_to_utf16(&self, offset: usize) -> usize {
        self.text[..offset.min(self.text.len())].encode_utf16().count()
    }

    pub fn offset_from_utf16(&self, utf16: usize) -> usize {
        let mut n = 0;
        for (i, ch) in self.text.char_indices() {
            if n >= utf16 {
                return i;
            }
            n += ch.len_utf16();
        }
        self.text.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(s: &str) -> LineBuffer {
        let mut b = LineBuffer::new();
        b.replace(None, s);
        b
    }

    #[test]
    fn graphemes() {
        let mut b = typed("ae\u{301}👨‍👩‍👧x");
        b.backspace();
        b.backspace();
        assert_eq!(b.text(), "ae\u{301}");
        b.left();
        assert_eq!(b.cursor(), 1);
        b.select_right();
        assert_eq!(b.selected_text(), "e\u{301}");
    }

    #[test]
    fn undo_redo() {
        let mut b = typed("hola");
        b.replace(None, " mundo");
        b.undo();
        assert_eq!(b.text(), "hola");
        b.undo();
        assert_eq!(b.text(), "");
        b.redo();
        b.redo();
        assert_eq!(b.text(), "hola mundo");
    }

    #[test]
    fn ime_dead_key() {
        let mut b = typed("cafe");
        b.backspace();
        b.replace_and_mark(None, "´", Some(1..1));
        assert_eq!(b.marked(), Some(3..5));
        b.replace(None, "é");
        assert_eq!(b.text(), "café");
        assert_eq!(b.marked(), None);
        b.undo();
        assert_eq!(b.text(), "caf");
    }

    #[test]
    fn utf16() {
        let b = typed("a😀b");
        assert_eq!(b.offset_to_utf16(5), 3);
        assert_eq!(b.offset_from_utf16(3), 5);
    }
}
