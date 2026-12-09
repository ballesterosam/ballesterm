//! `ballesterm-hook <agente> [args…]`: lo invocan los hooks de los agentes (§6.1, §6.9).
//!
//! Añade `BALLESTERM_PANE_ID`, lee el stdin (solo para los agentes que lo usan) y escribe una
//! línea JSON en `hooks.sock`. Nunca falla de forma visible: sale siempre con 0, sin imprimir
//! nada, aunque no exista el socket o no estemos dentro de ballesterm.

use bt_ipc::HookMsg;
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

/// Agentes que mandan su información por stdin (el resto la manda por argumentos).
const STDIN_AGENTS: &[&str] = &["claude", "antigravity", "claude-status"];
/// La status line de Claude Code (cuota de uso): la cuota es de la cuenta, así que también vale
/// una sesión fuera de ballesterm (sin `BALLESTERM_PANE_ID`), si ballesterm está abierto.
const STATUS: &str = "claude-status";
const NO_PANE: &str = "external";
const STDIN_LIMIT: usize = 64 * 1024;
/// Tiempo máximo esperando a que el agente cierre el stdin.
const STDIN_BUDGET: Duration = Duration::from_millis(150);
const WRITE_TIMEOUT: Duration = Duration::from_millis(100);

fn main() {
    std::panic::set_hook(Box::new(|_| {}));
    let _ = std::panic::catch_unwind(run);
    std::process::exit(0);
}

fn run() -> Option<()> {
    let mut argv = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned());
    let agent = argv.next()?;
    let pane = std::env::var("BALLESTERM_PANE_ID").ok().filter(|v| !v.is_empty()).or_else(|| (agent == STATUS).then(|| NO_PANE.to_string()))?;
    // Sin ballesterm abierto no hay socket: no se lee el stdin para nada.
    let sock_path = bt_ipc::paths::hooks_socket_path();
    if agent == STATUS && !sock_path.exists() {
        return None;
    }
    let mut want_stdin = STDIN_AGENTS.contains(&agent.as_str());
    let mut args = Vec::new();
    for a in argv {
        if a == "--stdin" {
            want_stdin = true;
        } else {
            args.push(a);
        }
    }
    let stdin = if want_stdin { read_stdin() } else { String::new() };
    let ts = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let msg = HookMsg { agent, pane, args, stdin, ts };

    debug_log(&msg);
    let mut sock = UnixStream::connect(&sock_path).ok()?;
    sock.set_write_timeout(Some(WRITE_TIMEOUT)).ok()?;
    bt_ipc::write_line(&mut sock, &msg.to_json()).ok()
}

/// Diagnóstico: si existe `$TMPDIR/ballesterm-$UID/hooks.debug` (se activa con `touch`), cada
/// hook se anota también en `hooks.log` de esa carpeta. Cuesta un `stat` cuando está apagado.
fn debug_log(msg: &HookMsg) {
    use std::io::Write;
    let dir = bt_ipc::paths::runtime_dir();
    if !dir.join("hooks.debug").exists() {
        return;
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("hooks.log")) {
        let _ = writeln!(f, "{}", msg.to_json());
    }
}

/// Lee el stdin sin quedarse colgado: si es un terminal no se lee, y si la tubería no se cierra
/// se corta a los `STDIN_BUDGET`.
fn read_stdin() -> String {
    // SAFETY: llamadas simples sobre el fd 0 con buffers locales válidos.
    unsafe {
        if libc::isatty(0) == 1 {
            return String::new();
        }
        let deadline = Instant::now() + STDIN_BUDGET;
        let mut data = Vec::new();
        let mut chunk = [0u8; 8192];
        while data.len() < STDIN_LIMIT {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            let mut p = libc::pollfd { fd: 0, events: libc::POLLIN, revents: 0 };
            let ms = left.as_millis().clamp(1, i32::MAX as u128) as i32;
            if libc::poll(&mut p, 1, ms) <= 0 {
                break;
            }
            let n = libc::read(0, chunk.as_mut_ptr().cast(), chunk.len());
            if n <= 0 {
                break;
            }
            data.extend_from_slice(&chunk[..n as usize]);
        }
        data.truncate(STDIN_LIMIT);
        String::from_utf8_lossy(&data).into_owned()
    }
}
