//! Núcleo de terminal: PTY, reactor y `Term` de alacritty. Sin dependencias de GPUI (§6.2).

pub mod marks;
pub mod pty;
mod reactor;

use std::io;
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::Config;
use alacritty_terminal::vte::ansi::{CursorShape, CursorStyle};
use polling::{Event as PollEvent, PollMode, Poller};

pub use alacritty_terminal;
pub use pty::{SpawnOptions, TermSize};
pub use reactor::Reactor;

pub type SessionId = usize;

/// Eventos que la sesión envía a la UI.
#[derive(Debug, Clone)]
pub enum SessionEvent {
    /// Hay contenido nuevo. Se envía como mucho una vez hasta que la UI llama a `begin_frame`.
    Redraw,
    Title(String),
    ResetTitle,
    Bell,
    Exited(Option<i32>),
}

/// Callback hacia la UI. Se invoca desde el hilo del reactor.
pub type Notifier = Arc<dyn Fn(SessionId, SessionEvent) + Send + Sync>;

pub type SharedTerm = Arc<FairMutex<alacritty_terminal::Term<Listener>>>;

/// Cola de salida hacia el PTY, compartida por la UI, el reactor y el `Listener` de `Term`.
pub(crate) struct Outbox {
    master: OwnedFd,
    queue: Mutex<Vec<u8>>,
    poller: Arc<Poller>,
    key: usize,
}

impl Outbox {
    /// Escribe directamente si no hay nada encolado; encola lo que no quepa (EAGAIN).
    fn write(&self, mut bytes: &[u8]) {
        let mut q = self.queue.lock().unwrap();
        if q.is_empty() {
            while !bytes.is_empty() {
                // SAFETY: fd válido mientras viva el Outbox.
                let n = unsafe { libc::write(self.master.as_raw_fd(), bytes.as_ptr().cast(), bytes.len()) };
                if n > 0 {
                    bytes = &bytes[n as usize..];
                } else {
                    let err = io::Error::last_os_error();
                    if err.kind() == io::ErrorKind::Interrupted {
                        continue;
                    }
                    if err.kind() != io::ErrorKind::WouldBlock {
                        tracing::warn!("pty write: {err}");
                        return;
                    }
                    break;
                }
            }
            if bytes.is_empty() {
                return;
            }
        }
        let was_empty = q.is_empty();
        q.extend_from_slice(bytes);
        drop(q);
        if was_empty {
            let _ = self.poller.modify_with_mode(self.master.as_fd(), PollEvent::all(self.key), PollMode::Level);
        }
    }

    /// Lo llama el reactor cuando el fd admite escritura. Devuelve true si la cola quedó vacía.
    fn flush(&self) -> bool {
        let mut q = self.queue.lock().unwrap();
        let mut off = 0;
        while off < q.len() {
            // SAFETY: fd válido.
            let n = unsafe { libc::write(self.master.as_raw_fd(), q[off..].as_ptr().cast(), q.len() - off) };
            if n > 0 {
                off += n as usize;
            } else {
                let err = io::Error::last_os_error();
                if err.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                if err.kind() != io::ErrorKind::WouldBlock {
                    q.clear();
                    off = 0;
                }
                break;
            }
        }
        q.drain(..off);
        q.is_empty()
    }
}

/// `EventListener` de `Term`: respuestas al PTY (DSR, DA…) y eventos para la UI.
pub struct Listener {
    id: SessionId,
    outbox: Arc<Outbox>,
    notifier: Notifier,
}

impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        match event {
            Event::PtyWrite(s) => self.outbox.write(s.as_bytes()),
            Event::Title(t) => (self.notifier)(self.id, SessionEvent::Title(t)),
            Event::ResetTitle => (self.notifier)(self.id, SessionEvent::ResetTitle),
            Event::Bell => (self.notifier)(self.id, SessionEvent::Bell),
            _ => {}
        }
    }
}

struct Dims(TermSize);

impl Dimensions for Dims {
    fn total_lines(&self) -> usize {
        self.0.rows as usize
    }
    fn screen_lines(&self) -> usize {
        self.0.rows as usize
    }
    fn columns(&self) -> usize {
        self.0.cols as usize
    }
}

pub(crate) struct Shared {
    pub(crate) id: SessionId,
    pub(crate) term: SharedTerm,
    pub(crate) outbox: Arc<Outbox>,
    pub(crate) pid: libc::pid_t,
    pub(crate) pending_redraw: AtomicBool,
    pub(crate) exited: AtomicBool,
    pub(crate) notifier: Notifier,
    pub(crate) marks: marks::SessionMarks,
}

impl Shared {
    /// Notifica `Redraw` solo si la UI ya consumió la notificación anterior.
    pub(crate) fn request_redraw(&self) {
        if !self.pending_redraw.swap(true, Ordering::AcqRel) {
            (self.notifier)(self.id, SessionEvent::Redraw);
        }
    }
}

/// Un PTY con su shell y su `Term`. Se cierra (SIGHUP al grupo) al soltarlo.
pub struct TermSession {
    shared: Arc<Shared>,
    reactor: Reactor,
}

pub struct SessionConfig {
    pub spawn: SpawnOptions,
    pub size: TermSize,
    pub scrollback: usize,
}

impl TermSession {
    pub fn spawn(reactor: &Reactor, id: SessionId, cfg: SessionConfig, notifier: Notifier) -> io::Result<Self> {
        let pty = pty::spawn(&cfg.spawn, cfg.size)?;
        let outbox = Arc::new(Outbox {
            master: pty.master,
            queue: Mutex::new(Vec::new()),
            poller: reactor.poller().clone(),
            key: reactor::fd_key(id),
        });
        let listener = Listener { id, outbox: outbox.clone(), notifier: notifier.clone() };
        let config = Config {
            scrolling_history: cfg.scrollback,
            // §6.13: cursor en barra por defecto; las apps pueden cambiarlo con DECSCUSR.
            default_cursor_style: CursorStyle { shape: CursorShape::Beam, blinking: false },
            ..Config::default()
        };
        let term = alacritty_terminal::Term::new(config, &Dims(cfg.size), listener);
        let shared = Arc::new(Shared {
            id,
            term: Arc::new(FairMutex::new(term)),
            outbox,
            pid: pty.pid,
            pending_redraw: AtomicBool::new(false),
            exited: AtomicBool::new(false),
            notifier,
            marks: Default::default(),
        });
        reactor.register(shared.clone())?;
        Ok(Self { shared, reactor: reactor.clone() })
    }

    pub fn id(&self) -> SessionId {
        self.shared.id
    }

    pub fn pid(&self) -> libc::pid_t {
        self.shared.pid
    }

    pub fn term(&self) -> &SharedTerm {
        &self.shared.term
    }

    pub fn has_exited(&self) -> bool {
        self.shared.exited.load(Ordering::Acquire)
    }

    /// Escritura directa al PTY desde el hilo que llama (UI), sin pasar por el reactor (§5.1).
    pub fn write(&self, bytes: &[u8]) {
        if marks::enabled() {
            let m = &self.shared.marks;
            m.write_seq.store(m.processed_seq.load(Ordering::Acquire), Ordering::Relaxed);
            m.write_ns.store(marks::now_ns(), Ordering::Relaxed);
            m.echo_pending.store(true, Ordering::Release);
        }
        self.shared.outbox.write(bytes);
    }

    pub fn resize(&self, size: TermSize) {
        self.shared.term.lock().resize(Dims(size));
        if let Err(e) = pty::resize(self.shared.outbox.master.as_raw_fd(), size) {
            tracing::warn!("TIOCSWINSZ: {e}");
        }
    }

    /// La UI lo llama justo antes de tomar el snapshot: rearma la notificación de `Redraw`.
    pub fn begin_frame(&self) {
        self.shared.pending_redraw.store(false, Ordering::Release);
    }

    pub fn marks(&self) -> &marks::SessionMarks {
        &self.shared.marks
    }
}

impl Drop for TermSession {
    fn drop(&mut self) {
        self.reactor.unregister(self.shared.id);
        if !self.has_exited() {
            // SAFETY: señal al grupo de procesos del shell (es líder de sesión y de grupo).
            unsafe { libc::kill(-self.shared.pid, libc::SIGHUP) };
        }
    }
}
