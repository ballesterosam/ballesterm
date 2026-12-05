//! Núcleo de terminal: PTY, reactor y `Term` de alacritty. Sin dependencias de GPUI (§6.2).

pub mod blocks;
pub mod marks;
pub mod palette;
pub mod prescan;
pub mod procinfo;
pub mod pty;
mod reactor;

use std::io;
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use alacritty_terminal::event::{Event, EventListener, WindowSize};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::{Config, Osc52};
use alacritty_terminal::vte::ansi::{CursorShape, CursorStyle, Rgb};
use polling::{Event as PollEvent, PollMode, Poller};

pub use alacritty_terminal;
pub use blocks::{AbsLine, Block, BlockId, BlockStore, ShellState};
pub use palette::Palette;
pub use prescan::{MarkKind, ShellMark};
pub use pty::{SpawnOptions, TermSize};
pub use reactor::Reactor;

pub type SessionId = usize;

static NEXT_ID: AtomicUsize = AtomicUsize::new(1);

/// Id único de sesión dentro del proceso (no se reutiliza, ni siquiera al reiniciar el shell).
pub fn next_session_id() -> SessionId {
    NEXT_ID.fetch_add(1, Ordering::Relaxed)
}

/// Duración del modo interactivo tras una escritura (§5.1).
const INTERACTIVE_NS: u64 = 50_000_000;

/// Eventos que la sesión envía a la UI.
#[derive(Debug, Clone)]
pub enum SessionEvent {
    /// Hay contenido nuevo. Se envía como mucho una vez hasta que la UI llama a `begin_frame`.
    Redraw,
    Title(String),
    ResetTitle,
    Bell,
    /// OSC 52 (solo si `osc52_clipboard` está activo).
    ClipboardStore(String),
    /// DECSCUSR cambió el parpadeo del cursor.
    CursorBlinkingChange,
    /// Marca de integración con el shell (solo si `SessionConfig::shell_marks`).
    ShellMark(ShellMark),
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

/// Tamaño actual empaquetado en un `u64` (filas, columnas, ancho y alto de celda), para responder a
/// `CSI 14 t` desde dentro de `Term` sin tomar ningún lock.
#[derive(Default)]
struct AtomicSize(AtomicU64);

impl AtomicSize {
    fn store(&self, s: TermSize) {
        let v = (s.rows as u64) << 48 | (s.cols as u64) << 32 | (s.cell_width as u64) << 16 | s.cell_height as u64;
        self.0.store(v, Ordering::Relaxed);
    }
    fn load(&self) -> WindowSize {
        let v = self.0.load(Ordering::Relaxed);
        WindowSize { num_lines: (v >> 48) as u16, num_cols: (v >> 32) as u16, cell_width: (v >> 16) as u16, cell_height: v as u16 }
    }
}

/// `EventListener` de `Term`: respuestas al PTY (DSR, DA, colores, tamaño…) y eventos para la UI.
///
/// Se invoca con el lock de `Term` tomado (desde el reactor): no puede bloquear `Term` ni esperar.
pub struct Listener {
    id: SessionId,
    outbox: Arc<Outbox>,
    notifier: Notifier,
    palette: Arc<Mutex<Arc<Palette>>>,
    size: Arc<AtomicSize>,
}

impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        match event {
            Event::PtyWrite(s) => self.outbox.write(s.as_bytes()),
            Event::Title(t) => (self.notifier)(self.id, SessionEvent::Title(t)),
            Event::ResetTitle => (self.notifier)(self.id, SessionEvent::ResetTitle),
            Event::Bell => (self.notifier)(self.id, SessionEvent::Bell),
            // Colores del tema. Los redefinidos con OSC 4/10/11 los consulta `Term` antes de llegar
            // aquí solo en la UI de Alacritty; aquí se responde con el tema (limitación aceptada).
            Event::ColorRequest(index, fmt) => {
                let palette = self.palette.lock().unwrap_or_else(|e| e.into_inner()).clone();
                if let Some(c) = palette.by_index(index) {
                    let rgb = Rgb { r: (c >> 16) as u8, g: (c >> 8) as u8, b: c as u8 };
                    self.outbox.write(fmt(rgb).as_bytes());
                }
            }
            Event::TextAreaSizeRequest(fmt) => self.outbox.write(fmt(self.size.load()).as_bytes()),
            Event::ClipboardStore(_, text) => (self.notifier)(self.id, SessionEvent::ClipboardStore(text)),
            Event::CursorBlinkingChange => (self.notifier)(self.id, SessionEvent::CursorBlinkingChange),
            // ClipboardLoad queda desactivado por `Osc52::OnlyCopy`/`Disabled`.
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
    /// Fin del modo interactivo (ns de `marks::now_ns`); 0 = inactivo.
    pub(crate) interactive_until: AtomicU64,
    pub(crate) shell_marks: bool,
    /// Bloques del panel; los actualiza el reactor al procesar cada marca (§6.6).
    pub(crate) blocks: Mutex<BlockStore>,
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

    pub(crate) fn interactive(&self) -> bool {
        let until = self.interactive_until.load(Ordering::Relaxed);
        until != 0 && marks::now_ns() < until
    }
}

/// Un PTY con su shell y su `Term`. Se cierra (SIGHUP al grupo) al soltarlo.
pub struct TermSession {
    shared: Arc<Shared>,
    reactor: Reactor,
    size: Arc<AtomicSize>,
    pane_id: String,
    palette: Arc<Mutex<Arc<Palette>>>,
}

#[derive(Clone)]
pub struct SessionConfig {
    pub spawn: SpawnOptions,
    pub size: TermSize,
    pub scrollback: usize,
    pub palette: Arc<Palette>,
    /// Forma por defecto del cursor (DECSCUSR 0 vuelve a ella).
    pub cursor_shape: CursorShape,
    pub cursor_blink: bool,
    /// Permitir que las apps escriban en el portapapeles con OSC 52.
    pub osc52: bool,
    pub kitty_keyboard: bool,
    /// Emitir `SessionEvent::ShellMark` (fase 3).
    pub shell_marks: bool,
}

impl SessionConfig {
    pub fn new(spawn: SpawnOptions, size: TermSize) -> Self {
        Self {
            spawn,
            size,
            scrollback: 5000,
            palette: Arc::new(Palette::default()),
            cursor_shape: CursorShape::Beam,
            cursor_blink: false,
            osc52: false,
            kitty_keyboard: true,
            shell_marks: false,
        }
    }
}

fn term_config(cfg: &SessionConfig) -> Config {
    Config {
        scrolling_history: cfg.scrollback,
        default_cursor_style: CursorStyle { shape: cfg.cursor_shape, blinking: cfg.cursor_blink },
        osc52: if cfg.osc52 { Osc52::OnlyCopy } else { Osc52::Disabled },
        kitty_keyboard: cfg.kitty_keyboard,
        ..Config::default()
    }
}

impl TermSession {
    pub fn spawn(reactor: &Reactor, id: SessionId, cfg: &SessionConfig, notifier: Notifier) -> io::Result<Self> {
        let pane_id = pty::random_uuid();
        let mut spawn = cfg.spawn.clone();
        spawn.env.push(("BALLESTERM_PANE_ID".into(), pane_id.clone()));
        let pty = pty::spawn(&spawn, cfg.size)?;
        let outbox = Arc::new(Outbox {
            master: pty.master,
            queue: Mutex::new(Vec::new()),
            poller: reactor.poller().clone(),
            key: reactor::fd_key(id),
        });
        let size = Arc::new(AtomicSize::default());
        size.store(cfg.size);
        let palette = Arc::new(Mutex::new(cfg.palette.clone()));
        let listener = Listener {
            id,
            outbox: outbox.clone(),
            notifier: notifier.clone(),
            palette: palette.clone(),
            size: size.clone(),
        };
        let config = term_config(cfg);
        let term = alacritty_terminal::Term::new(config, &Dims(cfg.size), listener);
        let shared = Arc::new(Shared {
            id,
            term: Arc::new(FairMutex::new(term)),
            outbox,
            pid: pty.pid,
            pending_redraw: AtomicBool::new(false),
            exited: AtomicBool::new(false),
            interactive_until: AtomicU64::new(0),
            shell_marks: cfg.shell_marks,
            blocks: Mutex::new(BlockStore::new(cfg.scrollback.max(1))),
            notifier,
            marks: Default::default(),
        });
        reactor.register(shared.clone())?;
        Ok(Self { shared, reactor: reactor.clone(), size, pane_id, palette })
    }

    /// Aplica en caliente tema, cursor por defecto, scrollback y OSC 52 (recarga de configuración).
    pub fn reconfigure(&self, cfg: &SessionConfig) {
        *self.palette.lock().unwrap_or_else(|e| e.into_inner()) = cfg.palette.clone();
        self.shared.term.lock().set_options(term_config(cfg));
    }

    /// `BALLESTERM_PANE_ID` del shell de esta sesión.
    pub fn pane_id(&self) -> &str {
        &self.pane_id
    }

    pub fn id(&self) -> SessionId {
        self.shared.id
    }

    pub fn pid(&self) -> libc::pid_t {
        self.shared.pid
    }

    /// Ejecuta `f` con los bloques del panel (lock breve: no llamar a nada lento dentro).
    pub fn with_blocks<R>(&self, f: impl FnOnce(&mut BlockStore) -> R) -> R {
        f(&mut self.shared.blocks.lock().unwrap_or_else(|e| e.into_inner()))
    }

    pub fn term(&self) -> &SharedTerm {
        &self.shared.term
    }

    pub fn has_exited(&self) -> bool {
        self.shared.exited.load(Ordering::Acquire)
    }

    /// Escritura directa al PTY desde el hilo que llama (UI), sin pasar por el reactor (§5.1).
    /// Activa el modo interactivo: el reactor procesa y notifica el eco sin demora.
    pub fn write(&self, bytes: &[u8]) {
        self.shared.interactive_until.store(marks::now_ns() + INTERACTIVE_NS, Ordering::Relaxed);
        if marks::enabled() {
            let m = &self.shared.marks;
            m.write_seq.store(m.processed_seq.load(Ordering::Acquire), Ordering::Relaxed);
            m.write_ns.store(marks::now_ns(), Ordering::Relaxed);
            m.echo_pending.store(true, Ordering::Release);
        }
        self.shared.outbox.write(bytes);
    }

    /// Redimensiona `Term` (con reflow) al momento. El aviso al proceso (`TIOCSWINSZ` → SIGWINCH)
    /// va aparte, en `notify_resize`, para que la UI lo agrupe (§3.3).
    pub fn resize_term(&self, size: TermSize) {
        let old = self.size.load();
        self.size.store(size);
        self.shared.term.lock().resize(Dims(size));
        // Al cambiar el ancho el contenido se reajusta y las líneas absolutas guardadas dejan de
        // valer: se descartan los bloques (los siguientes salen bien).
        if old.num_cols != 0 && old.num_cols != size.cols {
            self.with_blocks(|b| b.invalidate());
        }
    }

    /// Texto de las líneas absolutas `[from, to)` (None si ya salieron del historial).
    pub fn text_between(&self, from: AbsLine, to: AbsLine) -> Option<String> {
        use alacritty_terminal::index::{Column, Line, Point};
        let term = self.shared.term.lock();
        let scrolled = term.grid().total_scrolled() as i64;
        let (first, last) = (from as i64 - scrolled, to as i64 - 1 - scrolled);
        if first < -(term.history_size() as i64) {
            return None;
        }
        if last < first {
            return Some(String::new());
        }
        let last = last.min(term.bottommost_line().0 as i64);
        let start = Point::new(Line(first as i32), Column(0));
        let end = Point::new(Line(last as i32), term.last_column());
        let mut text = term.bounds_to_string(start, end);
        while text.ends_with('\n') {
            text.pop();
        }
        Some(text)
    }

    /// Borra el historial y los bloques del panel (⌘⇧⌫).
    pub fn clear_history(&self) {
        {
            let mut term = self.shared.term.lock();
            term.grid_mut().clear_history();
            term.selection = None;
        }
        self.with_blocks(|b| b.clear());
        self.shared.request_redraw();
    }

    /// Líneas absolutas: desplazadas totales y filas de historial (para convertir a filas visibles).
    pub fn scroll_info(&self) -> (u64, usize) {
        let term = self.shared.term.lock();
        (term.grid().total_scrolled(), term.history_size())
    }

    /// Memoria estimada de la rejilla y el historial (celdas × tamaño de celda), en bytes.
    pub fn grid_bytes(&self) -> u64 {
        let term = self.shared.term.lock();
        let g = term.grid();
        (g.total_lines() as u64) * (g.columns() as u64) * std::mem::size_of::<alacritty_terminal::term::cell::Cell>() as u64
    }

    /// `TIOCSWINSZ` con el último tamaño de `resize_term`.
    pub fn notify_resize(&self) {
        let ws = self.size.load();
        let size = TermSize { cols: ws.num_cols, rows: ws.num_lines, cell_width: ws.cell_width, cell_height: ws.cell_height };
        if let Err(e) = pty::resize(self.shared.outbox.master.as_raw_fd(), size) {
            tracing::warn!("TIOCSWINSZ: {e}");
        }
    }

    /// Redimensiona y avisa al proceso a la vez (sin agrupar).
    pub fn resize(&self, size: TermSize) {
        self.resize_term(size);
        self.notify_resize();
    }

    /// Proceso en primer plano del PTY (para el título de la pestaña), si lo hay.
    pub fn foreground_pid(&self) -> Option<libc::pid_t> {
        // SAFETY: fd válido mientras viva la sesión.
        let pgid = unsafe { libc::tcgetpgrp(self.shared.outbox.master.as_raw_fd()) };
        (pgid > 0).then_some(pgid)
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
