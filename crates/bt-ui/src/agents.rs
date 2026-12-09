//! Modelo compartido de agentes (§3.5): recibe los eventos del auxiliar, mantiene las filas y
//! envía al auxiliar la lista de paneles de todas las ventanas. Las vistas lo observan.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Instant;

use bt_agents::{Agent, State};
use bt_i18n::t;
use bt_ipc::proto::{AgentMsg, PortInfo, QuotaWindow};
use bt_ipc::{Event, FromHelper, Helper, PaneInfo, ToHelper};
use futures::channel::mpsc;
use futures::StreamExt;
use gpui::{App, AppContext as _, Context, Entity};

/// Una sesión de agente tal como la muestra el panel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub pane: String,
    pub agent: Agent,
    pub session: String,
    pub state: State,
    pub step: String,
    pub title: String,
    pub cwd: String,
    /// Segundos Unix del último cambio y de la entrada en el estado actual.
    pub ts: u64,
    pub since: u64,
}

impl Row {
    fn from_msg(m: AgentMsg) -> Option<Row> {
        Some(Row {
            agent: Agent::from_id(&m.agent)?,
            state: State::from_id(&m.state)?,
            pane: m.pane,
            session: m.session,
            step: m.step,
            title: m.title,
            cwd: m.cwd,
            ts: m.ts,
            since: m.since,
        })
    }

    fn same_key(&self, pane: &str, agent: Agent, session: &str) -> bool {
        self.pane == pane && self.agent == agent && self.session == session
    }

    /// Nombre del proyecto (último componente del cwd).
    pub fn project(&self) -> &str {
        self.cwd.trim_end_matches('/').rsplit('/').next().filter(|s| !s.is_empty()).unwrap_or("~")
    }
}

/// Cuota de uso de un agente (de la cuenta, no de una sesión).
#[derive(Clone, Debug, PartialEq)]
pub struct Quota {
    pub agent: Agent,
    pub windows: Vec<QuotaWindow>,
    /// Segundos Unix de la lectura.
    pub ts: u64,
}

/// Fichero en el que se guarda la última cuota conocida, para verla nada más abrir.
fn quota_cache_path() -> Option<std::path::PathBuf> {
    bt_config::support_dir().map(|d| d.join("quota.json"))
}

fn load_quotas() -> Vec<Quota> {
    let Some(text) = quota_cache_path().and_then(|p| std::fs::read_to_string(p).ok()) else { return Vec::new() };
    let Ok(serde_json::Value::Array(items)) = serde_json::from_str::<serde_json::Value>(&text) else { return Vec::new() };
    let mut v: Vec<Quota> = items
        .into_iter()
        .filter_map(|i| {
            let agent = Agent::from_id(i.get("agent")?.as_str()?)?;
            let windows: Vec<QuotaWindow> = serde_json::from_value(i.get("windows")?.clone()).ok()?;
            Some(Quota { agent, windows, ts: i.get("ts").and_then(serde_json::Value::as_u64).unwrap_or(0) })
        })
        .collect();
    v.sort_by_key(|q| q.agent);
    v
}

fn save_quotas(quotas: &[Quota]) {
    let Some(path) = quota_cache_path() else { return };
    let items: Vec<serde_json::Value> = quotas.iter().map(|q| serde_json::json!({ "agent": q.agent.id(), "windows": q.windows, "ts": q.ts })).collect();
    let _ = std::fs::create_dir_all(path.parent().unwrap_or(&path));
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, serde_json::Value::Array(items).to_string()).is_ok() {
        let _ = std::fs::rename(&tmp, &path);
    }
}

/// Emisor para el callback del supervisor del auxiliar (que corre en su propio hilo).
#[derive(Clone)]
pub struct EventSender(mpsc::UnboundedSender<Event>);

impl EventSender {
    pub fn send(&self, e: Event) {
        let _ = self.0.unbounded_send(e);
    }
}

pub struct Events(mpsc::UnboundedReceiver<Event>);

pub fn channel() -> (EventSender, Events) {
    let (tx, rx) = mpsc::unbounded();
    (EventSender(tx), Events(rx))
}

pub struct AgentsModel {
    helper: Option<Arc<Helper>>,
    rows: Vec<Row>,
    up: bool,
    helper_pid: Option<u32>,
    /// Paneles por ventana (clave de ventana de la sesión) y lo último enviado al auxiliar.
    panes: HashMap<u64, Vec<PaneInfo>>,
    sent_panes: Option<Vec<PaneInfo>>,
    /// Ventanas que tienen la sección Agentes visible.
    watchers: HashSet<u64>,
    sent_watch: bool,
    enabled: Vec<String>,
    /// Último SIGINT por panel (un segundo en < 3 s escala a SIGTERM).
    last_stop: HashMap<String, Instant>,
    ports: PortsState,
    notify: Notify,
    alerts: Vec<Alert>,
    badge_sent: Option<Option<u32>>,
    /// Cuota por agente, ordenada por agente. Sobrevive a un auxiliar caído.
    quotas: Vec<Quota>,
    quotas_dirty: bool,
}

/// `[agents] notify_*` / `dock_badge`.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Notify {
    pub waiting: bool,
    pub done: bool,
    pub badge: bool,
}

/// Una transición que merece una notificación del sistema.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Alert {
    pub pane: String,
    pub kind: AlertKind,
    pub project: String,
    pub agent: Agent,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlertKind {
    Waiting,
    Permission,
    Done,
}

/// Estado de la sección Puertos (§3.6).
#[derive(Default)]
struct PortsState {
    web: Vec<PortInfo>,
    other: Vec<PortInfo>,
    /// Ya llegó al menos una lista (distingue «buscando» de «sin servidores»).
    scanned: bool,
    watchers: HashSet<u64>,
    sent_watch: bool,
    sent_cfg: Option<(u32, u32)>,
    cfg: Option<(u32, u32)>,
    /// Puertos a los que se ha pedido parar: (pid, cuándo, ventana que lo pidió, nombre).
    stopping: HashMap<u16, Stopping>,
    /// Avisos «Detenido :puerto» pendientes por ventana.
    stopped: Vec<(u64, u16, String)>,
}

#[derive(Clone)]
struct Stopping {
    pid: i32,
    at: Instant,
    window: u64,
    name: String,
}

struct Handle(Entity<AgentsModel>);

impl gpui::Global for Handle {}

/// Instala el modelo y arranca la tarea que consume los eventos del auxiliar.
pub fn install(cx: &mut App, helper: Option<Arc<Helper>>, events: Events) {
    let quotas = load_quotas();
    let model = cx.new(|_| AgentsModel { quotas, ..AgentsModel::new(helper) });
    cx.set_global(Handle(model.clone()));
    let mut rx = events.0;
    cx.spawn(async move |cx| {
        while let Some(ev) = rx.next().await {
            // `ballesterm open` llega por el auxiliar pero no es del modelo de agentes.
            if let Event::Message(FromHelper::Open { dir }) = ev {
                if cx.update(|cx| crate::workspace::open_in(cx, dir.into())).is_err() {
                    break;
                }
                continue;
            }
            let m = model.clone();
            if cx.update(|cx| {
                m.update(cx, |m, cx| {
                    m.on_event(ev, cx);
                    if let Some(q) = m.take_quotas_to_save() {
                        cx.background_executor().spawn(async move { save_quotas(&q) }).detach();
                    }
                });
                deliver(cx, &m);
            })
            .is_err()
            {
                break;
            }
        }
    })
    .detach();
}

/// Insignia del Dock y notificaciones del sistema (solo con la app sin foco, §3.9).
fn deliver(cx: &mut App, model: &Entity<AgentsModel>) {
    let (alerts, badge) = model.update(cx, |m, _| (m.take_alerts(), m.badge_change()));
    if let Some(n) = badge {
        bt_platform::notify::set_badge(n);
    }
    if cx.active_window().is_some() {
        return;
    }
    for a in alerts {
        let name = a.agent.display_name();
        let body = match a.kind {
            AlertKind::Waiting => t!("notify-waiting", agent = name),
            AlertKind::Permission => t!("notify-permission", agent = name),
            AlertKind::Done => t!("notify-done", agent = name),
        };
        bt_platform::notify::notify(&a.project, &body);
    }
}

pub fn model(cx: &App) -> Option<Entity<AgentsModel>> {
    cx.try_global::<Handle>().map(|h| h.0.clone())
}

impl AgentsModel {
    pub fn new(helper: Option<Arc<Helper>>) -> Self {
        AgentsModel {
            helper,
            rows: Vec::new(),
            up: false,
            helper_pid: None,
            panes: HashMap::new(),
            sent_panes: None,
            watchers: HashSet::new(),
            sent_watch: false,
            enabled: Vec::new(),
            last_stop: HashMap::new(),
            ports: PortsState::default(),
            notify: Notify::default(),
            alerts: Vec::new(),
            badge_sent: None,
            quotas: Vec::new(),
            quotas_dirty: false,
        }
    }

    /// Cuotas de los agentes activos (`[agents] enabled`; vacío = todos).
    pub fn quotas(&self) -> impl Iterator<Item = &Quota> {
        self.quotas.iter().filter(|q| self.enabled.is_empty() || self.enabled.iter().any(|e| e == q.agent.id()))
    }

    /// Copia para guardar en disco si la cuota cambió desde la última vez.
    fn take_quotas_to_save(&mut self) -> Option<Vec<Quota>> {
        std::mem::take(&mut self.quotas_dirty).then(|| self.quotas.clone())
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// El auxiliar está vivo (si no, se está relanzando).
    pub fn helper_up(&self) -> bool {
        self.up || self.helper.is_none()
    }

    pub fn helper_pid(&self) -> Option<u32> {
        self.helper_pid.filter(|_| self.up)
    }

    pub fn has_helper(&self) -> bool {
        self.helper.is_some()
    }

    fn send(&self, msg: ToHelper) {
        if let Some(h) = &self.helper {
            h.send(&msg);
        }
    }

    /// Envía el estado completo: lo necesita un auxiliar recién (re)lanzado.
    fn resync(&mut self) {
        self.send(ToHelper::Config { agents: self.enabled.clone() });
        self.send(ToHelper::Panes { panes: self.merged_panes() });
        self.sent_panes = Some(self.merged_panes());
        self.send(ToHelper::AgentsWatch { on: !self.watchers.is_empty() });
        self.sent_watch = !self.watchers.is_empty();
        self.ports.sent_cfg = None;
        self.send_ports_cfg();
        self.send(ToHelper::PortsWatch { on: !self.ports.watchers.is_empty() });
        self.ports.sent_watch = !self.ports.watchers.is_empty();
    }

    fn send_ports_cfg(&mut self) {
        if let Some((scan_interval_ms, probe_timeout_ms)) = self.ports.cfg
            && self.ports.sent_cfg != self.ports.cfg
        {
            self.send(ToHelper::PortsConfig { scan_interval_ms, probe_timeout_ms });
            self.ports.sent_cfg = self.ports.cfg;
        }
    }

    fn merged_panes(&self) -> Vec<PaneInfo> {
        let mut keys: Vec<&u64> = self.panes.keys().collect();
        keys.sort();
        keys.into_iter().flat_map(|k| self.panes[k].iter().cloned()).collect()
    }

    pub fn on_event(&mut self, ev: Event, cx: &mut Context<Self>) {
        if self.apply_event(ev) {
            cx.notify();
        }
    }

    /// Aplica un evento; `true` si cambió algo que la vista deba repintar.
    fn apply_event(&mut self, ev: Event) -> bool {
        match ev {
            Event::Up { pid } => {
                self.up = true;
                self.helper_pid = Some(pid);
                self.resync();
            }
            Event::Down { .. } => {
                // Un auxiliar nuevo empieza sin memoria: las filas viejas ya no son fiables.
                self.up = false;
                self.rows.clear();
                self.ports.web.clear();
                self.ports.other.clear();
                self.ports.scanned = false;
                self.ports.stopping.clear();
            }
            Event::Message(FromHelper::Ports { web, other }) => {
                if self.ports.scanned && self.ports.web == web && self.ports.other == other {
                    return false;
                }
                self.ports.scanned = true;
                // Un puerto que se pidió parar y ya no está: aviso a la ventana que lo pidió.
                let gone: Vec<u16> = self.ports.stopping.keys().copied().filter(|p| !web.iter().chain(other.iter()).any(|i| i.port == *p)).collect();
                for p in gone {
                    if let Some(st) = self.ports.stopping.remove(&p) {
                        self.ports.stopped.push((st.window, p, st.name));
                    }
                }
                self.ports.web = web;
                self.ports.other = other;
            }
            Event::Message(FromHelper::Agent(m)) => {
                let Some(row) = Row::from_msg(m) else { return false };
                match self.rows.iter().position(|r| r.same_key(&row.pane, row.agent, &row.session)) {
                    Some(i) if self.rows[i] == row => return false,
                    Some(i) => {
                        self.queue_alert(Some(self.rows[i].state), &row);
                        self.rows[i] = row;
                    }
                    None => self.rows.push(row),
                }
            }
            Event::Message(FromHelper::Quota { agent, windows, ts }) => {
                let Some(agent) = Agent::from_id(&agent) else { return false };
                let q = Quota { agent, windows, ts };
                match self.quotas.binary_search_by_key(&agent, |q| q.agent) {
                    Ok(i) if self.quotas[i].windows == q.windows => return false,
                    Ok(i) => self.quotas[i] = q,
                    Err(i) => self.quotas.insert(i, q),
                }
                self.quotas_dirty = true;
            }
            Event::Message(FromHelper::AgentGone { pane, agent, session }) => {
                let Some(agent) = Agent::from_id(&agent) else { return false };
                let before = self.rows.len();
                self.rows.retain(|r| !r.same_key(&pane, agent, &session));
                if self.rows.len() == before {
                    return false;
                }
            }
            Event::Message(_) => return false,
        }
        true
    }

    /// Avisos a emitir por una transición. Un agente recién descubierto no avisa (sin estado
    /// previo no hay transición), ni Done→Waiting (ya avisó al terminar).
    fn queue_alert(&mut self, prev: Option<State>, row: &Row) {
        let Some(prev) = prev else { return };
        let kind = match row.state {
            State::NeedsPermission if self.notify.waiting && prev != State::NeedsPermission => AlertKind::Permission,
            State::Waiting if self.notify.waiting && !prev.is_waiting() && prev != State::Done => AlertKind::Waiting,
            State::Done if self.notify.done && prev != State::Done => AlertKind::Done,
            _ => return,
        };
        self.alerts.push(Alert { pane: row.pane.clone(), kind, project: row.project().to_string(), agent: row.agent });
    }

    pub fn configure_notify(&mut self, n: Notify) {
        self.notify = n;
    }

    pub fn take_alerts(&mut self) -> Vec<Alert> {
        std::mem::take(&mut self.alerts)
    }

    /// Número de la insignia del Dock (agentes esperando) o `None` si no hay o está desactivada.
    pub fn badge(&self) -> Option<u32> {
        let n = self.rows.iter().filter(|r| r.state.is_waiting()).count() as u32;
        (self.notify.badge && n > 0).then_some(n)
    }

    /// `Some(valor)` solo cuando la insignia cambió desde la última vez que se aplicó.
    pub fn badge_change(&mut self) -> Option<Option<u32>> {
        let now = self.badge();
        if self.badge_sent == Some(now) || (self.badge_sent.is_none() && now.is_none()) {
            self.badge_sent = Some(now);
            return None;
        }
        self.badge_sent = Some(now);
        Some(now)
    }

    /// Adaptadores activos (`[agents] enabled`).
    pub fn configure(&mut self, enabled: &[String]) {
        if self.enabled == enabled {
            return;
        }
        self.enabled = enabled.to_vec();
        self.send(ToHelper::Config { agents: self.enabled.clone() });
    }

    /// Los paneles de una ventana (su clave de sesión); `vec![]` al cerrarla.
    pub fn set_panes(&mut self, window: u64, panes: Vec<PaneInfo>) {
        if panes.is_empty() {
            self.panes.remove(&window);
        } else {
            self.panes.insert(window, panes);
        }
        let merged = self.merged_panes();
        if self.sent_panes.as_ref() != Some(&merged) {
            self.send(ToHelper::Panes { panes: merged.clone() });
            self.sent_panes = Some(merged);
        }
    }

    /// La ventana `window` muestra (o deja de mostrar) la sección Agentes.
    pub fn set_watch(&mut self, window: u64, on: bool) {
        let changed = if on { self.watchers.insert(window) } else { self.watchers.remove(&window) };
        let now = !self.watchers.is_empty();
        if changed && now != self.sent_watch {
            self.send(ToHelper::AgentsWatch { on: now });
            self.sent_watch = now;
        }
    }

    // --- Puertos ----------------------------------------------------------------------------------

    pub fn ports_web(&self) -> &[PortInfo] {
        &self.ports.web
    }

    pub fn ports_other(&self) -> &[PortInfo] {
        &self.ports.other
    }

    pub fn ports_scanned(&self) -> bool {
        self.ports.scanned
    }

    /// Intervalo de escaneo y tiempo de sondeo (`[ports]`, ya acotados).
    pub fn configure_ports(&mut self, scan_interval_ms: u32, probe_timeout_ms: u32) {
        self.ports.cfg = Some((scan_interval_ms, probe_timeout_ms));
        self.send_ports_cfg();
    }

    /// La ventana muestra (o deja de mostrar) la sección Puertos. Al abrir pide un escaneo ya.
    pub fn set_ports_watch(&mut self, window: u64, on: bool) {
        let changed = if on { self.ports.watchers.insert(window) } else { self.ports.watchers.remove(&window) };
        let now = !self.ports.watchers.is_empty();
        if changed && now != self.ports.sent_watch {
            self.send_ports_cfg();
            self.send(ToHelper::PortsWatch { on: now });
            self.ports.sent_watch = now;
        } else if changed && on {
            self.send(ToHelper::PortsScan);
        }
    }

    /// Pide parar el servidor del puerto. Primera vez SIGTERM; si sigue vivo tras 5 s, SIGKILL.
    /// Devuelve la señal enviada, o `None` si el puerto ya no existe.
    pub fn stop_port(&mut self, port: u16, window: u64) -> Option<i32> {
        let info = self.ports.web.iter().chain(self.ports.other.iter()).find(|p| p.port == port)?.clone();
        let now = Instant::now();
        let kill = self.ports.stopping.get(&port).is_some_and(|s| s.pid == info.pid && now.duration_since(s.at) >= std::time::Duration::from_secs(5));
        let sig = if kill { libc_sig::KILL } else { libc_sig::TERM };
        if !kill {
            self.ports.stopping.insert(port, Stopping { pid: info.pid, at: now, window, name: info.name.clone() });
        }
        self.send(ToHelper::Signal { pid: info.pid, sig: sig_name(sig).into() });
        Some(sig)
    }

    /// El puerto está en proceso de pararse y han pasado ≥ 5 s: la siguiente `x` será SIGKILL.
    pub fn can_kill(&self, port: u16) -> bool {
        self.ports.stopping.get(&port).is_some_and(|s| s.at.elapsed() >= std::time::Duration::from_secs(5))
    }

    pub fn is_stopping(&self, port: u16) -> bool {
        self.ports.stopping.contains_key(&port)
    }

    /// Avisos «detenido» pendientes de esa ventana (se vacían).
    pub fn take_stopped(&mut self, window: u64) -> Vec<(u16, String)> {
        let mut out = Vec::new();
        self.ports.stopped.retain(|(w, p, n)| {
            if *w == window {
                out.push((*p, n.clone()));
                false
            } else {
                true
            }
        });
        out
    }

    /// Registra una orden de parar y dice qué señal toca: SIGINT, o SIGTERM si es la segunda en < 3 s.
    pub fn next_stop_signal(&mut self, pane: &str) -> i32 {
        let now = Instant::now();
        let again = self.last_stop.get(pane).is_some_and(|t| now.duration_since(*t) < std::time::Duration::from_secs(3));
        self.last_stop.insert(pane.to_string(), now);
        if again { libc_sig::TERM } else { libc_sig::INT }
    }

    /// La fila que más tiempo lleva esperando (⌘⇧J).
    pub fn longest_waiting(&self) -> Option<&Row> {
        self.rows.iter().filter(|r| r.state.is_waiting()).min_by_key(|r| r.since)
    }

    /// Filas en el orden del panel.
    pub fn ordered(&self) -> Vec<Row> {
        let mut rows = self.rows.clone();
        bt_agents::sort_rows(&mut rows, |r| (r.state, r.ts));
        rows
    }

    pub fn counts(&self) -> (usize, usize) {
        bt_agents::counts(self.rows.iter().map(|r| r.state))
    }
}

/// Números de señal (macOS) sin depender de `libc` aquí.
pub mod libc_sig {
    pub const INT: i32 = 2;
    pub const TERM: i32 = 15;
    pub const KILL: i32 = 9;
}

/// Nombre de la señal tal como lo entiende el auxiliar (`INT/TERM/KILL/HUP`).
fn sig_name(sig: i32) -> &'static str {
    match sig {
        libc_sig::KILL => "KILL",
        libc_sig::INT => "INT",
        _ => "TERM",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(pane: &str, state: &str, session: &str) -> AgentMsg {
        AgentMsg { pane: pane.into(), agent: "claude".into(), session: session.into(), state: state.into(), ..Default::default() }
    }

    #[test]
    fn rows_parse_and_reject_unknown_values() {
        assert!(Row::from_msg(msg("p", "working", "s")).is_some());
        assert!(Row::from_msg(msg("p", "bogus", "s")).is_none());
        let mut m = msg("p", "working", "s");
        m.agent = "bogus".into();
        assert!(Row::from_msg(m).is_none());
    }

    fn up(m: &mut AgentsModel, pane: &str, state: &str, session: &str) -> bool {
        m.apply_event(Event::Message(FromHelper::Agent(msg(pane, state, session))))
    }

    #[test]
    fn events_upsert_and_remove_rows_and_report_changes() {
        let mut m = AgentsModel::new(None);
        assert!(up(&mut m, "p", "working", "s"));
        assert!(!up(&mut m, "p", "working", "s"), "sin cambios no repinta");
        assert!(up(&mut m, "p", "waiting", "s"));
        assert_eq!((m.rows().len(), m.rows()[0].state), (1, State::Waiting));
        assert!(up(&mut m, "p", "working", "s2"));
        assert_eq!(m.rows().len(), 2);
        assert!(m.apply_event(Event::Message(FromHelper::AgentGone { pane: "p".into(), agent: "claude".into(), session: "s".into() })));
        assert!(!m.apply_event(Event::Message(FromHelper::AgentGone { pane: "p".into(), agent: "claude".into(), session: "s".into() })));
        assert_eq!(m.rows().len(), 1);
        assert!(!m.apply_event(Event::Message(FromHelper::Error { msg: "x".into() })));
    }

    #[test]
    fn a_dead_helper_clears_the_rows() {
        let mut m = AgentsModel::new(None);
        up(&mut m, "p", "working", "s");
        assert!(m.apply_event(Event::Down { restart_in: std::time::Duration::from_secs(1) }));
        assert!(m.rows().is_empty());
    }

    fn quota_ev(agent: &str, used: f32) -> Event {
        Event::Message(FromHelper::Quota { agent: agent.into(), windows: vec![QuotaWindow { id: "five_hour".into(), used, resets_at: 9, minutes: 300, ..Default::default() }], ts: 1 })
    }

    #[test]
    fn quotas_upsert_survive_the_helper_and_respect_enabled_agents() {
        let mut m = AgentsModel::new(None);
        assert!(m.apply_event(quota_ev("codex", 10.0)));
        assert!(m.apply_event(quota_ev("claude", 20.0)));
        assert!(!m.apply_event(quota_ev("claude", 20.0)), "sin cambios no se repinta");
        assert!(!m.apply_event(quota_ev("nope", 1.0)));
        assert_eq!(m.quotas().map(|q| q.agent).collect::<Vec<_>>(), [Agent::Claude, Agent::Codex]);
        assert_eq!(m.take_quotas_to_save().map(|q| q.len()), Some(2));
        assert!(m.take_quotas_to_save().is_none());
        m.apply_event(Event::Down { restart_in: std::time::Duration::from_secs(1) });
        assert_eq!(m.quotas().count(), 2);
        m.configure(&["claude".to_string()]);
        assert_eq!(m.quotas().map(|q| q.agent).collect::<Vec<_>>(), [Agent::Claude]);
    }

    #[test]
    fn counts_order_and_longest_waiting() {
        let mut m = AgentsModel::new(None);
        for (p, st, ts, since) in [("a", "working", 5, 5), ("b", "waiting", 3, 3), ("c", "permission", 9, 1), ("d", "done", 99, 99)] {
            let mut r = msg(p, st, "s");
            r.ts = ts;
            r.since = since;
            m.apply_event(Event::Message(FromHelper::Agent(r)));
        }
        assert_eq!(m.counts(), (1, 2));
        let order: Vec<&str> = m.ordered().iter().map(|r| r.pane.clone()).map(|p| Box::leak(p.into_boxed_str()) as &str).collect();
        assert_eq!(order, ["c", "b", "a", "d"]);
        assert_eq!(m.longest_waiting().unwrap().pane, "c", "el que lleva más tiempo (since menor)");
    }

    #[test]
    fn second_stop_within_three_seconds_escalates_to_term() {
        let mut m = AgentsModel::new(None);
        assert_eq!(m.next_stop_signal("p"), libc_sig::INT);
        assert_eq!(m.next_stop_signal("p"), libc_sig::TERM);
        assert_eq!(m.next_stop_signal("other"), libc_sig::INT);
        m.last_stop.insert("p".into(), Instant::now() - std::time::Duration::from_secs(4));
        assert_eq!(m.next_stop_signal("p"), libc_sig::INT);
    }

    fn port(port: u16, pid: i32) -> PortInfo {
        PortInfo { port, pid, name: "node".into(), ..Default::default() }
    }

    fn ports_msg(web: Vec<PortInfo>, other: Vec<PortInfo>) -> Event {
        Event::Message(FromHelper::Ports { web, other })
    }

    #[test]
    fn ports_lists_replace_and_skip_repaints_when_equal() {
        let mut m = AgentsModel::new(None);
        assert!(!m.ports_scanned());
        assert!(m.apply_event(ports_msg(vec![], vec![])), "la primera lista (vacía) cambia «buscando» por «sin servidores»");
        assert!(m.ports_scanned());
        assert!(!m.apply_event(ports_msg(vec![], vec![])));
        assert!(m.apply_event(ports_msg(vec![port(3000, 10)], vec![port(5432, 11)])));
        assert_eq!((m.ports_web().len(), m.ports_other().len()), (1, 1));
        assert!(m.apply_event(Event::Down { restart_in: std::time::Duration::from_secs(1) }));
        assert!(!m.ports_scanned() && m.ports_web().is_empty());
    }

    #[test]
    fn stop_escalates_to_kill_only_after_five_seconds_and_reports_when_gone() {
        let mut m = AgentsModel::new(None);
        m.apply_event(ports_msg(vec![port(3000, 10)], vec![]));
        assert_eq!(m.stop_port(9999, 1), None);
        assert_eq!(m.stop_port(3000, 7), Some(libc_sig::TERM));
        assert!(m.is_stopping(3000) && !m.can_kill(3000));
        assert_eq!(m.stop_port(3000, 7), Some(libc_sig::TERM), "antes de 5 s sigue siendo TERM");
        m.ports.stopping.get_mut(&3000).unwrap().at = Instant::now() - std::time::Duration::from_secs(6);
        assert!(m.can_kill(3000));
        assert_eq!(m.stop_port(3000, 7), Some(libc_sig::KILL));
        // El puerto desaparece: aviso solo para la ventana que lo pidió.
        m.apply_event(ports_msg(vec![], vec![]));
        assert!(m.take_stopped(8).is_empty());
        assert_eq!(m.take_stopped(7), vec![(3000, "node".to_string())]);
        assert!(m.take_stopped(7).is_empty());
        assert!(!m.is_stopping(3000));
    }

    #[test]
    fn a_port_that_stays_is_not_reported_as_stopped() {
        let mut m = AgentsModel::new(None);
        m.apply_event(ports_msg(vec![port(3000, 10)], vec![]));
        m.stop_port(3000, 1);
        m.apply_event(ports_msg(vec![port(3000, 10), port(4000, 12)], vec![]));
        assert!(m.take_stopped(1).is_empty());
        assert!(m.is_stopping(3000));
    }

    fn set(m: &mut AgentsModel, state: &str) {
        up(m, "p", state, "s");
    }

    #[test]
    fn alerts_fire_on_transitions_only_and_respect_settings() {
        let mut m = AgentsModel::new(None);
        m.configure_notify(Notify { waiting: true, done: true, badge: true });
        set(&mut m, "working");
        assert!(m.take_alerts().is_empty(), "un agente nuevo no avisa");
        set(&mut m, "permission");
        set(&mut m, "working");
        set(&mut m, "done");
        set(&mut m, "waiting");
        let kinds: Vec<AlertKind> = m.take_alerts().iter().map(|a| a.kind).collect();
        assert_eq!(kinds, [AlertKind::Permission, AlertKind::Done], "Done→Waiting no repite");
        set(&mut m, "working");
        set(&mut m, "waiting");
        assert_eq!(m.take_alerts().iter().map(|a| a.kind).collect::<Vec<_>>(), [AlertKind::Waiting]);
        m.configure_notify(Notify { waiting: false, done: false, badge: true });
        set(&mut m, "working");
        set(&mut m, "waiting");
        set(&mut m, "done");
        assert!(m.take_alerts().is_empty());
    }

    #[test]
    fn badge_counts_waiting_and_reports_only_changes() {
        let mut m = AgentsModel::new(None);
        m.configure_notify(Notify { waiting: true, done: true, badge: true });
        assert_eq!(m.badge_change(), None, "nada que quitar al inicio");
        up(&mut m, "a", "waiting", "s");
        up(&mut m, "b", "permission", "s");
        up(&mut m, "c", "working", "s");
        assert_eq!(m.badge(), Some(2));
        assert_eq!(m.badge_change(), Some(Some(2)));
        assert_eq!(m.badge_change(), None);
        up(&mut m, "a", "working", "s");
        up(&mut m, "b", "done", "s");
        assert_eq!(m.badge_change(), Some(None), "se quita al llegar a cero");
        m.configure_notify(Notify { waiting: true, done: true, badge: false });
        up(&mut m, "a", "waiting", "s");
        assert_eq!(m.badge(), None, "desactivada");
    }

    #[test]
    fn project_is_the_last_cwd_component() {
        let mut r = Row::from_msg(msg("p", "working", "s")).unwrap();
        r.cwd = "/Users/a/Dev/web/".into();
        assert_eq!(r.project(), "web");
        r.cwd = String::new();
        assert_eq!(r.project(), "~");
        r.cwd = "/".into();
        assert_eq!(r.project(), "~");
    }
}
