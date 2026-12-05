//! Integración del editor de entrada (§3.4) con `TerminalView`: teclas, envío al PTY, historial,
//! texto fantasma y búsqueda `⌃R`. El modelo está en `bt-input`; aquí solo se conecta.
//!
//! El shell sigue siendo el dueño del prompt: el editor se superpone desde la posición del cursor
//! del PTY (justo tras el prompt) y, al pulsar ⏎, manda la línea entera al shell.

use std::time::Duration;

use bt_input::editor::Editor;
use bt_input::wrap::{self, VisualRow};
use bt_term::alacritty_terminal::grid::Dimensions;
use bt_term::alacritty_terminal::term::TermMode;
use bt_term::alacritty_terminal::vte::ansi::Handler;
use bt_term::ShellState;
use bt_config::InputMode;
use gpui::{div, prelude::*, px, rgb, AnyElement, Context, KeyDownEvent, Window};

use super::{keys, InputToggleMode, TerminalView};

/// Resultados que muestra el popover de ⌃R.
const SEARCH_ROWS: usize = 10;

/// Acción de edición asociada a una pulsación.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum EdKey {
    Submit,
    Newline,
    Backspace,
    Delete,
    Left { word: bool, sel: bool },
    Right { word: bool, sel: bool },
    Home { sel: bool },
    End { sel: bool },
    Up,
    Down,
    KillToEnd,
    KillToStart,
    KillWordBack,
    KillWordForward,
    Yank,
    Undo,
    Redo,
    Tab,
    Escape,
    /// ⌃C: el shell recibe la interrupción y el editor se vacía.
    Interrupt,
    /// ⌃D: borra un carácter o, con el editor vacío, es EOF para el shell.
    DeleteOrEof,
    /// ⌃F: acepta el fantasma o avanza un carácter.
    GhostOrRight,
    HistorySearch,
}

/// Mapa de teclas del editor. `meta`: ⌥ actúa como Meta (emacs ⌥B/⌥F/⌥D). `None` = no es del
/// editor (sigue hacia el PTY o las acciones).
pub(super) fn map_key(key: &str, m: keys::Mods, meta: bool) -> Option<EdKey> {
    use EdKey::*;
    if m.platform {
        return match key {
            "z" if m.shift => Some(Redo),
            "z" => Some(Undo),
            "backspace" => Some(KillToStart),
            "left" => Some(Home { sel: m.shift }),
            "right" => Some(End { sel: m.shift }),
            _ => None,
        };
    }
    if m.control && !m.alt {
        return match key {
            "a" => Some(Home { sel: false }),
            "e" => Some(End { sel: false }),
            "k" => Some(KillToEnd),
            "u" => Some(KillToStart),
            "w" | "backspace" => Some(KillWordBack),
            "y" => Some(Yank),
            "b" => Some(Left { word: false, sel: false }),
            "f" => Some(GhostOrRight),
            "d" => Some(DeleteOrEof),
            "h" => Some(Backspace),
            "p" => Some(Up),
            "n" => Some(Down),
            "c" => Some(Interrupt),
            "r" => Some(HistorySearch),
            "left" => Some(Left { word: true, sel: m.shift }),
            "right" => Some(Right { word: true, sel: m.shift }),
            _ => None,
        };
    }
    if m.alt {
        return match key {
            "left" => Some(Left { word: true, sel: m.shift }),
            "right" => Some(Right { word: true, sel: m.shift }),
            "backspace" => Some(KillWordBack),
            "delete" | "d" if meta || key == "delete" => Some(KillWordForward),
            "b" if meta => Some(Left { word: true, sel: false }),
            "f" if meta => Some(Right { word: true, sel: false }),
            "enter" => Some(Newline),
            _ => None,
        };
    }
    let sel = m.shift;
    match key {
        "enter" if sel => Some(Newline),
        "enter" => Some(Submit),
        "backspace" => Some(Backspace),
        "delete" => Some(Delete),
        "left" => Some(Left { word: false, sel }),
        "right" => Some(Right { word: false, sel }),
        "home" => Some(Home { sel }),
        "end" => Some(End { sel }),
        "up" if !sel => Some(Up),
        "down" if !sel => Some(Down),
        "tab" => Some(Tab),
        "escape" => Some(Escape),
        _ => None,
    }
}

/// Un resultado de ⌃R ya preparado para pintar.
#[derive(Clone, Debug)]
pub(crate) struct SearchHit {
    pub command: String,
    pub cwd: String,
    pub secs_ago: u64,
    pub exit_code: Option<i32>,
}

#[derive(Default)]
pub(crate) struct HistorySearch {
    pub query: String,
    pub hits: Vec<SearchHit>,
    pub selected: usize,
}

/// Estado del editor en la vista.
#[derive(Default)]
pub(crate) struct EditorState {
    pub editor: Editor,
    /// La línea se envió y se espera a que el shell empiece a ejecutarla: se sigue pintando el
    /// texto (sin cursor) para que no parpadee, y las teclas van directas al PTY.
    pub hold: bool,
    /// `⌘⇧I`: `Some(true)` = modo shell en este panel, `Some(false)` = editor, `None` = ajuste global.
    pub shell_override: Option<bool>,
    /// Parte del texto sugerido que falta por escribir.
    pub ghost: Option<String>,
    pub search: Option<HistorySearch>,
    /// Filas visuales y cursor del último frame (cursor en celdas de la rejilla visible).
    pub rows: Vec<VisualRow>,
    pub cursor_cell: Option<(usize, usize)>,
    /// Posición (fila, columna) del cursor del PTY tras el prompt, fijada mientras el editor está activo.
    pub anchor: Option<(usize, usize)>,
    /// Menú de Tab abierto.
    pub menu: Option<Menu>,
    /// Identificador de la última petición de completado (descarta respuestas tardías).
    pub complete_req: u64,
    /// Primer token de la línea y su estado (verde = existe, rojo = no existe).
    pub first_token: Option<(std::ops::Range<usize>, bt_complete::Highlight)>,
}

/// Menú de candidatos del completado.
pub(crate) struct Menu {
    pub items: Vec<bt_complete::Candidate>,
    pub selected: usize,
    pub replace: std::ops::Range<usize>,
}

impl TerminalView {
    fn input_is_shell_mode(&self) -> bool {
        self.ed.shell_override.unwrap_or(self.settings.input_mode == InputMode::Shell)
    }

    /// ¿El shell espera una línea y el editor propio debe capturarla?
    pub(crate) fn editor_active(&self) -> bool {
        self.settings.shell_integration
            && !self.input_is_shell_mode()
            && !self.ed.hold
            && self.exited.is_none()
            && matches!(self.session.with_blocks(|s| s.state()), ShellState::Prompt { input_ready: true })
            && !self.session.term().lock().mode().contains(TermMode::ALT_SCREEN)
    }

    /// ¿Hay que pintar el texto del editor (activo o enviado y pendiente de ejecutarse)?
    pub(crate) fn editor_visible(&self) -> bool {
        (self.editor_active() || (self.ed.hold && !self.ed.editor.is_empty())) && self.exited.is_none()
    }

    /// Con integración y el shell esperando, ⌃R funciona también en modo shell.
    pub(super) fn prompt_ready(&self) -> bool {
        self.settings.shell_integration && matches!(self.session.with_blocks(|s| s.state()), ShellState::Prompt { input_ready: true })
    }

    fn cwd_string(&self) -> String {
        self.session.with_blocks(|s| s.cwd().to_string_lossy().into_owned())
    }

    /// Tras cualquier cambio del texto: fantasma, hueco en pantalla y repintado.
    pub(super) fn editor_changed(&mut self, cx: &mut Context<Self>) {
        self.ed.menu = None;
        self.ed.complete_req += 1;
        self.recompute_ghost();
        self.recompute_first_token();
        self.reserve_rows();
        self.scroll_to_bottom(cx);
        self.blink_on = true;
        cx.notify();
    }

    fn recompute_first_token(&mut self) {
        self.ed.first_token = None;
        let text = self.ed.editor.text();
        let Some(range) = bt_complete::first_word(text) else { return };
        // Terminado = el cursor ya pasó el token o hay texto detrás.
        let complete = self.ed.editor.cursor() > range.end || range.end < text.len();
        let word = &text[range.clone()];
        let cwd = self.session.with_blocks(|s| s.cwd().to_path_buf());
        let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
        let alias = |w: &str| self.session.with_blocks(|s| s.aliases().iter().any(|a| a == w));
        let hl = crate::complete::global().classify(word, complete, &cwd, home.as_deref(), &alias);
        self.ed.first_token = Some((range, hl));
    }

    fn recompute_ghost(&mut self) {
        self.ed.ghost = None;
        if !self.settings.suggestions {
            return;
        }
        let cwd = self.cwd_string();
        let Some(history) = crate::history::get() else { return };
        let text = self.ed.editor.text();
        self.ed.ghost = history
            .with_index(|i| i.suggest(text, &cwd).map(str::to_owned))
            .and_then(|s| self.ed.editor.ghost(&s).map(str::to_owned));
    }

    /// Hace sitio bajo el prompt para las filas del editor: desplaza la pantalla y sube el cursor
    /// del emulador (el shell no se entera, igual que si zle hubiera dibujado una línea larga).
    fn reserve_rows(&mut self) {
        let Some((_, col, _, _)) = self.info.and_then(|i| i.cursor) else { return };
        let cols = self.snap.cols;
        if cols < 2 {
            return;
        }
        let mut rows = std::mem::take(&mut self.ed.rows);
        let pos = wrap::layout(self.ed.editor.text(), self.ed.editor.cursor(), col, cols, &mut rows);
        let ghost_rows = rows.len().max(pos.row + 1);
        self.ed.rows = rows;
        let mut term = self.session.term().lock();
        let screen = term.screen_lines();
        let cur = term.grid().cursor.point.line.0.max(0) as usize;
        let need = ghost_rows.saturating_sub(1);
        let avail = screen.saturating_sub(1).saturating_sub(cur);
        if need > avail {
            let k = (need - avail).min(screen.saturating_sub(1));
            Handler::scroll_up(&mut *term, k);
            Handler::move_up(&mut *term, k);
            self.force_full = true;
        }
    }

    /// Envía la línea al shell (bracketed paste + ⏎ si el shell lo soporta).
    fn submit(&mut self, cx: &mut Context<Self>) {
        let text = self.ed.editor.text().to_owned();
        let bracketed = self.session.term().lock().mode().contains(TermMode::BRACKETED_PASTE);
        let mut bytes = Vec::with_capacity(text.len() + 16);
        // Sin ESC no se puede cerrar el pegado desde el contenido (`\e[201~`).
        let clean = text.replace('\x1b', "");
        if bracketed && !clean.is_empty() {
            bytes.extend_from_slice(b"\x1b[200~");
            bytes.extend_from_slice(clean.as_bytes());
            bytes.extend_from_slice(b"\x1b[201~");
        } else {
            bytes.extend_from_slice(clean.replace("\r\n", "\r").replace('\n', "\r").as_bytes());
        }
        bytes.push(b'\r');
        self.ed.hold = true;
        self.ed.ghost = None;
        self.write_input(&bytes, cx);
        self.refresh_proc_info_later(Duration::from_millis(300), cx);
        cx.notify();
    }

    /// Teclas con el editor activo. Devuelve `true` si la pulsación quedó consumida.
    pub(super) fn editor_key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let k = &ev.keystroke;
        let m = keys::Mods { shift: k.modifiers.shift, alt: k.modifiers.alt, control: k.modifiers.control, platform: k.modifiers.platform };
        let meta = m.alt && keys::alt_is_meta(self.settings.option_as_alt);
        if self.ed.menu.is_some() {
            match (k.key.as_str(), m.shift, m.control) {
                ("tab", false, _) | ("down", _, _) | ("n", _, true) => self.menu_move(1, cx),
                ("tab", true, _) | ("up", _, _) | ("p", _, true) => self.menu_move(-1, cx),
                ("enter", false, _) => self.menu_accept(cx),
                ("escape", _, _) => {
                    self.ed.menu = None;
                    cx.notify();
                }
                _ => {
                    self.ed.menu = None;
                    cx.notify();
                    if k.key != "enter" || m.shift {
                        return self.editor_key_inner(&k.key, m, meta, cx);
                    }
                }
            }
            return true;
        }
        self.editor_key_inner(&k.key, m, meta, cx)
    }

    fn editor_key_inner(&mut self, key: &str, m: keys::Mods, meta: bool, cx: &mut Context<Self>) -> bool {
        let Some(op) = map_key(key, m, meta) else { return false };
        use EdKey::*;
        let ed = &mut self.ed.editor;
        match op {
            Submit => {
                self.submit(cx);
                return true;
            }
            Newline => ed.newline(),
            Backspace => ed.backspace(),
            Delete => ed.delete(),
            Left { word, sel } => match (word, sel) {
                (false, false) => ed.left(),
                (false, true) => ed.select_left(),
                (true, false) => ed.word_left(),
                (true, true) => ed.select_word_left(),
            },
            Right { word, sel } => {
                let ghost = self.ed.ghost.clone();
                match (word, sel, ghost) {
                    (false, false, Some(g)) if self.ed.editor.at_end() => self.ed.editor.accept_ghost(&g),
                    (true, false, Some(g)) if self.ed.editor.at_end() => self.ed.editor.accept_ghost_word(&g),
                    (false, false, _) => self.ed.editor.right(),
                    (false, true, _) => self.ed.editor.select_right(),
                    (true, false, _) => self.ed.editor.word_right(),
                    (true, true, _) => self.ed.editor.select_word_right(),
                }
            }
            GhostOrRight => match self.ed.ghost.clone() {
                Some(g) if self.ed.editor.at_end() => self.ed.editor.accept_ghost(&g),
                _ => self.ed.editor.right(),
            },
            Home { sel } => if sel { ed.select_home() } else { ed.home() },
            End { sel } => {
                // En el final de la línea, «fin» acepta el fantasma (como fish).
                match self.ed.ghost.clone() {
                    Some(g) if !sel && self.ed.editor.at_end() => self.ed.editor.accept_ghost(&g),
                    _ => if sel { self.ed.editor.select_end() } else { self.ed.editor.end() },
                }
            }
            Up => self.editor_up(),
            Down => self.editor_down(),
            KillToEnd => ed.kill_to_end(),
            KillToStart => ed.kill_to_start(),
            KillWordBack => ed.kill_word_back(),
            KillWordForward => ed.kill_word_forward(),
            Yank => ed.yank(),
            Undo => ed.undo(),
            Redo => ed.redo(),
            // El completado llega en la subfase 3e; mientras, el Tab no llega al shell (que
            // completaría su propio búfer, vacío).
            Tab => return self.editor_tab(cx),
            Escape => {}
            Interrupt => {
                self.ed.editor.take();
                self.ed.ghost = None;
                self.write_input(&[3], cx);
                cx.notify();
                return true;
            }
            DeleteOrEof => {
                if self.ed.editor.is_empty() {
                    return false; // ⌃D con la línea vacía: EOF para el shell
                }
                self.ed.editor.delete();
            }
            HistorySearch => {
                self.open_history_search(cx);
                return true;
            }
        }
        self.editor_changed(cx);
        true
    }

    fn editor_up(&mut self) {
        if self.ed.editor.is_navigating() {
            self.ed.editor.history_prev();
            return;
        }
        if self.ed.editor.on_first_line() && self.settings.history_on_up && self.ed.editor.selection().is_empty() {
            let prefix = self.ed.editor.text()[..self.ed.editor.cursor()].to_owned();
            let items = self.history_walk(&prefix);
            self.ed.editor.start_history(items);
            self.ed.editor.history_prev();
        } else {
            self.ed.editor.up_line();
        }
    }

    fn editor_down(&mut self) {
        if self.ed.editor.is_navigating() {
            self.ed.editor.history_next();
        } else {
            self.ed.editor.down_line();
        }
    }

    fn history_walk(&self, prefix: &str) -> Vec<String> {
        let cwd = self.cwd_string();
        crate::history::get().map(|h| h.with_index(|i| i.walk(&cwd, prefix).into_iter().map(str::to_owned).collect())).unwrap_or_default()
    }

    /// Texto escrito con el teclado o el IME.
    pub(super) fn editor_insert(&mut self, text: &str, cx: &mut Context<Self>) {
        if let Some(s) = &mut self.ed.search {
            s.query.push_str(text);
            self.refresh_search();
            cx.notify();
            return;
        }
        self.ed.editor.insert(text);
        self.editor_changed(cx);
    }

    // --- ⌃R ---------------------------------------------------------------------------------

    pub(super) fn open_history_search(&mut self, cx: &mut Context<Self>) {
        self.ed.search = Some(HistorySearch::default());
        self.refresh_search();
        cx.notify();
    }

    pub(crate) fn refresh_search(&mut self) {
        let Some(history) = crate::history::get() else { return };
        let Some(s) = &mut self.ed.search else { return };
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64);
        s.hits = history.with_index(|i| {
            let unique = i.unique();
            bt_history::search::fuzzy(&unique, &s.query, SEARCH_ROWS)
                .into_iter()
                .map(|n| SearchHit {
                    command: unique[n].command.to_owned(),
                    cwd: unique[n].cwd.to_owned(),
                    secs_ago: ((now - unique[n].last_started_at).max(0) / 1000) as u64,
                    exit_code: unique[n].last_exit,
                })
                .collect()
        });
        s.selected = s.selected.min(s.hits.len().saturating_sub(1));
    }

    /// Teclas con el popover de ⌃R abierto (consume todo salvo atajos con ⌘).
    pub(super) fn search_key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let k = &ev.keystroke;
        if k.modifiers.platform {
            return false;
        }
        let Some(s) = &mut self.ed.search else { return false };
        match (k.key.as_str(), k.modifiers.control) {
            ("escape", _) | ("c", true) | ("g", true) => self.ed.search = None,
            ("enter", _) => {
                let chosen = s.hits.get(s.selected).map(|h| h.command.clone());
                self.ed.search = None;
                if let Some(c) = chosen {
                    self.pick_history(&c, cx);
                }
            }
            ("up", _) | ("p", true) => s.selected = s.selected.saturating_sub(1),
            ("down", _) | ("n", true) => s.selected = (s.selected + 1).min(s.hits.len().saturating_sub(1)),
            ("r", true) => s.selected = if s.hits.is_empty() { 0 } else { (s.selected + 1) % s.hits.len() },
            ("backspace", _) => {
                s.query.pop();
                self.refresh_search();
            }
            ("u", true) => {
                s.query.clear();
                self.refresh_search();
            }
            // Texto normal: sigue hacia el IME (`editor_insert` lo añade a la consulta).
            (_, false) if !k.modifiers.alt => return false,
            _ => {}
        }
        cx.notify();
        true
    }

    /// Inserta el comando elegido en ⌃R: en el editor propio, o en el búfer del shell (modo shell).
    fn pick_history(&mut self, command: &str, cx: &mut Context<Self>) {
        if self.editor_active() {
            self.ed.editor.set_text(command);
            self.editor_changed(cx);
        } else if self.prompt_ready() {
            let clean = command.replace('\x1b', "");
            let mut bytes = vec![0x15]; // ⌃U
            bytes.extend_from_slice(b"\x1b[200~");
            bytes.extend_from_slice(clean.as_bytes());
            bytes.extend_from_slice(b"\x1b[201~");
            self.write_input(&bytes, cx);
        }
    }

    /// Popover de ⌃R anclado abajo del panel.
    pub(super) fn search_popover(&self) -> Option<AnyElement> {
        let s = self.ed.search.as_ref()?;
        let t = &self.theme;
        let mut list = div().flex().flex_col().gap_px();
        if s.hits.is_empty() {
            list = list.child(div().px_2().text_color(rgb(t.muted)).child(bt_i18n::t!("history-search-empty")));
        }
        for (i, h) in s.hits.iter().enumerate() {
            let sel = i == s.selected;
            let mark = match h.exit_code {
                Some(0) | None => "",
                Some(_) => "✗",
            };
            list = list.child(
                div()
                    .flex()
                    .gap_2()
                    .px_2()
                    .rounded_sm()
                    .when(sel, |d| d.bg(rgb(t.surface_hover)))
                    .child(div().flex_1().overflow_hidden().whitespace_nowrap().text_color(rgb(t.fg)).child(h.command.replace('\n', " ⏎ ")))
                    .child(div().w(px(180.)).overflow_hidden().whitespace_nowrap().text_color(rgb(t.muted)).child(h.cwd.clone()))
                    .child(div().w(px(70.)).text_color(rgb(t.muted)).child(bt_i18n::relative_time(h.secs_ago)))
                    .child(div().w(px(14.)).text_color(rgb(t.error)).child(mark)),
            );
        }
        Some(
            div()
                .absolute()
                .bottom_2()
                .left_2()
                .right_2()
                .p_2()
                .gap_1()
                .flex()
                .flex_col()
                .rounded_md()
                .border_1()
                .border_color(rgb(t.border))
                .bg(rgb(t.surface))
                .text_size(px(self.settings.font_size))
                .child(div().flex().gap_2().child(div().text_color(rgb(t.muted)).child(bt_i18n::t!("history-search-title"))).child(div().text_color(rgb(t.accent)).child(format!("{}▏", s.query))))
                .child(list)
                .child(div().text_size(px(11.)).text_color(rgb(t.muted)).child(bt_i18n::t!("history-search-hint")))
                .into_any_element(),
        )
    }

    fn menu_move(&mut self, delta: isize, cx: &mut Context<Self>) {
        if let Some(m) = &mut self.ed.menu {
            let n = m.items.len() as isize;
            m.selected = (m.selected as isize + delta).rem_euclid(n.max(1)) as usize;
            cx.notify();
        }
    }

    fn menu_accept(&mut self, cx: &mut Context<Self>) {
        let Some(m) = self.ed.menu.take() else { return };
        if let Some(c) = m.items.get(m.selected) {
            self.apply_candidate(m.replace, c.clone(), cx);
        }
    }

    /// Sustituye el token por el candidato (con un espacio detrás salvo en directorios y comillas abiertas).
    fn apply_candidate(&mut self, range: std::ops::Range<usize>, c: bt_complete::Candidate, cx: &mut Context<Self>) {
        let mut text = c.insert;
        if !matches!(c.kind, bt_complete::Kind::Dir) && !text.ends_with('/') {
            text.push(' ');
        }
        self.ed.editor.buffer_mut().replace(Some(range), &text);
        self.editor_changed(cx);
    }

    /// Tab: pide candidatos en segundo plano (sin E/S en el hilo de UI). Con un solo candidato lo
    /// inserta; con varios, inserta el prefijo común y abre el menú.
    pub(super) fn editor_tab(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.settings.completions {
            return true;
        }
        let line = self.ed.editor.text().to_owned();
        let cursor = self.ed.editor.cursor();
        let cwd = self.session.with_blocks(|s| s.cwd().to_path_buf());
        let cwd = if cwd.as_os_str().is_empty() { std::env::current_dir().unwrap_or_default() } else { cwd };
        let aliases = self.session.with_blocks(|s| s.aliases().to_vec());
        let env = bt_complete::Env::from_process(cwd, aliases);
        let engine = crate::complete::global();
        self.ed.complete_req += 1;
        let req = self.ed.complete_req;
        cx.spawn(async move |this, cx| {
            let (l, c) = (line.clone(), cursor);
            let result = cx.background_executor().spawn(async move { engine.complete(&l, c, &env) }).await;
            let _ = this.update(cx, |v, cx| {
                if v.ed.complete_req != req || v.ed.editor.text() != line || v.ed.editor.cursor() != cursor {
                    return; // el usuario siguió escribiendo
                }
                v.apply_completion(result, cx);
            });
        })
        .detach();
        true
    }

    fn apply_completion(&mut self, result: bt_complete::Completion, cx: &mut Context<Self>) {
        match result.items.len() {
            0 => {}
            1 => {
                let c = result.items.into_iter().next().unwrap();
                self.apply_candidate(result.replace, c, cx);
            }
            _ => {
                let prefix = result.common_prefix();
                let raw = self.ed.editor.text()[result.replace.clone()].to_owned();
                let mut replace = result.replace;
                let mut grew = false;
                if prefix.len() > raw.len() && prefix.to_lowercase().starts_with(&raw.to_lowercase()) {
                    self.ed.editor.buffer_mut().replace(Some(replace.clone()), &prefix);
                    replace.end = replace.start + prefix.len();
                    grew = true;
                }
                if grew {
                    self.editor_changed(cx);
                }
                self.ed.menu = Some(Menu { items: result.items, selected: 0, replace });
                cx.notify();
            }
        }
    }

    /// Menú de candidatos del completado, junto al borde inferior del panel.
    pub(super) fn completion_menu(&self) -> Option<AnyElement> {
        let m = self.ed.menu.as_ref()?;
        let t = &self.theme;
        const VISIBLE: usize = 10;
        let first = m.selected.saturating_sub(VISIBLE - 1).min(m.items.len().saturating_sub(VISIBLE));
        let mut list = div().flex().flex_col();
        for (i, c) in m.items.iter().enumerate().skip(first).take(VISIBLE) {
            list = list.child(
                div()
                    .flex()
                    .gap_2()
                    .px_2()
                    .rounded_sm()
                    .when(i == m.selected, |d| d.bg(rgb(t.surface_hover)))
                    .child(div().w(px(14.)).text_color(rgb(t.accent)).child(c.kind.icon()))
                    .child(div().min_w(px(160.)).text_color(rgb(t.fg)).child(c.display.clone()))
                    .child(div().flex_1().overflow_hidden().whitespace_nowrap().text_color(rgb(t.muted)).child(c.desc.clone().unwrap_or_default())),
            );
        }
        Some(
            div()
                .absolute()
                .bottom_2()
                .left_2()
                .max_w(px(640.))
                .p_1()
                .flex()
                .flex_col()
                .rounded_md()
                .border_1()
                .border_color(rgb(t.border))
                .bg(rgb(t.surface))
                .text_size(px(self.settings.font_size))
                .child(list)
                .child(div().px_2().text_size(px(11.)).text_color(rgb(t.muted)).child(bt_i18n::t!("complete-hint")))
                .into_any_element(),
        )
    }

    /// ⌘⇧I: alterna entre el editor propio y la entrada directa al shell en este panel.
    pub(super) fn toggle_input_mode(&mut self, _: &InputToggleMode, _: &mut Window, cx: &mut Context<Self>) {
        let shell_now = self.input_is_shell_mode();
        self.ed.shell_override = Some(!shell_now);
        self.ed.editor.take();
        self.ed.ghost = None;
        self.ed.search = None;
        cx.notify();
    }

    /// Marcas del shell que afectan al editor.
    pub(super) fn editor_on_mark(&mut self, kind: &bt_term::MarkKind, cx: &mut Context<Self>) {
        match kind {
            bt_term::MarkKind::CommandStart => {
                if self.settings.completions {
                    crate::complete::warm_once();
                }
                self.ed.hold = false;
                self.ed.editor.take();
                self.ed.ghost = None;
                cx.notify();
            }
            // Un prompt nuevo siempre libera el editor, aunque no llegara la marca B.
            bt_term::MarkKind::PromptStart => {
                self.ed.hold = false;
            }
            bt_term::MarkKind::CommandExecuted => {
                self.ed.editor.take();
                self.ed.ghost = None;
                cx.notify();
            }
            _ => {}
        }
    }

    /// Posición (fila, columna) del cursor del editor en la rejilla visible, para el IME.
    pub(crate) fn editor_cursor_cell(&self) -> Option<(usize, usize)> {
        if self.editor_visible() { self.ed.cursor_cell } else { None }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m() -> keys::Mods {
        keys::Mods::default()
    }

    #[test]
    fn teclas_basicas() {
        assert_eq!(map_key("enter", m(), false), Some(EdKey::Submit));
        assert_eq!(map_key("enter", keys::Mods { shift: true, ..m() }, false), Some(EdKey::Newline));
        assert_eq!(map_key("a", m(), false), None, "el texto va por el IME");
        assert_eq!(map_key("up", m(), false), Some(EdKey::Up));
        assert_eq!(map_key("left", keys::Mods { shift: true, ..m() }, false), Some(EdKey::Left { word: false, sel: true }));
    }

    #[test]
    fn emacs_y_alt() {
        let ctrl = keys::Mods { control: true, ..m() };
        assert_eq!(map_key("a", ctrl, false), Some(EdKey::Home { sel: false }));
        assert_eq!(map_key("k", ctrl, false), Some(EdKey::KillToEnd));
        assert_eq!(map_key("r", ctrl, false), Some(EdKey::HistorySearch));
        assert_eq!(map_key("c", ctrl, false), Some(EdKey::Interrupt));
        assert_eq!(map_key("z", ctrl, false), None, "⌃Z va al PTY");
        let alt = keys::Mods { alt: true, ..m() };
        assert_eq!(map_key("left", alt, false), Some(EdKey::Left { word: true, sel: false }));
        assert_eq!(map_key("backspace", alt, false), Some(EdKey::KillWordBack));
        assert_eq!(map_key("b", alt, false), None, "sin Meta, ⌥B es texto");
        assert_eq!(map_key("b", alt, true), Some(EdKey::Left { word: true, sel: false }));
    }

    #[test]
    fn comandos_con_cmd() {
        let cmd = keys::Mods { platform: true, ..m() };
        assert_eq!(map_key("z", cmd, false), Some(EdKey::Undo));
        assert_eq!(map_key("z", keys::Mods { shift: true, ..cmd }, false), Some(EdKey::Redo));
        assert_eq!(map_key("c", cmd, false), None, "⌘C es una acción");
    }
}
