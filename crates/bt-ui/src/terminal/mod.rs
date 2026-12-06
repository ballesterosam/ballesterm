//! Vista de terminal (§3.3, §6.12): sesión, entrada (teclado, IME, ratón), selección, scroll y
//! portapapeles. El pintado vive en `element.rs`.

pub mod blocks;
mod block_actions;
pub mod boxdraw;
mod find_ui;
pub mod find;
mod element;
mod input_editor;
mod preview_ui;
pub mod grid;
pub mod keys;
pub mod mouse;

use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bt_config::theme::{parse_hex, Theme};
use bt_config::{Config, CursorStyle as CfgCursor, OptionAsAlt};
use bt_term::alacritty_terminal::grid::{Dimensions, Scroll};
use bt_term::alacritty_terminal::index::{Column, Point, Side};
use bt_term::alacritty_terminal::selection::{Selection, SelectionType};
use bt_term::alacritty_terminal::term::TermMode;
use bt_term::alacritty_terminal::vte::ansi::CursorShape;
use bt_term::{marks, Palette, Reactor, SessionConfig, SessionEvent, SessionId, SpawnOptions, TermSession, TermSize};
use futures::StreamExt;
use gpui::{
    actions, div, prelude::*, px, rgb, App, Bounds, ClipboardItem, Context, CursorStyle, Entity, EventEmitter,
    FocusHandle, Focusable, Font, FontStyle, FontWeight, KeyDownEvent, KeyUpEvent, ModifiersChangedEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, PromptLevel, ScrollDelta, ScrollWheelEvent, SharedString,
    Task, UTF16Selection, Window, font, point,
};

use crate::theme;
use element::{FrameBufs, RowCache, TerminalElement};
use grid::{FrameInfo, GridSnapshot};

actions!(
    terminal,
    [
        Paste,
        Copy,
        SelectAll,
        Restart,
        BlockPrev,
        BlockNext,
        BlockCopyOutput,
        BlockCopyCommand,
        BlockCopyBoth,
        BlockRerun,
        BlockToggleFold,
        BlockShare,
        BlockSaveToWiki,
        ClearPanel,
        InputToggleMode,
        FindOpen,
        FindNext,
        FindPrev,
        FindToggleCase,
        FindToggleRegex
    ]
);

/// Ajustes de la terminal derivados de `config.toml` (§6.13).
#[derive(Clone, Debug)]
pub struct TerminalSettings {
    pub font_family: SharedString,
    pub font_size: f32,
    pub line_height: f32,
    pub padding: f32,
    pub cursor_shape: CursorShape,
    pub cursor_blink: bool,
    /// `None` = el del tema.
    pub cursor_color: Option<u32>,
    pub background_opacity: f32,
    pub scrollback: usize,
    pub option_as_alt: OptionAsAlt,
    pub copy_on_select: bool,
    pub confirm_multiline_paste: bool,
    pub osc52: bool,
    pub kitty_keyboard: bool,
    pub open_command: String,
    /// «Reducir movimiento» (§8): sin scroll suave, sin parpadeo del cursor ni destello de campana.
    pub reduce_motion: bool,
    pub bell: bool,
    pub shell_program: Option<String>,
    pub shell_args: Vec<String>,
    /// Integración con el shell (bloques, §6.6) y carpeta donde se extraen sus scripts.
    pub shell_integration: bool,
    pub support_dir: Option<std::path::PathBuf>,
    pub history_max_entries: usize,
    pub history_ignore: Vec<String>,
    pub input_mode: bt_config::InputMode,
    pub history_on_up: bool,
    pub suggestions: bool,
    pub completions: bool,
}

/// `on`/`off` mandan; `system` consulta Ajustes del Sistema (se relee con cada recarga de la configuración).
pub fn resolve_reduce_motion(setting: bt_config::ReduceMotion) -> bool {
    match setting {
        bt_config::ReduceMotion::On => true,
        bt_config::ReduceMotion::Off => false,
        bt_config::ReduceMotion::System => bt_platform::accessibility::system_reduce_motion(),
    }
}

impl TerminalSettings {
    pub fn from_config(c: &Config) -> Self {
        Self {
            font_family: c.appearance.font_family.clone().into(),
            font_size: c.appearance.font_size,
            line_height: c.appearance.line_height,
            padding: c.appearance.padding,
            cursor_shape: match c.appearance.cursor_style {
                CfgCursor::Bar => CursorShape::Beam,
                CfgCursor::Block => CursorShape::Block,
                CfgCursor::Underline => CursorShape::Underline,
            },
            cursor_blink: c.appearance.cursor_blink,
            cursor_color: parse_hex(&c.appearance.cursor_color),
            background_opacity: c.appearance.background_opacity,
            scrollback: c.terminal.scrollback_lines,
            option_as_alt: c.terminal.option_as_alt,
            copy_on_select: c.terminal.copy_on_select,
            confirm_multiline_paste: c.terminal.confirm_multiline_paste,
            osc52: c.terminal.osc52_clipboard,
            kitty_keyboard: c.terminal.kitty_keyboard,
            open_command: c.editor.open_command.clone(),
            reduce_motion: resolve_reduce_motion(c.appearance.reduce_motion),
            bell: c.terminal.bell != "off",
            shell_program: c.shell_program(),
            shell_args: c.shell.args.clone(),
            shell_integration: c.shell.integration,
            support_dir: bt_config::support_dir(),
            history_max_entries: c.history.max_entries,
            history_ignore: c.history.ignore.clone(),
            input_mode: c.input.mode,
            history_on_up: c.input.history_on_up,
            suggestions: c.input.suggestions,
            completions: c.input.completions,
        }
    }
}

/// Fuente pedida con reserva: si la familia no está instalada (p. ej. Hack), Menlo. GPUI, en cambio,
/// caería en una fuente proporcional. Se detecta resolviendo la fuente (no se enumeran las del
/// sistema, que cuesta decenas de ms en el arranque): si el id resuelto es el de otra familia, falta.
fn make_fonts(window: &Window, family: &SharedString) -> [Font; 4] {
    let ts = window.text_system();
    let wanted = font(family.clone());
    let id = ts.resolve_font(&wanted);
    let found = ts.get_font_for_id(id).is_some_and(|f| f.family == *family);
    let base = if found { wanted } else { font("Menlo") };
    [
        base.clone(),
        Font { weight: FontWeight::BOLD, ..base.clone() },
        Font { style: FontStyle::Italic, ..base.clone() },
        Font { weight: FontWeight::BOLD, style: FontStyle::Italic, ..base },
    ]
}

impl Default for TerminalSettings {
    fn default() -> Self {
        Self::from_config(&Config::default())
    }
}

/// Una muestra de latencia en ns, relativa a la escritura en el PTY.
#[derive(Clone, Copy, Debug)]
pub struct LatencySample {
    pub echo_ns: u64,
    pub paint_ns: u64,
}

/// Contadores de frames para `ballesterm-bench`.
#[derive(Default)]
pub struct FrameStats {
    pub frames: AtomicU64,
    pub first_content_paint_ns: AtomicU64,
    pub last_paint_ns: AtomicU64,
    pub max_frame_gap_ns: AtomicU64,
    /// Filas copiadas bajo el lock y filas conformadas (fallos de caché), acumuladas.
    pub rows_copied: AtomicU64,
    pub rows_shaped: AtomicU64,
    pub samples: Mutex<Vec<LatencySample>>,
}

pub enum TerminalEvent {
    TitleChanged,
    Exited,
    Bell,
    /// OSC 133;D: un comando terminó (con su código de salida, si el shell lo da).
    CommandFinished(Option<i32>),
    /// «Guardar en la wiki…» sobre un bloque: su comando y su salida.
    SaveBlock { command: String, output: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BlockBtn {
    Copy,
    Note,
}

/// Si la terminal admite que se le envíe un comando ahora (notas, §3.7).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunState {
    /// Prompt esperando entrada.
    Ready,
    /// Hay un comando en ejecución.
    Busy,
    /// Pantalla alternativa (vim, less…): nunca se envía nada.
    AltScreen,
    /// Sin integración del shell (ssh, shell sin marcas): no se sabe cuándo termina un comando.
    NoIntegration,
    Exited,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Metrics {
    pub cell_width: Pixels,
    pub line_height: Pixels,
}

/// Geometría del último frame: traduce posiciones del ratón a celdas.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Layout {
    pub origin: gpui::Point<Pixels>,
    pub bounds: Bounds<Pixels>,
    pub metrics: Metrics,
}

/// Enlace OSC 8 bajo el ratón con ⌘ pulsado: fila visible y columnas [c0, c1].
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LinkHover {
    pub row: usize,
    pub c0: usize,
    pub c1: usize,
    pub uri: String,
    /// Ruta existente (con `:línea:col` opcionales) en vez de una URL.
    pub path: Option<(std::path::PathBuf, Option<u32>, Option<u32>)>,
}

/// Agrupación de SIGWINCH: un `TIOCSWINSZ` como máximo cada 16 ms y siempre al final (§3.3).
const WINCH_INTERVAL: Duration = Duration::from_millis(16);
const BLINK: Duration = Duration::from_millis(530);
const BELL_FLASH: Duration = Duration::from_millis(150);

/// Sesión de reserva (shell ya lanzado) para adoptar con [`TerminalView::spawn`].
pub struct Prewarmed {
    session: TermSession,
    rx: futures::channel::mpsc::UnboundedReceiver<(SessionId, SessionEvent)>,
    spawn_opts: SpawnOptions,
}

impl Prewarmed {
    /// Directorio en el que arrancó el shell.
    pub fn cwd(&self) -> Option<&std::path::Path> {
        self.spawn_opts.cwd.as_deref()
    }
}

pub struct TerminalView {
    reactor: Reactor,
    settings: Rc<TerminalSettings>,
    spawn_opts: SpawnOptions,
    session: TermSession,
    pub(crate) palette: Arc<Palette>,
    pub(crate) theme: Arc<Theme>,
    focus: FocusHandle,
    pub stats: Arc<FrameStats>,
    title: SharedString,
    exited: Option<Option<i32>>,
    /// Proceso en primer plano y cwd del shell (para la barra lateral).
    proc_name: SharedString,
    cwd: SharedString,
    cwd_path: Option<std::path::PathBuf>,
    proc_task: Option<Task<()>>,
    /// Rama git del cwd (leída en segundo plano en cada prompt).
    git_branch: Option<String>,

    // Bloques (§3.3): selección y datos del último frame.
    pub(crate) selected_block: Option<bt_term::BlockId>,
    pub(crate) block_decos: Vec<blocks::BlockDeco>,
    /// Cápsulas del último frame (clic = seleccionar el bloque).
    pub(crate) block_hits: Vec<(Bounds<Pixels>, bt_term::BlockId)>,
    /// Botones del bloque seleccionado (copiar bloque, guardar como nota).
    pub(crate) block_btns: Vec<(Bounds<Pixels>, BlockBtn)>,
    /// Botón de bloque bajo el puntero (resalte y mano).
    pub(crate) hover_btn: Option<BlockBtn>,
    pub(crate) chips: element::ChipCache,

    /// Editor de entrada, historial con ⌃R y fantasma (§3.4).
    pub(crate) ed: input_editor::EditorState,
    /// Barra de búsqueda ⌘F.
    pub(crate) find: Option<find_ui::FindState>,

    // Render.
    pub(crate) snap: GridSnapshot,
    pub(crate) info: Option<FrameInfo>,
    pub(crate) force_full: bool,
    metrics: Option<Metrics>,
    pub(crate) fonts: [Font; 4],
    pub(crate) cache: RowCache,
    frame_bufs: FrameBufs,
    pub(crate) layout: Option<Layout>,
    size: Option<TermSize>,
    winch_task: Option<Task<()>>,
    last_winch: Option<std::time::Instant>,

    // Scroll suave: desplazamiento en px dentro de la línea superior (0 ≤ scroll_px < line_height).
    pub(crate) scroll_px: f32,
    /// Acumulador de la rueda cuando el scroll va a la app (no desplaza el dibujo).
    wheel_accum: f32,
    // Selección y ratón.
    selecting: bool,
    mouse_button: Option<mouse::Button>,
    last_mouse_cell: Option<(usize, usize)>,
    pub(crate) hover_link: Option<LinkHover>,
    /// Previsualización de archivos bajo el ratón (§3.8).
    pub(crate) pv: preview_ui::PreviewState,
    // IME: texto en composición (teclas muertas, CJK).
    pub(crate) marked: Option<String>,
    // Cursor parpadeante y campana.
    pub(crate) blink_on: bool,
    blink_task: Option<Task<()>>,
    pub(crate) bell_flash: bool,
    /// Pendiente de precalentar las variantes de la fuente (tras el primer frame con contenido).
    prewarm_pending: bool,
    bell_task: Option<Task<()>>,
    _subs: Vec<gpui::Subscription>,
}

impl EventEmitter<TerminalEvent> for TerminalView {}

impl TerminalView {
    /// Lanza el PTY (o adopta el de reserva) y crea la vista. El spawn va fuera de `cx.new` para
    /// poder devolver el error.
    pub fn spawn<V: 'static>(
        reactor: &Reactor,
        settings: Rc<TerminalSettings>,
        theme: Arc<Theme>,
        spawn_opts: SpawnOptions,
        spare: Option<Prewarmed>,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> std::io::Result<Entity<Self>> {
        let palette = Arc::new(theme::palette(&theme));
        let (spawn_opts, session, rx) = match spare {
            Some(p) => (p.spawn_opts, p.session, p.rx),
            None => {
                let opts = Self::normalize(&settings, spawn_opts);
                let (session, rx) = Self::start_session(reactor, &settings, &opts, &palette)?;
                (opts, session, rx)
            }
        };
        Ok(cx.new(|cx| Self::new(reactor.clone(), settings, theme, spawn_opts, palette, session, rx, window, cx)))
    }

    /// Shell en reserva (F21): ya arrancado y esperando en su primer prompt, listo para que una
    /// pestaña o panel nuevo lo adopte sin pagar el arranque del shell.
    pub fn prewarm(reactor: &Reactor, settings: &TerminalSettings, theme: &Theme, spawn_opts: SpawnOptions) -> std::io::Result<Prewarmed> {
        let palette = Arc::new(theme::palette(theme));
        let spawn_opts = Self::normalize(settings, spawn_opts);
        let (session, rx) = Self::start_session(reactor, settings, &spawn_opts, &palette)?;
        Ok(Prewarmed { session, rx, spawn_opts })
    }

    /// Programa y cwd por defecto (el shell de la configuración y `$HOME`).
    fn normalize(settings: &TerminalSettings, mut spawn_opts: SpawnOptions) -> SpawnOptions {
        if spawn_opts.program.is_none() {
            spawn_opts.program = settings.shell_program.clone();
            if spawn_opts.program.is_some() {
                spawn_opts.args = settings.shell_args.clone();
            }
        }
        if spawn_opts.cwd.is_none() {
            spawn_opts.cwd = std::env::var_os("HOME").map(Into::into);
        }
        if settings.shell_integration && spawn_opts.integration_dir.is_none() {
            spawn_opts.integration_dir = settings.support_dir.clone();
        }
        spawn_opts
    }

    fn start_session(
        reactor: &Reactor,
        settings: &TerminalSettings,
        spawn_opts: &SpawnOptions,
        palette: &Arc<Palette>,
    ) -> std::io::Result<(TermSession, futures::channel::mpsc::UnboundedReceiver<(SessionId, SessionEvent)>)> {
        let (tx, rx) = futures::channel::mpsc::unbounded();
        let notifier: bt_term::Notifier = Arc::new(move |id, ev| {
            let _ = tx.unbounded_send((id, ev));
        });
        let mut cfg = SessionConfig::new(spawn_opts.clone(), TermSize { cols: 80, rows: 24, cell_width: 9, cell_height: 18 });
        cfg.scrollback = settings.scrollback;
        cfg.palette = palette.clone();
        cfg.cursor_shape = settings.cursor_shape;
        cfg.cursor_blink = settings.cursor_blink;
        cfg.osc52 = settings.osc52;
        cfg.kitty_keyboard = settings.kitty_keyboard;
        cfg.shell_marks = spawn_opts.integration_dir.is_some();
        let session = TermSession::spawn(reactor, bt_term::next_session_id(), &cfg, notifier)?;
        Ok((session, rx))
    }

    #[allow(clippy::too_many_arguments)]
    fn new(
        reactor: Reactor,
        settings: Rc<TerminalSettings>,
        theme: Arc<Theme>,
        spawn_opts: SpawnOptions,
        palette: Arc<Palette>,
        session: TermSession,
        rx: futures::channel::mpsc::UnboundedReceiver<(SessionId, SessionEvent)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let fonts = make_fonts(window, &settings.font_family);
        let focus = cx.focus_handle();
        let subs = vec![
            cx.on_focus(&focus, window, |v, _, cx| v.focus_changed(true, cx)),
            cx.on_blur(&focus, window, |v, _, cx| v.focus_changed(false, cx)),
        ];
        let mut view = Self {
            ed: Default::default(),
            find: None,
            reactor,
            settings,
            spawn_opts,
            session,
            palette,
            theme,
            focus,
            stats: Default::default(),
            title: "".into(),
            exited: None,
            proc_name: "".into(),
            cwd: "".into(),
            cwd_path: None,
            proc_task: None,
            git_branch: None,
            selected_block: None,
            block_decos: Vec::new(),
            block_hits: Vec::new(),
            block_btns: Vec::new(),
            hover_btn: None,
            chips: Default::default(),
            snap: GridSnapshot::default(),
            info: None,
            force_full: true,
            metrics: None,
            fonts,
            cache: RowCache::default(),
            frame_bufs: FrameBufs::default(),
            layout: None,
            size: None,
            winch_task: None,
            last_winch: None,
            scroll_px: 0.,
            wheel_accum: 0.,
            selecting: false,
            mouse_button: None,
            last_mouse_cell: None,
            hover_link: None,
            pv: Default::default(),
            marked: None,
            blink_on: true,
            blink_task: None,
            bell_flash: false,
            prewarm_pending: true,
            bell_task: None,
            _subs: subs,
        };
        view.listen(rx, window, cx);
        view.refresh_proc_info_later(Duration::from_millis(300), cx);
        view
    }

    fn listen(&mut self, mut rx: futures::channel::mpsc::UnboundedReceiver<(SessionId, SessionEvent)>, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            while let Some((id, ev)) = rx.next().await {
                let r = this.update_in(cx, |view, window, cx| {
                    if id != view.session.id() {
                        return; // Evento de una sesión anterior (reinicio).
                    }
                    view.on_session_event(ev, window, cx);
                });
                if r.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn on_session_event(&mut self, ev: SessionEvent, window: &mut Window, cx: &mut Context<Self>) {
        match ev {
            SessionEvent::Redraw => cx.notify(),
            SessionEvent::Title(t) => {
                self.title = t.into();
                cx.emit(TerminalEvent::TitleChanged);
            }
            SessionEvent::ResetTitle => {
                self.title = "".into();
                cx.emit(TerminalEvent::TitleChanged);
            }
            SessionEvent::Bell => self.ring_bell(cx),
            SessionEvent::ClipboardStore(text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
            SessionEvent::CursorBlinkingChange => {
                self.update_blink(window, cx);
                cx.notify();
            }
            SessionEvent::ShellMark(m) => self.on_shell_mark(m, window, cx),
            SessionEvent::Exited(code) => {
                self.exited = Some(code);
                cx.emit(TerminalEvent::Exited);
                cx.notify();
            }
        }
    }

    pub fn session(&self) -> &TermSession {
        &self.session
    }

    pub fn title(&self) -> &SharedString {
        &self.title
    }

    /// Nombre del proceso en primer plano (o del shell).
    pub fn process_name(&self) -> &SharedString {
        &self.proc_name
    }

    /// cwd del shell abreviado con `~`.
    pub fn cwd(&self) -> &SharedString {
        &self.cwd
    }

    /// Subtítulo de la pestaña: cwd y, si es un repositorio, la rama.
    pub fn subtitle(&self) -> SharedString {
        match (&self.git_branch, self.cwd.is_empty()) {
            (Some(b), false) => format!("{} · ⎇ {b}", self.cwd).into(),
            (Some(b), true) => format!("⎇ {b}").into(),
            (None, _) => self.cwd.clone(),
        }
    }

    /// La pestaña pasa a segundo plano: se libera todo el estado de dibujo (caché de filas, snapshot,
    /// búferes). Al volver se reconstruye con un único repintado completo.
    pub fn release_render_state(&mut self) {
        self.cache = RowCache::default();
        self.frame_bufs = FrameBufs::default();
        self.snap = GridSnapshot::default();
        self.layout = None;
        self.force_full = true;
    }

    /// El shell ya imprimió algo (su prompt): el cursor salió de la columna 0.
    pub fn has_prompt(&self) -> bool {
        self.session.term().lock().grid().cursor.point.column.0 > 0
    }

    /// cwd real del shell (para abrir una pestaña en el mismo directorio).
    pub fn cwd_path(&self) -> Option<&std::path::Path> {
        self.cwd_path.as_deref()
    }

    /// `true` si hay un proceso distinto del shell en primer plano.
    pub fn has_running_process(&self) -> bool {
        !self.has_exited() && self.session.foreground_pid().is_some_and(|p| p != self.session.pid())
    }

    pub fn has_exited(&self) -> bool {
        self.exited.is_some()
    }

    pub(crate) fn settings(&self) -> &TerminalSettings {
        &self.settings
    }

    /// Aplica una configuración o tema nuevos sin reiniciar la sesión (recarga en caliente).
    /// Invalida métricas y cachés de forma controlada: un único repintado completo.
    pub fn apply_settings(&mut self, settings: Rc<TerminalSettings>, theme: Arc<Theme>, window: &mut Window, cx: &mut Context<Self>) {
        let font_changed = settings.font_family != self.settings.font_family
            || settings.font_size != self.settings.font_size
            || settings.line_height != self.settings.line_height;
        let settings_padding_changed = settings.padding != self.settings.padding;
        let family_changed = settings.font_family != self.settings.font_family;
        let session_changed = settings.scrollback != self.settings.scrollback
            || settings.cursor_shape != self.settings.cursor_shape
            || settings.cursor_blink != self.settings.cursor_blink
            || settings.osc52 != self.settings.osc52
            || settings.kitty_keyboard != self.settings.kitty_keyboard
            || *theme != *self.theme;
        if family_changed {
            self.fonts = make_fonts(window, &settings.font_family);
        }
        if font_changed {
            self.metrics = None;
            self.prewarm_pending = true;
        }
        if *theme != *self.theme {
            self.palette = Arc::new(theme::palette(&theme));
            self.theme = theme;
        }
        self.settings = settings;
        if session_changed {
            let mut cfg = SessionConfig::new(self.spawn_opts.clone(), TermSize { cols: 80, rows: 24, cell_width: 9, cell_height: 18 });
            cfg.scrollback = self.settings.scrollback;
            cfg.palette = self.palette.clone();
            cfg.cursor_shape = self.settings.cursor_shape;
            cfg.cursor_blink = self.settings.cursor_blink;
            cfg.osc52 = self.settings.osc52;
            cfg.kitty_keyboard = self.settings.kitty_keyboard;
            self.session.reconfigure(&cfg);
        }
        // Las filas conformadas dependen de fuente y colores: se rehacen una vez.
        self.cache = RowCache::default();
        self.force_full = true;
        if font_changed || settings_padding_changed {
            self.size = None;
        }
        cx.notify();
    }

    pub(crate) fn metrics(&mut self, window: &mut Window) -> Metrics {
        if let Some(m) = self.metrics {
            return m;
        }
        let ts = window.text_system();
        let id = ts.resolve_font(&self.fonts[0]);
        let fs = px(self.settings.font_size);
        let cell_width = ts.advance(id, fs, 'm').map(|s| s.width).unwrap_or(px(self.settings.font_size * 0.6));
        let line_height = ((ts.ascent(id, fs) + ts.descent(id, fs).abs()) * self.settings.line_height).ceil();
        let m = Metrics { cell_width, line_height };
        self.metrics = Some(m);
        m
    }

    /// Lo llama el elemento en `prepaint` con el tamaño disponible. Redimensiona `Term` al momento
    /// y agrupa el aviso al proceso.
    pub(crate) fn set_size(&mut self, size: TermSize, cx: &mut Context<Self>) {
        if self.size == Some(size) {
            return;
        }
        self.size = Some(size);
        self.session.resize_term(size);
        self.force_full = true;
        let now = std::time::Instant::now();
        let due = self.last_winch.is_none_or(|t| now.duration_since(t) >= WINCH_INTERVAL);
        if due && self.winch_task.is_none() {
            self.last_winch = Some(now);
            self.session.notify_resize();
        } else if self.winch_task.is_none() {
            let wait = WINCH_INTERVAL.saturating_sub(self.last_winch.map_or(Duration::ZERO, |t| now.duration_since(t)));
            self.winch_task = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(wait).await;
                let _ = this.update(cx, |v, _| {
                    v.winch_task = None;
                    v.last_winch = Some(std::time::Instant::now());
                    v.session.notify_resize();
                });
            }));
        }
    }

    // --- Sesión ---------------------------------------------------------------------------------

    fn restart(&mut self, _: &Restart, window: &mut Window, cx: &mut Context<Self>) {
        if self.exited.is_none() {
            return;
        }
        match Self::start_session(&self.reactor, &self.settings, &self.spawn_opts, &self.palette) {
            Ok((session, rx)) => {
                self.session = session;
                self.exited = None;
                self.selected_block = None;
                self.size = None;
                self.force_full = true;
                self.scroll_px = 0.;
                self.listen(rx, window, cx);
                self.refresh_proc_info_later(Duration::from_millis(300), cx);
                cx.notify();
            }
            Err(e) => tracing::error!("no se pudo relanzar el shell: {e}"),
        }
    }

    /// Lee nombre del proceso y cwd un poco después (tras un ⏎ el comando aún no ha arrancado).
    fn refresh_proc_info_later(&mut self, delay: Duration, cx: &mut Context<Self>) {
        self.proc_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let _ = this.update(cx, |v, cx| v.refresh_proc_info(cx));
        }));
    }

    fn refresh_proc_info(&mut self, cx: &mut Context<Self>) {
        let shell = self.session.pid();
        let fg = self.session.foreground_pid().unwrap_or(shell);
        let name: SharedString = bt_term::procinfo::name(fg).unwrap_or_default().into();
        let path = bt_term::procinfo::cwd(shell);
        let cwd: SharedString = path.as_deref().map(abbreviate_home).unwrap_or_default().into();
        self.cwd_path = path;
        if name != self.proc_name || cwd != self.cwd {
            self.proc_name = name;
            self.cwd = cwd;
            cx.emit(TerminalEvent::TitleChanged);
        }
    }

    // --- Teclado e IME --------------------------------------------------------------------------

    fn on_key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &ev.keystroke;
        self.clear_preview(cx);
        if self.exited.is_some() {
            if k.key == "enter" && !k.modifiers.platform {
                self.restart(&Restart, window, cx);
                cx.stop_propagation();
            }
            return;
        }
        if self.marked.is_some() {
            return; // El IME está componiendo: la tecla es suya.
        }
        if self.find.is_some() {
            if self.find_key(ev, cx) {
                cx.stop_propagation();
            }
            return;
        }
        if self.ed.search.is_some() {
            if self.search_key(ev, cx) {
                cx.stop_propagation();
            }
            return;
        }
        if self.editor_active() {
            if self.editor_key(ev, cx) {
                cx.stop_propagation();
                return;
            }
        } else if k.key == "r" && k.modifiers.control && !k.modifiers.platform && !k.modifiers.alt && self.prompt_ready() {
            self.open_history_search(cx);
            cx.stop_propagation();
            return;
        }
        let m = keys::Mods { shift: k.modifiers.shift, alt: k.modifiers.alt, control: k.modifiers.control, platform: k.modifiers.platform };
        let mode = self.session.term().lock().mode().to_owned();
        let meta = m.alt && keys::alt_is_meta(self.settings.option_as_alt);
        if mode.intersects(TermMode::KITTY_KEYBOARD_PROTOCOL) {
            let kev = if ev.is_held { keys::KeyEvent::Repeat } else { keys::KeyEvent::Press };
            if let Some(bytes) = keys::kitty_key(&k.key, k.key_char.as_deref(), m, mode, meta, kev) {
                self.write_input(&bytes, cx);
                cx.stop_propagation();
                return;
            }
        }
        if let Some(bytes) = keys::key_to_bytes(&k.key, k.key_char.as_deref(), m, mode, meta) {
            self.write_input(&bytes, cx);
            if k.key == "enter" {
                self.refresh_proc_info_later(Duration::from_millis(300), cx);
            }
            cx.stop_propagation();
        }
    }

    /// Soltar una tecla: solo se informa en el modo Kitty con `REPORT_EVENT_TYPES`.
    fn on_key_up(&mut self, ev: &KeyUpEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if self.exited.is_some() || self.marked.is_some() || self.find.is_some() || self.ed.search.is_some() {
            return;
        }
        let mode = self.session.term().lock().mode().to_owned();
        if !mode.contains(TermMode::REPORT_EVENT_TYPES) {
            return;
        }
        let k = &ev.keystroke;
        let m = keys::Mods { shift: k.modifiers.shift, alt: k.modifiers.alt, control: k.modifiers.control, platform: k.modifiers.platform };
        let meta = m.alt && keys::alt_is_meta(self.settings.option_as_alt);
        if let Some(bytes) = keys::kitty_key(&k.key, k.key_char.as_deref(), m, mode, meta, keys::KeyEvent::Release) {
            self.session.write(&bytes);
            cx.stop_propagation();
        }
    }

    /// Entrada del usuario hacia el PTY: escritura directa (§5.1) y vuelta al final del scroll.
    fn write_input(&mut self, bytes: &[u8], cx: &mut Context<Self>) {
        self.session.write(bytes);
        self.scroll_to_bottom(cx);
        self.blink_on = true;
    }

    fn scroll_to_bottom(&mut self, cx: &mut Context<Self>) {
        let mut term = self.session.term().lock();
        if term.grid().display_offset() != 0 || self.scroll_px != 0. {
            term.scroll_display(Scroll::Bottom);
            self.scroll_px = 0.;
            cx.notify();
        }
    }

    fn focus_changed(&mut self, focused: bool, cx: &mut Context<Self>) {
        if self.session.term().lock().mode().contains(TermMode::FOCUS_IN_OUT) && self.exited.is_none() {
            self.session.write(if focused { b"\x1b[I" } else { b"\x1b[O" });
        }
        self.blink_on = true;
        self.blink_task = None;
        cx.notify();
    }

    /// Arranca o para el timer de parpadeo: solo existe con foco y parpadeo activo (§6.12).
    pub(crate) fn update_blink(&mut self, window: &Window, cx: &mut Context<Self>) {
        let blinking = self.session.term().lock().cursor_style().blinking;
        let want = blinking && !self.settings.reduce_motion && self.focus.is_focused(window) && self.exited.is_none();
        if !want {
            self.blink_task = None;
            self.blink_on = true;
            return;
        }
        if self.blink_task.is_some() {
            return;
        }
        self.blink_task = Some(cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(BLINK).await;
            let alive = this.update(cx, |v, cx| {
                v.blink_on = !v.blink_on;
                cx.notify();
            });
            if alive.is_err() {
                break;
            }
        }));
    }

    pub(crate) fn blink_running(&self) -> bool {
        self.blink_task.is_some()
    }

    fn ring_bell(&mut self, cx: &mut Context<Self>) {
        cx.emit(TerminalEvent::Bell);
        if !self.settings.bell || self.settings.reduce_motion {
            return;
        }
        self.bell_flash = true;
        cx.notify();
        self.bell_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(BELL_FLASH).await;
            let _ = this.update(cx, |v, cx| {
                v.bell_flash = false;
                cx.notify();
            });
        }));
    }

    // --- Portapapeles ---------------------------------------------------------------------------

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) else { return };
        if self.exited.is_some() || text.is_empty() {
            return;
        }
        if self.find.is_some() {
            self.find_insert(text.trim_end_matches(['\n', '\r']), cx);
            return;
        }
        if self.ed.search.is_some() {
            self.editor_insert(text.trim_end_matches(['\n', '\r']), cx);
            return;
        }
        if self.editor_active() {
            // Sin saltos de línea al final: una selección de línea entera (triple clic) los lleva y,
            // invisibles, harían que ⌫ solo moviera el cursor sin borrar nada a la vista.
            self.editor_insert(text.trim_end().replace("\r\n", "\n").replace('\r', "\n").as_str(), cx);
            return;
        }
        let bracketed = self.session.term().lock().mode().contains(TermMode::BRACKETED_PASTE);
        let lines = text.trim_end_matches(['\n', '\r']).lines().count();
        if !bracketed && lines > 1 && self.settings.confirm_multiline_paste {
            let msg = format!("Paste {lines} lines?");
            let detail = "The running program does not support bracketed paste: each line may run as a command.";
            let answer = window.prompt(PromptLevel::Warning, &msg, Some(detail), &["Paste", "Cancel"], cx);
            cx.spawn(async move |this, cx| {
                if answer.await == Ok(0) {
                    let _ = this.update(cx, |v, cx| v.send_paste(&text, false, cx));
                }
            })
            .detach();
            return;
        }
        self.send_paste(&text, bracketed, cx);
    }

    fn send_paste(&mut self, text: &str, bracketed: bool, cx: &mut Context<Self>) {
        if bracketed {
            // Sin ESC no se puede cerrar el pegado desde el contenido (`\e[201~`).
            let clean = text.replace('\x1b', "");
            self.write_input(format!("\x1b[200~{clean}\x1b[201~").as_bytes(), cx);
        } else {
            self.write_input(text.replace("\r\n", "\r").replace('\n', "\r").as_bytes(), cx);
        }
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        let text = self.session.term().lock().selection_to_string();
        if let Some(text) = text.map(|t| t.trim_end().to_owned()).filter(|t| !t.is_empty()) {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        let mut term = self.session.term().lock();
        let start = Point::new(term.topmost_line(), Column(0));
        let end = Point::new(term.bottommost_line(), term.last_column());
        let mut sel = Selection::new(SelectionType::Simple, start, Side::Left);
        sel.update(end, Side::Right);
        term.selection = Some(sel);
        drop(term);
        cx.notify();
    }

    fn copy_selection_if_enabled(&self, cx: &mut Context<Self>) {
        if !self.settings.copy_on_select {
            return;
        }
        if let Some(text) = self.session.term().lock().selection_to_string().filter(|t| !t.is_empty()) {
            // Sin espacios ni saltos finales: arrastrar un poco más allá del último carácter (o un
            // triple clic) los incluye, y al pegarlos serían invisibles y ⌫ solo movería el cursor.
            let text = text.trim_end().to_owned();
            if text.is_empty() {
                return;
            }
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    // --- Ratón ----------------------------------------------------------------------------------

    /// Celda visible bajo `pos` (con recorte a la rejilla) y lado de la celda.
    fn cell_at(&self, pos: gpui::Point<Pixels>) -> Option<(usize, usize, Side)> {
        let l = self.layout?;
        let snap = &self.snap;
        if snap.cols == 0 || snap.rows == 0 {
            return None;
        }
        let x = f32::from(pos.x - l.origin.x) / f32::from(l.metrics.cell_width);
        let y = (f32::from(pos.y - l.origin.y) - self.scroll_px) / f32::from(l.metrics.line_height);
        let col = (x.max(0.) as usize).min(snap.cols - 1);
        let row = (y.max(0.) as usize).min(snap.rows - 1);
        let side = if x.fract() < 0.5 || x < 0. { Side::Left } else { Side::Right };
        Some((row, col, side))
    }

    fn mouse_mode(&self) -> TermMode {
        self.info.map(|i| i.mode).unwrap_or_else(TermMode::empty)
    }

    /// ¿Se reporta este evento a la app? Con ⇧ se fuerza la selección local (§3.3).
    fn reports_mouse(&self, shift: bool) -> bool {
        !shift && self.exited.is_none() && mouse::reporting(self.mouse_mode())
    }

    fn report(&mut self, button: mouse::Button, kind: mouse::Kind, m: gpui::Modifiers, row: usize, col: usize) {
        if let Some(bytes) = mouse::encode(self.mouse_mode(), button, kind, m.shift, m.alt, m.control, col, row) {
            self.session.write(&bytes);
        }
    }

    fn on_mouse_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus);
        self.clear_preview(cx);
        // Botones del bloque seleccionado.
        if ev.button == MouseButton::Left
            && let Some(&(_, btn)) = self.block_btns.iter().find(|(b, _)| b.contains(&ev.position))
        {
            match btn {
                BlockBtn::Copy => self.block_copy_both(&BlockCopyBoth, window, cx),
                BlockBtn::Note => self.block_save_to_wiki(&BlockSaveToWiki, window, cx),
            }
            cx.stop_propagation();
            return;
        }
        // Clic en la cápsula de un bloque: lo selecciona.
        if ev.button == MouseButton::Left
            && let Some(&(_, id)) = self.block_hits.iter().find(|(b, _)| b.contains(&ev.position))
        {
            self.select_block((self.selected_block != Some(id)).then_some(id), cx);
            cx.stop_propagation();
            return;
        }
        let Some((row, col, side)) = self.cell_at(ev.position) else { return };
        let button = match ev.button {
            MouseButton::Left => mouse::Button::Left,
            MouseButton::Middle => mouse::Button::Middle,
            MouseButton::Right => mouse::Button::Right,
            _ => return,
        };
        if ev.modifiers.platform && button == mouse::Button::Left
            && let Some(link) = self.hover_link.clone() {
                match link.path {
                    Some((path, line, col)) => self.open_path(&path, line, col, cx),
                    None => cx.open_url(&link.uri),
                }
                return;
            }
        if self.reports_mouse(ev.modifiers.shift) {
            self.mouse_button = Some(button);
            self.last_mouse_cell = Some((row, col));
            self.report(button, mouse::Kind::Press, ev.modifiers, row, col);
            cx.stop_propagation();
            return;
        }
        // Botón central: pega el portapapeles (que ya contiene la selección si `copy_on_select`).
        if button == mouse::Button::Middle {
            self.paste(&Paste, window, cx);
            cx.stop_propagation();
            return;
        }
        if button != mouse::Button::Left {
            return;
        }
        let ty = match ev.click_count {
            2 => SelectionType::Semantic,
            n if n >= 3 => SelectionType::Lines,
            _ if ev.modifiers.alt => SelectionType::Block,
            _ => SelectionType::Simple,
        };
        let display_offset = self.info.map_or(0, |i| i.display_offset);
        let p = grid::viewport_point(display_offset, row, col);
        let mut term = self.session.term().lock();
        term.selection = Some(Selection::new(ty, p, side));
        drop(term);
        self.selecting = true;
        if ty != SelectionType::Simple && ty != SelectionType::Block {
            self.copy_selection_if_enabled(cx);
        }
        cx.notify();
    }

    /// Movimiento del ratón en toda la ventana (también fuera del elemento mientras se arrastra).
    pub(crate) fn on_mouse_move(&mut self, ev: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some(l) = self.layout else { return };
        let inside = l.bounds.contains(&ev.position);
        let hovered = self.block_btns.iter().find(|(b, _)| b.contains(&ev.position)).map(|(_, k)| *k);
        if hovered != self.hover_btn {
            self.hover_btn = hovered;
            cx.notify();
        }
        if self.selecting {
            self.drag_selection(ev.position, cx);
            return;
        }
        if let Some(button) = self.mouse_button {
            if mouse::wants_motion(self.mouse_mode(), true)
                && let Some((row, col, _)) = self.cell_at(ev.position)
                    && self.last_mouse_cell != Some((row, col)) {
                        self.last_mouse_cell = Some((row, col));
                        self.report(button, mouse::Kind::Motion, ev.modifiers, row, col);
                    }
            return;
        }
        if !inside {
            self.set_hover_link(None, cx);
            self.clear_preview(cx);
            return;
        }
        if self.reports_mouse(ev.modifiers.shift) && mouse::wants_motion(self.mouse_mode(), false)
            && let Some((row, col, _)) = self.cell_at(ev.position)
                && self.last_mouse_cell != Some((row, col)) {
                    self.last_mouse_cell = Some((row, col));
                    self.report(mouse::Button::None, mouse::Kind::Motion, ev.modifiers, row, col);
                }
        self.update_hover_link(ev.position, ev.modifiers.platform, cx);
        self.update_preview(ev.position, ev.modifiers.platform, cx);
    }

    fn drag_selection(&mut self, pos: gpui::Point<Pixels>, cx: &mut Context<Self>) {
        let Some(l) = self.layout else { return };
        // Autoscroll al arrastrar por encima o por debajo de la rejilla.
        let top = l.origin.y;
        let bottom = l.origin.y + l.metrics.line_height * self.snap.rows as f32;
        let mut term = self.session.term().lock();
        if pos.y < top {
            term.scroll_display(Scroll::Delta(1));
        } else if pos.y > bottom {
            term.scroll_display(Scroll::Delta(-1));
        }
        let display_offset = term.grid().display_offset();
        drop(term);
        let Some((row, col, side)) = self.cell_at(pos) else { return };
        let p = grid::viewport_point(display_offset, row, col);
        let mut term = self.session.term().lock();
        if let Some(sel) = term.selection.as_mut() {
            sel.update(p, side);
        }
        drop(term);
        cx.notify();
    }

    pub(crate) fn on_mouse_up(&mut self, ev: &MouseUpEvent, cx: &mut Context<Self>) {
        if let Some(button) = self.mouse_button.take() {
            if let Some((row, col, _)) = self.cell_at(ev.position) {
                self.report(button, mouse::Kind::Release, ev.modifiers, row, col);
            }
            self.last_mouse_cell = None;
            return;
        }
        if !self.selecting || ev.button != MouseButton::Left {
            return;
        }
        self.selecting = false;
        let mut term = self.session.term().lock();
        if term.selection.as_ref().is_some_and(|s| s.is_empty()) {
            term.selection = None;
            drop(term);
            cx.notify();
            return;
        }
        drop(term);
        self.copy_selection_if_enabled(cx);
    }

    fn on_modifiers_changed(&mut self, ev: &ModifiersChangedEvent, window: &mut Window, cx: &mut Context<Self>) {
        let pos = window.mouse_position();
        if self.layout.is_some_and(|l| l.bounds.contains(&pos)) {
            self.update_hover_link(pos, ev.modifiers.platform, cx);
        }
    }

    /// Texto de las filas visibles (sin espacios finales): lo que lee VoiceOver.
    pub fn visible_text(&self) -> String {
        use bt_term::alacritty_terminal::grid::Dimensions;
        use bt_term::alacritty_terminal::index::Column;
        use bt_term::alacritty_terminal::term::cell::Flags;
        let display_offset = self.info.map_or(0, |i| i.display_offset);
        let term = self.session.term().lock();
        let mut out = String::new();
        for row in 0..term.screen_lines() {
            let line = grid::viewport_point(display_offset, row, 0).line;
            let grid_row = &term.grid()[line];
            let start = out.len();
            for c in 0..term.columns() {
                let cell = &grid_row[Column(c)];
                if !cell.flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
                    out.push(cell.c);
                }
            }
            out.truncate(start + out[start..].trim_end().len());
            out.push('\n');
        }
        out.truncate(out.trim_end().len());
        out
    }

    pub(crate) fn cwd_for_preview(&self) -> Option<std::path::PathBuf> {
        self.cwd_path.clone()
    }

    fn update_hover_link(&mut self, pos: gpui::Point<Pixels>, cmd: bool, cx: &mut Context<Self>) {
        if !cmd {
            self.set_hover_link(None, cx);
            return;
        }
        let Some((row, col, _)) = self.cell_at(pos) else { return };
        let display_offset = self.info.map_or(0, |i| i.display_offset);
        let term = self.session.term().lock();
        let line = grid::viewport_point(display_offset, row, 0).line;
        let grid_row = &term.grid()[line];
        let link = grid_row[Column(col)].hyperlink();
        if link.is_none() {
            drop(term);
            let hover = self.text_link_at(row, col);
            self.set_hover_link(hover, cx);
            return;
        }
        let hover = link.map(|link| {
            let same = |c: usize| grid_row[Column(c)].hyperlink().as_ref() == Some(&link);
            let mut c0 = col;
            while c0 > 0 && same(c0 - 1) {
                c0 -= 1;
            }
            let mut c1 = col;
            while c1 + 1 < term.columns() && same(c1 + 1) {
                c1 += 1;
            }
            LinkHover { row, c0, c1, uri: link.uri().to_owned(), path: None }
        });
        drop(term);
        self.set_hover_link(hover, cx);
    }

    fn set_hover_link(&mut self, hover: Option<LinkHover>, cx: &mut Context<Self>) {
        if self.hover_link != hover {
            self.hover_link = hover;
            cx.notify();
        }
    }

    // --- Scroll ---------------------------------------------------------------------------------

    fn on_scroll(&mut self, ev: &ScrollWheelEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_preview(cx);
        let m = self.metrics(window);
        let lh = f32::from(m.line_height);
        let (dy_px, precise) = match ev.delta {
            ScrollDelta::Pixels(p) => (f32::from(p.y), true),
            ScrollDelta::Lines(l) => (l.y * lh, false),
        };
        if dy_px == 0. {
            return;
        }
        let mode = self.mouse_mode();
        // Apps con ratón: rueda como botones 4/5.
        if self.reports_mouse(ev.modifiers.shift) {
            let lines = self.take_whole_lines(dy_px, lh);
            if let Some((row, col, _)) = self.cell_at(ev.position) {
                let button = if lines > 0 { mouse::Button::WheelUp } else { mouse::Button::WheelDown };
                for _ in 0..lines.unsigned_abs() {
                    self.report(button, mouse::Kind::Press, ev.modifiers, row, col);
                }
            }
            return;
        }
        // Pantalla alternativa sin ratón (less, man): la rueda envía flechas.
        if mode.contains(TermMode::ALT_SCREEN) && mode.contains(TermMode::ALTERNATE_SCROLL) && !ev.modifiers.shift {
            let lines = self.take_whole_lines(dy_px, lh);
            let app = mode.contains(TermMode::APP_CURSOR);
            let seq: &[u8] = match (lines > 0, app) {
                (true, true) => b"\x1bOA",
                (true, false) => b"\x1b[A",
                (false, true) => b"\x1bOB",
                (false, false) => b"\x1b[B",
            };
            for _ in 0..lines.unsigned_abs() {
                self.session.write(seq);
            }
            return;
        }
        if self.settings.reduce_motion {
            // Sin scroll suave: siempre por líneas enteras (lo que sobra se acumula para el siguiente evento).
            let lines = self.take_whole_lines(dy_px, lh);
            if lines != 0 {
                self.scroll_history(lines as f32 * lh, false, lh, cx);
            }
            return;
        }
        self.scroll_history(dy_px, precise, lh, cx);
    }

    /// Scroll del historial: fraccional por píxel con el trackpad (`precise`), por líneas con la rueda.
    pub fn scroll_history(&mut self, dy_px: f32, precise: bool, lh: f32, cx: &mut Context<Self>) {
        let mut term = self.session.term().lock();
        let offset = term.grid().display_offset();
        let history = term.total_lines() - term.screen_lines();
        let total = offset as f32 * lh + self.scroll_px;
        let target = if precise { (total + dy_px).clamp(0., history as f32 * lh) } else { ((total + dy_px) / lh).round().clamp(0., history as f32) * lh };
        let new_offset = (target / lh).floor() as usize;
        let new_px = if precise { target - new_offset as f32 * lh } else { 0. };
        if new_offset != offset {
            term.scroll_display(Scroll::Delta(new_offset as i32 - offset as i32));
        }
        drop(term);
        if new_offset != offset || new_px != self.scroll_px {
            self.scroll_px = new_px;
            cx.notify();
        }
    }

    /// Alto de línea en píxeles (tras el primer frame).
    pub fn line_height(&self) -> Option<f32> {
        self.metrics.map(|m| f32::from(m.line_height))
    }

    /// Para scroll que va a la app: acumula píxeles y devuelve líneas enteras (+ arriba, − abajo).
    fn take_whole_lines(&mut self, dy_px: f32, lh: f32) -> i32 {
        self.wheel_accum += dy_px;
        let lines = (self.wheel_accum / lh).trunc() as i32;
        self.wheel_accum -= lines as f32 * lh;
        lines
    }

    pub(crate) fn exited_code(&self) -> Option<Option<i32>> {
        self.exited
    }

    pub(crate) fn focus_handle_ref(&self) -> &FocusHandle {
        &self.focus
    }

    /// §5.1: precalienta las cuatro variantes de la fuente en segundo plano. Se lanza tras el primer
    /// frame con contenido: antes competía con él por el sistema de texto (+2,5–10 ms de arranque).
    pub(crate) fn maybe_prewarm(&mut self, seq: u64, cx: &mut App) {
        if !self.prewarm_pending || seq == 0 {
            return;
        }
        self.prewarm_pending = false;
        let fonts = self.fonts.clone();
        let size = px(self.settings.font_size);
        let ts = cx.text_system().clone();
        cx.background_executor()
            .spawn(async move {
                for f in &fonts {
                    let id = ts.resolve_font(f);
                    for c in ' '..='~' {
                        let _ = ts.advance(id, size, c);
                    }
                }
            })
            .detach();
    }

    pub(crate) fn record_frame(&self, seq: u64) {
        let now = marks::now_ns();
        let s = &self.stats;
        s.frames.fetch_add(1, Ordering::Relaxed);
        let last = s.last_paint_ns.swap(now, Ordering::Relaxed);
        if last != 0 {
            s.max_frame_gap_ns.fetch_max(now - last, Ordering::Relaxed);
        }
        if seq > 0 && s.first_content_paint_ns.load(Ordering::Relaxed) == 0 {
            s.first_content_paint_ns.store(now, Ordering::Relaxed);
        }
        let mk = self.session.marks();
        let write_ns = mk.write_ns.load(Ordering::Relaxed);
        if write_ns != 0 && seq > mk.write_seq.load(Ordering::Relaxed) {
            mk.write_ns.store(0, Ordering::Relaxed);
            let echo = mk.echo_ns.load(Ordering::Relaxed).saturating_sub(write_ns);
            s.samples.lock().unwrap().push(LatencySample { echo_ns: echo, paint_ns: now - write_ns });
        }
    }
}

fn abbreviate_home(p: &std::path::Path) -> String {
    if let Some(home) = std::env::var_os("HOME")
        && let Ok(rest) = p.strip_prefix(&home) {
            return if rest.as_os_str().is_empty() { "~".into() } else { format!("~/{}", rest.display()) };
        }
    p.display().to_string()
}

impl Focusable for TerminalView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl gpui::EntityInputHandler for TerminalView {
    fn text_for_range(&mut self, r: std::ops::Range<usize>, actual: &mut Option<std::ops::Range<usize>>, _: &mut Window, _: &mut Context<Self>) -> Option<String> {
        let m = self.marked.as_ref()?;
        let units: Vec<u16> = m.encode_utf16().collect();
        let r = r.start.min(units.len())..r.end.min(units.len());
        actual.replace(r.clone());
        Some(String::from_utf16_lossy(&units[r]))
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        let end = self.marked.as_ref().map_or(0, |m| m.encode_utf16().count());
        Some(UTF16Selection { range: end..end, reversed: false })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<std::ops::Range<usize>> {
        self.marked.as_ref().map(|m| 0..m.encode_utf16().count())
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        cx.notify();
    }

    fn replace_text_in_range(&mut self, _: Option<std::ops::Range<usize>>, text: &str, _: &mut Window, cx: &mut Context<Self>) {
        let had_marked = self.marked.take().is_some();
        if self.exited.is_none() && !text.is_empty() {
            if self.find.is_some() {
                self.find_insert(text, cx);
            } else if self.ed.search.is_some() || self.editor_active() {
                self.editor_insert(text, cx);
            } else {
                self.write_input(text.as_bytes(), cx);
            }
        }
        if had_marked {
            cx.notify();
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<std::ops::Range<usize>>,
        text: &str,
        _: Option<std::ops::Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.marked = (!text.is_empty()).then(|| text.to_owned());
        cx.notify();
    }

    fn bounds_for_range(&mut self, _: std::ops::Range<usize>, _: Bounds<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        // Ventana de candidatos del IME junto al cursor.
        let l = self.layout?;
        let (row, col) = match self.editor_cursor_cell() {
            Some(rc) => rc,
            None => self.info?.cursor.map(|(r, c, _, _)| (r, c))?,
        };
        let o = point(l.origin.x + l.metrics.cell_width * col as f32, l.origin.y + px(self.scroll_px) + l.metrics.line_height * row as f32);
        Some(Bounds::new(o, gpui::size(l.metrics.cell_width, l.metrics.line_height)))
    }

    fn character_index_for_point(&mut self, _: gpui::Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        None
    }
}

impl Render for TerminalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.update_blink(window, cx);
        let cursor = if self.hover_link.is_some() || self.hover_btn.is_some() {
            CursorStyle::PointingHand
        } else if self.reports_mouse(window.modifiers().shift) {
            CursorStyle::Arrow
        } else {
            CursorStyle::IBeam
        };
        div()
            .id("terminal")
            .key_context("Terminal")
            .track_focus(&self.focus)
            .size_full()
            .bg(gpui::Hsla::from(rgb(self.palette.bg)).opacity(self.settings.background_opacity))
            .cursor(cursor)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_key_up(cx.listener(Self::on_key_up))
            .on_scroll_wheel(cx.listener(Self::on_scroll))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::on_mouse_down))
            .on_modifiers_changed(cx.listener(Self::on_modifiers_changed))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::restart))
            .on_action(cx.listener(Self::block_prev))
            .on_action(cx.listener(Self::block_next))
            .on_action(cx.listener(Self::block_copy_output))
            .on_action(cx.listener(Self::block_copy_command))
            .on_action(cx.listener(Self::block_copy_both))
            .on_action(cx.listener(Self::block_rerun))
            .on_action(cx.listener(Self::block_toggle_fold))
            .on_action(cx.listener(Self::block_share))
            .on_action(cx.listener(Self::block_save_to_wiki))
            .on_action(cx.listener(Self::clear_panel))
            .on_action(cx.listener(Self::toggle_input_mode))
            .on_action(cx.listener(Self::find_open))
            .on_action(cx.listener(Self::find_next))
            .on_action(cx.listener(Self::find_prev))
            .on_action(cx.listener(Self::find_toggle_case))
            .on_action(cx.listener(Self::find_toggle_regex))
            .child(TerminalElement::new(cx.entity()))
            .children(self.search_popover())
            .children(self.completion_menu())
            .children(self.preview_popover(window, cx))
            .children(self.find_bar(cx))
            .when_some(self.exited, |d, code| {
                let code = code.map_or("?".into(), |c| c.to_string());
                d.child(
                    div()
                        .absolute()
                        .bottom_2()
                        .left_2()
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .bg(rgb(self.theme.surface))
                        .text_color(rgb(self.theme.muted))
                        .text_size(px(12.))
                        .child(bt_i18n::t!("process-exited", code = code)),
                )
            })
    }
}

#[cfg(test)]
mod reduce_motion_tests {
    use super::*;
    use bt_config::ReduceMotion;

    #[test]
    fn on_and_off_override_the_system() {
        assert!(resolve_reduce_motion(ReduceMotion::On));
        assert!(!resolve_reduce_motion(ReduceMotion::Off));
        let mut c = bt_config::Config::default();
        c.appearance.reduce_motion = ReduceMotion::On;
        assert!(TerminalSettings::from_config(&c).reduce_motion);
        c.appearance.reduce_motion = ReduceMotion::Off;
        assert!(!TerminalSettings::from_config(&c).reduce_motion);
    }
}
