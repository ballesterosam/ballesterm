//! Barra ⌘F del panel: estado, teclas, escaneo en segundo plano, desplazamiento y resaltado.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use bt_term::alacritty_terminal::grid::{Dimensions, Scroll};
use gpui::{div, prelude::*, px, rgb, AnyElement, Context, KeyDownEvent, MouseButton, Window};

use super::blocks::row_of;
use super::find::{self, Match, Matcher};
use super::{FindNext, FindOpen, FindPrev, FindToggleCase, FindToggleRegex, TerminalView};

pub(crate) struct FindState {
    pub query: String,
    pub regex: bool,
    pub case_sensitive: bool,
    pub invalid: bool,
    pub matches: Arc<Vec<Match>>,
    pub current: Option<usize>,
    /// Última búsqueda lanzada; las anteriores se abandonan al ver que ya no es la vigente.
    latest: Arc<AtomicU64>,
    ticket: u64,
}

/// Qué hacer con la selección al terminar un escaneo.
#[derive(Clone, Copy)]
enum Then {
    /// Consulta nueva: la coincidencia más cercana al final.
    Last,
    Next,
    Prev,
    /// Opciones o texto cambiaron: la coincidencia actual más cercana a la anterior.
    Keep,
}

impl TerminalView {
    pub(super) fn find_open(&mut self, _: &FindOpen, _: &mut Window, cx: &mut Context<Self>) {
        self.ed.search = None;
        self.ed.menu = None;
        if self.find.is_none() {
            self.find = Some(FindState {
                query: String::new(),
                regex: false,
                case_sensitive: false,
                invalid: false,
                matches: Arc::default(),
                current: None,
                latest: Arc::new(AtomicU64::new(0)),
                ticket: 0,
            });
        }
        cx.notify();
    }

    pub(super) fn find_close(&mut self, cx: &mut Context<Self>) {
        if let Some(f) = self.find.take() {
            f.latest.fetch_add(1, Ordering::Relaxed); // aborta un escaneo en curso
        }
        cx.notify();
    }

    pub(super) fn find_next(&mut self, _: &FindNext, _: &mut Window, cx: &mut Context<Self>) {
        self.find_step(Then::Next, cx);
    }

    pub(super) fn find_prev(&mut self, _: &FindPrev, _: &mut Window, cx: &mut Context<Self>) {
        self.find_step(Then::Prev, cx);
    }

    pub(super) fn find_toggle_case(&mut self, _: &FindToggleCase, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(f) = &mut self.find {
            f.case_sensitive = !f.case_sensitive;
            self.find_step(Then::Keep, cx);
        }
    }

    pub(super) fn find_toggle_regex(&mut self, _: &FindToggleRegex, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(f) = &mut self.find {
            f.regex = !f.regex;
            self.find_step(Then::Keep, cx);
        }
    }

    /// Texto escrito (teclado, IME o pegado) en el campo.
    pub(super) fn find_insert(&mut self, text: &str, cx: &mut Context<Self>) {
        if let Some(f) = &mut self.find {
            f.query.push_str(text);
            self.find_step(Then::Last, cx);
        }
    }

    /// `true` si la tecla se consumió; el resto (texto normal) sigue hacia el IME, que lo escribe
    /// en el campo vía `find_insert`.
    pub(super) fn find_key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let k = &ev.keystroke;
        if k.modifiers.platform {
            return false; // ⌘G, ⌘F, ⌘V… siguen siendo acciones
        }
        match (k.key.as_str(), k.modifiers.shift) {
            ("escape", _) => self.find_close(cx),
            ("enter", false) => self.find_step(Then::Next, cx),
            ("enter", true) => self.find_step(Then::Prev, cx),
            ("backspace", _) => {
                if let Some(f) = &mut self.find {
                    if k.modifiers.control || k.modifiers.alt {
                        f.query.clear();
                    } else {
                        f.query.pop();
                    }
                }
                self.find_step(Then::Last, cx);
            }
            ("u", _) if k.modifiers.control => {
                if let Some(f) = &mut self.find {
                    f.query.clear();
                }
                self.find_step(Then::Last, cx);
            }
            // Atajos con Control: no deben llegar al PTY mientras la barra tiene el foco.
            (_, _) if k.modifiers.control => {}
            _ => return false,
        }
        true
    }

    /// Lanza el escaneo en segundo plano y, al terminar, coloca la selección y desplaza la vista.
    fn find_step(&mut self, then: Then, cx: &mut Context<Self>) {
        let Some(f) = &mut self.find else { return };
        f.ticket = f.latest.fetch_add(1, Ordering::Relaxed) + 1;
        let (ticket, latest) = (f.ticket, f.latest.clone());
        let matcher = Matcher::new(&f.query, f.regex, f.case_sensitive);
        f.invalid = matcher.is_err();
        let matcher = match matcher {
            Ok(Some(m)) => m,
            _ => {
                f.matches = Arc::default();
                f.current = None;
                cx.notify();
                return;
            }
        };
        let anchor = f.current.and_then(|i| f.matches.get(i).copied());
        let term = self.session.term().clone();
        cx.spawn(async move |this, cx| {
            let found = cx.background_executor().spawn(async move { find::scan(&term, &matcher, &latest, ticket) }).await;
            let _ = this.update(cx, |v, cx| v.find_done(ticket, found, anchor, then, cx));
        })
        .detach();
        cx.notify();
    }

    fn find_done(&mut self, ticket: u64, found: Vec<Match>, anchor: Option<Match>, then: Then, cx: &mut Context<Self>) {
        let Some(f) = &mut self.find else { return };
        if f.ticket != ticket {
            return; // llegó una búsqueda más reciente
        }
        let idx = match then {
            Then::Last => found.len().checked_sub(1),
            Then::Next => find::next_after(&found, anchor),
            Then::Prev => find::prev_before(&found, anchor),
            // Con las mismas coincidencias que antes se mantiene la posición; si no, la más cercana.
            Then::Keep => anchor.map(|a| find::next_after(&found, Some(Match { abs: a.abs, col: a.col.saturating_sub(1), width: 0 })).unwrap_or(0)).or_else(|| found.len().checked_sub(1)),
        };
        f.matches = Arc::new(found);
        f.current = idx.filter(|_| !f.matches.is_empty());
        if let Some(m) = f.current.and_then(|i| f.matches.get(i).copied()) {
            self.reveal(m.abs);
        }
        self.force_full = true;
        cx.notify();
    }

    /// Desplaza el historial para que la fila absoluta quede visible (a un tercio de la altura).
    fn reveal(&mut self, abs: u64) {
        let mut term = self.session.term().lock();
        let rows = term.screen_lines() as i32;
        let line = abs as i64 - term.grid().total_scrolled() as i64;
        let row = row_of(abs, term.grid().total_scrolled(), term.grid().display_offset());
        if (0..rows).contains(&row) {
            return;
        }
        let want = (rows as i64 / 3 - line).clamp(0, term.history_size() as i64) as i32;
        let delta = want - term.grid().display_offset() as i32;
        term.scroll_display(Scroll::Delta(delta));
        self.scroll_px = 0.;
    }

    /// Rectángulos de coincidencias visibles: (fila, columna, ancho, ¿es la actual?).
    pub(crate) fn find_rects(&self, out: &mut Vec<(i32, u32, u32, bool)>) {
        out.clear();
        let (Some(f), Some(info)) = (&self.find, self.info) else { return };
        if f.matches.is_empty() {
            return;
        }
        let rows = self.snap.rows as i32;
        let first = info.scrolled as i64 - info.display_offset as i64;
        let last = first + rows as i64 - 1;
        let cur = f.current;
        let range = find::visible(&f.matches, first.max(0) as u64, last.max(0) as u64);
        for i in range {
            let m = f.matches[i];
            out.push((row_of(m.abs, info.scrolled, info.display_offset), m.col, m.width, cur == Some(i)));
        }
    }

    /// Barra flotante arriba a la derecha.
    pub(super) fn find_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let f = self.find.as_ref()?;
        let t = &self.theme;
        let status = if f.invalid {
            bt_i18n::t!("find-invalid")
        } else if f.query.is_empty() {
            String::new()
        } else if let Some(i) = f.current {
            bt_i18n::t!("find-count", current = i + 1, total = f.matches.len())
        } else {
            bt_i18n::t!("find-none")
        };
        let status_color = if f.invalid || (f.current.is_none() && !f.query.is_empty()) { t.error } else { t.muted };
        let chip = |label: String, on: bool, id: &'static str, cx: &mut Context<Self>, act: fn(&mut Self, &mut Context<Self>)| {
            div()
                .id(id)
                .px_1()
                .rounded_sm()
                .cursor_pointer()
                .text_color(rgb(if on { t.accent } else { t.muted }))
                .when(on, |d| d.bg(rgb(t.surface_hover)))
                .child(label)
                .on_mouse_down(MouseButton::Left, cx.listener(move |v, _, _, cx| {
                    act(v, cx);
                    cx.stop_propagation();
                }))
        };
        let query = if f.query.is_empty() {
            div().text_color(rgb(t.muted)).child(bt_i18n::t!("find-placeholder"))
        } else {
            div().text_color(rgb(t.fg)).child(f.query.clone())
        };
        Some(
            div()
                .absolute()
                .top_2()
                .right_3()
                .flex()
                .items_center()
                .gap_2()
                .px_2()
                .py_1()
                .rounded_md()
                .border_1()
                .border_color(rgb(t.border))
                .bg(rgb(t.surface))
                .text_size(px(12.))
                .child(div().min_w(px(140.)).flex().child(query).child(div().text_color(rgb(t.accent)).child("▏")))
                .child(div().min_w(px(64.)).text_color(rgb(status_color)).child(status))
                .child(chip(bt_i18n::t!("find-case"), f.case_sensitive, "find-case", cx, |v, cx| {
                    if let Some(f) = &mut v.find {
                        f.case_sensitive = !f.case_sensitive;
                    }
                    v.find_step(Then::Keep, cx);
                }))
                .child(chip(bt_i18n::t!("find-regex"), f.regex, "find-regex", cx, |v, cx| {
                    if let Some(f) = &mut v.find {
                        f.regex = !f.regex;
                    }
                    v.find_step(Then::Keep, cx);
                }))
                .into_any_element(),
        )
    }
}
