//! Agentes de código (§3.5, §6.9): tipos, adaptadores de hooks, máquina de estados, detección
//! por proceso/título e instalador de integraciones. Sin GPUI ni E/S de red: lo usan el auxiliar
//! (que rastrea los estados) y la UI (que los ordena y los pinta).

pub mod adapters;
pub mod detect;
pub mod install;
pub mod quota;
pub mod tracker;

pub use tracker::{Change, Key, Session, Tracker};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Agent {
    Claude,
    Codex,
    OpenCode,
    Grok,
    Antigravity,
    Generic,
}

impl Agent {
    pub const ALL: [Agent; 6] = [Agent::Claude, Agent::Codex, Agent::OpenCode, Agent::Grok, Agent::Antigravity, Agent::Generic];

    /// Identificador estable (IPC, `[agents] enabled`, argumento de `ballesterm-hook`).
    pub fn id(self) -> &'static str {
        match self {
            Agent::Claude => "claude",
            Agent::Codex => "codex",
            Agent::OpenCode => "opencode",
            Agent::Grok => "grok",
            Agent::Antigravity => "antigravity",
            Agent::Generic => "generic",
        }
    }

    pub fn from_id(id: &str) -> Option<Agent> {
        Agent::ALL.into_iter().find(|a| a.id() == id)
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Agent::Claude => "Claude Code",
            Agent::Codex => "Codex",
            Agent::OpenCode => "OpenCode",
            Agent::Grok => "Grok",
            Agent::Antigravity => "Antigravity",
            Agent::Generic => "Agent",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum State {
    Working,
    Waiting,
    NeedsPermission,
    Done,
    Error,
    Exited,
}

impl State {
    pub fn id(self) -> &'static str {
        match self {
            State::Working => "working",
            State::Waiting => "waiting",
            State::NeedsPermission => "permission",
            State::Done => "done",
            State::Error => "error",
            State::Exited => "exited",
        }
    }

    pub fn from_id(id: &str) -> Option<State> {
        [State::Working, State::Waiting, State::NeedsPermission, State::Done, State::Error, State::Exited].into_iter().find(|s| s.id() == id)
    }

    /// Espera una respuesta del usuario.
    pub fn is_waiting(self) -> bool {
        matches!(self, State::Waiting | State::NeedsPermission)
    }

    /// Grupo de orden en el panel (§3.5): primero los que esperan, luego los que trabajan y al
    /// final los terminados.
    pub fn group(self) -> u8 {
        match self {
            State::Waiting | State::NeedsPermission => 0,
            State::Working => 1,
            State::Done | State::Error | State::Exited => 2,
        }
    }
}

/// Ordena filas para el panel: por grupo y, dentro de él, la más reciente primero.
/// `key` devuelve `(estado, instante de la última actualización)`.
pub fn sort_rows<T>(rows: &mut [T], key: impl Fn(&T) -> (State, u64)) {
    rows.sort_by(|a, b| {
        let (sa, ta) = key(a);
        let (sb, tb) = key(b);
        sa.group().cmp(&sb.group()).then(tb.cmp(&ta))
    });
}

/// `(trabajando, esperando)` para la cabecera `Agents · N working` / `· N waiting`.
pub fn counts(states: impl IntoIterator<Item = State>) -> (usize, usize) {
    states.into_iter().fold((0, 0), |(w, p), s| match s {
        State::Working => (w + 1, p),
        s if s.is_waiting() => (w, p + 1),
        _ => (w, p),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_roundtrip() {
        for a in Agent::ALL {
            assert_eq!(Agent::from_id(a.id()), Some(a));
        }
        for s in [State::Working, State::Waiting, State::NeedsPermission, State::Done, State::Error, State::Exited] {
            assert_eq!(State::from_id(s.id()), Some(s));
        }
        assert_eq!(Agent::from_id("nope"), None);
        assert_eq!(State::from_id("nope"), None);
    }

    #[test]
    fn rows_are_ordered_waiting_working_finished_then_recent_first() {
        let mut rows = vec![(State::Done, 50), (State::Working, 10), (State::Waiting, 5), (State::Working, 20), (State::NeedsPermission, 7), (State::Exited, 90)];
        sort_rows(&mut rows, |r| *r);
        assert_eq!(rows, [(State::NeedsPermission, 7), (State::Waiting, 5), (State::Working, 20), (State::Working, 10), (State::Exited, 90), (State::Done, 50)]);
    }

    #[test]
    fn header_counts() {
        assert_eq!(counts([State::Working, State::Working, State::Waiting, State::NeedsPermission, State::Done]), (2, 2));
        assert_eq!(counts([]), (0, 0));
    }
}
