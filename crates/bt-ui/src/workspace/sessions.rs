//! Sesiones guardadas: grabar la disposición de una pestaña con nombre y cargarla en otra nueva.
//! Submódulo de `workspace`. La lista vive en `crate::saved_sessions` (caché en memoria).

use super::*;
use crate::saved_sessions as store;
use gpui::AnyElement;

/// Diálogo que pide el nombre con el que se guarda la pestaña `tab`.
pub(super) struct SessionDlg {
    tab: u64,
    input: Entity<TextInput>,
    _sub: Subscription,
}

impl Workspace {
    /// Estado serializable de una pestaña (el mismo que usa la restauración automática).
    pub(super) fn tab_state(t: &Tab, cx: &App) -> TabState {
        TabState {
            name: t.name.as_ref().map(|n| n.to_string()),
            active_pane: t.tree.leaves().iter().position(|&l| l == t.active_pane).unwrap_or(0),
            root: Self::node_state(&t.tree.root, t, cx),
        }
    }

    pub(super) fn open_session_dialog(&mut self, tab: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.index_of(tab) else { return };
        if !store::enabled(cx) {
            return;
        }
        self.menu = None;
        self.bar_menu = None;
        let initial = self.tab_title_at(ix, cx).to_string();
        let input = cx.new(|cx| {
            let mut i = TextInput::new(t!("session-name-placeholder"), cx);
            i.set_text(&initial, cx);
            i
        });
        let sub = cx.subscribe_in(&input, window, |ws, inp, ev: &InputEvent, window, cx| match ev {
            InputEvent::Submit(text) => {
                inp.update(cx, |i, cx| i.set_text(text, cx));
                ws.session_dialog_commit(window, cx);
            }
            InputEvent::Cancel => ws.close_session_dialog(window, cx),
            // Repinta para mostrar u ocultar el aviso de «se sustituirá».
            InputEvent::Changed => cx.notify(),
        });
        window.focus(&input.focus_handle(cx));
        self.session_dlg = Some(SessionDlg { tab, input, _sub: sub });
        cx.notify();
    }

    fn close_session_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.session_dlg = None;
        if let Some(t) = self.tabs.get(self.active) {
            window.focus(&t.active_focus(cx));
        }
        cx.notify();
    }

    fn session_dialog_commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = &self.session_dlg else { return };
        let name = d.input.read(cx).text().trim().to_owned();
        // Un nombre vacío no cierra el diálogo.
        if name.is_empty() {
            return;
        }
        let tab = d.tab;
        self.close_session_dialog(window, cx);
        let Some(state) = self.index_of(tab).map(|ix| Self::tab_state(&self.tabs[ix], cx)) else { return };
        if store::save(cx, &name, &state) {
            self.show_toast(t!("session-saved", name = name).into(), cx);
        } else {
            self.show_toast(t!("session-save-failed").into(), cx);
        }
    }

    /// Abre la sesión guardada `name` en una pestaña nueva, justo después de la activa.
    pub(super) fn load_session(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.bar_menu = None;
        let Some(state) = store::get(cx, name) else {
            return self.show_toast(t!("session-missing", name = name.to_owned()).into(), cx);
        };
        match self.restore_tab(&state, window, cx) {
            Ok(()) => {
                if let Some(tab) = self.tabs.pop() {
                    let at = if self.tabs.is_empty() { 0 } else { self.active + 1 };
                    self.tabs.insert(at, tab);
                    self.activate(at, window, cx);
                }
            }
            Err(e) => tracing::error!("no se pudo abrir la sesión «{name}»: {e}"),
        }
    }

    /// Pide confirmación y, si se acepta, elimina la sesión guardada `name`.
    pub(super) fn delete_session(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.bar_menu = None;
        cx.notify();
        let name = name.to_owned();
        let (msg, ok, cancel) = (t!("session-delete-confirm", name = name.clone()), t!("session-delete-ok"), t!("confirm-cancel"));
        let answer = window.prompt(PromptLevel::Warning, &msg, None, &[ok.as_str(), cancel.as_str()], cx);
        cx.spawn(async move |this, cx| {
            if answer.await == Ok(0) {
                let _ = this.update(cx, |ws, cx| ws.delete_session_now(&name, cx));
            }
        })
        .detach();
    }

    fn delete_session_now(&mut self, name: &str, cx: &mut Context<Self>) {
        let msg = if store::remove(cx, name) { t!("session-deleted", name = name.to_owned()) } else { t!("session-missing", name = name.to_owned()) };
        self.show_toast(msg.into(), cx);
        cx.notify();
    }

    /// Menú del fondo de la barra de pestañas (clic derecho): guardar la pestaña activa y la lista
    /// de sesiones guardadas (clic = cargar, × = eliminar).
    pub(super) fn bar_menu_view(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let pos = self.bar_menu?;
        let th = Settings::get(cx).theme.clone();
        let names = store::names(cx);
        let active_tab = self.tabs.get(self.active).map(|t| t.id);
        let row = |id: (&'static str, usize)| div().id(id).flex().items_center().gap_2().px_3().py_1().text_size(px(12.)).text_color(rgb(th.fg)).cursor_pointer().hover(|d| d.bg(rgb(th.surface_hover)));
        let save = row(("bar-save", 0)).on_click(cx.listener(move |ws, _, window, cx| {
            if let Some(id) = active_tab {
                ws.open_session_dialog(id, window, cx);
            }
        }));
        let (muted, hover, fg) = (th.muted, th.surface_hover, th.fg);
        let list = names.into_iter().enumerate().map(|(i, name)| {
            let (load_name, del_name) = (name.clone(), name.clone());
            row(("bar-session", i))
                .on_click(cx.listener(move |ws, _, window, cx| ws.load_session(&load_name, window, cx)))
                .child(div().flex_1().min_w_0().truncate().child(name))
                .child(
                    div()
                        .id(("bar-session-del", i))
                        .flex_none()
                        .px_1()
                        .rounded_sm()
                        .text_color(rgb(muted))
                        .hover(move |d| d.text_color(rgb(fg)).bg(rgb(hover)))
                        .on_click(cx.listener(move |ws, _, window, cx| {
                            cx.stop_propagation();
                            ws.delete_session(&del_name, window, cx);
                        }))
                        .child("×"),
                )
        });
        let close = |ws: &mut Workspace, cx: &mut Context<Workspace>| {
            ws.bar_menu = None;
            cx.notify();
        };
        Some(
            div()
                .id("bar-menu-backdrop")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .occlude()
                .on_mouse_down(MouseButton::Left, cx.listener(move |ws, _, _, cx| close(ws, cx)))
                .on_mouse_down(MouseButton::Right, cx.listener(move |ws, _, _, cx| close(ws, cx)))
                .child(
                    div()
                        .absolute()
                        .left(pos.x)
                        .top(pos.y)
                        .min_w(px(200.))
                        .max_w(px(320.))
                        .py_1()
                        .rounded_md()
                        .bg(rgb(th.surface))
                        .border_1()
                        .border_color(rgb(th.border))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                        .child(save.child(t!("session-save")))
                        .child(div().my_1().h(px(1.)).bg(rgb(th.border)))
                        .children(list)
                        .when(self.bar_menu_empty(cx), |d| d.child(div().px_3().py_1().text_size(px(12.)).text_color(rgb(th.muted)).child(t!("menu-session-none")))),
                )
                .into_any_element(),
        )
    }

    fn bar_menu_empty(&self, cx: &App) -> bool {
        store::names(cx).is_empty()
    }

    pub(super) fn session_dialog_view(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let d = self.session_dlg.as_ref()?;
        let th = Settings::get(cx).theme.clone();
        let (fg, muted, hover, border, accent) = (th.fg, th.muted, th.surface_hover, th.border, th.accent);
        let overwrite = store::contains(cx, d.input.read(cx).text());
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
                .on_mouse_down(MouseButton::Left, cx.listener(|ws, _, window, cx| ws.close_session_dialog(window, cx)))
                .child(
                    div()
                        .id("session-dialog")
                        .w(px(420.))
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
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(div().text_size(px(13.)).font_weight(gpui::FontWeight::SEMIBOLD).child(t!("session-heading")))
                        .child(div().px_2().py_1().rounded_sm().border_1().border_color(rgb(border)).text_size(px(13.)).child(d.input.clone()))
                        .when(overwrite, |d| d.child(div().text_size(px(12.)).text_color(rgb(muted)).child(t!("session-overwrite"))))
                        .child(
                            div().flex().justify_end().child(
                                div()
                                    .id("session-go")
                                    .px_2()
                                    .py_0p5()
                                    .rounded_sm()
                                    .text_size(px(12.))
                                    .text_color(rgb(accent))
                                    .cursor_pointer()
                                    .hover(move |d| d.bg(rgb(hover)))
                                    .on_click(cx.listener(|ws, _, window, cx| ws.session_dialog_commit(window, cx)))
                                    .child(t!("session-go")),
                            ),
                        ),
                )
                .into_any_element(),
        )
    }
}
