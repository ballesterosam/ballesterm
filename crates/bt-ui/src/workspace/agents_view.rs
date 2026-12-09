//! Barra derecha: panel de Agentes (§3.5). Vive como submódulo de `workspace` para usar sus
//! campos privados.

use super::*;
use crate::agents::{self, Quota, Row};
use bt_agents::{install, Agent, State};
use gpui::{AnyElement, ClipboardItem, KeyDownEvent};

/// Sección visible de la barra derecha.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RightPanel {
    Agents,
    Ports,
}

/// Colores de estado (§3.5): azul, ámbar, verde, rojo, gris.
fn state_color(th: &bt_config::theme::Theme, s: State) -> u32 {
    match s {
        State::Working => th.accent,
        State::Waiting | State::NeedsPermission => th.warning,
        State::Done => th.success,
        State::Error => th.error,
        State::Exited => th.muted,
    }
}

fn state_label(s: State) -> String {
    match s {
        State::Working => t!("agents-state-working"),
        State::Waiting => t!("agents-state-waiting"),
        State::NeedsPermission => t!("agents-state-permission"),
        State::Done => t!("agents-state-done"),
        State::Error => t!("agents-state-error"),
        State::Exited => t!("agents-state-exited"),
    }
}

// --- Cuota de uso ------------------------------------------------------------------------------

/// Nombre corto de la ventana: «5 h», «Semana», «30 d».
fn quota_label(w: &bt_ipc::proto::QuotaWindow) -> String {
    match w.minutes {
        10080 => t!("quota-window-week"),
        m if m > 0 && m < 1440 => t!("quota-window-hours", n = m.div_ceil(60)),
        m if m > 0 => t!("quota-window-days", n = m.div_ceil(1440)),
        _ => match w.id.as_str() {
            "five_hour" => t!("quota-window-hours", n = 5),
            "seven_day" => t!("quota-window-week"),
            id => id.to_string(),
        },
    }
}

/// Tiempo que falta, compacto: «3 d 4 h», «2 h 10 min», «12 min».
fn time_left(secs: u64) -> String {
    let (d, h, m) = (secs / 86400, secs % 86400 / 3600, secs % 3600 / 60);
    match (d, h) {
        (0, 0) => format!("{} min", m.max(1)),
        (0, _) if m > 0 => format!("{h} h {m} min"),
        (0, _) => format!("{h} h"),
        _ if h > 0 => format!("{d} d {h} h"),
        _ => format!("{d} d"),
    }
}

/// Lo que la UI pinta de una ventana: porcentaje usado (0 si ya se reinició), fracción del tiempo
/// de la ventana que ha pasado (si se sabe) y segundos que faltan para el reinicio.
#[derive(Debug, PartialEq)]
struct QuotaView {
    used: f32,
    elapsed: Option<f32>,
    left: Option<u64>,
}

fn quota_view(w: &bt_ipc::proto::QuotaWindow, now: u64) -> QuotaView {
    if w.resets_at == 0 {
        return QuotaView { used: w.used, elapsed: None, left: None };
    }
    if w.resets_at <= now {
        return QuotaView { used: 0.0, elapsed: None, left: Some(0) };
    }
    let left = w.resets_at - now;
    let elapsed = (w.minutes > 0).then(|| (1.0 - left as f32 / (w.minutes as f32 * 60.0)).clamp(0.0, 1.0));
    QuotaView { used: w.used, elapsed, left: Some(left) }
}

/// Color de la barra: rojo desde el 90 %, ámbar desde el 75 % o si se gasta más deprisa de lo que
/// pasa el tiempo (más de 15 puntos por delante), y el de acento en otro caso.
fn quota_color(th: &bt_config::theme::Theme, v: &QuotaView) -> u32 {
    let ahead = v.elapsed.is_some_and(|e| v.used > e * 100.0 + 15.0);
    if v.used >= 90.0 {
        th.error
    } else if v.used >= 75.0 || ahead {
        th.warning
    } else {
        th.accent
    }
}

fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// `ballesterm-hook` junto al ejecutable (en el `.app`, `Contents/MacOS/`).
fn hook_path() -> Option<std::path::PathBuf> {
    let p = exe_dir()?.join("ballesterm-hook");
    p.is_file().then_some(p)
}

impl Workspace {
    // --- Conexión con el modelo ---------------------------------------------------------------

    pub(super) fn init_agents(&mut self, cx: &mut Context<Self>) {
        if let Some(m) = self.agents.clone() {
            self._subs.push(cx.observe(&m, |ws, m, cx| {
                let key = ws.key;
                for (port, name) in m.update(cx, |m, _| m.take_stopped(key)) {
                    ws.show_toast(t!("ports-stopped", port = port, name = name).into(), cx);
                }
                cx.notify();
            }));
        }
        self.configure_agents(cx);
    }

    pub(super) fn configure_agents(&mut self, cx: &mut Context<Self>) {
        let (enabled, ports, notify) = {
            let c = &Settings::get(cx).config;
            (c.agents.enabled.clone(), c.ports.sanitized(), agents::Notify { waiting: c.agents.notify_waiting, done: c.agents.notify_done, badge: c.agents.dock_badge })
        };
        if let Some(m) = &self.agents {
            m.update(cx, |m, _| {
                m.configure(&enabled);
                m.configure_notify(notify);
                m.configure_ports(ports.scan_interval_ms, ports.probe_timeout_ms);
            });
        }
    }

    /// Publica los paneles de esta ventana al auxiliar (el modelo solo envía si algo cambió).
    pub(super) fn report_panes(&self, cx: &mut Context<Self>) {
        let Some(m) = self.agents.clone() else { return };
        let panes: Vec<bt_ipc::PaneInfo> = self
            .tabs
            .iter()
            .flat_map(|t| t.panes.values())
            .map(|p| {
                let t = p.terminal.read(cx);
                let s = t.session();
                bt_ipc::PaneInfo { pane: s.pane_id().to_string(), shell_pid: s.pid() as u32, running: false, title: t.title().to_string() }
            })
            .collect();
        let key = self.key;
        m.update(cx, |m, _| m.set_panes(key, panes));
    }

    pub(super) fn clear_agent_panes(&self, cx: &mut Context<Self>) {
        if let Some(m) = self.agents.clone() {
            let key = self.key;
            m.update(cx, |m, _| {
                m.set_panes(key, Vec::new());
                m.set_watch(key, false);
                m.set_ports_watch(key, false);
            });
        }
    }

    /// Filas en el orden en que se pintan: agrupadas por agente y, dentro, por urgencia.
    fn agent_rows(&self, cx: &App) -> Vec<Row> {
        let mut rows = self.agents.as_ref().map(|m| m.read(cx).ordered()).unwrap_or_default();
        rows.sort_by_key(|r| r.agent); // estable: conserva el orden por urgencia
        rows
    }

    // --- Mostrar / ocultar ----------------------------------------------------------------------

    pub(super) fn toggle_right(&mut self, panel: RightPanel, window: &mut Window, cx: &mut Context<Self>) {
        let focused = self.agents_focus.contains_focused(window, cx);
        match self.right {
            // Abierto y con el foco: ⇧⌘A lo cierra y devuelve el foco al terminal.
            Some(p) if p == panel && focused => self.close_right(window, cx),
            Some(p) if p == panel => window.focus(&self.agents_focus),
            _ => {
                self.right = Some(panel);
                self.sync_watch(cx);
                window.focus(&self.agents_focus);
            }
        }
        cx.notify();
    }

    /// Menú «Ver»: abre el panel derecho pedido, o lo cierra si ya está abierto.
    pub(super) fn panel_right(&mut self, panel: RightPanel, window: &mut Window, cx: &mut Context<Self>) {
        if self.right == Some(panel) {
            self.close_right(window, cx);
        } else {
            self.right = Some(panel);
            self.sync_watch(cx);
            window.focus(&self.agents_focus);
        }
        cx.notify();
    }

    fn close_right(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.right = None;
        self.sync_watch(cx);
        if let Some(t) = self.tabs.get(self.active) {
            window.focus(&t.terminal().focus_handle(cx));
        }
    }

    /// Cada sección solo vigila (y cuesta CPU en el auxiliar) mientras está visible.
    fn sync_watch(&self, cx: &mut Context<Self>) {
        if let Some(m) = self.agents.clone() {
            let (key, right) = (self.key, self.right);
            m.update(cx, |m, _| {
                m.set_watch(key, right == Some(RightPanel::Agents));
                m.set_ports_watch(key, right == Some(RightPanel::Ports));
            });
        }
    }

    // --- Acciones sobre sesiones ----------------------------------------------------------------

    /// Enfoca el panel con ese `BALLESTERM_PANE_ID` si está en esta ventana.
    pub(super) fn go_to_pane(&mut self, uuid: &str, keep_panel_focus: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let found = self.tabs.iter().enumerate().find_map(|(ix, t)| t.panes.iter().find(|(_, p)| p.terminal.read(cx).session().pane_id() == uuid).map(|(id, _)| (ix, *id)));
        let Some((ix, pane)) = found else { return false };
        let tab = &mut self.tabs[ix];
        tab.active_pane = pane;
        if tab.zoomed.is_some_and(|z| z != pane) {
            tab.zoomed = None;
        }
        self.activate(ix, window, cx);
        // Con el ratón el foco se queda en la barra (para poder pulsar `s` enseguida).
        if keep_panel_focus && self.right.is_some() {
            window.focus(&self.agents_focus);
        }
        window.activate_window();
        true
    }

    /// Grupo de procesos en primer plano del panel (si hay un comando en marcha, no el shell).
    fn foreground_pgid(&self, uuid: &str, cx: &App) -> Option<i32> {
        self.tabs.iter().flat_map(|t| t.panes.values()).find_map(|p| {
            let s = p.terminal.read(cx);
            let s = s.session();
            (s.pane_id() == uuid).then(|| s.foreground_pid().filter(|&g| g > 1 && g != s.pid())).flatten()
        })
    }

    pub(super) fn jump_waiting(&mut self, cx: &mut Context<Self>) {
        let Some(m) = &self.agents else { return };
        let Some(uuid) = m.read(cx).longest_waiting().map(|r| r.pane.clone()) else { return };
        cx.defer(move |cx| go_to_session(cx, &uuid));
    }

    fn agent_go(&mut self, row: &Row, keep_panel_focus: bool, cx: &mut Context<Self>) {
        let uuid = row.pane.clone();
        cx.defer(move |cx| go_to_session_with(cx, &uuid, keep_panel_focus));
    }

    fn agent_stop(&mut self, row: &Row, cx: &mut Context<Self>) {
        let uuid = row.pane.clone();
        cx.defer(move |cx| stop_session(cx, &uuid));
    }

    // --- Integraciones --------------------------------------------------------------------------

    /// Instala (o quita) las integraciones: enseña el diff y pide confirmación.
    pub(super) fn integrations(&mut self, install_it: bool, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(hook), Some(home)) = (hook_path(), std::env::var_os("HOME").map(std::path::PathBuf::from)) else {
            return self.show_toast(t!("agents-no-hook").into(), cx);
        };
        let plans: Vec<install::Plan> = install::INSTALLABLE.iter().filter_map(|&a| install::plan(a, &home, &hook, install_it).ok()).collect();
        let conflicts: Vec<String> = plans.iter().filter_map(|p| p.conflict.as_ref().map(|c| format!("{}: {c}", p.agent.display_name()))).collect();
        let changing: Vec<install::Plan> = plans.into_iter().filter(|p| p.changed()).collect();
        if changing.is_empty() {
            let msg = if conflicts.is_empty() { t!("agents-install-nothing") } else { t!("agents-install-skipped", details = conflicts.join("; ")) };
            return self.show_toast(msg.into(), cx);
        }
        let full: String = changing.iter().map(|p| p.diff()).collect::<Vec<_>>().join("\n");
        let diff_path = bt_config::support_dir().map(|d| d.join("integrations.diff"));
        if let Some(p) = &diff_path {
            let _ = std::fs::create_dir_all(p.parent().unwrap_or(p));
            let _ = std::fs::write(p, &full);
        }
        const SHOWN_LINES: usize = 36;
        let lines: Vec<&str> = full.lines().collect();
        let mut detail = format!("{}\n\n{}", t!("agents-install-detail"), lines.iter().take(SHOWN_LINES).copied().collect::<Vec<_>>().join("\n"));
        if lines.len() > SHOWN_LINES {
            let path = diff_path.as_ref().map(|p| p.display().to_string()).unwrap_or_default();
            detail.push_str(&format!("\n{}", t!("agents-diff-more", n = lines.len() - SHOWN_LINES, path = path)));
        }
        let (title, yes, cancel) =
            (if install_it { t!("agents-install-title") } else { t!("agents-uninstall-title") }, if install_it { t!("agents-install-yes") } else { t!("agents-uninstall-yes") }, t!("confirm-cancel"));
        let answer = window.prompt(PromptLevel::Info, &title, Some(&detail), &[yes.as_str(), cancel.as_str()], cx);
        cx.spawn_in(window, async move |this, cx| {
            if answer.await != Ok(0) {
                return;
            }
            let _ = this.update_in(cx, |ws, _, cx| ws.apply_integrations(&changing, conflicts, install_it, cx));
        })
        .detach();
    }

    fn apply_integrations(&mut self, plans: &[install::Plan], conflicts: Vec<String>, install_it: bool, cx: &mut Context<Self>) {
        let mut done = Vec::new();
        let mut errors = Vec::new();
        for p in plans {
            match install::apply(p) {
                Ok(()) => done.push(p.agent.display_name()),
                Err(e) => errors.push(t!("agents-install-failed", path = p.path.display().to_string(), error = e.to_string())),
            }
        }
        let mut parts = Vec::new();
        if !done.is_empty() {
            let names = done.join(", ");
            parts.push(if install_it { t!("agents-install-done", names = names) } else { t!("agents-uninstall-done", names = names) });
        }
        parts.extend(errors);
        if !conflicts.is_empty() {
            parts.push(t!("agents-install-skipped", details = conflicts.join("; ")));
        }
        self.show_toast(parts.join(" · ").into(), cx);
    }

    // --- Vista ------------------------------------------------------------------------------------

    pub(super) fn right_bar(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        match self.right? {
            RightPanel::Agents => Some(self.agents_panel(cx)),
            RightPanel::Ports => Some(self.ports_panel(cx)),
        }
    }

    fn agents_panel(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let s = Settings::get(cx);
        let (th, o, width) = (s.theme.clone(), s.config.appearance.background_opacity, crate::layout::width(cx, crate::layout::Side::Right));
        let rows = self.agent_rows(cx);
        let (working, waiting) = self.agents.as_ref().map(|m| m.read(cx).counts()).unwrap_or((0, 0));
        let helper_up = self.agents.as_ref().is_none_or(|m| m.read(cx).helper_up());
        self.agent_sel = self.agent_sel.min(rows.len().saturating_sub(1));
        let heading = if waiting > 0 {
            t!("agents-heading-waiting", n = waiting)
        } else if working > 0 {
            t!("agents-heading-working", n = working)
        } else {
            t!("agents-heading")
        };
        let (fg, muted, accent) = (th.fg, th.muted, th.accent);
        let link = |id: &'static str, label: String| {
            div().id(id).text_size(px(11.)).text_color(rgb(accent)).cursor_pointer().hover(|d| d.underline()).child(label)
        };
        let mut items = self.agent_groups(&rows, &th, cx);
        if rows.is_empty() {
            items.push(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .px_3()
                    .py_4()
                    .child(div().text_size(px(12.)).text_color(rgb(muted)).child(t!("agents-empty")))
                    .child(link("agents-install", t!("agents-install-link")).on_click(cx.listener(|ws, _, window, cx| ws.integrations(true, window, cx))))
                    .into_any_element(),
            );
        }
        let body = div().id("agent-list").flex().flex_col().flex_1().min_h_0().overflow_y_scroll().children(items).into_any_element();
        div()
            .id("agents-panel")
            .key_context("AgentsPanel")
            .track_focus(&self.agents_focus)
            .on_key_down(cx.listener(|ws, ev: &KeyDownEvent, window, cx| ws.agents_key(ev, window, cx)))
            .w(px(width))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .bg(tint(th.surface, o))
            .child(div().px_3().pt_3().pb_1().text_size(px(11.)).text_color(rgb(muted)).child(heading))
            .when(!helper_up, |d| d.child(div().px_3().pb_1().text_size(px(11.)).text_color(rgb(th.warning)).child(t!("agents-helper-down"))))
            .child(body)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .px_3()
                    .py_2()
                    .border_t_1()
                    .border_color(rgb(th.border))
                    .child(div().text_size(px(10.)).text_color(rgb(muted)).child(t!("agents-hint")))
                    .when(!rows.is_empty(), |d| {
                        d.child(link("agents-install2", t!("agents-install-link")).on_click(cx.listener(|ws, _, window, cx| ws.integrations(true, window, cx))))
                    })
                    .child(link("agents-uninstall", t!("agents-uninstall-link")).text_color(rgb(muted)).on_click(cx.listener(|ws, _, window, cx| ws.integrations(false, window, cx)))),
            )
            .text_color(rgb(fg))
            .on_mouse_down(MouseButton::Left, cx.listener(move |ws, _, window, _| window.focus(&ws.agents_focus)))
            .into_any_element()
    }

    /// Un bloque por agente, en el orden de `Agent`: cabecera, barras de cuota (si las publica)
    /// y debajo sus sesiones. `rows` ya viene agrupado así (ver `agent_rows`).
    fn agent_groups(&self, rows: &[Row], th: &bt_config::theme::Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let quotas: Vec<Quota> = self.agents.as_ref().map(|m| m.read(cx).quotas().filter(|q| !q.windows.is_empty()).cloned().collect()).unwrap_or_default();
        let mut agents: Vec<Agent> = rows.iter().map(|r| r.agent).chain(quotas.iter().map(|q| q.agent)).collect();
        agents.sort();
        agents.dedup();
        let now = now_secs();
        let mut out = Vec::new();
        for agent in agents {
            let quota = quotas.iter().find(|q| q.agent == agent);
            // Cabecera de grupo: más grande, en negrita, sobre una banda con filo de acento para que
            // destaque frente a las filas de sesión (13 px).
            let head = div()
                .flex()
                .items_center()
                .gap_2()
                .px_3()
                .py_1p5()
                .bg(rgb(th.surface_hover))
                .border_b_1()
                .border_color(rgb(th.border))
                .child(div().flex_none().w(px(3.)).h(px(16.)).rounded_sm().bg(rgb(th.accent)))
                .child(div().flex_1().min_w_0().truncate().text_size(px(15.)).font_weight(gpui::FontWeight::BOLD).text_color(rgb(th.fg)).child(agent.display_name()))
                .when_some(quota, |d, q| d.child(div().flex_none().text_size(px(10.)).text_color(rgb(th.muted)).child(bt_i18n::relative_time(now.saturating_sub(q.ts)))));
            let bars = quota.map(|q| {
                let mut col = div().flex().flex_col().gap_1().px_3().py_2().border_b_1().border_color(rgb(th.border));
                let mut group = "";
                for w in &q.windows {
                    if !w.group.is_empty() && w.group != group {
                        group = &w.group;
                        col = col.child(div().pt_0p5().truncate().text_size(px(10.)).text_color(rgb(th.muted)).child(w.group.clone()));
                    }
                    col = col.child(quota_bar(th, w, now));
                }
                col
            });
            out.push(div().flex().flex_col().child(head).children(bars).into_any_element());
            for (ix, r) in rows.iter().enumerate().filter(|(_, r)| r.agent == agent) {
                out.push(self.agent_row(ix, r, th, cx));
            }
        }
        out
    }

    fn agent_row(&self, ix: usize, r: &Row, th: &bt_config::theme::Theme, cx: &mut Context<Self>) -> AnyElement {
        let selected = ix == self.agent_sel;
        let color = state_color(th, r.state);
        let (fg, muted, hover, border) = (th.fg, th.muted, th.surface_hover, th.border);
        let title = if r.title.is_empty() { r.agent.display_name().to_string() } else { r.title.clone() };
        let age = bt_i18n::relative_time(now_secs().saturating_sub(r.ts));
        let for_stop = r.clone();
        let for_select = r.clone();
        let live = r.state != State::Exited;
        let key = r.state == State::NeedsPermission;
        div()
            .id(("agent-row", ix))
            .flex()
            .flex_col()
            .gap_0p5()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(rgb(border))
            .cursor_pointer()
            .when(selected, |d| d.bg(rgb(hover)))
            .hover(|d| d.bg(rgb(hover)))
            .on_click(cx.listener(move |ws, _, _, cx| {
                ws.agent_sel = ix;
                ws.agent_go(&for_select, true, cx);
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_none().w(px(8.)).h(px(8.)).rounded_full().bg(rgb(color)))
                    .child(div().flex_1().min_w_0().truncate().text_size(px(13.)).text_color(rgb(fg)).child(r.project().to_string()))
                    .child(div().flex_none().text_size(px(10.)).text_color(rgb(muted)).child(age))
                    .when(live, |d| {
                        d.child(
                            div()
                                .id(("agent-stop", ix))
                                .flex_none()
                                .px_1()
                                .rounded_sm()
                                .text_size(px(12.))
                                .text_color(rgb(muted))
                                .hover(|d| d.text_color(rgb(fg)))
                                .on_click(cx.listener(move |ws, _, _, cx| {
                                    cx.stop_propagation();
                                    ws.agent_stop(&for_stop, cx);
                                }))
                                .child("▢"),
                        )
                    })
                    .child(div().flex_none().text_size(px(12.)).text_color(rgb(muted)).child("→")),
            )
            .child(div().truncate().text_size(px(12.)).text_color(rgb(fg)).child(title))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .text_size(px(11.))
                    .text_color(rgb(color))
                    .when(key, |d| d.child("⚿"))
                    .child(state_label(r.state))
                    .when(!r.step.is_empty(), |d| d.child(div().flex_1().min_w_0().truncate().text_color(rgb(muted)).child(format!("· {}", r.step)))),
            )
            .into_any_element()
    }

    fn agents_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let m = ev.keystroke.modifiers;
        if m.platform || m.control || m.alt {
            return;
        }
        let rows = self.agent_rows(cx);
        match ev.keystroke.key.as_str() {
            "up" => self.agent_sel = self.agent_sel.saturating_sub(1),
            "down" => self.agent_sel = (self.agent_sel + 1).min(rows.len().saturating_sub(1)),
            "enter" => {
                if let Some(r) = rows.get(self.agent_sel) {
                    self.agent_go(r, false, cx);
                }
            }
            "s" => {
                if let Some(r) = rows.get(self.agent_sel).filter(|r| r.state != State::Exited) {
                    self.agent_stop(r, cx);
                }
            }
            "escape" => {
                if let Some(t) = self.tabs.get(self.active) {
                    window.focus(&t.terminal().focus_handle(cx));
                }
            }
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }
}

/// Una fila «5 h  [████░░|░░]  42 %  ↻ 2 h 10 min». La marca vertical es cuánto ha pasado de
/// la ventana: si la barra la adelanta, se está gastando más deprisa de lo que corre el tiempo.
fn quota_bar(th: &bt_config::theme::Theme, w: &bt_ipc::proto::QuotaWindow, now: u64) -> AnyElement {
    let v = quota_view(w, now);
    let color = quota_color(th, &v);
    let reset = match v.left {
        Some(0) => t!("quota-reset-done"),
        Some(s) => t!("quota-resets", t = time_left(s)),
        None => String::new(),
    };
    let track = div()
        .relative()
        .flex_1()
        .min_w_0()
        .h(px(6.))
        .rounded_full()
        .bg(rgb(th.border))
        .child(div().absolute().top_0().left_0().h_full().rounded_full().w(gpui::relative(v.used / 100.0)).bg(rgb(color)))
        .when_some(v.elapsed, |d, e| d.child(div().absolute().top(px(-2.)).h(px(10.)).w(px(1.)).left(gpui::relative(e)).bg(rgb(th.fg)).opacity(0.6)));
    div()
        .flex()
        .items_center()
        .gap_2()
        .text_size(px(10.))
        .text_color(rgb(th.muted))
        .child(div().flex_none().w(px(40.)).truncate().child(quota_label(w)))
        .child(track)
        .child(div().flex_none().w(px(32.)).flex().justify_end().text_color(rgb(color)).child(format!("{:.0} %", v.used)))
        .child(div().flex_none().w(px(76.)).truncate().child(reset))
        .into_any_element()
}

impl Workspace {
    // --- Puertos (§3.6) ---------------------------------------------------------------------------

    /// Filas navegables: servidores web y, si se expande, el resto.
    fn port_list(&self, cx: &App) -> Vec<bt_ipc::proto::PortInfo> {
        let Some(m) = self.agents.as_ref() else { return Vec::new() };
        let m = m.read(cx);
        let mut v = m.ports_web().to_vec();
        if self.ports_more {
            v.extend(m.ports_other().iter().cloned());
        }
        v
    }

    fn port_open(&self, p: &bt_ipc::proto::PortInfo, cx: &mut Context<Self>) {
        cx.open_url(&format!("http://localhost:{}", p.port));
    }

    fn port_copy(&self, p: &bt_ipc::proto::PortInfo, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(format!("http://localhost:{}", p.port)));
    }

    fn port_stop(&mut self, p: &bt_ipc::proto::PortInfo, cx: &mut Context<Self>) {
        let (key, port) = (self.key, p.port);
        if let Some(m) = self.agents.clone() {
            m.update(cx, |m, cx| {
                m.stop_port(port, key);
                cx.notify();
            });
        }
        // Tras 5 s el propio texto de la fila ofrece SIGKILL: un repintado único.
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(std::time::Duration::from_millis(5100)).await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    fn port_go(&mut self, p: &bt_ipc::proto::PortInfo, cx: &mut Context<Self>) {
        if p.pane.is_empty() {
            return;
        }
        let uuid = p.pane.clone();
        cx.defer(move |cx| go_to_session(cx, &uuid));
    }

    fn ports_panel(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let s = Settings::get(cx);
        let (th, o, width) = (s.theme.clone(), s.config.appearance.background_opacity, crate::layout::width(cx, crate::layout::Side::Right));
        let (scanned, nweb, nother, helper_up) = match self.agents.as_ref().map(|m| m.read(cx)) {
            Some(m) => (m.ports_scanned(), m.ports_web().len(), m.ports_other().len(), m.helper_up()),
            None => (false, 0, 0, true),
        };
        let list = self.port_list(cx);
        self.port_sel = self.port_sel.min(list.len().saturating_sub(1));
        let heading = if nweb > 0 { t!("ports-heading-web", n = nweb) } else { t!("ports-heading") };
        let (fg, muted, accent) = (th.fg, th.muted, th.accent);
        let items: Vec<AnyElement> = list.iter().enumerate().map(|(ix, p)| self.port_row(ix, p, ix < nweb, &th, cx)).collect();
        let empty = if !scanned { Some(t!("ports-looking")) } else if nweb == 0 && !self.ports_more { Some(t!("ports-none")) } else { None };
        let more = (nother > 0).then(|| {
            let label = if self.ports_more { t!("ports-hide-other", n = nother) } else { t!("ports-show-other", n = nother) };
            div()
                .id("ports-more")
                .px_3()
                .py_2()
                .text_size(px(11.))
                .text_color(rgb(accent))
                .cursor_pointer()
                .hover(|d| d.underline())
                .child(label)
                .on_click(cx.listener(|ws, _, _, cx| {
                    ws.ports_more = !ws.ports_more;
                    cx.notify();
                }))
        });
        div()
            .id("ports-panel")
            .key_context("PortsPanel")
            .track_focus(&self.agents_focus)
            .on_key_down(cx.listener(|ws, ev: &KeyDownEvent, window, cx| ws.ports_key(ev, window, cx)))
            .w(px(width))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .bg(tint(th.surface, o))
            .child(div().px_3().pt_3().pb_1().text_size(px(11.)).text_color(rgb(muted)).child(heading))
            .when(!helper_up, |d| d.child(div().px_3().pb_1().text_size(px(11.)).text_color(rgb(th.warning)).child(t!("agents-helper-down"))))
            .when_some(empty, |d, text| d.child(div().px_3().py_4().text_size(px(12.)).text_color(rgb(muted)).child(text)))
            .child(div().id("port-list").flex().flex_col().flex_1().min_h_0().overflow_y_scroll().children(items).children(more))
            .child(div().px_3().py_2().border_t_1().border_color(rgb(th.border)).child(div().text_size(px(10.)).text_color(rgb(muted)).child(t!("ports-hint"))))
            .text_color(rgb(fg))
            .on_mouse_down(MouseButton::Left, cx.listener(move |ws, _, window, _| window.focus(&ws.agents_focus)))
            .into_any_element()
    }

    fn port_row(&self, ix: usize, p: &bt_ipc::proto::PortInfo, web: bool, th: &bt_config::theme::Theme, cx: &mut Context<Self>) -> AnyElement {
        let selected = ix == self.port_sel;
        let (fg, muted, hover, border, warn) = (th.fg, th.muted, th.surface_hover, th.border, th.warning);
        let (stopping, can_kill) = self.agents.as_ref().map(|m| (m.read(cx).is_stopping(p.port), m.read(cx).can_kill(p.port))).unwrap_or((false, false));
        let project = p.cwd.trim_end_matches('/').rsplit('/').next().filter(|s| !s.is_empty()).unwrap_or("").to_string();
        let (for_open, for_stop) = (p.clone(), p.clone());
        let name = if p.cmd.is_empty() { p.name.clone() } else { format!("{} · {}", p.name, p.cmd) };
        div()
            .id(("port-row", ix))
            .flex()
            .flex_col()
            .gap_0p5()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(rgb(border))
            .cursor_pointer()
            .when(selected, |d| d.bg(rgb(hover)))
            .hover(|d| d.bg(rgb(hover)))
            .on_click(cx.listener(move |ws, _, _, cx| {
                ws.port_sel = ix;
                if web {
                    ws.port_open(&for_open, cx);
                }
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_none().text_size(px(13.)).text_color(rgb(if web { th.accent } else { fg })).child(format!(":{}", p.port)))
                    .child(div().flex_1().min_w_0().truncate().text_size(px(12.)).text_color(rgb(fg)).child(name))
                    .child(
                        div()
                            .id(("port-stop", ix))
                            .flex_none()
                            .px_1()
                            .rounded_sm()
                            .text_size(px(12.))
                            .text_color(rgb(muted))
                            .hover(|d| d.text_color(rgb(fg)))
                            .on_click(cx.listener(move |ws, _, _, cx| {
                                cx.stop_propagation();
                                ws.port_stop(&for_stop, cx);
                            }))
                            .child("▢"),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .text_size(px(11.))
                    .text_color(rgb(muted))
                    .child(div().flex_1().min_w_0().truncate().child(project))
                    .when(!p.pane.is_empty(), |d| d.child("→"))
                    .when(stopping, |d| d.child(div().text_color(rgb(warn)).child(if can_kill { t!("ports-force") } else { t!("ports-stopping") }))),
            )
            .into_any_element()
    }

    fn ports_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let m = ev.keystroke.modifiers;
        if m.platform || m.control || m.alt {
            return;
        }
        let list = self.port_list(cx);
        let cur = list.get(self.port_sel).cloned();
        let web = self.port_sel < self.agents.as_ref().map_or(0, |m| m.read(cx).ports_web().len());
        match ev.keystroke.key.as_str() {
            "up" => self.port_sel = self.port_sel.saturating_sub(1),
            "down" => self.port_sel = (self.port_sel + 1).min(list.len().saturating_sub(1)),
            "enter" => {
                if let Some(p) = cur.filter(|_| web) {
                    self.port_open(&p, cx);
                }
            }
            "c" => {
                if let Some(p) = cur {
                    self.port_copy(&p, cx);
                }
            }
            "x" => {
                if let Some(p) = cur {
                    self.port_stop(&p, cx);
                }
            }
            "g" => {
                if let Some(p) = cur {
                    self.port_go(&p, cx);
                }
            }
            "o" => self.ports_more = !self.ports_more,
            "escape" => {
                if let Some(t) = self.tabs.get(self.active) {
                    window.focus(&t.terminal().focus_handle(cx));
                }
            }
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }
}

/// Carpeta del ejecutable (resolviendo enlaces: lo normal es llegar por `~/.local/bin`).
fn exe_dir() -> Option<std::path::PathBuf> {
    std::fs::canonicalize(std::env::current_exe().ok()?).ok()?.parent().map(std::path::Path::to_path_buf)
}

/// «Instalar herramientas de línea de órdenes»: enlaces en `~/.local/bin` (§6.3).
pub fn install_cli(cx: &mut App) {
    use bt_platform::cli::{self, Outcome};
    let msg = match (exe_dir(), std::env::var_os("HOME").map(std::path::PathBuf::from)) {
        (Some(exe), Some(home)) => {
            let links = cli::links(&exe, &home);
            if links.is_empty() {
                t!("cli-none")
            } else {
                let mut done = Vec::new();
                let mut problems = Vec::new();
                for l in &links {
                    match cli::install(l) {
                        Ok(Outcome::Created | Outcome::Updated | Outcome::Unchanged) => done.push(l.name),
                        Ok(Outcome::Skipped(why)) => problems.push(t!("cli-skipped", why = why)),
                        Err(e) => problems.push(t!("cli-failed", name = l.name, error = e.to_string())),
                    }
                }
                let bin = home.join(".local/bin");
                let mut parts = Vec::new();
                if !done.is_empty() {
                    parts.push(t!("cli-done", names = done.join(", "), dir = bin.display().to_string()));
                    if !cli::on_path(&bin, &std::env::var("PATH").unwrap_or_default()) {
                        parts.push(t!("cli-path", dir = bin.display().to_string()));
                    }
                }
                parts.extend(problems);
                parts.join(" · ")
            }
        }
        _ => t!("cli-none"),
    };
    if let Some(w) = cx.active_window() {
        let _ = w.update(cx, |root, _, cx| {
            if let Ok(ws) = root.downcast::<Workspace>() {
                ws.update(cx, |ws, cx| ws.show_toast(msg.clone().into(), cx));
            }
        });
    }
}

/// Enfoca la ventana, pestaña y panel de una sesión (de cualquier ventana). Debe llamarse
/// diferida (`cx.defer`): actualiza otras ventanas y la actual.
pub fn go_to_session(cx: &mut App, uuid: &str) {
    go_to_session_with(cx, uuid, false);
}

fn go_to_session_with(cx: &mut App, uuid: &str, keep_panel_focus: bool) {
    let handles: Vec<gpui::WindowHandle<Workspace>> = cx.windows().into_iter().filter_map(|w| w.downcast()).collect();
    for h in handles {
        let u = uuid.to_string();
        if h.update(cx, move |ws, window, cx| ws.go_to_pane(&u, keep_panel_focus, window, cx)).unwrap_or(false) {
            return;
        }
    }
}

/// SIGINT al grupo de procesos en primer plano del panel; repetido en < 3 s, SIGTERM (§3.5).
pub fn stop_session(cx: &mut App, uuid: &str) {
    let handles: Vec<gpui::WindowHandle<Workspace>> = cx.windows().into_iter().filter_map(|w| w.downcast()).collect();
    let pgid = handles.iter().find_map(|h| h.read_with(cx, |ws, cx| ws.foreground_pgid(uuid, cx)).ok().flatten());
    let Some(pgid) = pgid else { return };
    let sig = match agents::model(cx) {
        Some(m) => m.update(cx, |m, _| m.next_stop_signal(uuid)),
        None => agents::libc_sig::INT,
    };
    // SAFETY: `pgid` > 1 y distinto del shell (validado en `foreground_pgid`); `killpg` no toca memoria.
    unsafe { libc::killpg(pgid, sig) };
}

#[cfg(test)]
mod quota_tests {
    use super::*;
    use bt_ipc::proto::QuotaWindow;

    fn w(minutes: u32, used: f32, resets_at: u64) -> QuotaWindow {
        QuotaWindow { id: "x".into(), used, resets_at, minutes, ..Default::default() }
    }

    #[test]
    fn time_left_is_compact() {
        assert_eq!(time_left(20), "1 min");
        assert_eq!(time_left(12 * 60), "12 min");
        assert_eq!(time_left(2 * 3600 + 600), "2 h 10 min");
        assert_eq!(time_left(3 * 3600), "3 h");
        assert_eq!(time_left(3 * 86400 + 4 * 3600 + 59), "3 d 4 h");
        assert_eq!(time_left(2 * 86400), "2 d");
    }

    #[test]
    fn view_handles_reset_unknown_and_pace() {
        // Ventana de 5 h a la que le quedan 4 h: ha pasado un 20 %.
        let v = quota_view(&w(300, 50.0, 1000 + 4 * 3600), 1000);
        assert_eq!((v.used, v.left), (50.0, Some(4 * 3600)));
        assert!((v.elapsed.unwrap() - 0.2).abs() < 1e-4);
        assert_eq!(quota_view(&w(300, 80.0, 500), 1000), QuotaView { used: 0.0, elapsed: None, left: Some(0) });
        assert_eq!(quota_view(&w(0, 30.0, 0), 1000), QuotaView { used: 30.0, elapsed: None, left: None });
    }

    #[test]
    fn color_thresholds() {
        let th = bt_config::theme::builtin().into_iter().next().unwrap();
        let v = |used, elapsed| QuotaView { used, elapsed, left: None };
        assert_eq!(quota_color(&th, &v(10.0, Some(0.5))), th.accent);
        assert_eq!(quota_color(&th, &v(70.0, Some(0.5))), th.warning, "por delante del tiempo");
        assert_eq!(quota_color(&th, &v(76.0, None)), th.warning);
        assert_eq!(quota_color(&th, &v(95.0, Some(0.99))), th.error);
    }
}
