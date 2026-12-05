//! Motor de agentes del auxiliar: recibe hooks, la lista de paneles y los resultados del escaneo
//! de procesos, y produce los mensajes `agent`/`agent.gone` para el principal. No hace E/S ni
//! lee el reloj (lo recibe), así que se prueba sin esperar.

use bt_agents::adapters;
use bt_agents::detect;
use bt_agents::tracker::Tracker;
use bt_agents::{Agent, Change};
use bt_ipc::proto::AgentMsg;
use bt_ipc::{FromHelper, HookMsg, PaneInfo};
use std::collections::{HashMap, HashSet};
use std::time::Duration;

/// Cada cuánto se mira el árbol de procesos de los paneles (§6.9).
pub const SCAN_INTERVAL_MS: u64 = 1000;
/// Escaneos seguidos sin ver algo antes de darlo por terminado (evita parpadeos).
const MISSES_TO_EXIT: u32 = 2;

/// Lo que se vio en el árbol de procesos de un panel.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScanResult {
    /// El shell tiene algún descendiente (hay un comando en marcha).
    pub busy: bool,
    pub agents: Vec<Agent>,
    pub cwd: String,
}

#[derive(Default)]
struct PaneScan {
    idle: u32,
    seen: HashSet<Agent>,
    missing: HashMap<Agent, u32>,
}

pub struct Engine {
    tracker: Tracker,
    panes: HashMap<String, PaneInfo>,
    scans: HashMap<String, PaneScan>,
    /// `None` = todos los adaptadores activos.
    enabled: Option<HashSet<Agent>>,
    watch: bool,
    /// Segundos Unix correspondientes a `now_ms == 0`.
    epoch_unix: u64,
    last_scan_ms: Option<u64>,
}

impl Engine {
    pub fn new(epoch_unix: u64) -> Self {
        Engine { tracker: Tracker::default(), panes: HashMap::new(), scans: HashMap::new(), enabled: None, watch: false, epoch_unix, last_scan_ms: None }
    }

    fn allowed(&self, a: Agent) -> bool {
        self.enabled.as_ref().is_none_or(|e| e.contains(&a))
    }

    fn out(&self, changes: Vec<Change>) -> Vec<FromHelper> {
        changes
            .into_iter()
            .map(|c| match c {
                Change::Upsert(s) => FromHelper::Agent(AgentMsg {
                    pane: s.key.pane,
                    agent: s.key.agent.id().into(),
                    session: s.key.session,
                    state: s.state.id().into(),
                    step: s.step,
                    title: s.title,
                    cwd: s.cwd,
                    ts: self.epoch_unix + s.updated_ms / 1000,
                    since: self.epoch_unix + s.since_ms / 1000,
                }),
                Change::Gone(k) => FromHelper::AgentGone { pane: k.pane, agent: k.agent.id().into(), session: k.session },
            })
            .collect()
    }

    pub fn on_config(&mut self, now: u64, agents: &[String]) -> Vec<FromHelper> {
        let set: HashSet<Agent> = agents.iter().filter_map(|a| Agent::from_id(a)).collect();
        self.enabled = Some(set);
        // Un adaptador desactivado deja de mostrarse.
        let mut changes = Vec::new();
        for a in Agent::ALL {
            if !self.allowed(a) {
                let panes: Vec<String> = self.tracker.sessions().iter().filter(|s| s.key.agent == a).map(|s| s.key.pane.clone()).collect();
                for p in panes {
                    changes.extend(self.tracker.exit_pane(now, &p, Some(a)));
                }
            }
        }
        self.out(changes)
    }

    pub fn on_watch(&mut self, on: bool) {
        self.watch = on;
        // Al abrir el panel se escanea enseguida (la primera mirada no espera al segundo).
        if on {
            self.last_scan_ms = None;
        }
    }

    pub fn on_hook(&mut self, now: u64, h: &HookMsg) -> Vec<FromHelper> {
        let Some(agent) = Agent::from_id(&h.agent).filter(|a| self.allowed(*a)) else { return Vec::new() };
        let Some(update) = adapters::parse(agent, h) else { return Vec::new() };
        let changes = self.tracker.apply(now, &h.pane, agent, update);
        self.out(changes)
    }

    /// Nueva lista completa de paneles (la manda el principal al cambiar).
    pub fn on_panes(&mut self, now: u64, panes: Vec<PaneInfo>) -> Vec<FromHelper> {
        let mut changes = Vec::new();
        let new: HashMap<String, PaneInfo> = panes.into_iter().map(|p| (p.pane.clone(), p)).collect();
        // Paneles que ya no existen: sus agentes terminan.
        let gone: Vec<String> = self.panes.keys().filter(|k| !new.contains_key(*k)).cloned().collect();
        for p in gone {
            changes.extend(self.tracker.exit_pane(now, &p, None));
            self.scans.remove(&p);
        }
        for (id, info) in &new {
            let changed = self.panes.get(id).is_none_or(|old| old.title != info.title);
            if changed {
                changes.extend(self.tracker.heuristic(now, id, detect::title_working(&info.title), &detect::clean_title(&info.title)));
            }
        }
        self.panes = new;
        self.out(changes)
    }

    /// Hay que mirar procesos: la sección está visible o hay agentes vivos que vigilar.
    pub fn scanning(&self) -> bool {
        !self.panes.is_empty() && (self.watch || self.tracker.has_live())
    }

    pub fn scan_due(&self, now: u64) -> bool {
        self.scanning() && self.last_scan_ms.is_none_or(|t| now.saturating_sub(t) >= SCAN_INTERVAL_MS)
    }

    pub fn pane_shells(&self) -> Vec<(String, u32)> {
        self.panes.values().map(|p| (p.pane.clone(), p.shell_pid)).collect()
    }

    pub fn on_scan(&mut self, now: u64, results: HashMap<String, ScanResult>) -> Vec<FromHelper> {
        self.last_scan_ms = Some(now);
        let mut changes = Vec::new();
        for (pane, r) in results {
            if !self.panes.contains_key(&pane) {
                continue;
            }
            let mut ps = self.scans.remove(&pane).unwrap_or_default();
            if r.busy {
                ps.idle = 0;
            } else {
                ps.idle += 1;
            }
            if ps.idle >= MISSES_TO_EXIT {
                // De vuelta al prompt: ningún agente sigue en este panel.
                changes.extend(self.tracker.exit_pane(now, &pane, None));
                ps.seen.clear();
                ps.missing.clear();
            } else if r.busy {
                let wanted: Vec<Agent> = r.agents.iter().copied().filter(|a| self.allowed(*a)).collect();
                for a in wanted {
                    ps.seen.insert(a);
                    ps.missing.remove(&a);
                    if self.watch {
                        changes.extend(self.tracker.discover(now, &pane, a, &r.cwd));
                    }
                }
                let lost: Vec<Agent> = ps.seen.iter().copied().filter(|a| !r.agents.contains(a)).collect();
                for a in lost {
                    let n = ps.missing.entry(a).or_insert(0);
                    *n += 1;
                    if *n >= MISSES_TO_EXIT {
                        changes.extend(self.tracker.exit_pane(now, &pane, Some(a)));
                        ps.seen.remove(&a);
                        ps.missing.remove(&a);
                    }
                }
                // Un agente descubierto al abrir el panel toma el título actual del panel.
                if let Some(info) = self.panes.get(&pane) {
                    changes.extend(self.tracker.heuristic(now, &pane, detect::title_working(&info.title), &detect::clean_title(&info.title)));
                }
            }
            self.scans.insert(pane, ps);
        }
        self.out(changes)
    }

    pub fn tick(&mut self, now: u64) -> Vec<FromHelper> {
        let changes = self.tracker.tick(now);
        self.out(changes)
    }

    /// Cuánto puede dormir el bucle antes de tener algo que hacer. `None` = indefinidamente
    /// (0 % de CPU sin agentes ni sección visible).
    pub fn timeout(&self, now: u64) -> Option<Duration> {
        let tick = self.tracker.next_deadline();
        let scan = self.scanning().then(|| self.last_scan_ms.map_or(now, |t| t + SCAN_INTERVAL_MS));
        [tick, scan].into_iter().flatten().min().map(|t| Duration::from_millis(t.saturating_sub(now)))
    }

    #[cfg(test)]
    pub fn state_of(&self, pane: &str, agent: Agent) -> Option<bt_agents::State> {
        self.tracker.sessions().iter().find(|s| s.key.pane == pane && s.key.agent == agent).map(|s| s.state)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bt_agents::State;

    fn pane(id: &str, title: &str) -> PaneInfo {
        PaneInfo { pane: id.into(), shell_pid: 100, running: false, title: title.into() }
    }

    fn hook(agent: &str, pane: &str, args: &[&str], stdin: &str) -> HookMsg {
        HookMsg { agent: agent.into(), pane: pane.into(), args: args.iter().map(|s| s.to_string()).collect(), stdin: stdin.into(), ts: 0 }
    }

    fn states(msgs: &[FromHelper]) -> Vec<(String, String, String)> {
        msgs.iter()
            .filter_map(|m| match m {
                FromHelper::Agent(a) => Some((a.pane.clone(), a.agent.clone(), a.state.clone())),
                _ => None,
            })
            .collect()
    }

    fn scan(pairs: &[(&str, bool, &[Agent])]) -> HashMap<String, ScanResult> {
        pairs.iter().map(|(p, busy, ag)| (p.to_string(), ScanResult { busy: *busy, agents: ag.to_vec(), cwd: "/proj".into() })).collect()
    }

    #[test]
    fn claude_hooks_drive_the_state_and_done_decays_to_waiting() {
        let mut e = Engine::new(1_000_000);
        e.on_panes(0, vec![pane("p", "")]);
        let m = e.on_hook(0, &hook("claude", "p", &[], r#"{"hook_event_name":"PreToolUse","session_id":"s","tool_name":"Read","tool_input":{"file_path":"a.rs"}}"#));
        assert_eq!(states(&m), [("p".into(), "claude".into(), "working".into())]);
        let FromHelper::Agent(a) = &m[0] else { panic!() };
        assert_eq!((a.step.as_str(), a.session.as_str(), a.ts), ("Read a.rs", "s", 1_000_000));
        e.on_hook(500, &hook("claude", "p", &[], r#"{"hook_event_name":"Stop","session_id":"s"}"#));
        assert_eq!(e.state_of("p", Agent::Claude), Some(State::Done));
        // Tras un escaneo, lo próximo es el siguiente escaneo (a 1,5 s) y Done→Waiting (a 2,5 s).
        e.on_scan(500, scan(&[("p", true, &[])]));
        assert_eq!(e.timeout(600), Some(Duration::from_millis(900)));
        let m = e.tick(2500);
        assert_eq!(states(&m), [("p".into(), "claude".into(), "waiting".into())]);
    }

    #[test]
    fn disabled_adapters_are_ignored_and_hidden() {
        let mut e = Engine::new(0);
        e.on_panes(0, vec![pane("p", "")]);
        e.on_hook(0, &hook("claude", "p", &[], r#"{"hook_event_name":"UserPromptSubmit","session_id":"s"}"#));
        let m = e.on_config(10, &["codex".into()]);
        assert_eq!(states(&m), [("p".into(), "claude".into(), "exited".into())]);
        assert!(e.on_hook(20, &hook("claude", "p", &[], r#"{"hook_event_name":"UserPromptSubmit","session_id":"s"}"#)).is_empty());
        let codex = r#"{"type":"agent-turn-complete","thread-id":"t"}"#;
        assert_eq!(states(&e.on_hook(30, &hook("codex", "p", &[codex], ""))).len(), 1);
        assert!(e.on_hook(30, &hook("nope", "p", &[], "")).is_empty());
    }

    #[test]
    fn closing_a_pane_exits_its_agents() {
        let mut e = Engine::new(0);
        e.on_panes(0, vec![pane("a", ""), pane("b", "")]);
        e.on_hook(0, &hook("generic", "a", &["--state", "working"], ""));
        e.on_hook(0, &hook("generic", "b", &["--state", "working"], ""));
        let m = e.on_panes(5, vec![pane("b", "")]);
        assert_eq!(states(&m), [("a".into(), "generic".into(), "exited".into())]);
        assert_eq!(e.state_of("b", Agent::Generic), Some(State::Working));
    }

    #[test]
    fn returning_to_the_prompt_for_two_scans_ends_the_agents() {
        let mut e = Engine::new(0);
        e.on_panes(0, vec![pane("p", "")]);
        e.on_hook(0, &hook("claude", "p", &[], r#"{"hook_event_name":"UserPromptSubmit","session_id":"s"}"#));
        assert!(e.scanning(), "hay un agente vivo que vigilar");
        assert!(e.on_scan(1000, scan(&[("p", false, &[])])).is_empty(), "un solo escaneo no basta");
        let m = e.on_scan(2000, scan(&[("p", false, &[])]));
        assert_eq!(states(&m), [("p".into(), "claude".into(), "exited".into())]);
        assert!(!e.scanning(), "sin agentes vivos ni panel visible no se escanea");
    }

    #[test]
    fn a_vanished_process_ends_only_that_agent_after_two_scans() {
        let mut e = Engine::new(0);
        e.on_panes(0, vec![pane("p", "")]);
        e.on_hook(0, &hook("claude", "p", &[], r#"{"hook_event_name":"UserPromptSubmit","session_id":"s"}"#));
        // Se ve el proceso de claude, luego deja de verse mientras el panel sigue ocupado.
        assert!(e.on_scan(1000, scan(&[("p", true, &[Agent::Claude])])).is_empty());
        assert!(e.on_scan(2000, scan(&[("p", true, &[])])).is_empty());
        let m = e.on_scan(3000, scan(&[("p", true, &[])]));
        assert_eq!(states(&m), [("p".into(), "claude".into(), "exited".into())]);
    }

    #[test]
    fn an_agent_that_was_never_seen_as_a_process_is_not_exited_while_the_pane_is_busy() {
        // Claude dentro de tmux/ssh: el árbol de procesos no lo ve y no debe darse por muerto.
        let mut e = Engine::new(0);
        e.on_panes(0, vec![pane("p", "")]);
        e.on_hook(0, &hook("claude", "p", &[], r#"{"hook_event_name":"UserPromptSubmit","session_id":"s"}"#));
        for t in 1..6 {
            assert!(e.on_scan(t * 1000, scan(&[("p", true, &[])])).is_empty());
        }
        assert_eq!(e.state_of("p", Agent::Claude), Some(State::Working));
    }

    #[test]
    fn discovery_only_happens_while_the_section_is_visible() {
        let mut e = Engine::new(0);
        e.on_panes(0, vec![pane("p", "⠂ Refactor")]);
        assert!(!e.scanning());
        assert_eq!(e.timeout(0), None, "sin nada que vigilar el auxiliar duerme para siempre");
        e.on_watch(true);
        assert!(e.scan_due(0));
        let m = e.on_scan(0, scan(&[("p", true, &[Agent::Grok])]));
        let FromHelper::Agent(a) = &m[0] else { panic!("{m:?}") };
        assert_eq!((a.agent.as_str(), a.session.as_str()), ("grok", "proc"));
        // El título con spinner la deja en «working»; sin spinner, en «waiting».
        assert_eq!(e.state_of("p", Agent::Grok), Some(State::Working));
        let m = e.on_panes(10, vec![pane("p", "grok")]);
        assert_eq!(states(&m), [("p".into(), "grok".into(), "waiting".into())]);
        e.on_watch(false);
        // Con una sesión viva se sigue vigilando aunque se oculte la sección.
        assert!(e.scanning());
    }

    #[test]
    fn scan_cadence_and_immediate_scan_on_open() {
        let mut e = Engine::new(0);
        e.on_panes(0, vec![pane("p", "")]);
        e.on_watch(true);
        assert_eq!(e.timeout(0), Some(Duration::ZERO));
        e.on_scan(0, scan(&[("p", false, &[])]));
        assert!(!e.scan_due(999));
        assert!(e.scan_due(1000));
        assert_eq!(e.timeout(400), Some(Duration::from_millis(600)));
        e.on_watch(false);
        e.on_watch(true);
        assert!(e.scan_due(1), "al reabrir se escanea ya");
    }

    #[test]
    fn hook_session_replaces_the_discovered_one() {
        let mut e = Engine::new(0);
        e.on_panes(0, vec![pane("p", "")]);
        e.on_watch(true);
        e.on_scan(0, scan(&[("p", true, &[Agent::Claude])]));
        let m = e.on_hook(5, &hook("claude", "p", &[], r#"{"hook_event_name":"UserPromptSubmit","session_id":"real"}"#));
        assert!(matches!(&m[0], FromHelper::AgentGone { session, .. } if session == "proc"));
        assert!(matches!(&m[1], FromHelper::Agent(a) if a.session == "real"));
    }

    #[test]
    fn exited_sessions_are_announced_gone_after_the_grace_period() {
        let mut e = Engine::new(0);
        e.on_panes(0, vec![pane("p", "")]);
        e.on_hook(0, &hook("claude", "p", &[], r#"{"hook_event_name":"SessionStart","session_id":"s"}"#));
        e.on_hook(100, &hook("claude", "p", &[], r#"{"hook_event_name":"SessionEnd","session_id":"s"}"#));
        assert_eq!(e.timeout(100), Some(Duration::from_millis(60_000)));
        let m = e.tick(60_100);
        assert!(matches!(&m[0], FromHelper::AgentGone { agent, .. } if agent == "claude"));
        assert_eq!(e.timeout(60_100), None);
    }
}
