//! Cuota de uso de los agentes: la de Claude Code llega por su status line (un hook más); la de
//! Codex se lee del final de su fichero de sesión más reciente al terminar cada turno (y una vez
//! al arrancar), en un hilo aparte para no frenar el bucle.

use crate::Out;
use bt_agents::quota;
use bt_ipc::proto::QuotaWindow;
use bt_ipc::{FromHelper, HookMsg};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// Bytes del final del fichero de Codex que se leen (un turno escribe bastante menos).
const CODEX_TAIL: u64 = 256 * 1024;

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Lo último enviado por agente: solo se manda lo que cambia (la status line se refresca a menudo).
#[derive(Clone, Default)]
pub struct Quotas {
    out: Option<Out>,
    sent: Arc<Mutex<HashMap<String, Vec<QuotaWindow>>>>,
}

impl Quotas {
    pub fn new(out: Out) -> Self {
        Quotas { out: Some(out), sent: Arc::default() }
    }

    fn publish(&self, agent: &str, windows: Vec<QuotaWindow>) {
        let mut sent = self.sent.lock().unwrap_or_else(|e| e.into_inner());
        if sent.get(agent) == Some(&windows) {
            return;
        }
        sent.insert(agent.to_string(), windows.clone());
        drop(sent);
        if let Some(o) = &self.out {
            o.send(&FromHelper::Quota { agent: agent.into(), windows, ts: now() });
        }
    }

    /// `true` si el hook era de cuota y ya está atendido (no es de ninguna sesión).
    pub fn on_hook(&self, h: &HookMsg) -> bool {
        if h.agent == quota::CLAUDE_STATUS {
            if let Some(w) = quota::claude_status(&h.stdin) {
                self.publish("claude", w);
            }
            return true;
        }
        if h.agent == "codex" {
            self.read_codex();
        }
        false
    }

    /// Relee la cuota de Codex en segundo plano.
    pub fn read_codex(&self) {
        let me = self.clone();
        let _ = std::thread::Builder::new().name("codex-quota".into()).spawn(move || {
            let Some(home) = std::env::var_os("HOME").map(std::path::PathBuf::from) else { return };
            let Some(file) = quota::codex_newest_rollout(&home) else { return };
            if let Some(w) = quota::read_tail(&file, CODEX_TAIL).and_then(|t| quota::codex_latest(&t, now())) {
                me.publish("codex", w);
            }
        });
    }

    /// Un auxiliar nuevo (o un principal que se reconecta) vuelve a mandarlo todo.
    pub fn forget(&self) {
        self.sent.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statusline_hooks_are_consumed() {
        let q = Quotas::default();
        let h = HookMsg { agent: "claude-status".into(), pane: "external".into(), stdin: "{}".into(), ..Default::default() };
        assert!(q.on_hook(&h));
        let h = HookMsg { agent: "claude".into(), pane: "p".into(), ..Default::default() };
        assert!(!q.on_hook(&h));
    }

    #[test]
    fn unchanged_windows_are_not_resent() {
        let q = Quotas::default();
        let w = vec![QuotaWindow { id: "five_hour".into(), used: 1.0, resets_at: 5, minutes: 300 }];
        q.publish("claude", w.clone());
        assert_eq!(q.sent.lock().unwrap().get("claude"), Some(&w));
    }
}
