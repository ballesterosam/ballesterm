//! ⌘P (abrir nota), ⌘⇧F (buscar en las notas) y «Guardar en la wiki…» (§3.7). Submódulo de `workspace`.

use super::*;
use crate::widgets::input::{InputEvent, TextInput};
use gpui::AnyElement;
use std::path::{Path, PathBuf};

const MAX_RESULTS: usize = 40;
/// Líneas de salida que entran en una nota guardada desde un bloque.
pub(super) const OUTPUT_LINES: usize = 200;

/// Qué hace un resultado al aceptarlo. Las notas son el caso de ⌘P y ⌘⇧F; el resto, de la paleta.
#[derive(Clone)]
pub(super) enum Kind {
    Note,
    Action(&'static str),
    Tab(usize),
    Theme(String),
}

pub(super) struct Item {
    path: PathBuf,
    title: String,
    detail: String,
    kind: Kind,
}

impl Item {
    pub(super) fn kind(&self) -> &Kind {
        &self.kind
    }

    #[cfg(test)]
    pub(super) fn title(&self) -> &str {
        &self.title
    }

    pub(super) fn set_path(&mut self, path: PathBuf) {
        self.path = path;
    }

    pub(super) fn new(kind: Kind, title: String, detail: String) -> Self {
        Self { path: PathBuf::new(), title, detail, kind }
    }
}

pub(super) struct Quick {
    pub(super) text_mode: bool,
    /// Paleta de comandos (⌘K): acciones, pestañas, notas y temas.
    pub(super) palette: bool,
    /// Tema configurado al abrir la paleta, para deshacer la vista previa al cancelar.
    pub(super) restore_theme: Option<String>,
    /// Acciones de la paleta: (id, etiqueta, atajo). Se construyen al abrirla.
    pub(super) actions: Vec<(&'static str, String, String)>,
    pub(super) input: Entity<TextInput>,
    pub(super) items: Vec<Item>,
    pub(super) sel: usize,
    pub(super) _sub: Subscription,
}

pub(super) struct SaveDlg {
    command: String,
    output: String,
    input: Entity<TextInput>,
    root: usize,
    with_output: bool,
    _sub: Subscription,
}

/// Nota nueva con el comando (y, si se pide, las últimas `OUTPUT_LINES` líneas de la salida).
pub(super) fn block_note(title: &str, command: &str, output: &str, with_output: bool) -> String {
    let mut s = format!("# {title}\n\n```sh\n{}\n```\n", command.trim_end());
    let out = output.trim_end();
    if with_output && !out.is_empty() {
        let lines: Vec<&str> = out.lines().collect();
        let skip = lines.len().saturating_sub(OUTPUT_LINES);
        s.push_str("\n```text\n");
        if skip > 0 {
            s.push_str(&format!("… ({skip})\n"));
        }
        s.push_str(&lines[skip..].join("\n"));
        s.push_str("\n```\n");
    }
    s
}

impl Workspace {
    /// La primera vez que se necesita, se cargan las raíces y se empieza a vigilar (como al abrir el árbol).
    pub(super) fn wiki_ensure_loaded(&mut self, cx: &mut Context<Self>) {
        if !self.wiki.loaded {
            self.wiki.loaded = true;
            self.wiki_sync_roots(cx);
        }
    }

    pub(super) fn open_quick(&mut self, text_mode: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.wiki_ensure_loaded(cx);
        let input = cx.new(|cx| TextInput::new(if text_mode { t!("quick-search-placeholder") } else { t!("quick-open-placeholder") }, cx));
        let sub = cx.subscribe_in(&input, window, |ws, _, ev: &InputEvent, window, cx| match ev {
            InputEvent::Changed => ws.quick_refresh(cx),
            InputEvent::Submit(_) => ws.quick_accept(window, cx),
            InputEvent::Cancel => ws.close_quick(window, cx),
        });
        window.focus(&input.focus_handle(cx));
        self.quick = Some(Quick { text_mode, palette: false, restore_theme: None, actions: Vec::new(), input, items: Vec::new(), sel: 0, _sub: sub });
        self.quick_refresh(cx);
    }

    /// Abre ⌘P o ⌘⇧F, escribe `query` y devuelve cuántos resultados salen; lo cierra (bench y pruebas).
    pub fn bench_quick(&mut self, text_mode: bool, query: &str, window: &mut Window, cx: &mut Context<Self>) -> usize {
        self.open_quick(text_mode, window, cx);
        if let Some(q) = &self.quick {
            q.input.update(cx, |i, cx| i.set_text(query, cx));
        }
        self.quick_refresh(cx);
        let n = self.quick.as_ref().map_or(0, |q| q.items.len());
        self.close_quick(window, cx);
        n
    }

    pub(super) fn close_quick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(name) = self.quick.take().and_then(|q| q.restore_theme) {
            settings::apply_theme_name(cx, &name);
        }
        if let Some(t) = self.tabs.get(self.active) {
            window.focus(&t.active_focus(cx));
        }
        cx.notify();
    }

    pub(super) fn quick_refresh(&mut self, cx: &mut Context<Self>) {
        let Some(q) = &self.quick else { return };
        if q.palette {
            return self.palette_refresh(cx);
        }
        let (text_mode, query) = (q.text_mode, q.input.read(cx).text().to_owned());
        let items: Vec<Item> = {
            let idx = self.wiki_index();
            if text_mode {
                if query.trim().chars().count() < 2 {
                    Vec::new()
                } else {
                    idx.search_text(&query, MAX_RESULTS)
                        .into_iter()
                        .map(|h| Item { path: h.path, title: h.title, detail: format!("{}: {}", h.line, h.snippet), kind: Kind::Note })
                        .collect()
                }
            } else {
                idx.find_notes(&query, MAX_RESULTS).into_iter().map(|d| Item { path: d.path.clone(), title: d.title.clone(), detail: d.rel.clone(), kind: Kind::Note }).collect()
            }
        };
        if let Some(q) = &mut self.quick {
            q.items = items;
            q.sel = 0;
        }
        cx.notify();
    }

    pub(super) fn quick_accept(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((kind, path)) = self.quick.as_ref().and_then(|q| q.items.get(q.sel)).map(|i| (i.kind.clone(), i.path.clone())) else { return };
        // Un tema elegido se queda; en cualquier otro caso se deshace la vista previa.
        if let (Some(q), Kind::Theme(_)) = (&mut self.quick, &kind) {
            q.restore_theme = None;
        }
        self.close_quick(window, cx);
        if let Kind::Theme(name) = &kind {
            settings::apply_theme_name(cx, name);
        }
        match kind {
            Kind::Note => self.open_note_path(path, false, window, cx),
            Kind::Tab(ix) => self.goto(ix, window, cx),
            Kind::Theme(_) => {}
            Kind::Action(id) => {
                if let Some(action) = crate::keymap::action_by_id(id) {
                    window.dispatch_action(action, cx);
                }
            }
        }
    }

    fn quick_move(&mut self, delta: isize, cx: &mut Context<Self>) {
        if let Some(q) = &mut self.quick
            && !q.items.is_empty()
        {
            q.sel = (q.sel as isize + delta).rem_euclid(q.items.len() as isize) as usize;
            self.palette_preview(cx);
            cx.notify();
        }
    }

    pub(super) fn quick_view(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let q = self.quick.as_ref()?;
        let th = Settings::get(cx).theme.clone();
        let (fg, muted, hover, border) = (th.fg, th.muted, th.surface_hover, th.border);
        let rows = q.items.iter().enumerate().map(|(i, it)| {
            div()
                .id(("quick-item", i))
                .px_3()
                .py_1()
                .flex()
                .flex_col()
                .cursor_pointer()
                .when(i == q.sel, |d| d.bg(rgb(hover)))
                .hover(move |d| d.bg(rgb(hover)))
                .on_click(cx.listener(move |ws, _, window, cx| {
                    if let Some(q) = &mut ws.quick {
                        q.sel = i;
                    }
                    ws.quick_accept(window, cx);
                }))
                .child(div().text_size(px(13.)).text_color(rgb(fg)).truncate().child(it.title.clone()))
                .child(div().text_size(px(11.)).text_color(rgb(muted)).truncate().child(it.detail.clone()))
        });
        let empty = q.items.is_empty();
        Some(
            div()
                .absolute()
                .size_full()
                .top_0()
                .left_0()
                .flex()
                .justify_center()
                .items_start()
                .pt(px(90.))
                .on_mouse_down(gpui::MouseButton::Left, cx.listener(|ws, _, window, cx| ws.close_quick(window, cx)))
                .child(
                    div()
                        .id("quick")
                        .w(px(580.))
                        .max_h(px(460.))
                        .flex()
                        .flex_col()
                        .rounded_lg()
                        .border_1()
                        .border_color(rgb(border))
                        .bg(rgb(th.surface))
                        .shadow_lg()
                        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_key_down(cx.listener(|ws, ev: &gpui::KeyDownEvent, _, cx| match ev.keystroke.key.as_str() {
                            "down" => ws.quick_move(1, cx),
                            "up" => ws.quick_move(-1, cx),
                            _ => {}
                        }))
                        .child(div().px_3().py_2().text_size(px(14.)).border_b_1().border_color(rgb(border)).child(q.input.clone()))
                        .child(
                            div()
                                .id("quick-list")
                                .flex_1()
                                .min_h_0()
                                .overflow_y_scroll()
                                .when(empty, |d| d.child(div().px_3().py_2().text_size(px(12.)).text_color(rgb(muted)).child(t!("quick-empty"))))
                                .children(rows),
                        ),
                )
                .into_any_element(),
        )
    }

    // --- Guardar bloque como nota -----------------------------------------------------------------

    pub(super) fn open_save_dialog(&mut self, command: String, output: String, window: &mut Window, cx: &mut Context<Self>) {
        self.wiki_ensure_loaded(cx);
        let input = cx.new(|cx| {
            let mut i = TextInput::new(t!("save-title-placeholder"), cx);
            i.set_text(command.lines().next().unwrap_or("").chars().take(60).collect::<String>().trim(), cx);
            i
        });
        let sub = cx.subscribe_in(&input, window, |ws, inp, ev: &InputEvent, window, cx| match ev {
            InputEvent::Submit(text) => {
                inp.update(cx, |i, cx| i.set_text(text, cx));
                ws.save_dialog_commit(window, cx);
            }
            InputEvent::Cancel => ws.close_save_dialog(window, cx),
            InputEvent::Changed => {}
        });
        window.focus(&input.focus_handle(cx));
        // Por defecto: la wiki del proyecto si existe (primera raíz), si no la global.
        self.save_dlg = Some(SaveDlg { command, output, input, root: 0, with_output: false, _sub: sub });
        cx.notify();
    }

    fn close_save_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.save_dlg = None;
        if let Some(t) = self.tabs.get(self.active) {
            window.focus(&t.active_focus(cx));
        }
        cx.notify();
    }

    fn save_dialog_commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.save_dlg.take() else { return };
        let title = d.input.read(cx).text().trim().to_owned();
        let Some(dir) = self.wiki_roots().get(d.root).map(|r| r.dir.clone()) else {
            return self.show_toast(t!("save-no-root").into(), cx);
        };
        let title = if title.is_empty() { t!("save-default-title") } else { title };
        let result = bt_wiki::ops::create_note(&dir, &title).and_then(|path| {
            std::fs::write(&path, block_note(&title, &d.command, &d.output, d.with_output))?;
            Ok(path)
        });
        match result {
            Ok(path) => {
                self.wiki_created(&path, cx);
                self.show_toast(t!("save-done", name = title).into(), cx);
                self.open_note_path(path.clone(), false, window, cx);
                self.note_edit(&path, window, cx);
            }
            Err(e) => self.show_toast(t!("save-failed", error = e.to_string()).into(), cx),
        }
        cx.notify();
    }

    /// Abre en edición la nota con esa ruta, si está abierta en la pestaña activa.
    fn note_edit(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = self.tabs.get(self.active).and_then(|t| t.notes.values().map(|n| n.view.clone()).find(|v| v.read(cx).path() == path)) else { return };
        view.update(cx, |v, cx| v.set_editing(true, window, cx));
    }

    pub(super) fn save_dialog_view(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let d = self.save_dlg.as_ref()?;
        let th = Settings::get(cx).theme.clone();
        let (fg, muted, hover, border, accent) = (th.fg, th.muted, th.surface_hover, th.border, th.accent);
        let chip = |id: (&'static str, usize), label: String, on: bool| {
            div()
                .id(id)
                .px_2()
                .py_0p5()
                .rounded_sm()
                .text_size(px(12.))
                .cursor_pointer()
                .text_color(rgb(if on { accent } else { muted }))
                .when(on, |d| d.bg(rgb(hover)))
                .hover(move |d| d.bg(rgb(hover)))
                .child(label)
        };
        let roots = self.wiki_roots().iter().enumerate().map(|(i, r)| {
            let label = match r.kind {
                bt_wiki::roots::RootKind::Project => t!("wiki-root-project", name = r.name.clone()),
                _ => t!("wiki-root-global"),
            };
            chip(("save-root", i), label, i == d.root).on_click(cx.listener(move |ws, _, _, cx| {
                if let Some(d) = &mut ws.save_dlg {
                    d.root = i;
                }
                cx.notify();
            }))
        });
        let with_output = d.with_output;
        Some(
            div()
                .absolute()
                .size_full()
                .top_0()
                .left_0()
                .flex()
                .justify_center()
                .items_start()
                .pt(px(110.))
                .on_mouse_down(gpui::MouseButton::Left, cx.listener(|ws, _, window, cx| ws.close_save_dialog(window, cx)))
                .child(
                    div()
                        .id("save-dialog")
                        .w(px(520.))
                        .flex()
                        .flex_col()
                        .gap_2()
                        .p_3()
                        .rounded_lg()
                        .border_1()
                        .border_color(rgb(border))
                        .bg(rgb(th.surface))
                        .shadow_lg()
                        .text_color(rgb(fg))
                        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(div().text_size(px(13.)).font_weight(gpui::FontWeight::SEMIBOLD).child(t!("save-heading")))
                        .child(div().px_2().py_1().rounded_sm().border_1().border_color(rgb(border)).text_size(px(13.)).child(d.input.clone()))
                        .child(div().flex().items_center().gap_1().text_color(rgb(muted)).child(t!("save-destination")).children(roots))
                        .child(
                            chip(("save-output", 0), if with_output { t!("save-output-on", lines = OUTPUT_LINES.to_string()) } else { t!("save-output-off") }, with_output).on_click(
                                cx.listener(|ws, _, _, cx| {
                                    if let Some(d) = &mut ws.save_dlg {
                                        d.with_output = !d.with_output;
                                    }
                                    cx.notify();
                                }),
                            ),
                        )
                        .child(
                            div().flex().justify_end().gap_2().child(
                                div()
                                    .id("save-go")
                                    .px_2()
                                    .py_0p5()
                                    .rounded_sm()
                                    .text_size(px(12.))
                                    .text_color(rgb(accent))
                                    .cursor_pointer()
                                    .hover(move |d| d.bg(rgb(hover)))
                                    .on_click(cx.listener(|ws, _, window, cx| ws.save_dialog_commit(window, cx)))
                                    .child(t!("save-go")),
                            ),
                        ),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn note_from_block() {
        let n = block_note("Deploy", "make deploy\n", "ok\n", false);
        assert_eq!(n, "# Deploy\n\n```sh\nmake deploy\n```\n");
        let n = block_note("D", "ls", "a\nb\n", true);
        assert!(n.ends_with("```text\na\nb\n```\n"));
        let long: String = (0..300).map(|i| format!("l{i}\n")).collect();
        let n = block_note("D", "x", &long, true);
        assert!(n.contains("… (100)") && n.contains("l299") && !n.contains("\nl99\n"));
        // El bloque guardado es ejecutable al releerlo.
        assert_eq!(bt_wiki::note::Note::parse(&block_note("D", "echo hi", "", false)).exec.len(), 1);
    }
}
