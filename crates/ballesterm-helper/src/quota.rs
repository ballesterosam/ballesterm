//! Cuota de uso de los agentes: la de Claude Code llega por su status line (un hook más); la de
//! Codex se lee del final de su fichero de sesión más reciente al terminar cada turno (y una vez
//! al arrancar); la de Antigravity CLI se pide con `agy usage --json` al terminar cada turno (y al
//! arrancar). Las lecturas van en un hilo aparte para no frenar el bucle.

use crate::Out;
use bt_agents::quota;
use bt_ipc::proto::QuotaWindow;
use bt_ipc::{FromHelper, HookMsg};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Bytes del final del fichero de Codex que se leen (un turno escribe bastante menos).
const CODEX_TAIL: u64 = 256 * 1024;
/// `agy usage` consulta al servidor: como mucho una vez cada tanto, y se mata si se cuelga.
const AGY_MIN_GAP_SECS: u64 = 20;
const AGY_TIMEOUT: Duration = Duration::from_secs(20);

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Lo último enviado por agente: solo se manda lo que cambia (la status line se refresca a menudo).
#[derive(Clone, Default)]
pub struct Quotas {
    out: Option<Out>,
    sent: Arc<Mutex<HashMap<String, Vec<QuotaWindow>>>>,
    /// `agy usage` en curso y cuándo se lanzó el último (segundos Unix).
    agy_busy: Arc<AtomicBool>,
    agy_last: Arc<AtomicU64>,
}

impl Quotas {
    pub fn new(out: Out) -> Self {
        Quotas { out: Some(out), ..Default::default() }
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
        if h.agent == "antigravity" && agy_turn_ended(&h.stdin) {
            self.read_agy();
        }
        false
    }

    /// Pide la cuota de Antigravity CLI en segundo plano (si `agy` está instalado).
    pub fn read_agy(&self) {
        let t = now();
        if t.saturating_sub(self.agy_last.load(Ordering::Relaxed)) < AGY_MIN_GAP_SECS || self.agy_busy.swap(true, Ordering::AcqRel) {
            return;
        }
        self.agy_last.store(t, Ordering::Relaxed);
        let me = self.clone();
        let spawned = std::thread::Builder::new().name("agy-quota".into()).spawn(move || {
            if let Some(w) = agy_binary().and_then(|bin| run_with_timeout(&bin, &["usage", "--json"], AGY_TIMEOUT)).and_then(|o| quota::agy_usage(&o)) {
                me.publish("antigravity", w);
            }
            me.agy_busy.store(false, Ordering::Release);
        });
        if spawned.is_err() {
            self.agy_busy.store(false, Ordering::Release);
        }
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

/// Fin de un turno (o sesión nueva) en un hook de Antigravity: momento de releer la cuota.
fn agy_turn_ended(stdin: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(stdin).ok().and_then(|v| v.get("hookEventName")?.as_str().map(|e| matches!(e, "Stop" | "SessionStart"))).unwrap_or(false)
}

/// `agy` en el PATH o donde lo deja su instalador (la app lanzada desde Finder no trae el PATH del shell).
fn agy_binary() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    std::env::var_os("PATH")
        .into_iter()
        .flat_map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
        .chain(home.map(|h| h.join(".local/bin")))
        .chain(["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from))
        .map(|d| d.join("agy"))
        .find(|p| p.is_file())
}

/// Salida estándar de un programa, o `None` si falla o tarda más de `limit` (entonces se mata).
fn run_with_timeout(bin: &std::path::Path, args: &[&str], limit: Duration) -> Option<String> {
    use std::io::Read;
    use std::process::{Command, Stdio};
    let mut child = Command::new(bin).args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let mut stdout = child.stdout.take()?;
    // La salida se lee en otro hilo: así no se bloquea si llena el pipe antes de terminar.
    let reader = std::thread::spawn(move || {
        let mut s = String::new();
        stdout.read_to_string(&mut s).ok().map(|_| s)
    });
    let deadline = std::time::Instant::now() + limit;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break Some(st),
            Ok(None) if std::time::Instant::now() < deadline => std::thread::sleep(Duration::from_millis(50)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    // Si se mató, no se espera al lector: un nieto podría tener aún el pipe abierto.
    status.filter(|s| s.success())?;
    reader.join().ok().flatten()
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
        let w = vec![QuotaWindow { id: "five_hour".into(), used: 1.0, resets_at: 5, minutes: 300, ..Default::default() }];
        q.publish("claude", w.clone());
        assert_eq!(q.sent.lock().unwrap().get("claude"), Some(&w));
    }

    #[test]
    fn agy_reads_at_turn_end_only() {
        assert!(agy_turn_ended(r#"{"hookEventName":"Stop","conversationId":"c"}"#));
        assert!(agy_turn_ended(r#"{"hookEventName":"SessionStart"}"#));
        assert!(!agy_turn_ended(r#"{"hookEventName":"PreToolUse"}"#));
        assert!(!agy_turn_ended("basura"));
    }

    #[test]
    fn timeout_kills_and_output_is_read() {
        let sh = std::path::Path::new("/bin/sh");
        assert_eq!(run_with_timeout(sh, &["-c", "echo hola"], Duration::from_secs(5)).as_deref(), Some("hola\n"));
        assert!(run_with_timeout(sh, &["-c", "exit 3"], Duration::from_secs(5)).is_none());
        let t = std::time::Instant::now();
        assert!(run_with_timeout(sh, &["-c", "sleep 5; echo tarde"], Duration::from_millis(200)).is_none());
        assert!(t.elapsed() < Duration::from_secs(2));
    }
}
