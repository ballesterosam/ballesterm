//! Popover de Actividad (§3.9). Solo muestrea mientras está abierto: la tarea de 1 Hz vive en
//! `Activity` y se cancela al soltarla, así que cerrado no hay temporizadores ni frames.

use super::*;
use crate::activity::{human_bytes, sparkline, Series};
use gpui::{AnyElement, ClipboardItem, Task};
use std::time::{Duration, Instant};

pub(super) struct Activity {
    main: Series,
    helper: Series,
    _task: Task<()>,
}

/// Fila de la tabla por pestaña.
struct TabUsage {
    title: String,
    bytes: u64,
    ptys: usize,
    children: usize,
}

impl Workspace {
    pub(super) fn toggle_activity(&mut self, cx: &mut Context<Self>) {
        if self.activity.take().is_some() {
            cx.notify();
            return;
        }
        let task = cx.spawn(async move |this, cx| {
            loop {
                if this.update(cx, |ws, cx| ws.sample_activity(cx)).is_err() {
                    return;
                }
                cx.background_executor().timer(Duration::from_secs(1)).await;
            }
        });
        self.activity = Some(Activity { main: Series::default(), helper: Series::default(), _task: task });
        cx.notify();
    }

    fn sample_activity(&mut self, cx: &mut Context<Self>) {
        let helper_pid = self.agents.as_ref().and_then(|m| m.read(cx).helper_pid());
        let Some(a) = self.activity.as_mut() else { return };
        let now = Instant::now();
        let me = std::process::id() as i32;
        a.main.push(bt_platform::stats::footprint_bytes(me).unwrap_or(0), bt_platform::stats::cpu_ns(me).unwrap_or(0), now);
        if let Some(pid) = helper_pid.map(|p| p as i32) {
            a.helper.push(bt_platform::stats::footprint_bytes(pid).unwrap_or(0), bt_platform::stats::cpu_ns(pid).unwrap_or(0), now);
        }
        cx.notify();
    }

    fn tab_usage(&self, cx: &App) -> Vec<TabUsage> {
        (0..self.tabs.len())
            .map(|ix| {
                let tab = &self.tabs[ix];
                let (mut bytes, mut children) = (0, 0);
                for p in tab.panes.values() {
                    let t = p.terminal.read(cx);
                    let s = t.session();
                    bytes += s.grid_bytes();
                    children += bt_platform::proc::descendants(s.pid(), 4, 64).len();
                }
                TabUsage { title: self.tab_title_at(ix, cx).to_string(), bytes, ptys: tab.panes.len(), children }
            })
            .collect()
    }

    /// Texto para pegar en un informe: versión, sistema, configuración efectiva y métricas.
    fn diagnostics(&self, cx: &App) -> String {
        let mut out = format!("ballesterm {}\n", env!("CARGO_PKG_VERSION"));
        out.push_str(&format!("os {} {}\n", std::env::consts::OS, std::env::consts::ARCH));
        if let Some(a) = &self.activity {
            for (name, s) in [("main", &a.main), ("helper", &a.helper)] {
                if let (Some(m), Some(c)) = (s.last_mem(), s.last_cpu()) {
                    out.push_str(&format!("{name}: {} · {c:.1} % CPU\n", human_bytes(m)));
                }
            }
        }
        for t in self.tab_usage(cx) {
            out.push_str(&format!("tab \"{}\": {} · {} PTY · {} child processes\n", t.title, human_bytes(t.bytes), t.ptys, t.children));
        }
        out.push_str(&format!("\n{:#?}\n", Settings::get(cx).config));
        out
    }

    pub(super) fn activity_popover(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let a = self.activity.as_ref()?;
        let s = Settings::get(cx);
        let th = s.theme.clone();
        let (fg, muted, accent) = (th.fg, th.muted, th.accent);
        let proc_block = |name: String, series: &Series| {
            let mem = series.last_mem().map(human_bytes).unwrap_or_else(|| t!("activity-na"));
            let cpu = series.last_cpu().map(|c| format!("{c:.1} %")).unwrap_or_else(|| t!("activity-na"));
            let usage = format!("{mem} · {cpu}");
            div()
                .flex()
                .flex_col()
                .gap_0p5()
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .text_size(px(12.))
                        .child(div().text_color(rgb(fg)).child(name))
                        .child(div().text_color(rgb(muted)).child(usage)),
                )
                .child(div().text_size(px(10.)).text_color(rgb(accent)).child(sparkline(series.cpu.iter().map(|&c| f64::from(c)), 60, 5.0)))
                .child(div().text_size(px(10.)).text_color(rgb(muted)).child(sparkline(series.mem.iter().map(|&m| m as f64), 60, 1.0)))
        };
        let tabs: Vec<AnyElement> = self
            .tab_usage(cx)
            .into_iter()
            .map(|u| {
                div()
                    .flex()
                    .justify_between()
                    .gap_2()
                    .text_size(px(11.))
                    .child(div().flex_1().min_w_0().truncate().text_color(rgb(fg)).child(u.title))
                    .child(div().flex_none().text_color(rgb(muted)).child(t!("activity-tab", mem = human_bytes(u.bytes), ptys = u.ptys, children = u.children)))
                    .into_any_element()
            })
            .collect();
        let helper = proc_block(t!("activity-helper"), &a.helper);
        let main = proc_block(t!("activity-main"), &a.main);
        Some(
            div()
                .id("activity-popover")
                .absolute()
                .top(px(TITLEBAR_HEIGHT + 4.))
                .right_2()
                .w(px(340.))
                .flex()
                .flex_col()
                .gap_2()
                .p_3()
                .rounded_md()
                .bg(rgb(th.surface))
                .border_1()
                .border_color(rgb(th.border))
                .text_color(rgb(fg))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(div().text_size(px(11.)).text_color(rgb(muted)).child(t!("activity-heading")))
                .child(main)
                .when(self.agents.as_ref().is_some_and(|m| m.read(cx).helper_pid().is_some()), |d| d.child(helper))
                .child(div().text_size(px(11.)).text_color(rgb(muted)).child(t!("activity-tabs")))
                .children(tabs)
                .child(
                    div()
                        .id("activity-copy")
                        .text_size(px(11.))
                        .text_color(rgb(accent))
                        .cursor_pointer()
                        .hover(|d| d.underline())
                        .child(t!("activity-copy"))
                        .on_click(cx.listener(|ws, _, _, cx| {
                            let text = ws.diagnostics(cx);
                            cx.write_to_clipboard(ClipboardItem::new_string(text));
                            ws.show_toast(t!("activity-copied").into(), cx);
                        })),
                )
                .into_any_element(),
        )
    }
}
