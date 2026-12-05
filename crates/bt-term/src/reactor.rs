//! Reactor PTY: un único hilo con kqueue para todas las sesiones (§6.5).

use std::collections::{HashMap, VecDeque};
use std::io;
use std::num::NonZeroI32;
use std::os::fd::{AsFd, AsRawFd};
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::vte::ansi::Processor;
use polling::os::kqueue::{PollerKqueueExt, Process, ProcessOps};
use polling::{Event, Events, PollMode, Poller};

use crate::prescan::{Prescanner, ShellMark};
use crate::{marks, SessionEvent, SessionId, Shared};

/// Lectura máxima por fd y turno.
const READ_CHUNK: usize = 64 * 1024;
/// Bytes que se parsean como mucho por cada toma del lock de `Term`: acota la espera de la UI.
const FEED_SLICE: usize = 64 * 1024;
/// Si la UI tiene el lock, el reactor acumula hasta este tamaño antes de esperar al lock. Solo
/// acota la memoria: con la UI pintando a 60–120 Hz no se alcanza.
const MAX_PENDING: usize = 8 * 1024 * 1024;
/// Salida masiva: con más de esto entre dos notificaciones, la UI pinta a 60 Hz como máximo (§6.5).
const MASS_OUTPUT: u64 = 4 * 1024 * 1024;
const MASS_FRAME_NS: u64 = 16_666_667;

pub(crate) fn fd_key(id: SessionId) -> usize {
    id * 2
}
fn proc_key(id: SessionId) -> usize {
    id * 2 + 1
}

enum Cmd {
    /// El segundo campo indica que el proceso ya había terminado al registrarlo.
    Add(Arc<Shared>, bool),
    Remove(SessionId),
}

struct Entry {
    shared: Arc<Shared>,
    parser: Processor,
    prescan: Prescanner,
    /// Marcas halladas aún no aplicadas (se aplican al alcanzar su posición en el flujo).
    marks_q: VecDeque<ShellMark>,
    /// Bytes del flujo ya entregados al parser (posición en el flujo de `pending[0]`).
    fed: u64,
    pending: Vec<u8>,
    hung_up: bool,
    /// Bytes procesados desde la última notificación de `Redraw`.
    since_notify: u64,
    last_notify_ns: u64,
    /// Hay una notificación retenida por el tope de 60 Hz.
    deferred: bool,
}

impl Entry {
    fn new(shared: Arc<Shared>) -> Self {
        Self {
            shared,
            parser: Processor::new(),
            prescan: Prescanner::new(),
            marks_q: VecDeque::new(),
            fed: 0,
            pending: Vec::new(),
            hung_up: false,
            since_notify: 0,
            last_notify_ns: 0,
            deferred: false,
        }
    }

    /// Pide un redibujado respetando el tope de 60 Hz con salida masiva.
    fn notify(&mut self, now: u64) {
        let mass = self.since_notify >= MASS_OUTPUT && !self.shared.interactive();
        if mass && now.saturating_sub(self.last_notify_ns) < MASS_FRAME_NS {
            self.deferred = true;
            return;
        }
        self.deferred = false;
        self.since_notify = 0;
        self.last_notify_ns = now;
        self.shared.request_redraw();
    }

    /// Momento en que vence una notificación retenida.
    fn deferred_deadline(&self) -> Option<u64> {
        self.deferred.then_some(self.last_notify_ns + MASS_FRAME_NS)
    }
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
        // Si el hijo ya terminó (`sh -c 'exit 3'`), kqueue rechaza el fd del PTY (ENXIO) o el filtro
        // del proceso: se trata como salida inmediata y se lee lo que haya quedado en el PTY.
        let already_exited = unsafe {
            let fd = self.poller.add_with_mode(&shared.outbox.master, Event::readable(fd_key(id)), PollMode::Level);
            let pid = NonZeroI32::new(shared.pid).ok_or(io::ErrorKind::InvalidInput)?;
            let proc = self.poller.add_filter(Process::from_pid(pid, ProcessOps::Exit), proc_key(id), PollMode::Oneshot);
            fd.is_err() || proc.is_err()
        };
        let _ = self.tx.send(Cmd::Add(shared, already_exited));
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
        let now_ns = marks::now_ns();
        let deferred = entries
            .values()
            .filter_map(Entry::deferred_deadline)
            .min()
            .map(|d| Duration::from_nanos(d.saturating_sub(now_ns)));
        let mut timeout = sync_deadline.map(|d| d.saturating_duration_since(Instant::now()));
        if retry_pending {
            timeout = Some(Duration::from_millis(1));
        }
        timeout = match (timeout, deferred) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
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
                Ok(Cmd::Add(shared, already_exited)) => {
                    let id = shared.id;
                    let mut e = Entry::new(shared);
                    if already_exited {
                        finish(&poller, &mut e, &mut buf);
                    }
                    entries.insert(id, e);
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
                    finish(&poller, e, &mut buf);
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

        // Fin de actualizaciones sincronizadas (DEC 2026) caducadas y notificaciones retenidas.
        let now = Instant::now();
        let now_ns = marks::now_ns();
        for e in entries.values_mut() {
            if e.parser.sync_timeout().sync_timeout().is_some_and(|d| d <= now) {
                e.parser.stop_sync(&mut *e.shared.term.lock());
                e.notify(now_ns);
            } else if e.deferred_deadline().is_some_and(|d| d <= now_ns) {
                e.notify(now_ns);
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
            let chunk = &buf[..n as usize];
            total += chunk.len();
            if e.shared.shell_marks {
                e.marks_q.extend(e.prescan.scan(chunk).iter().cloned());
            }
            e.pending.extend_from_slice(chunk);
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
        // En modo interactivo (eco de una tecla) se espera al lock: el reintento costaría 1 ms.
        let force = e.pending.len() >= MAX_PENDING || e.shared.interactive();
        feed(e, force);
    }
    total
}

/// Fin del proceso: vacía el PTY, recoge el estado y avisa a la UI.
fn finish(poller: &Poller, e: &mut Entry, buf: &mut [u8]) {
    drain_until_eof(poller, e, buf);
    let code = reap(e.shared.pid);
    e.shared.exited.store(true, Ordering::Release);
    (e.shared.notifier)(e.shared.id, SessionEvent::Exited(code));
}

/// Tras el fin del proceso: lee todo lo que quede en el PTY.
fn drain_until_eof(poller: &Poller, e: &mut Entry, buf: &mut [u8]) {
    while !e.hung_up && read_some(poller, e, buf) > 0 {}
    if !e.pending.is_empty() {
        feed(e, true);
    }
}

/// Pasa los bytes pendientes al parser en tramos de `FEED_SLICE`, soltando el lock entre tramos para
/// que la UI nunca espere más de un tramo. Sin `force`, no espera si la UI tiene el lock (§5.1).
fn feed(e: &mut Entry, force: bool) {
    let mut done = 0;
    let mut visible = false;
    let mut marked = false;
    while done < e.pending.len() {
        let guard = if force { Some(e.shared.term.lock_unfair()) } else { e.shared.term.try_lock_unfair() };
        let Some(mut term) = guard else { break };
        let mut end = (done + FEED_SLICE).min(e.pending.len());
        // Se corta el tramo en la siguiente marca para leer la posición del cursor justo ahí (§6.6).
        if let Some(m) = e.marks_q.front() {
            end = end.min((m.offset - e.fed) as usize).max(done);
        }
        let slice = &e.pending[done..end];
        e.parser.advance(&mut *term, slice);
        // Marcas en `fed + end`: línea absoluta = desplazadas + fila del cursor.
        let at = e.fed + end as u64;
        let mut handled = false;
        if e.marks_q.front().is_some_and(|m| m.offset <= at) {
            let line = term.grid().total_scrolled() + term.grid().cursor.point.line.0.max(0) as u64;
            let oldest = term.grid().total_scrolled().saturating_sub(term.history_size() as u64);
            let now = Instant::now();
            while let Some(mut m) = e.marks_q.front().cloned().filter(|m| m.offset <= at) {
                e.marks_q.pop_front();
                m.line = line;
                e.shared.blocks.lock().unwrap_or_else(|p| p.into_inner()).on_mark(&m.kind, line, now, oldest);
                (e.shared.notifier)(e.shared.id, SessionEvent::ShellMark(m));
                marked = true;
                handled = true;
            }
        }
        drop(term);
        // Dentro de una actualización sincronizada (DEC 2026) el parser retiene los bytes: no hay
        // nada nuevo que pintar hasta que termine.
        visible |= e.parser.sync_bytes_count() < slice.len();
        done = end;
        if slice.is_empty() && !handled {
            // Sin progreso posible (no debería ocurrir): evita un bucle infinito.
            break;
        }
    }
    if done == 0 && !marked {
        return;
    }
    e.since_notify += done as u64;
    e.fed += done as u64;
    if done == e.pending.len() {
        e.pending.clear();
    } else {
        e.pending.drain(..done);
    }
    e.shared.marks.processed_seq.fetch_add(1, Ordering::AcqRel);
    if visible || marked {
        e.notify(marks::now_ns());
    }
}

fn reap(pid: libc::pid_t) -> Option<i32> {
    let mut status = 0;
    // SAFETY: pid es un hijo nuestro.
    let r = unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG) };
    (r == pid && libc::WIFEXITED(status)).then(|| libc::WEXITSTATUS(status))
}
