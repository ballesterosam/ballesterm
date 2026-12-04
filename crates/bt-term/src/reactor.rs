//! Reactor PTY: un único hilo con kqueue para todas las sesiones (§6.5).

use std::collections::HashMap;
use std::io;
use std::num::NonZeroI32;
use std::os::fd::{AsFd, AsRawFd};
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use alacritty_terminal::vte::ansi::Processor;
use polling::os::kqueue::{PollerKqueueExt, Process, ProcessOps};
use polling::{Event, Events, PollMode, Poller};

use crate::{marks, SessionEvent, SessionId, Shared};

/// Lectura máxima por fd y turno.
const READ_CHUNK: usize = 64 * 1024;
/// Si la UI tiene el lock, el reactor acumula hasta este tamaño antes de esperar al lock.
const MAX_PENDING: usize = 1024 * 1024;

pub(crate) fn fd_key(id: SessionId) -> usize {
    id * 2
}
fn proc_key(id: SessionId) -> usize {
    id * 2 + 1
}

enum Cmd {
    Add(Arc<Shared>),
    Remove(SessionId),
}

struct Entry {
    shared: Arc<Shared>,
    parser: Processor,
    pending: Vec<u8>,
    hung_up: bool,
}

/// Handle clonable del reactor.
#[derive(Clone)]
pub struct Reactor {
    poller: Arc<Poller>,
    tx: mpsc::Sender<Cmd>,
}

impl Reactor {
    pub fn start() -> io::Result<Self> {
        let poller = Arc::new(Poller::new()?);
        let (tx, rx) = mpsc::channel();
        let p = poller.clone();
        std::thread::Builder::new().name("pty-reactor".into()).spawn(move || run(p, rx))?;
        Ok(Self { poller, tx })
    }

    pub(crate) fn poller(&self) -> &Arc<Poller> {
        &self.poller
    }

    pub(crate) fn register(&self, shared: Arc<Shared>) -> io::Result<()> {
        let id = shared.id;
        // SAFETY: el fd vive en el Outbox, que el reactor mantiene vivo hasta `Remove`.
        unsafe {
            self.poller.add_with_mode(&shared.outbox.master, Event::readable(fd_key(id)), PollMode::Level)?;
            let pid = NonZeroI32::new(shared.pid).ok_or(io::ErrorKind::InvalidInput)?;
            self.poller.add_filter(Process::from_pid(pid, ProcessOps::Exit), proc_key(id), PollMode::Oneshot)?;
        }
        let _ = self.tx.send(Cmd::Add(shared));
        self.poller.notify()
    }

    pub(crate) fn unregister(&self, id: SessionId) {
        let _ = self.tx.send(Cmd::Remove(id));
        let _ = self.poller.notify();
    }
}

fn run(poller: Arc<Poller>, rx: mpsc::Receiver<Cmd>) {
    let mut entries: HashMap<SessionId, Entry> = HashMap::new();
    // Sesiones cerradas cuyo proceso aún no ha terminado: id → pid.
    let mut zombies: HashMap<SessionId, libc::pid_t> = HashMap::new();
    let mut events = Events::new();
    let mut buf = vec![0u8; READ_CHUNK];
    let mut retry_pending = false;

    loop {
        let sync_deadline = entries.values().filter_map(|e| e.parser.sync_timeout().sync_timeout()).min();
        let timeout = match (retry_pending, sync_deadline) {
            (true, _) => Some(Duration::from_millis(1)),
            (false, Some(d)) => Some(d.saturating_duration_since(Instant::now())),
            (false, None) => None,
        };
        events.clear();
        if let Err(e) = poller.wait(&mut events, timeout) {
            if e.kind() != io::ErrorKind::Interrupted {
                tracing::error!("reactor wait: {e}");
            }
            continue;
        }

        loop {
            match rx.try_recv() {
                Ok(Cmd::Add(shared)) => {
                    let id = shared.id;
                    entries.insert(id, Entry { shared, parser: Processor::new(), pending: Vec::new(), hung_up: false });
                }
                Ok(Cmd::Remove(id)) => {
                    if let Some(e) = entries.remove(&id) {
                        if !e.hung_up {
                            let _ = poller.delete(e.shared.outbox.master.as_fd());
                        }
                        if !e.shared.exited.load(Ordering::Acquire) {
                            zombies.insert(id, e.shared.pid);
                        }
                    }
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => return,
            }
        }

        for ev in events.iter() {
            let id = ev.key / 2;
            if ev.key % 2 == 1 {
                // Fin del proceso.
                if let Some(pid) = zombies.remove(&id) {
                    reap(pid);
                } else if let Some(e) = entries.get_mut(&id) {
                    drain_until_eof(&poller, e, &mut buf);
                    let code = reap(e.shared.pid);
                    e.shared.exited.store(true, Ordering::Release);
                    (e.shared.notifier)(id, SessionEvent::Exited(code));
                }
                continue;
            }
            let Some(e) = entries.get_mut(&id) else { continue };
            if ev.writable && e.shared.outbox.flush() {
                let _ = poller.modify_with_mode(e.shared.outbox.master.as_fd(), Event::readable(ev.key), PollMode::Level);
            }
            if ev.readable {
                read_some(&poller, e, &mut buf);
            }
        }

        // Reintento de lotes que no se pudieron procesar porque la UI tenía el lock.
        retry_pending = false;
        for e in entries.values_mut() {
            if !e.pending.is_empty() {
                feed(e, false);
                retry_pending |= !e.pending.is_empty();
            }
        }

        // Fin de actualizaciones sincronizadas (DEC 2026) caducadas.
        let now = Instant::now();
        for e in entries.values_mut() {
            if e.parser.sync_timeout().sync_timeout().is_some_and(|d| d <= now) {
                e.parser.stop_sync(&mut *e.shared.term.lock());
                e.shared.request_redraw();
            }
        }
    }
}

/// Lee hasta EAGAIN o READ_CHUNK y alimenta `Term`. Devuelve los bytes leídos.
fn read_some(poller: &Poller, e: &mut Entry, buf: &mut [u8]) -> usize {
    let fd = e.shared.outbox.master.as_raw_fd();
    let mut total = 0;
    while total < READ_CHUNK {
        // SAFETY: buf es válido y fd vive mientras viva la entrada.
        let n = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len().min(READ_CHUNK - total)) };
        if n > 0 {
            if total == 0 && marks::enabled() && e.shared.marks.echo_pending.swap(false, Ordering::AcqRel) {
                e.shared.marks.echo_ns.store(marks::now_ns(), Ordering::Relaxed);
            }
            total += n as usize;
            e.pending.extend_from_slice(&buf[..n as usize]);
            continue;
        }
        let err = io::Error::last_os_error();
        match err.kind() {
            io::ErrorKind::Interrupted => continue,
            io::ErrorKind::WouldBlock => break,
            // EOF/EIO: el esclavo se cerró. Se deja de vigilar el fd; el fin del proceso llega por NOTE_EXIT.
            _ => {
                if !e.hung_up {
                    e.hung_up = true;
                    let _ = poller.delete(e.shared.outbox.master.as_fd());
                }
                break;
            }
        }
    }
    if !e.pending.is_empty() {
        feed(e, e.pending.len() >= MAX_PENDING);
    }
    total
}

/// Tras el fin del proceso: lee todo lo que quede en el PTY.
fn drain_until_eof(poller: &Poller, e: &mut Entry, buf: &mut [u8]) {
    while !e.hung_up && read_some(poller, e, buf) > 0 {}
    if !e.pending.is_empty() {
        feed(e, true);
    }
}

/// Pasa los bytes pendientes al parser. Sin `force`, no espera si la UI tiene el lock (§5.1).
fn feed(e: &mut Entry, force: bool) {
    let guard = if force { Some(e.shared.term.lock()) } else { e.shared.term.try_lock_unfair() };
    let Some(mut term) = guard else { return };
    e.parser.advance(&mut *term, &e.pending);
    drop(term);
    let all_synced = e.parser.sync_bytes_count() >= e.pending.len();
    e.pending.clear();
    e.shared.marks.processed_seq.fetch_add(1, Ordering::AcqRel);
    if !all_synced {
        e.shared.request_redraw();
    }
}

fn reap(pid: libc::pid_t) -> Option<i32> {
    let mut status = 0;
    // SAFETY: pid es un hijo nuestro.
    let r = unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG) };
    (r == pid && libc::WIFEXITED(status)).then(|| libc::WEXITSTATUS(status))
}
