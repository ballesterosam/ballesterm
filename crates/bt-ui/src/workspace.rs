//! Raíz de la ventana: barra de título propia, barra izquierda con la pestaña y la terminal.
//!
//! Fase 1: una ventana y una pestaña. Las vistas de wiki, markdown y el campo de entrada siguen en
//! el crate (`markdown`, `widgets::input`) pero no se enlazan hasta sus fases (3 y 5).

use std::rc::Rc;

use bt_term::{Reactor, SpawnOptions};
use gpui::{actions, div, prelude::*, px, rgb, App, Context, Entity, FocusHandle, Focusable, MouseButton, SharedString, Subscription, Window};

use crate::terminal::{TerminalEvent, TerminalSettings, TerminalView};
use crate::theme;

actions!(workspace, [ToggleSidebar, ClosePane]);

pub const TITLEBAR_HEIGHT: f32 = 28.;
const SIDEBAR_WIDTH: f32 = 240.;

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        gpui::KeyBinding::new("cmd-b", ToggleSidebar, None),
        gpui::KeyBinding::new("cmd-w", ClosePane, None),
    ]);
}

pub struct WorkspaceOptions {
    pub spawn: SpawnOptions,
    pub settings: Rc<TerminalSettings>,
    /// Ventana vacía (sin terminal): mide la base de GPUI.
    pub empty: bool,
}

pub struct Workspace {
    focus: FocusHandle,
    terminal: Option<Entity<TerminalView>>,
    sidebar: bool,
    _subs: Vec<Subscription>,
}

impl Workspace {
    pub fn new(reactor: &Reactor, opts: WorkspaceOptions, window: &mut Window, cx: &mut Context<Self>) -> std::io::Result<Self> {
        let mut ws = Self { focus: cx.focus_handle(), terminal: None, sidebar: true, _subs: Vec::new() };
        if opts.empty {
            return Ok(ws);
        }
        let terminal = TerminalView::spawn(reactor, opts.settings, opts.spawn, window, cx)?;
        ws._subs.push(cx.subscribe(&terminal, |_, _, ev, cx| match ev {
            TerminalEvent::TitleChanged | TerminalEvent::Exited | TerminalEvent::Bell => cx.notify(),
        }));
        window.focus(&terminal.focus_handle(cx));
        ws.terminal = Some(terminal);
        Ok(ws)
    }

    pub fn terminal(&self) -> Option<&Entity<TerminalView>> {
        self.terminal.as_ref()
    }

    /// Título de la pestaña: el de la sesión (OSC 0/2) o el proceso en primer plano.
    fn tab_title(&self, cx: &App) -> SharedString {
        let Some(t) = &self.terminal else { return "ballesterm".into() };
        let t = t.read(cx);
        [t.title(), t.process_name()].into_iter().find(|s| !s.is_empty()).cloned().unwrap_or_else(|| "shell".into())
    }

    fn titlebar(&self, cx: &App) -> impl IntoElement {
        div()
            .id("titlebar")
            .h(px(TITLEBAR_HEIGHT))
            .flex_none()
            .w_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgb(theme::SURFACE))
            .border_b_1()
            .border_color(rgb(theme::BORDER))
            .text_size(px(12.))
            .text_color(rgb(theme::MUTED))
            .on_mouse_down(MouseButton::Left, |ev, window, _| {
                if ev.click_count == 2 {
                    window.titlebar_double_click();
                } else {
                    window.start_window_move();
                }
            })
            .child(self.tab_title(cx))
    }

    fn sidebar(&self, cx: &App) -> impl IntoElement {
        let sub: SharedString = self.terminal.as_ref().map(|t| t.read(cx).cwd().clone()).unwrap_or_default();
        div()
            .w(px(SIDEBAR_WIDTH))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .bg(rgb(theme::SURFACE))
            .border_r_1()
            .border_color(rgb(theme::BORDER))
            .child(div().px_3().pt_3().pb_1().text_size(px(11.)).text_color(rgb(theme::MUTED)).child("TABS"))
            .child(
                div()
                    .id(("tab", 0usize))
                    .mx_2()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .bg(rgb(theme::SURFACE_HOVER))
                    .child(div().text_size(px(13.)).text_color(rgb(theme::FG)).truncate().child(self.tab_title(cx)))
                    .when(!sub.is_empty(), |d| d.child(div().text_size(px(11.)).text_color(rgb(theme::MUTED)).truncate().child(sub))),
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
        div()
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(theme::BG))
            .text_color(rgb(theme::FG))
            .on_action(cx.listener(|ws, _: &ToggleSidebar, _, cx| {
                ws.sidebar = !ws.sidebar;
                cx.notify();
            }))
            // Una sola pestaña y un panel: cerrar el panel cierra la ventana (y la app).
            .on_action(cx.listener(|_, _: &ClosePane, window, _| window.remove_window()))
            .child(self.titlebar(cx))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .when(self.sidebar, |d| d.child(self.sidebar(cx)))
                    .child(div().flex_1().min_w_0().h_full().when_some(self.terminal.clone(), |d, t| d.child(t))),
            )
    }
}
