//! Editor de entrada del prompt (§3.4): edición estilo emacs sobre `LineBuffer`, recorrido del
//! historial con `↑`/`↓` y texto fantasma. Sin GPUI ni E/S.

use crate::LineBuffer;

#[derive(Debug, Default)]
struct Nav {
    /// Candidatos (el más reciente primero) calculados al empezar a navegar.
    items: Vec<String>,
    /// `None` = el borrador del usuario.
    idx: Option<usize>,
    draft: String,
}

#[derive(Debug, Default)]
pub struct Editor {
    buf: LineBuffer,
    nav: Option<Nav>,
    /// Último texto cortado con ⌃K/⌃U/⌃W (⌃Y lo pega).
    kill: String,
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

impl Editor {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn text(&self) -> &str {
        self.buf.text()
    }

    pub fn is_empty(&self) -> bool {
        self.buf.text().is_empty()
    }

    pub fn cursor(&self) -> usize {
        self.buf.cursor()
    }

    pub fn selection(&self) -> std::ops::Range<usize> {
        self.buf.selection()
    }

    pub fn at_end(&self) -> bool {
        self.buf.selection().is_empty() && self.buf.cursor() == self.buf.text().len()
    }

    pub fn buffer(&self) -> &LineBuffer {
        &self.buf
    }

    pub fn buffer_mut(&mut self) -> &mut LineBuffer {
        self.nav = None;
        &mut self.buf
    }

    /// Vacía el editor y devuelve el texto.
    pub fn take(&mut self) -> String {
        self.nav = None;
        self.buf.take()
    }

    pub fn set_text(&mut self, text: &str) {
        self.nav = None;
        let len = self.buf.text().len();
        self.buf.replace(Some(0..len), text);
    }

    // --- Edición ---------------------------------------------------------------------------

    pub fn insert(&mut self, text: &str) {
        self.nav = None;
        self.buf.replace(None, text);
    }

    pub fn newline(&mut self) {
        self.insert("\n");
    }

    pub fn backspace(&mut self) {
        self.nav = None;
        self.buf.backspace();
    }

    pub fn delete(&mut self) {
        self.nav = None;
        self.buf.delete();
    }

    pub fn left(&mut self) {
        self.buf.left();
    }

    pub fn right(&mut self) {
        self.buf.right();
    }

    fn word_left_from(&self, from: usize) -> usize {
        let t = self.buf.text();
        let mut i = from;
        while i > 0 {
            let c = t[..i].chars().next_back().unwrap();
            if is_word(c) {
                break;
            }
            i -= c.len_utf8();
        }
        while i > 0 {
            let c = t[..i].chars().next_back().unwrap();
            if !is_word(c) {
                break;
            }
            i -= c.len_utf8();
        }
        i
    }

    fn word_right_from(&self, from: usize) -> usize {
        let t = self.buf.text();
        let mut i = from;
        while i < t.len() {
            let c = t[i..].chars().next().unwrap();
            if is_word(c) {
                break;
            }
            i += c.len_utf8();
        }
        while i < t.len() {
            let c = t[i..].chars().next().unwrap();
            if !is_word(c) {
                break;
            }
            i += c.len_utf8();
        }
        i
    }

    pub fn word_left(&mut self) {
        self.buf.move_to(self.word_left_from(self.buf.cursor()));
    }

    pub fn word_right(&mut self) {
        self.buf.move_to(self.word_right_from(self.buf.cursor()));
    }

    pub fn select_word_left(&mut self) {
        self.buf.select_to(self.word_left_from(self.buf.cursor()));
    }

    pub fn select_word_right(&mut self) {
        self.buf.select_to(self.word_right_from(self.buf.cursor()));
    }

    /// Inicio de la línea lógica que contiene `pos`.
    fn line_start(&self, pos: usize) -> usize {
        self.buf.text()[..pos].rfind('\n').map_or(0, |i| i + 1)
    }

    fn line_end(&self, pos: usize) -> usize {
        self.buf.text()[pos..].find('\n').map_or(self.buf.text().len(), |i| pos + i)
    }

    /// ⌃A / Inicio: principio de la línea lógica.
    pub fn home(&mut self) {
        self.buf.move_to(self.line_start(self.buf.cursor()));
    }

    /// ⌃E / Fin: final de la línea lógica.
    pub fn end(&mut self) {
        self.buf.move_to(self.line_end(self.buf.cursor()));
    }

    pub fn select_home(&mut self) {
        self.buf.select_to(self.line_start(self.buf.cursor()));
    }

    pub fn select_end(&mut self) {
        self.buf.select_to(self.line_end(self.buf.cursor()));
    }

    pub fn select_left(&mut self) {
        self.buf.select_left();
    }

    pub fn select_right(&mut self) {
        self.buf.select_right();
    }

    pub fn select_all(&mut self) {
        self.buf.select_all();
    }

    fn kill_range(&mut self, range: std::ops::Range<usize>) {
        if range.is_empty() {
            return;
        }
        self.nav = None;
        self.kill = self.buf.text()[range.clone()].to_owned();
        self.buf.replace(Some(range), "");
    }

    /// ⌃K: corta hasta el final de la línea (o el salto de línea si ya está al final).
    pub fn kill_to_end(&mut self) {
        let c = self.buf.cursor();
        let mut end = self.line_end(c);
        if end == c && end < self.buf.text().len() {
            end += 1;
        }
        self.kill_range(c..end);
    }

    /// ⌃U: corta hasta el principio de la línea.
    pub fn kill_to_start(&mut self) {
        let c = self.buf.cursor();
        self.kill_range(self.line_start(c)..c);
    }

    /// ⌃W / ⌥⌫: corta la palabra anterior.
    pub fn kill_word_back(&mut self) {
        let c = self.buf.cursor();
        self.kill_range(self.word_left_from(c)..c);
    }

    /// ⌥D: corta la palabra siguiente.
    pub fn kill_word_forward(&mut self) {
        let c = self.buf.cursor();
        self.kill_range(c..self.word_right_from(c));
    }

    /// ⌃Y.
    pub fn yank(&mut self) {
        if !self.kill.is_empty() {
            let k = self.kill.clone();
            self.insert(&k);
        }
    }

    pub fn undo(&mut self) {
        self.nav = None;
        self.buf.undo();
    }

    pub fn redo(&mut self) {
        self.nav = None;
        self.buf.redo();
    }

    // --- Líneas -----------------------------------------------------------------------------

    /// `true` si el cursor está en la primera línea lógica.
    pub fn on_first_line(&self) -> bool {
        !self.buf.text()[..self.buf.cursor()].contains('\n')
    }

    pub fn on_last_line(&self) -> bool {
        !self.buf.text()[self.buf.cursor()..].contains('\n')
    }

    fn column_of(&self, pos: usize) -> usize {
        self.buf.text()[self.line_start(pos)..pos].chars().count()
    }

    fn pos_at_column(&self, line_start: usize, col: usize) -> usize {
        let end = self.line_end(line_start);
        let t = &self.buf.text()[line_start..end];
        t.char_indices().nth(col).map_or(end, |(i, _)| line_start + i)
    }

    /// Sube una línea lógica conservando la columna.
    pub fn up_line(&mut self) {
        let c = self.buf.cursor();
        let ls = self.line_start(c);
        if ls == 0 {
            return;
        }
        let prev_start = self.line_start(ls - 1);
        let col = self.column_of(c);
        self.buf.move_to(self.pos_at_column(prev_start, col));
    }

    pub fn down_line(&mut self) {
        let c = self.buf.cursor();
        let le = self.line_end(c);
        if le >= self.buf.text().len() {
            return;
        }
        let col = self.column_of(c);
        self.buf.move_to(self.pos_at_column(le + 1, col));
    }

    // --- Historial --------------------------------------------------------------------------

    pub fn is_navigating(&self) -> bool {
        self.nav.is_some()
    }

    /// Empieza a recorrer el historial con `items` (más reciente primero). Los candidatos ya vienen
    /// filtrados por el prefijo escrito. Sin candidatos no hace nada.
    pub fn start_history(&mut self, items: Vec<String>) {
        if items.is_empty() {
            return;
        }
        self.nav = Some(Nav { items, idx: None, draft: self.buf.text().to_owned() });
    }

    fn show(&mut self, text: String) {
        let len = self.buf.text().len();
        self.buf.replace(Some(0..len), &text);
    }

    /// `↑`: entrada más antigua. Devuelve `false` si no hay más.
    pub fn history_prev(&mut self) -> bool {
        let Some(nav) = &mut self.nav else { return false };
        let next = nav.idx.map_or(0, |i| i + 1);
        if next >= nav.items.len() {
            return false;
        }
        nav.idx = Some(next);
        let text = nav.items[next].clone();
        self.show(text);
        true
    }

    /// `↓`: entrada más reciente; tras la primera, vuelve al borrador.
    pub fn history_next(&mut self) -> bool {
        let Some(nav) = &mut self.nav else { return false };
        let text = match nav.idx {
            None => return false,
            Some(0) => {
                nav.idx = None;
                nav.draft.clone()
            }
            Some(i) => {
                nav.idx = Some(i - 1);
                nav.items[i - 1].clone()
            }
        };
        self.show(text);
        true
    }

    // --- Texto fantasma ----------------------------------------------------------------------

    /// Parte de `suggestion` que falta por escribir, solo con el cursor al final de texto de una
    /// sola línea.
    pub fn ghost<'a>(&self, suggestion: &'a str) -> Option<&'a str> {
        let t = self.buf.text();
        if t.is_empty() || t.contains('\n') || !self.at_end() || self.is_navigating() {
            return None;
        }
        suggestion.strip_prefix(t).filter(|g| !g.is_empty())
    }

    /// Acepta todo el fantasma.
    pub fn accept_ghost(&mut self, ghost: &str) {
        self.insert(ghost);
    }

    /// Acepta hasta el final de la siguiente palabra del fantasma.
    pub fn accept_ghost_word(&mut self, ghost: &str) {
        let mut end = 0;
        let mut seen_word = false;
        for (i, c) in ghost.char_indices() {
            if is_word(c) {
                seen_word = true;
            } else if seen_word {
                break;
            }
            end = i + c.len_utf8();
        }
        self.insert(&ghost[..end]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ed(s: &str) -> Editor {
        let mut e = Editor::new();
        e.insert(s);
        e
    }

    #[test]
    fn palabras_y_cortes() {
        let mut e = ed("git commit -m fix");
        e.kill_word_back();
        assert_eq!(e.text(), "git commit -m ");
        e.yank();
        assert_eq!(e.text(), "git commit -m fix");
        e.word_left();
        assert_eq!(e.cursor(), 14);
        e.kill_to_end();
        assert_eq!(e.text(), "git commit -m ");
        e.kill_to_start();
        assert_eq!(e.text(), "");
        e.yank();
        assert_eq!(e.text(), "git commit -m ");
    }

    #[test]
    fn inicio_y_fin_por_linea() {
        let mut e = ed("uno\ndos tres");
        e.home();
        assert_eq!(e.cursor(), 4);
        e.end();
        assert_eq!(e.cursor(), 12);
        e.up_line();
        assert_eq!(e.cursor(), 3);
        assert!(e.on_first_line());
        e.kill_to_end();
        assert_eq!(e.text(), "uno" .to_owned() + "dos tres");
    }

    #[test]
    fn subir_y_bajar_conservan_columna() {
        let mut e = ed("abcdef\nxy\n12345");
        e.up_line();
        assert_eq!(e.cursor(), 9); // fin de "xy"
        e.up_line();
        assert_eq!(e.cursor(), 2);
        e.down_line();
        e.down_line();
        assert!(e.on_last_line());
    }

    #[test]
    fn historial_ida_y_vuelta_con_borrador() {
        let mut e = ed("gi");
        e.start_history(vec!["git push".into(), "git status".into()]);
        assert!(e.is_navigating());
        assert!(e.history_prev());
        assert_eq!(e.text(), "git push");
        assert!(e.history_prev());
        assert_eq!(e.text(), "git status");
        assert!(!e.history_prev());
        assert!(e.history_next());
        assert_eq!(e.text(), "git push");
        assert!(e.history_next());
        assert_eq!(e.text(), "gi");
        assert!(!e.history_next());
    }

    #[test]
    fn editar_sale_del_historial() {
        let mut e = ed("");
        e.start_history(vec!["ls".into()]);
        e.history_prev();
        e.insert("x");
        assert!(!e.is_navigating());
        assert_eq!(e.text(), "lsx");
    }

    #[test]
    fn fantasma() {
        let mut e = ed("git s");
        assert_eq!(e.ghost("git status"), Some("tatus"));
        assert_eq!(e.ghost("git s"), None);
        assert_eq!(e.ghost("ls"), None);
        let g = "tatus -sb".to_owned();
        e.accept_ghost_word(&g);
        assert_eq!(e.text(), "git status");
        e.left();
        assert_eq!(e.ghost("git status -sb"), None); // el cursor no está al final
    }

    #[test]
    fn fantasma_no_en_multilinea() {
        let e = ed("a\nb");
        assert_eq!(e.ghost("a\nbc"), None);
    }

    #[test]
    fn deshacer() {
        let mut e = ed("hola");
        e.insert(" mundo");
        e.undo();
        assert_eq!(e.text(), "hola");
        e.redo();
        assert_eq!(e.text(), "hola mundo");
    }
}
