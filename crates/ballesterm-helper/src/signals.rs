//! Envío de señales a petición del principal (parar un servidor del panel Puertos).

use crate::Out;
use bt_ipc::FromHelper;
use std::time::{Duration, Instant};

/// Señales que se aceptan; cualquier otra se rechaza.
pub fn parse_sig(name: &str) -> Option<i32> {
    match name {
        "INT" => Some(libc::SIGINT),
        "TERM" => Some(libc::SIGTERM),
        "KILL" => Some(libc::SIGKILL),
        "HUP" => Some(libc::SIGHUP),
        _ => None,
    }
}

/// Un pid es un destino válido solo si es un proceso concreto: nunca `0` (grupo propio),
/// negativos (grupos y `-1` = todos), `1` (launchd), ni el propio auxiliar ni el principal.
pub fn valid_target(pid: i32, own: i32, parent: i32) -> bool {
    pid > 1 && pid != own && pid != parent
}

pub fn handle(out: &Out, pid: i32, sig: &str, own: i32, parent: i32) {
    let signal = parse_sig(sig).filter(|_| valid_target(pid, own, parent));
    let Some(signal) = signal else {
        out.send(&FromHelper::SignalResult { pid, ok: false, exited: false });
        return;
    };
    let out = out.clone();
    // La espera a que el proceso muera no debe bloquear el bucle de mensajes.
    let _ = std::thread::Builder::new().name("signal".into()).spawn(move || {
        // SAFETY: `pid` > 1 validado arriba; `kill` no toca memoria.
        let ok = unsafe { libc::kill(pid, signal) } == 0;
        let exited = ok && wait_exit(pid, Duration::from_secs(1));
        out.send(&FromHelper::SignalResult { pid, ok, exited });
    });
}

fn alive(pid: i32) -> bool {
    // SAFETY: señal 0 solo comprueba la existencia.
    if unsafe { libc::kill(pid, 0) } == 0 {
        return true;
    }
    // EPERM = existe pero no es nuestro; solo ESRCH significa que ya no está.
    std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
}

fn wait_exit(pid: i32, limit: Duration) -> bool {
    let start = Instant::now();
    while start.elapsed() < limit {
        if !alive(pid) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    !alive(pid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_known_signals_are_accepted() {
        assert_eq!(parse_sig("TERM"), Some(libc::SIGTERM));
        assert_eq!(parse_sig("KILL"), Some(libc::SIGKILL));
        assert_eq!(parse_sig("INT"), Some(libc::SIGINT));
        assert_eq!(parse_sig("HUP"), Some(libc::SIGHUP));
        assert_eq!(parse_sig("STOP"), None);
        assert_eq!(parse_sig("9"), None);
        assert_eq!(parse_sig(""), None);
    }

    #[test]
    fn group_wide_and_system_pids_are_rejected() {
        let (own, parent) = (500, 400);
        for bad in [0, -1, -2, -500, 1, own, parent, i32::MIN] {
            assert!(!valid_target(bad, own, parent), "{bad}");
        }
        assert!(valid_target(2, own, parent));
        assert!(valid_target(12345, own, parent));
    }
}
