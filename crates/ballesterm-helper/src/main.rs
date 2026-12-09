//! `ballesterm-helper`: proceso auxiliar (§6.1). Lo lanza el principal con un `socketpair`
//! heredado (fd en `BALLESTERM_IPC_FD`) y termina solo cuando ese socket se cierra (EOF).
//!
//! Tres fuentes alimentan un único bucle: el socket del principal, los hooks (`hooks.sock`) y
//! los plazos del motor de agentes (Done→Waiting, escaneo de procesos). Sin nada que hacer, el
//! bucle duerme indefinidamente: 0 % de CPU.

mod engine;
mod hooks;
mod ports;
mod quota;
mod scan;
mod signals;

use bt_ipc::{FromHelper, HookMsg, ToHelper, PROTOCOL_VERSION};
use std::io::BufReader;
use std::os::fd::FromRawFd;
use std::os::unix::net::UnixStream;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

/// Extremo de escritura hacia el principal, compartido entre hilos.
#[derive(Clone)]
pub struct Out(Arc<Mutex<UnixStream>>);

impl Out {
    pub fn send(&self, msg: &FromHelper) {
        let mut s = self.0.lock().unwrap_or_else(|e| e.into_inner());
        // Si el principal ya no está, la lectura verá EOF y el proceso terminará.
        let _ = bt_ipc::write_line(&mut *s, msg);
    }

    fn send_all(&self, msgs: Vec<FromHelper>) {
        for m in &msgs {
            self.send(m);
        }
    }
}

/// Lo que llega al bucle principal.
pub enum Input {
    Main(ToHelper),
    Hook(HookMsg),
    /// `ballesterm open`: se reenvía al principal.
    Open(String),
    /// El principal cerró el socket.
    Eof,
}

fn main() {
    let fd = std::env::var(bt_ipc::supervisor::IPC_FD_ENV).ok().and_then(|v| v.parse::<i32>().ok());
    // SAFETY: `fcntl(F_GETFD)` solo comprueba que el fd esté abierto.
    let Some(fd) = fd.filter(|&fd| fd > 2 && unsafe { libc::fcntl(fd, libc::F_GETFD) } >= 0) else {
        eprintln!("ballesterm-helper: lo lanza ballesterm (falta {})", bt_ipc::supervisor::IPC_FD_ENV);
        std::process::exit(2);
    };
    // SAFETY: el principal nos dejó este fd abierto y nadie más en este proceso lo posee.
    let stream = unsafe { UnixStream::from_raw_fd(fd) };
    let out = Out(Arc::new(Mutex::new(stream.try_clone().expect("clonar el socket"))));
    let (tx, rx) = mpsc::channel::<Input>();

    let (mut hooks_server, err) = hooks::Server::start(tx.clone());
    if let Some(e) = err {
        out.send(&FromHelper::Error { msg: format!("hooks.sock: {e}") });
    }

    // Lector del socket del principal.
    let reader_tx = tx;
    std::thread::Builder::new()
        .name("ipc-reader".into())
        .spawn(move || {
            let mut reader = BufReader::new(stream);
            let mut buf = Vec::new();
            loop {
                match bt_ipc::read_line(&mut reader, &mut buf) {
                    Ok(Some(())) => {}
                    Ok(None) => break,
                    Err(e) if e.kind() == std::io::ErrorKind::InvalidData => continue,
                    Err(_) => break,
                }
                if let Ok(msg) = serde_json::from_slice::<ToHelper>(&buf)
                    && reader_tx.send(Input::Main(msg)).is_err()
                {
                    return;
                }
            }
            let _ = reader_tx.send(Input::Eof);
        })
        .expect("hilo lector");

    let own = std::process::id() as i32;
    // SAFETY: getppid no tiene precondiciones.
    let parent = unsafe { libc::getppid() };
    let started = Instant::now();
    let epoch = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let mut engine = engine::Engine::new(epoch);
    let mut ports = ports::Ports::new();
    let quotas = quota::Quotas::new(out.clone());
    let now = || started.elapsed().as_millis() as u64;

    loop {
        let wait = [engine.timeout(now()), ports.timeout(now()).map(std::time::Duration::from_millis)].into_iter().flatten().min();
        let input = match wait {
            Some(d) => rx.recv_timeout(d),
            None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        match input {
            Ok(Input::Main(msg)) => match msg {
                ToHelper::Hello { v } => {
                    out.send(&FromHelper::Hello { v: PROTOCOL_VERSION, pid: own as u32 });
                    quotas.forget();
                    quotas.read_codex();
                    quotas.read_agy();
                    if v != PROTOCOL_VERSION {
                        out.send(&FromHelper::Error { msg: format!("versión de protocolo {v} no soportada (se habla {PROTOCOL_VERSION})") });
                    }
                }
                ToHelper::Signal { pid, sig } => signals::handle(&out, pid, &sig, own, parent),
                ToHelper::Config { agents } => out.send_all(engine.on_config(now(), &agents)),
                ToHelper::AgentsWatch { on } => engine.on_watch(on),
                ToHelper::Panes { panes } => out.send_all(engine.on_panes(now(), panes)),
                ToHelper::PortsWatch { on } => ports.on_watch(on),
                ToHelper::PortsConfig { scan_interval_ms, probe_timeout_ms } => ports.on_config(scan_interval_ms, probe_timeout_ms),
                ToHelper::PortsScan => ports.scan_now(),
            },
            Ok(Input::Hook(h)) if quotas.on_hook(&h) => {}
            Ok(Input::Hook(h)) => {
                out.send_all(engine.on_hook(now(), &h));
                // El hook también se reenvía crudo (diagnóstico y adaptadores futuros).
                out.send(&FromHelper::Hook(h));
            }
            Ok(Input::Open(dir)) => out.send(&FromHelper::Open { dir }),
            Ok(Input::Eof) | Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {}
        }
        let t = now();
        if let Some(e) = hooks_server.check(t) {
            out.send(&FromHelper::Error { msg: format!("hooks.sock: {e}") });
        }
        out.send_all(engine.tick(t));
        if ports.due(t)
            && let Some(m) = ports.scan(t, &engine.pane_shells())
        {
            out.send(&m);
        }
        if engine.scan_due(t) {
            let results = scan::scan_panes(&engine.pane_shells());
            out.send_all(engine.on_scan(now(), results));
        }
    }
    // EOF: el principal se fue. Se retira el socket de hooks (solo si sigue siendo el nuestro).
    drop(hooks_server);
}
