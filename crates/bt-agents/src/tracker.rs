//! Máquina de estados de las sesiones de agente (§6.9). El reloj lo pone quien llama (ms), así
//! que las pruebas no esperan. Clave de sesión: `(panel, agente, sesión)`.

use crate::adapters::Update;
use crate::{Agent, State};

/// «Done» pasa a «Waiting» si el agente sigue vivo pasado este tiempo.
pub const DONE_TO_WAITING_MS: u64 = 2000;
/// Cuánto se mantiene una sesión terminada antes de desaparecer.
pub const EXITED_KEEP_MS: u64 = 60_000;
/// Identificador de las sesiones descubiertas por proceso (sin hooks).
pub const PROC_SESSION: &str = "proc";

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Key {
    pub pane: String,
    pub agent: Agent,
    pub session: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Session {
    pub key: Key,
    pub state: State,
    pub step: String,
    pub title: String,
    pub cwd: String,
    /// Instante (ms) en que entró en el estado actual y de la última actualización.
    pub since_ms: u64,
    pub updated_ms: u64,
}

impl Session {
    /// Descubierta por proceso/título, no por hooks.
    pub fn is_heuristic(&self) -> bool {
        self.key.session == PROC_SESSION
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    Upsert(Session),
    Gone(Key),
}

#[derive(Default)]
pub struct Tracker {
    sessions: Vec<Session>,
}

impl Tracker {
    pub fn sessions(&self) -> &[Session] {
        &self.sessions
    }

    /// Hay alguna sesión que no ha terminado (hace falta vigilar su proceso).
    pub fn has_live(&self) -> bool {
        self.sessions.iter().any(|s| s.state != State::Exited)
    }

    fn find(&self, pane: &str, agent: Agent, session: &str) -> Option<usize> {
        self.sessions.iter().position(|s| s.key.pane == pane && s.key.agent == agent && s.key.session == session)
    }

    /// Retira las sesiones ya terminadas de este panel y agente: la nueva las sustituye (si no,
    /// al reabrir un agente en el mismo panel se verían filas «duplicadas» hasta los 60 s).
    fn drop_exited(&mut self, pane: &str, agent: Agent, out: &mut Vec<Change>) {
        self.sessions.retain(|s| {
            let old = s.key.pane == pane && s.key.agent == agent && s.state == State::Exited;
            if old {
                out.push(Change::Gone(s.key.clone()));
            }
            !old
        });
    }

    /// Aplica una actualización de un hook. La primera de una sesión real sustituye a la sesión
    /// descubierta por proceso del mismo panel y agente.
    pub fn apply(&mut self, now: u64, pane: &str, agent: Agent, u: Update) -> Vec<Change> {
        let mut out = Vec::new();
        let mut created = false;
        let ix = match self.find(pane, agent, &u.session) {
            Some(ix) => ix,
            None => {
                // Un `Exited` sin sesión previa no crea nada.
                if u.state == Some(State::Exited) {
                    return out;
                }
                if let Some(p) = self.find(pane, agent, PROC_SESSION).filter(|_| u.session != PROC_SESSION) {
                    out.push(Change::Gone(self.sessions.remove(p).key));
                }
                self.drop_exited(pane, agent, &mut out);
                self.sessions.push(Session {
                    key: Key { pane: pane.to_string(), agent, session: u.session.clone() },
                    state: State::Waiting,
                    step: String::new(),
                    title: String::new(),
                    cwd: String::new(),
                    since_ms: now,
                    updated_ms: now,
                });
                // La sesión nueva se anuncia aunque el hook no cambie nada respecto a los valores
                // por defecto.
                created = true;
                self.sessions.len() - 1
            }
        };
        let s = &mut self.sessions[ix];
        let before = s.clone();
        if let Some(state) = u.state
            && s.state != state
        {
            s.state = state;
            s.since_ms = now;
            // Al salir de «trabajando» el paso en curso deja de tener sentido.
            if state != State::Working && state != State::NeedsPermission && state != State::Error {
                s.step.clear();
            }
        }
        if let Some(step) = u.step {
            s.step = step;
        }
        if let Some(t) = u.title.filter(|t| !t.is_empty()) {
            s.title = t;
        }
        if let Some(c) = u.cwd.filter(|c| !c.is_empty()) {
            s.cwd = c;
        }
        if *s != before || created {
            s.updated_ms = now;
            out.push(Change::Upsert(s.clone()));
        }
        out
    }

    /// Crea la sesión descubierta por proceso si el panel aún no tiene ninguna viva de ese agente.
    pub fn discover(&mut self, now: u64, pane: &str, agent: Agent, cwd: &str) -> Vec<Change> {
        let has_live = self.sessions.iter().any(|s| s.key.pane == pane && s.key.agent == agent && s.state != State::Exited);
        if has_live {
            return Vec::new();
        }
        // Una sesión descubierta que ya salió se reabre en lugar de duplicarse.
        let reopened = self.find(pane, agent, PROC_SESSION).is_some();
        if reopened {
            let ix = self.find(pane, agent, PROC_SESSION).unwrap_or(0);
            let s = &mut self.sessions[ix];
            s.state = State::Waiting;
            s.since_ms = now;
            s.updated_ms = now;
            return vec![Change::Upsert(s.clone())];
        }
        let mut out = Vec::new();
        self.drop_exited(pane, agent, &mut out);
        let s = Session {
            key: Key { pane: pane.to_string(), agent, session: PROC_SESSION.to_string() },
            state: State::Waiting,
            step: String::new(),
            title: String::new(),
            cwd: cwd.to_string(),
            since_ms: now,
            updated_ms: now,
        };
        self.sessions.push(s.clone());
        out.push(Change::Upsert(s));
        out
    }

    /// Indicio del título del panel para las sesiones descubiertas por proceso.
    pub fn heuristic(&mut self, now: u64, pane: &str, working: Option<bool>, title: &str) -> Vec<Change> {
        let mut out = Vec::new();
        for s in self.sessions.iter_mut().filter(|s| s.key.pane == pane && s.is_heuristic() && s.state != State::Exited) {
            let before = s.clone();
            match working {
                Some(true) if s.state != State::Working => {
                    s.state = State::Working;
                    s.since_ms = now;
                }
                Some(false) if s.state == State::Working => {
                    s.state = State::Waiting;
                    s.since_ms = now;
                }
                _ => {}
            }
            if !title.is_empty() {
                s.title = title.to_string();
            }
            if *s != before {
                s.updated_ms = now;
                out.push(Change::Upsert(s.clone()));
            }
        }
        out
    }

    /// Marca como terminadas las sesiones vivas del panel (de un agente o de todos).
    pub fn exit_pane(&mut self, now: u64, pane: &str, only: Option<Agent>) -> Vec<Change> {
        let mut out = Vec::new();
        for s in self.sessions.iter_mut().filter(|s| s.key.pane == pane && s.state != State::Exited && only.is_none_or(|a| a == s.key.agent)) {
            s.state = State::Exited;
            s.step.clear();
            s.since_ms = now;
            s.updated_ms = now;
            out.push(Change::Upsert(s.clone()));
        }
        out
    }

    /// Avanza el reloj: «Done» → «Waiting» y retirada de las sesiones terminadas hace tiempo.
    pub fn tick(&mut self, now: u64) -> Vec<Change> {
        let mut out = Vec::new();
        for s in self.sessions.iter_mut() {
            if s.state == State::Done && now.saturating_sub(s.since_ms) >= DONE_TO_WAITING_MS {
                s.state = State::Waiting;
                s.since_ms = now;
                s.updated_ms = now;
                out.push(Change::Upsert(s.clone()));
            }
        }
        self.sessions.retain(|s| {
            let gone = s.state == State::Exited && now.saturating_sub(s.since_ms) >= EXITED_KEEP_MS;
            if gone {
                out.push(Change::Gone(s.key.clone()));
            }
            !gone
        });
        out
    }

    /// Próximo instante (ms) en que `tick` tendrá algo que hacer.
    pub fn next_deadline(&self) -> Option<u64> {
        self.sessions
            .iter()
            .filter_map(|s| match s.state {
                State::Done => Some(s.since_ms + DONE_TO_WAITING_MS),
                State::Exited => Some(s.since_ms + EXITED_KEEP_MS),
                _ => None,
            })
            .min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn upd(session: &str, state: State) -> Update {
        Update { session: session.into(), state: Some(state), ..Default::default() }
    }

    fn last(changes: &[Change]) -> &Session {
        match changes.last() {
            Some(Change::Upsert(s)) => s,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn working_waiting_done_cycle() {
        let mut t = Tracker::default();
        let c = t.apply(0, "p", Agent::Claude, Update { step: Some("Read x".into()), ..upd("s", State::Working) });
        assert_eq!((last(&c).state, last(&c).step.as_str()), (State::Working, "Read x"));
        let c = t.apply(1000, "p", Agent::Claude, upd("s", State::NeedsPermission));
        assert_eq!(last(&c).state, State::NeedsPermission);
        let c = t.apply(2000, "p", Agent::Claude, upd("s", State::Done));
        assert_eq!((last(&c).state, last(&c).step.as_str(), last(&c).since_ms), (State::Done, "", 2000));
        assert_eq!(t.sessions().len(), 1);
    }

    #[test]
    fn done_becomes_waiting_after_two_seconds() {
        let mut t = Tracker::default();
        t.apply(0, "p", Agent::Claude, upd("s", State::Done));
        assert_eq!(t.next_deadline(), Some(DONE_TO_WAITING_MS));
        assert!(t.tick(1999).is_empty());
        let c = t.tick(2000);
        assert_eq!(last(&c).state, State::Waiting);
        assert_eq!(t.next_deadline(), None);
        // Un nuevo Done vuelve a empezar el plazo.
        t.apply(5000, "p", Agent::Claude, upd("s", State::Working));
        t.apply(6000, "p", Agent::Claude, upd("s", State::Done));
        assert!(t.tick(7999).is_empty());
        assert_eq!(last(&t.tick(8000)).state, State::Waiting);
    }

    #[test]
    fn unchanged_updates_produce_no_change() {
        let mut t = Tracker::default();
        assert_eq!(t.apply(0, "p", Agent::Claude, upd("s", State::Working)).len(), 1);
        assert!(t.apply(10, "p", Agent::Claude, upd("s", State::Working)).is_empty());
        let c = t.apply(20, "p", Agent::Claude, Update { step: Some("x".into()), ..upd("s", State::Working) });
        assert_eq!(c.len(), 1);
    }

    #[test]
    fn sessions_are_keyed_by_pane_agent_and_session() {
        let mut t = Tracker::default();
        t.apply(0, "p1", Agent::Claude, upd("s", State::Working));
        t.apply(0, "p2", Agent::Claude, upd("s", State::Waiting));
        t.apply(0, "p1", Agent::Codex, upd("s", State::Done));
        t.apply(0, "p1", Agent::Claude, upd("s2", State::Waiting));
        assert_eq!(t.sessions().len(), 4);
    }

    #[test]
    fn exited_without_a_session_creates_nothing_and_exited_is_kept_then_pruned() {
        let mut t = Tracker::default();
        assert!(t.apply(0, "p", Agent::Claude, upd("s", State::Exited)).is_empty());
        assert!(t.sessions().is_empty());
        t.apply(0, "p", Agent::Claude, upd("s", State::Working));
        let c = t.apply(100, "p", Agent::Claude, upd("s", State::Exited));
        assert_eq!(last(&c).state, State::Exited);
        assert!(!t.has_live());
        assert_eq!(t.next_deadline(), Some(100 + EXITED_KEEP_MS));
        assert!(t.tick(100 + EXITED_KEEP_MS - 1).is_empty());
        let c = t.tick(100 + EXITED_KEEP_MS);
        assert_eq!(c, vec![Change::Gone(Key { pane: "p".into(), agent: Agent::Claude, session: "s".into() })]);
        assert!(t.sessions().is_empty());
    }

    #[test]
    fn new_activity_revives_an_exited_session() {
        let mut t = Tracker::default();
        t.apply(0, "p", Agent::Claude, upd("s", State::Working));
        t.exit_pane(10, "p", None);
        let c = t.apply(20, "p", Agent::Claude, upd("s", State::Working));
        assert_eq!(last(&c).state, State::Working);
        assert!(t.has_live());
    }

    #[test]
    fn exit_pane_can_target_one_agent() {
        let mut t = Tracker::default();
        t.apply(0, "p", Agent::Claude, upd("s", State::Working));
        t.apply(0, "p", Agent::Codex, upd("c", State::Working));
        t.apply(0, "other", Agent::Claude, upd("s", State::Working));
        let c = t.exit_pane(5, "p", Some(Agent::Codex));
        assert_eq!(c.len(), 1);
        assert_eq!(last(&c).key.agent, Agent::Codex);
        assert_eq!(t.exit_pane(6, "p", None).len(), 1, "solo queda viva la de Claude");
        assert!(t.has_live(), "el otro panel sigue vivo");
        assert!(t.exit_pane(7, "p", None).is_empty(), "no se vuelve a terminar");
    }

    #[test]
    fn discovered_session_is_replaced_by_the_first_hook_session() {
        let mut t = Tracker::default();
        let c = t.discover(0, "p", Agent::Claude, "/proj");
        assert_eq!((last(&c).key.session.as_str(), last(&c).state, last(&c).cwd.as_str()), (PROC_SESSION, State::Waiting, "/proj"));
        assert!(t.discover(1, "p", Agent::Claude, "/proj").is_empty(), "no se duplica");
        let c = t.apply(2, "p", Agent::Claude, upd("real", State::Working));
        assert!(matches!(&c[0], Change::Gone(k) if k.session == PROC_SESSION));
        assert_eq!(last(&c).key.session, "real");
        assert_eq!(t.sessions().len(), 1);
        // Ya hay una sesión viva con hooks: no se descubre otra.
        assert!(t.discover(3, "p", Agent::Claude, "/proj").is_empty());
    }

    #[test]
    fn title_heuristic_only_moves_discovered_sessions() {
        let mut t = Tracker::default();
        t.apply(0, "p", Agent::Claude, upd("real", State::Done));
        assert!(t.heuristic(1, "p", Some(true), "⠂ x").is_empty(), "las de hooks mandan");
        let mut t = Tracker::default();
        t.discover(0, "q", Agent::Grok, "");
        let c = t.heuristic(1, "q", Some(true), "Refactor");
        assert_eq!((last(&c).state, last(&c).title.as_str()), (State::Working, "Refactor"));
        assert!(t.heuristic(2, "q", None, "Refactor").is_empty());
        let c = t.heuristic(3, "q", Some(false), "Refactor");
        assert_eq!(last(&c).state, State::Waiting);
    }

    #[test]
    fn a_new_session_replaces_the_exited_ones_of_the_same_pane_and_agent() {
        let mut t = Tracker::default();
        t.apply(0, "p", Agent::Claude, upd("old", State::Working));
        t.exit_pane(10, "p", None);
        t.apply(20, "q", Agent::Claude, upd("other-pane", State::Working));
        t.exit_pane(21, "q", None);
        let c = t.apply(30, "p", Agent::Claude, upd("new", State::Working));
        assert!(c.iter().any(|c| matches!(c, Change::Gone(k) if k.session == "old")), "{c:?}");
        let sessions: Vec<_> = t.sessions().iter().map(|s| s.key.session.as_str()).collect();
        assert_eq!(sessions, ["other-pane", "new"], "las de otros paneles no se tocan");
    }

    #[test]
    fn discovered_session_reopens_instead_of_duplicating() {
        let mut t = Tracker::default();
        t.discover(0, "p", Agent::Grok, "");
        t.exit_pane(5, "p", None);
        let c = t.discover(9, "p", Agent::Grok, "");
        assert_eq!((last(&c).state, t.sessions().len()), (State::Waiting, 1));
    }
}
