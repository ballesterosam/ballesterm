//! Raíz de la ventana: barra de título propia, barra izquierda con la pestaña y la terminal.
//!
//! Fase 2a: una pestaña, pero con tema, ajustes y textos vivos (recarga en caliente). Las vistas de
//! wiki, markdown y el campo de entrada siguen en el crate (`markdown`, `widgets::input`) pero no se
//! enlazan hasta sus fases (3 y 5).

use std::time::Duration;

use bt_i18n::t;
use bt_term::{Reactor, SpawnOptions};
use gpui::{
    actions, div, prelude::*, px, rgb, App, Context, Entity, FocusHandle, Focusable, Hsla, MouseButton, SharedString, Subscription,
    Task, Window, WindowBackgroundAppearance,
};

use crate::settings::{self, FontAdjust, Settings};
use crate::terminal::{TerminalEvent, TerminalView};

actions!(app, [Quit, About]);
actions!(workspace, [ToggleSidebar, ClosePane, FontIncrease, FontDecrease, FontReset]);

pub const TITLEBAR_HEIGHT: f32 = 28.;
const TOAST_TIME: Duration = Duration::from_secs(6);

pub struct WorkspaceOptions {
    pub spawn: SpawnOptions,
    /// Ventana vacía (sin terminal): mide la base de GPUI.
    pub empty: bool,
}

pub struct Workspace {
    focus: FocusHandle,
    terminal: Option<Entity<TerminalView>>,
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
            terminal: None,
            sidebar: true,
            toast: None,
            toast_seen: 0,
            toast_task: None,
            _subs: Vec::new(),
        };
        window_background(window, Settings::get(cx));
        let (terminal_settings, theme) = (Settings::get(cx).terminal.clone(), Settings::get(cx).theme.clone());
        ws._subs.push(cx.observe_global_in::<Settings>(window, Self::settings_changed));
        ws._subs.push(window.observe_window_appearance(|_, cx| settings::system_appearance_changed(cx)));
        // Un aviso de arranque (p. ej. un atajo inválido) se muestra igual que los de recarga.
        ws.show_toast_if_new(cx);
        if opts.empty {
            return Ok(ws);
        }
        let terminal = TerminalView::spawn(reactor, terminal_settings, theme, opts.spawn, window, cx)?;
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

    /// La configuración, el tema o el idioma cambiaron: se aplica sin reiniciar nada.
    fn settings_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let s = Settings::get(cx);
        window_background(window, s);
        let (terminal_settings, theme) = (s.terminal.clone(), s.theme.clone());
        if let Some(t) = &self.terminal {
            t.update(cx, |t, cx| t.apply_settings(terminal_settings, theme, window, cx));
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

    /// Título de la pestaña: el de la sesión (OSC 0/2) o el proceso en primer plano.
    fn tab_title(&self, cx: &App) -> SharedString {
        let Some(t) = &self.terminal else { return t!("app-name").into() };
        let t = t.read(cx);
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
            .child(self.tab_title(cx))
    }

    fn sidebar(&self, cx: &App) -> impl IntoElement {
        let s = Settings::get(cx);
        let (th, o) = (&s.theme, s.config.appearance.background_opacity);
        let sub: SharedString = self.terminal.as_ref().map(|t| t.read(cx).cwd().clone()).unwrap_or_default();
        div()
            .w(px(s.config.window.left_sidebar_width))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .bg(tint(th.surface, o))
            .border_r_1()
            .border_color(rgb(th.border))
            .child(div().px_3().pt_3().pb_1().text_size(px(11.)).text_color(rgb(th.muted)).child(t!("tabs-heading")))
            .child(
                div()
                    .id(("tab", 0usize))
                    .mx_2()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .bg(rgb(th.surface_hover))
                    .child(div().text_size(px(13.)).text_color(rgb(th.fg)).truncate().child(self.tab_title(cx)))
                    .when(!sub.is_empty(), |d| d.child(div().text_size(px(11.)).text_color(rgb(th.muted)).truncate().child(sub))),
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
            .on_action(cx.listener(|_, _: &ClosePane, window, _| window.remove_window()))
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
                    .child(div().flex_1().min_w_0().h_full().when_some(self.terminal.clone(), |d, t| d.child(t))),
            )
            .children(self.toast_view(cx))
    }
}
