//! Coste de memoria por sesión (sin UI): `cargo run --release -p bt-term --example session_mem`.
use bt_term::{Reactor, SessionConfig, SpawnOptions, TermSession, TermSize};
use std::sync::Arc;
use std::time::Duration;

fn footprint_mb() -> f64 {
    let mut ri: libc::rusage_info_v2 = unsafe { std::mem::zeroed() };
    unsafe { libc::proc_pid_rusage(std::process::id() as i32, libc::RUSAGE_INFO_V2, (&raw mut ri).cast()) };
    ri.ri_phys_footprint as f64 / 1048576.0
}

fn main() {
    let scrollback: usize = std::env::args().nth(1).and_then(|v| v.parse().ok()).unwrap_or(5000);
    let reactor = Reactor::start().unwrap();
    std::thread::sleep(Duration::from_millis(200));
    let base = footprint_mb();
    let mut v = Vec::new();
    for _ in 0..10 {
        let spawn = SpawnOptions { program: Some("/bin/zsh".into()), args: vec!["-f".into()], ..Default::default() };
        let mut cfg = SessionConfig::new(spawn, TermSize { cols: 120, rows: 40, cell_width: 9, cell_height: 18 });
        cfg.scrollback = scrollback;
        v.push(TermSession::spawn(&reactor, bt_term::next_session_id(), &cfg, Arc::new(|_, _| {})).unwrap());
    }
    std::thread::sleep(Duration::from_millis(1500));
    let after = footprint_mb();
    println!("scrollback {scrollback}: base {base:.1} MB, 10 sesiones {after:.1} MB → {:.2} MB/sesión", (after - base) / 10.0);
}
