//! Raíz de la ventana: barra de título propia, barra izquierda con la pestaña y la terminal.
//!
//! Fase 2a: una pestaña, pero con tema, ajustes y textos vivos (recarga en caliente). Las vistas de
//! wiki, markdown y el campo de entrada siguen en el crate (`markdown`, `widgets::input`) pero no se
//! enlazan hasta sus fases (3 y 5).

use std::time::Duration;

use bt_i18n::t;
use bt_term::{Reactor, SpawnOptions};
use gpui::{
    actions, div, prelude::*, px, rgb, App, Context, Entity, FocusHandle, Focusable, Hsla, MouseButton, Pixels, Point, PromptLevel,
    SharedString, Subscription, Task, Window, WindowBackgroundAppearance,
};
use bt_config::NewTabCwd;

use crate::settings::{self, FontAdjust, Settings};
use crate::terminal::{TerminalEvent, TerminalView};
use crate::widgets::input::{InputEvent, TextInput};

actions!(app, [Quit, About]);
actions!(
    workspace,
    [
        ToggleSidebar, ClosePane, FontIncrease, FontDecrease, FontReset, NewTab, CloseTab, CloseOtherTabs, NextTab, PrevTab, MoveTabUp,
        MoveTabDown, GotoTab1, GotoTab2, GotoTab3, GotoTab4, GotoTab5, GotoTab6, GotoTab7, GotoTab8, GotoTab9
    ]
);

pub const TITLEBAR_HEIGHT: f32 = 28.;
const TOAST_TIME: Duration = Duration::from_secs(6);

pub struct WorkspaceOptions {
    pub spawn: SpawnOptions,
    /// Ventana vacía (sin terminal): mide la base de GPUI.
    pub empty: bool,
}

struct Tab {
    id: u64,
    terminal: Entity<TerminalView>,
    /// Nombre puesto por el usuario (sustituye al automático).
    name: Option<SharedString>,
    _sub: Subscription,
}

/// Pestaña arrastrada en la barra lateral (también hace de vista del fantasma).
#[derive(Clone)]
struct DragTab {
    id: u64,
    title: SharedString,
}

impl Render for DragTab {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let th = &Settings::get(cx).theme;
        div().px_2().py_1().rounded_md().bg(rgb(th.surface_hover)).border_1().border_color(rgb(th.accent)).text_size(px(13.)).text_color(rgb(th.fg)).child(self.title.clone())
    }
}

pub struct Workspace {
    focus: FocusHandle,
    reactor: Reactor,
    spawn: SpawnOptions,
    tabs: Vec<Tab>,
    active: usize,
    next_id: u64,
    renaming: Option<(u64, Entity<TextInput>, Subscription)>,
    /// Menú contextual de una pestaña: id y posición del clic.
    menu: Option<(u64, Point<Pixels>)>,
    sidebar: bool,
    toast: Option<SharedString>,
    toast_seen: u64,
    toast_task: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

fn tint(c: u32, opacity: f32) -> Hsla {
    Hsla::from(rgb(c)).opacity(opacity)
}

fn window_background(window: &mut Window, s: &Settings) {
    let a = &s.config.appearance;
    window.set_background_appearance(if a.background_blur {
        WindowBackgroundAppearance::Blurred
    } else if a.background_opacity < 1.0 {
        WindowBackgroundAppearance::Transparent
    } else {
        WindowBackgroundAppearance::Opaque
    });
}

impl Workspace {
    pub fn new(reactor: &Reactor, opts: WorkspaceOptions, window: &mut Window, cx: &mut Context<Self>) -> std::io::Result<Self> {
        let mut ws = Self {
            focus: cx.focus_handle(),
            reactor: reactor.clone(),
            spawn: opts.spawn.clone(),
            tabs: Vec::new(),
            active: 0,
            next_id: 0,
            renaming: None,
            menu: None,
            sidebar: true,
            toast: None,
            toast_seen: 0,
            toast_task: None,
            _subs: Vec::new(),
        };
        window_background(window, Settings::get(cx));
        ws._subs.push(cx.observe_global_in::<Settings>(window, Self::settings_changed));
        ws._subs.push(window.observe_window_appearance(|_, cx| settings::system_appearance_changed(cx)));
        // Un aviso de arranque (p. ej. un atajo inválido) se muestra igual que los de recarga.
        ws.show_toast_if_new(cx);
        if opts.empty {
            return Ok(ws);
        }
        ws.add_tab(opts.spawn, window, cx)?;
        Ok(ws)
    }

    /// Terminal de la pestaña activa.
    pub fn terminal(&self) -> Option<&Entity<TerminalView>> {
        self.tabs.get(self.active).map(|t| &t.terminal)
    }

    pub fn tab_count(&self) -> usize {
        self.tabs.len()
    }

    fn add_tab(&mut self, spawn: SpawnOptions, window: &mut Window, cx: &mut Context<Self>) -> std::io::Result<()> {
        let s = Settings::get(cx);
        let (terminal_settings, theme) = (s.terminal.clone(), s.theme.clone());
        let terminal = TerminalView::spawn(&self.reactor, terminal_settings, theme, spawn, window, cx)?;
        let id = self.next_id;
        self.next_id += 1;
        let sub = cx.subscribe_in(&terminal, window, move |ws, _, ev, window, cx| {
            if let TerminalEvent::TitleChanged = ev {
                ws.sync_window_title(id, window, cx);
            }
            cx.notify();
        });
        // La pestaña nueva se coloca justo después de la activa.
        let at = if self.tabs.is_empty() { 0 } else { self.active + 1 };
        self.tabs.insert(at, Tab { id, terminal, name: None, _sub: sub });
        self.activate(at, window, cx);
        Ok(())
    }

    /// Abre una pestaña (⌘T) en el cwd de la activa o en `$HOME`, según `window.new_tab_cwd`.
    pub fn new_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let cwd = match Settings::get(cx).config.window.new_tab_cwd {
            NewTabCwd::Current => self.terminal().and_then(|t| t.read(cx).cwd_path().map(Into::into)),
            NewTabCwd::Home => None,
        };
        self.open_tab_in(cwd, window, cx);
    }

    fn open_tab_in(&mut self, cwd: Option<std::path::PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let mut spawn = self.spawn.clone();
        spawn.cwd = cwd.or(spawn.cwd);
        if let Err(e) = self.add_tab(spawn, window, cx) {
            tracing::error!("no se pudo abrir la pestaña: {e}");
        }
    }

    fn activate(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(ix) else { return };
        if let Some(prev) = self.tabs.get(self.active).filter(|p| p.id != tab.id) {
            prev.terminal.update(cx, |t, _| t.release_render_state());
        }
        self.active = ix;
        self.renaming = None;
        self.menu = None;
        window.focus(&tab.terminal.focus_handle(cx));
        let id = tab.id;
        self.sync_window_title(id, window, cx);
        cx.notify();
    }

    fn sync_window_title(&self, id: u64, window: &mut Window, cx: &App) {
        if self.tabs.get(self.active).is_some_and(|t| t.id == id) {
            window.set_window_title(&self.tab_title_at(self.active, cx));
        }
    }

    fn index_of(&self, id: u64) -> Option<usize> {
        self.tabs.iter().position(|t| t.id == id)
    }

    /// Cierra la pestaña `ix`; pide confirmación si hay un proceso vivo (salvo `force`).
    fn close_tab(&mut self, ix: usize, force: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(ix) else { return };
        let confirm = Settings::get(cx).config.window.confirm_close_running;
        if !force && confirm && tab.terminal.read(cx).has_running_process() {
            let id = tab.id;
            let (msg, ok, cancel) = (t!("confirm-close-running"), t!("confirm-ok"), t!("confirm-cancel"));
            let answer = window.prompt(PromptLevel::Warning, &msg, None, &[ok.as_str(), cancel.as_str()], cx);
            cx.spawn_in(window, async move |this, cx| {
                if answer.await == Ok(0) {
                    let _ = this.update_in(cx, |ws, window, cx| {
                        if let Some(ix) = ws.index_of(id) {
                            ws.close_tab(ix, true, window, cx);
                        }
                    });
                }
            })
            .detach();
            return;
        }
        self.tabs.remove(ix);
        if self.tabs.is_empty() {
            // Última pestaña: se cierra la ventana (y la app si era la única).
            window.remove_window();
            return;
        }
        let next = if ix < self.active { self.active - 1 } else { self.active.min(self.tabs.len() - 1) };
        self.activate(next, window, cx);
    }

    /// Cierra la pestaña activa sin confirmar (bench).
    pub fn close_active_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_tab(self.active, true, window, cx);
    }

    fn close_others(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let others: Vec<u64> = self.tabs.iter().map(|t| t.id).filter(|&i| i != id).collect();
        for other in others {
            if let Some(ix) = self.index_of(other) {
                self.close_tab(ix, false, window, cx);
            }
        }
        if let Some(ix) = self.index_of(id) {
            self.activate(ix, window, cx);
        }
    }

    fn duplicate(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.index_of(id) else { return };
        let cwd = self.tabs[ix].terminal.read(cx).cwd_path().map(Into::into);
        let name = self.tabs[ix].name.clone();
        self.active = ix;
        self.open_tab_in(cwd, window, cx);
        if let Some(t) = self.tabs.get_mut(self.active) {
            t.name = name;
        }
    }

    fn goto(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if ix < self.tabs.len() {
            self.activate(ix, window, cx);
        }
    }

    fn step(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let n = self.tabs.len() as isize;
        self.activate((self.active as isize + delta).rem_euclid(n) as usize, window, cx);
    }

    /// Mueve la pestaña `id` a la posición `to` (arrastrar y soltar o `⌘⌥↑/↓`).
    fn move_tab(&mut self, id: u64, to: usize, cx: &mut Context<Self>) {
        let Some(from) = self.index_of(id) else { return };
        let to = to.min(self.tabs.len() - 1);
        if from == to {
            return;
        }
        let active_id = self.tabs[self.active].id;
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        self.active = self.index_of(active_id).unwrap_or(0);
        cx.notify();
    }

    fn move_active(&mut self, delta: isize, cx: &mut Context<Self>) {
        let to = self.active as isize + delta;
        if (0..self.tabs.len() as isize).contains(&to) {
            let id = self.tabs[self.active].id;
            self.move_tab(id, to as usize, cx);
        }
    }

    fn start_rename(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.index_of(id) else { return };
        self.menu = None;
        let current = self.tab_title_at(ix, cx);
        let input = cx.new(|cx| {
            let mut i = TextInput::new("", cx);
            i.set_text(&current, cx);
            i
        });
        let sub = cx.subscribe_in(&input, window, move |ws, _, ev: &InputEvent, window, cx| {
            if let (InputEvent::Submit(text), Some(ix)) = (ev, ws.index_of(id)) {
                let text = text.trim();
                ws.tabs[ix].name = (!text.is_empty()).then(|| SharedString::from(text.to_owned()));
            }
            ws.renaming = None;
            if let Some(t) = ws.terminal() {
                window.focus(&t.focus_handle(cx));
            }
            ws.sync_window_title(id, window, cx);
            cx.notify();
        });
        window.focus(&input.focus_handle(cx));
        self.renaming = Some((id, input, sub));
        cx.notify();
    }

    /// La configuración, el tema o el idioma cambiaron: se aplica sin reiniciar nada.
    fn settings_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let s = Settings::get(cx);
        window_background(window, s);
        let (terminal_settings, theme) = (s.terminal.clone(), s.theme.clone());
        for tab in &self.tabs {
            let (ts, th) = (terminal_settings.clone(), theme.clone());
            tab.terminal.update(cx, |t, cx| t.apply_settings(ts, th, window, cx));
        }
        self.show_toast_if_new(cx);
        cx.notify();
    }

    fn show_toast_if_new(&mut self, cx: &mut Context<Self>) {
        let Some(toast) = Settings::get(cx).toast.clone() else { return };
        if toast.id == self.toast_seen {
            return;
        }
        self.toast_seen = toast.id;
        self.toast = Some(toast.message);
        // Un único temporizador de un disparo: no mantiene frames vivos en reposo.
        self.toast_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(TOAST_TIME).await;
            let _ = this.update(cx, |ws, cx| {
                ws.toast = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Título de la pestaña: el del usuario, el de la sesión (OSC 0/2) o el proceso en primer plano.
    fn tab_title_at(&self, ix: usize, cx: &App) -> SharedString {
        let Some(tab) = self.tabs.get(ix) else { return t!("app-name").into() };
        if let Some(n) = &tab.name {
            return n.clone();
        }
        let t = tab.terminal.read(cx);
        [t.title(), t.process_name()].into_iter().find(|s| !s.is_empty()).cloned().unwrap_or_else(|| t!("tab-default-title").into())
    }

    fn titlebar(&self, cx: &App) -> impl IntoElement {
        let s = Settings::get(cx);
        let (th, o) = (&s.theme, s.config.appearance.background_opacity);
        div()
            .id("titlebar")
            .h(px(TITLEBAR_HEIGHT))
            .flex_none()
            .w_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(tint(th.surface, o))
            .border_b_1()
            .border_color(rgb(th.border))
            .text_size(px(12.))
            .text_color(rgb(th.muted))
            .on_mouse_down(MouseButton::Left, |ev, window, _| {
                if ev.click_count == 2 {
                    window.titlebar_double_click();
                } else {
                    window.start_window_move();
                }
            })
            .child(self.tab_title_at(self.active, cx))
    }

    fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let s = Settings::get(cx);
        let (th, o) = (s.theme.clone(), s.config.appearance.background_opacity);
        let width = s.config.window.left_sidebar_width;
        let rows: Vec<_> = (0..self.tabs.len()).map(|ix| self.tab_row(ix, &th, cx)).collect();
        div()
            .w(px(width))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .bg(tint(th.surface, o))
            .border_r_1()
            .border_color(rgb(th.border))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_3()
                    .pt_3()
                    .pb_1()
                    .child(div().text_size(px(11.)).text_color(rgb(th.muted)).child(t!("tabs-heading")))
                    .child(
                        div()
                            .id("new-tab")
                            .px_1()
                            .rounded_sm()
                            .text_size(px(14.))
                            .text_color(rgb(th.muted))
                            .cursor_pointer()
                            .hover(|d| d.bg(rgb(th.surface_hover)).text_color(rgb(th.fg)))
                            .on_click(cx.listener(|ws, _, window, cx| ws.new_tab(window, cx)))
                            .child("+"),
                    ),
            )
            .child(div().id("tab-list").flex().flex_col().flex_1().min_h_0().overflow_y_scroll().children(rows))
    }

    fn tab_row(&self, ix: usize, th: &bt_config::theme::Theme, cx: &mut Context<Self>) -> gpui::AnyElement {
        let tab = &self.tabs[ix];
        let (id, active) = (tab.id, ix == self.active);
        let title = self.tab_title_at(ix, cx);
        let sub = tab.terminal.read(cx).cwd().clone();
        let group: SharedString = format!("tab-{id}").into();
        let (hover, fg, muted, accent) = (th.surface_hover, th.fg, th.muted, th.accent);
        let label = match &self.renaming {
            Some((rid, input, _)) if *rid == id => div().child(input.clone()).into_any_element(),
            _ => div()
                .flex_1()
                .min_w_0()
                .child(div().text_size(px(13.)).text_color(rgb(fg)).truncate().child(title.clone()))
                .when(!sub.is_empty(), |d| d.child(div().text_size(px(11.)).text_color(rgb(muted)).truncate().child(sub)))
                .into_any_element(),
        };
        div()
            .id(("tab", id as usize))
            .group(group.clone())
            .mx_2()
            .px_2()
            .py_1()
            .rounded_md()
            .flex()
            .items_center()
            .gap_1()
            .cursor_pointer()
            .when(active, |d| d.bg(rgb(hover)))
            .hover(move |d| d.bg(rgb(hover)))
            .drag_over::<DragTab>(move |d, _, _, _| d.border_t_2().border_color(rgb(accent)))
            .on_drag(DragTab { id, title: title.clone() }, |d, _, _, cx| cx.new(|_| d.clone()))
            .on_drop(cx.listener(move |ws, d: &DragTab, _, cx| {
                if let Some(to) = ws.index_of(id) {
                    ws.move_tab(d.id, to, cx);
                }
            }))
            .on_click(cx.listener(move |ws, _, window, cx| {
                if let Some(ix) = ws.index_of(id) {
                    ws.activate(ix, window, cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |ws, ev: &gpui::MouseDownEvent, _, cx| {
                    ws.menu = Some((id, ev.position));
                    cx.notify();
                }),
            )
            .child(label)
            .child(
                div()
                    .id(("tab-close", id as usize))
                    .flex_none()
                    .px_1()
                    .rounded_sm()
                    .text_size(px(12.))
                    .text_color(rgb(muted))
                    .invisible()
                    .group_hover(group, |d| d.visible())
                    .hover(move |d| d.text_color(rgb(fg)))
                    .on_click(cx.listener(move |ws, _, window, cx| {
                        cx.stop_propagation();
                        if let Some(ix) = ws.index_of(id) {
                            ws.close_tab(ix, false, window, cx);
                        }
                    }))
                    .child("×"),
            )
            .into_any_element()
    }

    /// Menú contextual de una pestaña (clic derecho): fondo transparente que lo cierra al pulsar fuera.
    fn context_menu(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let (id, pos) = self.menu?;
        let th = Settings::get(cx).theme.clone();
        let item = |key: &'static str, label: String, f: fn(&mut Workspace, u64, &mut Window, &mut Context<Workspace>)| {
            div()
                .id(key)
                .px_3()
                .py_1()
                .text_size(px(12.))
                .text_color(rgb(th.fg))
                .cursor_pointer()
                .hover(|d| d.bg(rgb(th.surface_hover)))
                .on_click(cx.listener(move |ws, _, window, cx| {
                    ws.menu = None;
                    f(ws, id, window, cx);
                    cx.notify();
                }))
                .child(label)
        };
        Some(
            div()
                .id("menu-backdrop")
                .absolute()
                .size_full()
                .occlude()
                .on_mouse_down(MouseButton::Left, cx.listener(|ws, _, _, cx| {
                    ws.menu = None;
                    cx.notify();
                }))
                .on_mouse_down(MouseButton::Right, cx.listener(|ws, _, _, cx| {
                    ws.menu = None;
                    cx.notify();
                }))
                .child(
                    div()
                        .absolute()
                        .left(pos.x)
                        .top(pos.y)
                        .min_w(px(180.))
                        .py_1()
                        .rounded_md()
                        .bg(rgb(th.surface))
                        .border_1()
                        .border_color(rgb(th.border))
                        .child(item("m-rename", t!("tab-rename"), |ws, id, w, cx| ws.start_rename(id, w, cx)))
                        .child(item("m-dup", t!("tab-duplicate"), |ws, id, w, cx| ws.duplicate(id, w, cx)))
                        .child(item("m-close", t!("tab-close"), |ws, id, w, cx| {
                            if let Some(ix) = ws.index_of(id) {
                                ws.close_tab(ix, false, w, cx);
                            }
                        }))
                        .child(item("m-others", t!("tab-close-others"), |ws, id, w, cx| ws.close_others(id, w, cx))),
                ),
        )
    }

    fn toast_view(&self, cx: &App) -> Option<impl IntoElement> {
        let message = self.toast.clone()?;
        let th = &Settings::get(cx).theme;
        Some(
            div()
                .absolute()
                .right_3()
                .bottom_3()
                .max_w(px(420.))
                .px_3()
                .py_2()
                .rounded_md()
                .bg(rgb(th.surface))
                .border_1()
                .border_color(rgb(th.warning))
                .text_size(px(12.))
                .text_color(rgb(th.fg))
                .child(message),
        )
    }
}

impl Focusable for Workspace {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Workspace {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = Settings::get(cx);
        let (th, o) = (s.theme.clone(), s.config.appearance.background_opacity);
        div()
            .track_focus(&self.focus)
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(tint(th.bg, o))
            .text_color(rgb(th.fg))
            .on_action(cx.listener(|ws, _: &ToggleSidebar, _, cx| {
                ws.sidebar = !ws.sidebar;
                cx.notify();
            }))
            // Una sola pestaña y un panel: cerrar el panel cierra la ventana (y la app).
            .on_action(cx.listener(|ws, _: &NewTab, window, cx| ws.new_tab(window, cx)))
            // Un panel por pestaña (hasta la Fase 2c): cerrar el panel cierra la pestaña.
            .on_action(cx.listener(|ws, _: &ClosePane, window, cx| ws.close_tab(ws.active, false, window, cx)))
            .on_action(cx.listener(|ws, _: &CloseTab, window, cx| ws.close_tab(ws.active, false, window, cx)))
            .on_action(cx.listener(|ws, _: &CloseOtherTabs, window, cx| {
                if let Some(id) = ws.tabs.get(ws.active).map(|t| t.id) {
                    ws.close_others(id, window, cx)
                }
            }))
            .on_action(cx.listener(|ws, _: &NextTab, window, cx| ws.step(1, window, cx)))
            .on_action(cx.listener(|ws, _: &PrevTab, window, cx| ws.step(-1, window, cx)))
            .on_action(cx.listener(|ws, _: &MoveTabUp, _, cx| ws.move_active(-1, cx)))
            .on_action(cx.listener(|ws, _: &MoveTabDown, _, cx| ws.move_active(1, cx)))
            .on_action(cx.listener(|ws, _: &GotoTab1, w, cx| ws.goto(0, w, cx)))
            .on_action(cx.listener(|ws, _: &GotoTab2, w, cx| ws.goto(1, w, cx)))
            .on_action(cx.listener(|ws, _: &GotoTab3, w, cx| ws.goto(2, w, cx)))
            .on_action(cx.listener(|ws, _: &GotoTab4, w, cx| ws.goto(3, w, cx)))
            .on_action(cx.listener(|ws, _: &GotoTab5, w, cx| ws.goto(4, w, cx)))
            .on_action(cx.listener(|ws, _: &GotoTab6, w, cx| ws.goto(5, w, cx)))
            .on_action(cx.listener(|ws, _: &GotoTab7, w, cx| ws.goto(6, w, cx)))
            .on_action(cx.listener(|ws, _: &GotoTab8, w, cx| ws.goto(7, w, cx)))
            // ⌘9 va a la última pestaña (como en los navegadores).
            .on_action(cx.listener(|ws, _: &GotoTab9, w, cx| ws.goto(ws.tabs.len().saturating_sub(1), w, cx)))
            .on_action(cx.listener(|_, _: &FontIncrease, _, cx| settings::adjust_font(cx, FontAdjust::Increase)))
            .on_action(cx.listener(|_, _: &FontDecrease, _, cx| settings::adjust_font(cx, FontAdjust::Decrease)))
            .on_action(cx.listener(|_, _: &FontReset, _, cx| settings::adjust_font(cx, FontAdjust::Reset)))
            .child(self.titlebar(cx))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .when(self.sidebar, |d| d.child(self.sidebar(cx)))
                    .child(div().flex_1().min_w_0().h_full().when_some(self.terminal().cloned(), |d, t| d.child(t))),
            )
            .children(self.context_menu(cx))
            .children(self.toast_view(cx))
    }
}
