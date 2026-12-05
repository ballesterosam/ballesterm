//! Lanzamiento y supervisión del auxiliar (§6.1).
//!
//! El principal crea un `socketpair`, lanza `ballesterm-helper` heredando un extremo (su número
//! va en `BALLESTERM_IPC_FD`) y lo relanza con backoff si muere. El auxiliar termina solo al ver
//! EOF en el socket, así que no sobrevive al principal ni con `kill -9`.

use crate::{FromHelper, ToHelper, PROTOCOL_VERSION};
use std::io::{self, BufReader};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Variable con el número del fd del socket heredado.
pub const IPC_FD_ENV: &str = "BALLESTERM_IPC_FD";

#[derive(Clone, Debug)]
pub struct Options {
    pub helper_path: PathBuf,
    /// Variables extra para el auxiliar.
    pub env: Vec<(String, String)>,
    /// Primera espera antes de relanzar (se duplica en cada fallo seguido).
    pub backoff_base: Duration,
    pub backoff_max: Duration,
    /// Si el auxiliar vivió al menos esto, el backoff vuelve a empezar.
    pub stable_after: Duration,
}

impl Options {
    pub fn new(helper_path: impl Into<PathBuf>) -> Self {
        Self {
            helper_path: helper_path.into(),
            env: Vec::new(),
            backoff_base: Duration::from_secs(1),
            backoff_max: Duration::from_secs(30),
            stable_after: Duration::from_secs(60),
        }
    }
}

/// Espera antes del intento número `attempt` (0 = primero): 1 s, 2 s, 4 s… hasta `max`.
pub fn backoff(attempt: u32, base: Duration, max: Duration) -> Duration {
    base.checked_mul(1u32 << attempt.min(16)).unwrap_or(max).min(max)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// El auxiliar respondió al `hello`; `pid` es el suyo.
    Up { pid: u32 },
    Message(FromHelper),
    /// El auxiliar cayó (o no pudo lanzarse); se relanzará tras `restart_in`.
    Down { restart_in: Duration },
}

/// Mango del auxiliar. Al soltarlo se detiene la supervisión y se cierra el socket (el
/// auxiliar ve EOF y termina).
pub struct Helper {
    writer: Arc<Mutex<Option<UnixStream>>>,
    stop: Option<mpsc::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl Helper {
    /// Arranca el hilo supervisor. `on_event` se llama desde ese hilo.
    pub fn start(opts: Options, on_event: impl Fn(Event) + Send + 'static) -> io::Result<Helper> {
        let writer = Arc::new(Mutex::new(None));
        let (stop_tx, stop_rx) = mpsc::channel();
        let w = writer.clone();
        let thread = std::thread::Builder::new().name("helper-supervisor".into()).spawn(move || run(opts, w, stop_rx, on_event))?;
        Ok(Helper { writer, stop: Some(stop_tx), thread: Some(thread) })
    }

    /// Envía un mensaje al auxiliar. `false` si ahora no hay auxiliar (se descarta).
    pub fn send(&self, msg: &ToHelper) -> bool {
        let mut guard = self.writer.lock().unwrap_or_else(|e| e.into_inner());
        match guard.as_mut() {
            Some(s) => crate::write_line(s, msg).is_ok(),
            None => false,
        }
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        // Primero se avisa de la parada y después se corta el socket para despertar la lectura.
        drop(self.stop.take());
        if let Some(s) = self.writer.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = s.shutdown(std::net::Shutdown::Both);
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn run(opts: Options, writer: Arc<Mutex<Option<UnixStream>>>, stop: mpsc::Receiver<()>, on_event: impl Fn(Event)) {
    let mut attempt = 0u32;
    loop {
        let started = Instant::now();
        if let Ok((mut child, parent)) = spawn_once(&opts) {
            if let Ok(reader) = parent.try_clone() {
                *writer.lock().unwrap_or_else(|e| e.into_inner()) = Some(parent);
                let hello = ToHelper::Hello { v: PROTOCOL_VERSION };
                if let Some(s) = writer.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
                    let _ = crate::write_line(s, &hello);
                }
                read_events(reader, &on_event);
            }
            *writer.lock().unwrap_or_else(|e| e.into_inner()) = None;
            let _ = child.kill();
            let _ = child.wait();
        }
        if matches!(stop.try_recv(), Err(TryRecvError::Disconnected)) {
            return;
        }
        if started.elapsed() >= opts.stable_after {
            attempt = 0;
        }
        let restart_in = backoff(attempt, opts.backoff_base, opts.backoff_max);
        attempt = attempt.saturating_add(1);
        on_event(Event::Down { restart_in });
        match stop.recv_timeout(restart_in) {
            Err(RecvTimeoutError::Timeout) => {}
            _ => return,
        }
    }
}

fn read_events(sock: UnixStream, on_event: &impl Fn(Event)) {
    let mut r = BufReader::new(sock);
    let mut buf = Vec::new();
    loop {
        match crate::read_line(&mut r, &mut buf) {
            Ok(Some(())) => match serde_json::from_slice::<FromHelper>(&buf) {
                Ok(FromHelper::Hello { pid, .. }) => on_event(Event::Up { pid }),
                Ok(msg) => on_event(Event::Message(msg)),
                Err(_) => {} // mensaje desconocido: se ignora (compatibilidad hacia delante)
            },
            Ok(None) => return,
            Err(e) if e.kind() == io::ErrorKind::InvalidData => {}
            Err(_) => return,
        }
    }
}

fn spawn_once(opts: &Options) -> io::Result<(std::process::Child, UnixStream)> {
    let (parent, child_end) = UnixStream::pair()?;
    let fd = child_end.as_raw_fd();
    let mut cmd = Command::new(&opts.helper_path);
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).env(IPC_FD_ENV, fd.to_string());
    for (k, v) in &opts.env {
        cmd.env(k, v);
    }
    // SAFETY: solo se llama a `fcntl` (async-signal-safe) entre el fork y el exec. No se usa
    // dup2 a un número fijo: podría pisar la tubería interna con la que std informa del exec.
    unsafe {
        cmd.pre_exec(move || {
            let flags = libc::fcntl(fd, libc::F_GETFD);
            if flags < 0 || libc::fcntl(fd, libc::F_SETFD, flags & !libc::FD_CLOEXEC) < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let child = cmd.spawn()?;
    drop(child_end);
    Ok((child, parent))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_doubles_up_to_the_cap() {
        let (b, m) = (Duration::from_secs(1), Duration::from_secs(30));
        let secs: Vec<u64> = (0..8).map(|a| backoff(a, b, m).as_secs()).collect();
        assert_eq!(secs, [1, 2, 4, 8, 16, 30, 30, 30]);
    }

    #[test]
    fn backoff_never_overflows() {
        let d = backoff(u32::MAX, Duration::from_secs(1), Duration::from_secs(30));
        assert_eq!(d, Duration::from_secs(30));
    }

    #[test]
    fn missing_binary_keeps_retrying_and_drop_stops_it() {
        use std::sync::atomic::{AtomicU32, Ordering};
        let downs = Arc::new(AtomicU32::new(0));
        let d2 = downs.clone();
        let mut opts = Options::new("/nonexistent/ballesterm-helper");
        opts.backoff_base = Duration::from_millis(5);
        opts.backoff_max = Duration::from_millis(20);
        let h = Helper::start(opts, move |e| {
            if matches!(e, Event::Down { .. }) {
                d2.fetch_add(1, Ordering::SeqCst);
            }
        })
        .unwrap();
        assert!(!h.send(&ToHelper::Hello { v: 1 }), "sin auxiliar el envío se descarta");
        let t = Instant::now();
        while downs.load(Ordering::SeqCst) < 3 && t.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(downs.load(Ordering::SeqCst) >= 3);
        let t = Instant::now();
        drop(h);
        assert!(t.elapsed() < Duration::from_secs(1), "el drop no debe esperar al backoff");
    }
}
