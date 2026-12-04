//! Raíz de la ventana: barra de título propia, barra izquierda, terminal, markdown e input.

use bt_term::{Reactor, SpawnOptions};
use gpui::{
    actions, div, prelude::*, px, rgb, AnyView, App, Context, Entity, FocusHandle, Focusable, MouseButton,
    SharedString, StyleRefinement, Subscription, Window,
};

use crate::markdown::MarkdownView;
use crate::terminal::{TerminalEvent, TerminalView};
use crate::theme;
use crate::widgets::input::{InputEvent, TextInput};

actions!(workspace, [ToggleSidebar, ToggleMarkdown, FocusInput, FocusTerminal]);

pub const TITLEBAR_HEIGHT: f32 = 28.;
const SIDEBAR_WIDTH: f32 = 240.;
const MARKDOWN_WIDTH: f32 = 380.;

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        gpui::KeyBinding::new("cmd-b", ToggleSidebar, None),
        gpui::KeyBinding::new("cmd-shift-m", ToggleMarkdown, None),
        gpui::KeyBinding::new("cmd-l", FocusInput, None),
        gpui::KeyBinding::new("escape", FocusTerminal, Some("TextInput")),
    ]);
}

pub struct WorkspaceOptions {
    pub spawn: SpawnOptions,
    /// Ventana vacía (sin terminal ni vistas): mide la base de GPUI.
    pub empty: bool,
}

struct Folder {
    name: &'static str,
    expanded: bool,
    notes: &'static [&'static str],
}

pub struct Workspace {
    focus: FocusHandle,
    terminal: Option<Entity<TerminalView>>,
    markdown: Option<Entity<MarkdownView>>,
    input: Option<Entity<TextInput>>,
    tree: Vec<Folder>,
    sidebar: bool,
    show_markdown: bool,
    _subs: Vec<Subscription>,
}

impl Workspace {
    pub fn new(reactor: &Reactor, opts: WorkspaceOptions, window: &mut Window, cx: &mut Context<Self>) -> std::io::Result<Self> {
        let mut ws = Self {
            focus: cx.focus_handle(),
            terminal: None,
            markdown: None,
            input: None,
            tree: vec![
                Folder { name: "Project · ballesterm", expanded: true, notes: &["deploy.md", "db-reset.md"] },
                Folder { name: "Global", expanded: true, notes: &["git.md", "docker.md"] },
            ],
            sidebar: true,
            show_markdown: true,
            _subs: Vec::new(),
        };
        if opts.empty {
            return Ok(ws);
        }
        let terminal = TerminalView::spawn(reactor, opts.spawn, window, cx)?;
        ws._subs.push(cx.subscribe(&terminal, |_, _, ev, cx| match ev {
            TerminalEvent::TitleChanged | TerminalEvent::Exited => cx.notify(),
        }));
        let input = cx.new(|cx| TextInput::new("Escribe un comando y pulsa ⏎ (se envía a la terminal)", cx));
        let term = terminal.clone();
        ws._subs.push(cx.subscribe(&input, move |_, _, ev: &InputEvent, cx| match ev {
            InputEvent::Submit(text) => {
                let mut bytes = text.clone().into_bytes();
                bytes.push(b'\r');
                term.read(cx).session().write(&bytes);
            }
        }));
        window.focus(&terminal.focus_handle(cx));
        ws.markdown = Some(cx.new(|_| MarkdownView::new(include_str!("../assets/welcome.md"))));
        ws.terminal = Some(terminal);
        ws.input = Some(input);
        Ok(ws)
    }

    pub fn terminal(&self) -> Option<&Entity<TerminalView>> {
        self.terminal.as_ref()
    }

    fn titlebar(&self, cx: &App) -> impl IntoElement {
        let title: SharedString = self
            .terminal
            .as_ref()
            .map(|t| t.read(cx).title().clone())
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| "ballesterm".into());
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
            .child(title)
    }

    fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tab_title: SharedString = self
            .terminal
            .as_ref()
            .map(|t| t.read(cx).title().clone())
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| "zsh".into());
        let section = |label: &'static str| {
            div().px_3().pt_3().pb_1().text_size(px(11.)).text_color(rgb(theme::MUTED)).child(label)
        };
        let tab = |id: usize, title: SharedString, sub: &'static str, active: bool| {
            div()
                .id(("tab", id))
                .mx_2()
                .px_2()
                .py_1()
                .rounded_md()
                .when(active, |d| d.bg(rgb(theme::SURFACE_HOVER)))
                .hover(|s| s.bg(rgb(theme::SURFACE_HOVER)))
                .child(div().text_size(px(13.)).text_color(rgb(theme::FG)).truncate().child(title))
                .child(div().text_size(px(11.)).text_color(rgb(theme::MUTED)).truncate().child(sub))
        };
        div()
            .w(px(SIDEBAR_WIDTH))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .bg(rgb(theme::SURFACE))
            .border_r_1()
            .border_color(rgb(theme::BORDER))
            .child(section("TABS"))
            .child(tab(0, tab_title, "~/Personal/projects/ballesterm", true))
            .child(tab(1, "aws-emulator".into(), "~/Dev/aws-emulator", false))
            .child(tab(2, "zsh".into(), "~", false))
            .child(div().mt_3().h(px(1.)).bg(rgb(theme::BORDER)))
            .child(section("WIKI"))
            .children(self.tree.iter().enumerate().map(|(i, f)| {
                div()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .id(("folder", i))
                            .mx_2()
                            .px_2()
                            .py_0p5()
                            .rounded_md()
                            .text_size(px(12.))
                            .text_color(rgb(theme::FG))
                            .hover(|s| s.bg(rgb(theme::SURFACE_HOVER)))
                            .on_click(cx.listener(move |ws, _, _, cx| {
                                ws.tree[i].expanded = !ws.tree[i].expanded;
                                cx.notify();
                            }))
                            .child(format!("{} {}", if f.expanded { "▾" } else { "▸" }, f.name)),
                    )
                    .when(f.expanded, |d| {
                        d.children(f.notes.iter().map(|n| {
                            div().ml_6().px_2().py_0p5().text_size(px(12.)).text_color(rgb(theme::MUTED)).child(*n)
                        }))
                    })
            }))
    }
}

impl Focusable for Workspace {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Workspace {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let cached = |v: AnyView| v.cached(StyleRefinement::default().size_full());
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
            .on_action(cx.listener(|ws, _: &ToggleMarkdown, _, cx| {
                ws.show_markdown = !ws.show_markdown;
                cx.notify();
            }))
            .on_action(cx.listener(|ws, _: &FocusInput, window, cx| {
                if let Some(i) = &ws.input {
                    window.focus(&i.focus_handle(cx));
                }
            }))
            .on_action(cx.listener(|ws, _: &FocusTerminal, window, cx| {
                if let Some(t) = &ws.terminal {
                    window.focus(&t.focus_handle(cx));
                }
            }))
            .child(self.titlebar(cx))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .when(self.sidebar, |d| d.child(self.sidebar(cx)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .flex()
                            .flex_col()
                            .when_some(self.terminal.clone(), |d, t| d.child(div().flex_1().min_h_0().child(t)))
                            .when_some(self.input.clone(), |d, i| {
                                d.child(div().flex_none().p_2().border_t_1().border_color(rgb(theme::BORDER)).child(i))
                            }),
                    )
                    .when(self.show_markdown, |d| {
                        d.when_some(self.markdown.clone(), |d, m| {
                            d.child(
                                div()
                                    .w(px(MARKDOWN_WIDTH))
                                    .flex_none()
                                    .h_full()
                                    .border_l_1()
                                    .border_color(rgb(theme::BORDER))
                                    .child(cached(m.into())),
                            )
                        })
                    }),
            )
    }
}
