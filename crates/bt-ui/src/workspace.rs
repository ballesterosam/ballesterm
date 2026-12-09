//! Raíz de la ventana: barra de título propia, barra izquierda con la pestaña y la terminal.
//!
//! Fase 2a: una pestaña, pero con tema, ajustes y textos vivos (recarga en caliente). Las vistas de
//! wiki, markdown y el campo de entrada siguen en el crate (`markdown`, `widgets::input`) pero no se
//! enlazan hasta sus fases (3 y 5).

use std::collections::HashMap;
use std::time::Duration;

use bt_i18n::t;
use bt_term::{Reactor, SpawnOptions};
use gpui::{
    actions, div, prelude::*, px, rgb, App, Context, Entity, FocusHandle, Focusable, Hsla, MouseButton, Pixels, Point, PromptLevel,
    SharedString, Subscription, Task, Window, WindowBackgroundAppearance,
};
use bt_config::session::{NodeState, SplitAxis, TabState, WindowState};
use bt_config::NewTabCwd;

use crate::pane_tree::{Axis, Dir, Node, PaneId, PaneTree, RESIZE_STEP};
use crate::layout::{self, Side};
use crate::session;
use crate::note::NoteView;
use crate::settings::{self, FontAdjust, Settings};
use crate::terminal::{Prewarmed, TerminalEvent, TerminalView};
use crate::widgets::input::{InputEvent, TextInput};

mod activity_view;
mod agents_view;
mod notes;
mod palette;
mod quick;
mod run;
mod sessions;
mod wiki_view;
use agents_view::RightPanel;
use wiki_view::{LeftView, WikiState};
pub use agents_view::install_cli;

actions!(app, [Quit, About, NewWindow, InstallCli]);
actions!(
    workspace,
    [
        ToggleAgents, TogglePorts, ToggleWiki, WikiNewNote, WikiNewFolder, WikiOpen, WikiSearch, OpenPalette, ToggleActivity, JumpWaiting, AgentsInstall, AgentsUninstall, SaveSession, ToggleSidebar, ClosePane, FontIncrease, FontDecrease, FontReset, NewTab, CloseTab, CloseOtherTabs, NextTab, PrevTab, MoveTabUp,
        MoveTabDown, SplitRight, SplitDown, FocusPaneLeft, FocusPaneRight, FocusPaneUp, FocusPaneDown, ResizePaneLeft, ResizePaneRight,
        ResizePaneUp, ResizePaneDown, ZoomPane, GotoTab1, GotoTab2, GotoTab3, GotoTab4, GotoTab5, GotoTab6, GotoTab7, GotoTab8, GotoTab9
    ]
);
// Menú «Ver»: abren o cierran el panel sin más (los atajos, en cambio, alternan el foco).
actions!(view, [PanelTabs, PanelWiki, PanelPorts, PanelAgents]);

pub const TITLEBAR_HEIGHT: f32 = 28.;

pub struct WorkspaceOptions {
    pub spawn: SpawnOptions,
    /// Ventana vacía (sin terminal): mide la base de GPUI.
    pub empty: bool,
    /// Estado a restaurar (sesión guardada); `None` = una pestaña nueva.
    pub restore: Option<WindowState>,
}

struct Pane {
    terminal: Entity<TerminalView>,
    _subs: Vec<Subscription>,
}

/// Panel de Nota (§3.7): una vista de lectura/edición de una nota markdown.
struct NotePane {
    view: Entity<NoteView>,
    _subs: Vec<Subscription>,
}

struct Tab {
    id: u64,
    /// Nombre puesto por el usuario (sustituye al automático).
    name: Option<SharedString>,
    tree: PaneTree,
    /// Paneles de terminal. Una pestaña siempre tiene al menos uno.
    panes: HashMap<PaneId, Pane>,
    /// Paneles de nota (hojas del mismo árbol que los de terminal).
    notes: HashMap<PaneId, NotePane>,
    /// Panel con el foco (terminal o nota).
    active_pane: PaneId,
    /// Último terminal enfocado: destino de los comandos de las notas y fuente del cwd (§3.7).
    last_terminal: PaneId,
    /// Última nota enfocada: donde se abre la siguiente nota que se pulsa en el árbol.
    last_note: Option<PaneId>,
    zoomed: Option<PaneId>,
}

impl Tab {
    /// Terminal de referencia: el activo o, si el foco está en una nota, el último enfocado.
    fn terminal(&self) -> &Entity<TerminalView> {
        &self.panes[&self.last_terminal].terminal
    }

    /// Foco del panel activo (terminal o nota).
    fn active_focus(&self, cx: &App) -> FocusHandle {
        match self.notes.get(&self.active_pane) {
            Some(n) => n.view.focus_handle(cx),
            None => self.terminal().focus_handle(cx),
        }
    }

    fn any_running(&self, cx: &App) -> bool {
        self.panes.values().any(|p| p.terminal.read(cx).has_running_process())
    }
}

/// Separador arrastrado (el fantasma del arrastre no dibuja nada).
#[derive(Clone)]
struct DividerDrag {
    split: u64,
    axis: Axis,
}

impl Render for DividerDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// Borde de una barra lateral arrastrado (el fantasma no dibuja nada).
#[derive(Clone)]
struct SidebarDrag(Side);

impl Render for SidebarDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// Anchura mínima que el arrastre de una barra lateral deja a la zona de paneles.
const MIN_PANE_AREA: f32 = 240.;

/// Pestaña arrastrada en la barra lateral (también hace de vista del fantasma).
#[derive(Clone)]
struct DragTab {
    id: u64,
    title: SharedString,
}

impl Render for DragTab {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let th = &Settings::get(cx).theme;
        div().px_2().py_1().rounded_md().bg(rgb(th.surface_hover)).border_1().border_color(rgb(th.accent)).text_size(px(13.)).text_color(rgb(th.fg)).child(self.title.clone())
    }
}

pub struct Workspace {
    focus: FocusHandle,
    reactor: Reactor,
    spawn: SpawnOptions,
    tabs: Vec<Tab>,
    active: usize,
    next_id: u64,
    renaming: Option<(u64, Entity<TextInput>, Subscription)>,
    /// El shell por defecto se cierra solo al terminar (Ctrl+D, `exit`); los programas del bench no.
    close_on_exit: bool,
    /// Menú contextual de una pestaña: id y posición del clic.
    menu: Option<(u64, Point<Pixels>)>,
    /// Clave de la ventana en el almacén de sesión y últimos límites conocidos `[x, y, w, h]`.
    key: u64,
    bounds: Option<[f32; 4]>,
    /// Shell de reserva para la próxima pestaña o panel (F21) y su temporizador de un disparo.
    spare: Option<Prewarmed>,
    spare_task: Option<Task<()>>,
    spare_hits: u32,
    /// Frames pintados cuando se programó la reposición: si el terminal sigue pintando (salida
    /// masiva) se pospone para no quitarle CPU.
    spare_frames: u64,
    sidebar: bool,
    /// Vista de la barra izquierda (pestañas o wiki) y su estado.
    left: LeftView,
    wiki: WikiState,
    /// Sección visible de la barra derecha y su estado (Agentes: fila elegida y foco).
    right: Option<RightPanel>,
    agents: Option<Entity<crate::agents::AgentsModel>>,
    agents_focus: FocusHandle,
    agent_sel: usize,
    port_sel: usize,
    activity: Option<activity_view::Activity>,
    ports_more: bool,
    toasts: crate::toasts::Stack,
    /// «Run all» en curso por panel de nota.
    runs: HashMap<PaneId, run::RunSession>,
    quick: Option<quick::Quick>,
    save_dlg: Option<quick::SaveDlg>,
    /// Menú del fondo de la barra de pestañas (sesiones guardadas): posición del clic.
    bar_menu: Option<Point<Pixels>>,
    session_dlg: Option<sessions::SessionDlg>,
    toast_seen: u64,
    _subs: Vec<Subscription>,
}

fn window_bounds(window: &Window) -> Option<[f32; 4]> {
    let b = window.bounds();
    Some([f32::from(b.origin.x), f32::from(b.origin.y), f32::from(b.size.width), f32::from(b.size.height)])
}

/// Reactor PTY compartido por todas las ventanas.
struct AppReactor(Reactor);

impl gpui::Global for AppReactor {}

/// Instala lo que comparten las ventanas: el reactor y el almacén de sesión (`None` = sin sesión).
pub fn install(cx: &mut App, reactor: Reactor, session_path: Option<std::path::PathBuf>) {
    cx.set_global(AppReactor(reactor));
    session::init(cx, session_path);
}

/// Abre una ventana de ballesterm (vacía, con una pestaña nueva o restaurando un estado guardado).
/// Abre una ventana nueva con el shell en `dir` y trae la app al frente (`ballesterm open`).
pub fn open_in(cx: &mut App, dir: std::path::PathBuf) {
    let mut spawn = SpawnOptions::default();
    spawn.cwd = Some(dir);
    open_window(cx, WorkspaceOptions { spawn, empty: false, restore: None });
    cx.activate(true);
}

pub fn open_window(cx: &mut App, opts: WorkspaceOptions) -> Option<gpui::WindowHandle<Workspace>> {
    let reactor = cx.try_global::<AppReactor>()?.0.clone();
    let bounds = match opts.restore.as_ref().and_then(|r| r.bounds) {
        Some([x, y, w, h]) => gpui::Bounds::new(gpui::point(px(x), px(y)), gpui::size(px(w), px(h))),
        // Las ventanas nuevas se escalonan para no taparse del todo.
        None => {
            let n = cx.windows().len() as f32;
            let mut b = gpui::Bounds::centered(None, gpui::size(px(1280.), px(800.)), cx);
            b.origin += gpui::point(px(24. * n), px(24. * n));
            b
        }
    };
    let handle = cx.open_window(
        gpui::WindowOptions {
            window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
            titlebar: Some(gpui::TitlebarOptions {
                title: Some("ballesterm".into()),
                appears_transparent: true,
                traffic_light_position: Some(gpui::point(px(10.), px((TITLEBAR_HEIGHT - 12.) / 2.))),
            }),
            ..Default::default()
        },
        |window, cx| {
            cx.new(|cx| match Workspace::new(&reactor, opts, window, cx) {
                Ok(ws) => ws,
                Err(e) => {
                    eprintln!("ballesterm: no se pudo lanzar el shell: {e}");
                    std::process::exit(1);
                }
            })
        },
    );
    handle.ok()
}

/// ⌘Q: confirma si hay procesos vivos, guarda la sesión y termina.
pub fn quit(cx: &mut App) {
    // La acción se despacha dentro de la actualización de una ventana: leerla ahora entra en pánico
    // (la ventana está prestada). Se difiere hasta que termine el ciclo de efectos.
    cx.defer(quit_now);
}

fn quit_now(cx: &mut App) {
    let handles: Vec<gpui::WindowHandle<Workspace>> = cx.windows().into_iter().filter_map(|w| w.downcast()).collect();
    let running = handles.iter().any(|h| h.read_with(cx, |ws, cx| ws.any_running(cx)).unwrap_or(false));
    let finish = |cx: &mut App| {
        session::flush(cx);
        crate::layout::flush(cx);
        cx.quit();
    };
    if !(running && Settings::get(cx).config.window.confirm_close_running) {
        return finish(cx);
    }
    let Some(first) = handles.first() else { return finish(cx) };
    let (msg, ok, cancel) = (t!("confirm-quit-running"), t!("confirm-ok"), t!("confirm-cancel"));
    let answer = first.update(cx, |_, window, cx| window.prompt(PromptLevel::Warning, &msg, None, &[ok.as_str(), cancel.as_str()], cx));
    if let Ok(answer) = answer {
        cx.spawn(async move |cx| {
            if answer.await == Ok(0) {
                let _ = cx.update(finish);
            }
        })
        .detach();
    }
}

fn tint(c: u32, opacity: f32) -> Hsla {
    Hsla::from(rgb(c)).opacity(opacity)
}

fn window_background(window: &mut Window, s: &Settings) {
    let a = &s.config.appearance;
    window.set_background_appearance(if a.background_blur {
        WindowBackgroundAppearance::Blurred
    } else if a.background_opacity < 1.0 {
        WindowBackgroundAppearance::Transparent
    } else {
        WindowBackgroundAppearance::Opaque
    });
}

impl Workspace {
    pub fn new(reactor: &Reactor, opts: WorkspaceOptions, window: &mut Window, cx: &mut Context<Self>) -> std::io::Result<Self> {
        let mut ws = Self {
            focus: cx.focus_handle(),
            reactor: reactor.clone(),
            spawn: opts.spawn.clone(),
            tabs: Vec::new(),
            active: 0,
            next_id: 0,
            renaming: None,
            close_on_exit: opts.spawn.program.is_none(),
            menu: None,
            key: session::next_key(cx),
            bounds: None,
            spare: None,
            spare_task: None,
            spare_hits: 0,
            spare_frames: 0,
            sidebar: true,
            left: LeftView::Tabs,
            wiki: WikiState::new(cx),
            right: None,
            agents: crate::agents::model(cx),
            agents_focus: cx.focus_handle(),
            agent_sel: 0,
            port_sel: 0,
            activity: None,
            ports_more: false,
            toasts: Default::default(),
            runs: HashMap::new(),
            quick: None,
            save_dlg: None,
            bar_menu: None,
            session_dlg: None,
            toast_seen: 0,
            _subs: Vec::new(),
        };
        window_background(window, Settings::get(cx));
        ws._subs.push(cx.observe_global_in::<Settings>(window, Self::settings_changed));
        ws._subs.push(window.observe_window_appearance(|_, cx| settings::system_appearance_changed(cx)));
        ws.init_agents(cx);
        // Un aviso de arranque (p. ej. un atajo inválido) se muestra igual que los de recarga.
        ws.show_toast_if_new(cx);
        if opts.empty {
            return Ok(ws);
        }
        ws.bounds = window_bounds(window);
        ws._subs.push(cx.observe_window_bounds(window, |ws, window, cx| {
            ws.bounds = window_bounds(window);
            ws.save_state(cx);
        }));
        // Cerrar la ventana a mano (botón rojo) la quita de la sesión; ⌘Q no pasa por aquí.
        let (weak, key) = (cx.weak_entity(), ws.key);
        window.on_window_should_close(cx, move |_, cx| {
            let _ = weak.update(cx, |ws, cx| {
                ws.clear_agent_panes(cx);
                session::update(cx, key, None)
            });
            true
        });
        ws.schedule_prewarm(cx);
        let restored = opts.restore.as_ref().is_some_and(|st| ws.restore(st, window, cx));
        if !restored {
            ws.add_tab(opts.spawn, window, cx)?;
        }
        Ok(ws)
    }

    /// Reconstruye pestañas y paneles de un estado guardado. `false` si no se pudo abrir ninguna.
    fn restore(&mut self, st: &WindowState, window: &mut Window, cx: &mut Context<Self>) -> bool {
        for tab in &st.tabs {
            if let Err(e) = self.restore_tab(tab, window, cx) {
                tracing::warn!("no se pudo restaurar una pestaña: {e}");
            }
        }
        if self.tabs.is_empty() {
            return false;
        }
        self.activate(st.active_tab.min(self.tabs.len() - 1), window, cx);
        if st.left_wiki {
            self.left = LeftView::Wiki;
            self.wiki.loaded = true;
            self.wiki_sync_roots(cx);
        }
        true
    }

    fn restore_tab(&mut self, st: &TabState, window: &mut Window, cx: &mut Context<Self>) -> std::io::Result<()> {
        let (mut panes, mut notes, mut next_split) = (HashMap::new(), HashMap::new(), 0);
        let root = self.build_node(&st.root, &mut next_split, &mut panes, &mut notes, window, cx)?;
        let tree = PaneTree::from_parts(root, next_split);
        let active_pane = tree.leaves().get(st.active_pane).copied().unwrap_or_else(|| tree.leaves()[0]);
        // La sesión se valida (≥ 1 terminal por pestaña), pero un fallo al lanzar un shell puede dejar solo notas.
        let first_terminal = if panes.contains_key(&active_pane) { Some(active_pane) } else { tree.leaves().into_iter().find(|l| panes.contains_key(l)) };
        let Some(last_terminal) = first_terminal else {
            return Err(std::io::Error::other("pestaña sin terminales"));
        };
        let last_note = notes.contains_key(&active_pane).then_some(active_pane).or_else(|| tree.leaves().into_iter().find(|l| notes.contains_key(l)));
        let id = self.next_id;
        self.next_id += 1;
        let name = st.name.clone().map(SharedString::from);
        self.tabs.push(Tab { id, name, tree, panes, notes, active_pane, last_terminal, last_note, zoomed: None });
        Ok(())
    }

    fn build_node(
        &mut self,
        st: &NodeState,
        next_split: &mut u64,
        panes: &mut HashMap<PaneId, Pane>,
        notes: &mut HashMap<PaneId, NotePane>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> std::io::Result<Node> {
        match st {
            NodeState::Note { path } => {
                let (id, pane) = self.spawn_note_pane(std::path::PathBuf::from(path), window, cx);
                notes.insert(id, pane);
                Ok(Node::Leaf(id))
            }
            NodeState::Leaf { cwd } => {
                let mut spawn = self.spawn.clone();
                // Un directorio que ya no existe no debe impedir abrir el panel.
                spawn.cwd = cwd.as_ref().map(std::path::PathBuf::from).filter(|p| p.is_dir()).or(spawn.cwd);
                let (id, pane) = self.spawn_pane(spawn, window, cx)?;
                panes.insert(id, pane);
                Ok(Node::Leaf(id))
            }
            NodeState::Split { axis, ratio, a, b } => {
                let a = self.build_node(a, next_split, panes, notes, window, cx)?;
                let b = self.build_node(b, next_split, panes, notes, window, cx)?;
                let id = *next_split;
                *next_split += 1;
                let axis = if *axis == SplitAxis::Horizontal { Axis::Horizontal } else { Axis::Vertical };
                Ok(Node::Split { id, axis, ratio: *ratio, a: Box::new(a), b: Box::new(b) })
            }
        }
    }

    fn node_state(node: &Node, tab: &Tab, cx: &App) -> NodeState {
        match node {
            Node::Leaf(id) => match tab.notes.get(id) {
                Some(n) => NodeState::Note { path: n.view.read(cx).path().to_string_lossy().into_owned() },
                None => NodeState::Leaf { cwd: tab.panes[id].terminal.read(cx).cwd_path().map(|p| p.to_string_lossy().into_owned()) },
            },
            Node::Split { axis, ratio, a, b, .. } => NodeState::Split {
                axis: if *axis == Axis::Horizontal { SplitAxis::Horizontal } else { SplitAxis::Vertical },
                ratio: *ratio,
                a: Box::new(Self::node_state(a, tab, cx)),
                b: Box::new(Self::node_state(b, tab, cx)),
            },
        }
    }

    /// Estado serializable de la ventana (lo que se guarda en la sesión).
    pub fn snapshot(&self, cx: &App) -> WindowState {
        let tabs = self
            .tabs
            .iter()
            .map(|t| Self::tab_state(t, cx))
            .collect();
        WindowState { bounds: self.bounds, active_tab: self.active, tabs, left_wiki: self.left == LeftView::Wiki }
    }

    /// Publica el estado de la ventana en el almacén de sesión (guardado agrupado, en segundo plano).
    fn save_state(&self, cx: &mut Context<Self>) {
        self.report_panes(cx);
        if session::enabled(cx) && !self.tabs.is_empty() {
            let st = self.snapshot(cx);
            session::update(cx, self.key, Some(st));
        }
    }

    // --- Shell de reserva (F21) ------------------------------------------------------------------

    /// Directorio en el que abriría la próxima pestaña/panel (el de la pestaña activa o `$HOME`).
    fn next_cwd(&self, cx: &App) -> Option<std::path::PathBuf> {
        let home = || std::env::var_os("HOME").map(std::path::PathBuf::from);
        match Settings::get(cx).config.window.new_tab_cwd {
            NewTabCwd::Current => self.terminal().and_then(|t| t.read(cx).cwd_path().map(Into::into)).or_else(home),
            NewTabCwd::Home => home(),
        }
    }

    /// Adopta el shell de reserva si arrancó en el directorio pedido.
    fn take_spare(&mut self, spawn: &SpawnOptions, cx: &App) -> Option<Prewarmed> {
        if !Settings::get(cx).config.terminal.prewarm {
            self.spare = None;
            return None;
        }
        let want = spawn.cwd.clone().or_else(|| std::env::var_os("HOME").map(Into::into));
        if self.spare.as_ref()?.cwd() == want.as_deref() {
            self.spare_hits += 1;
            self.spare.take()
        } else {
            None
        }
    }

    /// Repone la reserva poco después de un cambio (adopción, cambio de cwd o de pestaña). Un único
    /// temporizador de un disparo: en reposo no hay nada pendiente.
    fn schedule_prewarm(&mut self, cx: &mut Context<Self>) {
        if !Settings::get(cx).config.terminal.prewarm {
            self.spare = None;
            self.spare_task = None;
            return;
        }
        self.spare_frames = self.frames(cx);
        self.spare_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(400)).await;
            let _ = this.update(cx, |ws, cx| ws.refresh_spare(cx));
        }));
    }

    fn frames(&self, cx: &App) -> u64 {
        self.terminal().map_or(0, |t| t.read(cx).stats.frames.load(std::sync::atomic::Ordering::Relaxed))
    }

    fn refresh_spare(&mut self, cx: &mut Context<Self>) {
        // Terminal ocupado (≥ 4 frames en 400 ms; el parpadeo del cursor da ~1): lanzar un shell ahora
        // le robaría CPU (medido: +40 % en throughput). Se reintenta cuando haya calma.
        if self.frames(cx).saturating_sub(self.spare_frames) >= 4 {
            return self.schedule_prewarm(cx);
        }
        let want = self.next_cwd(cx);
        if self.spare.as_ref().is_some_and(|p| p.cwd() == want.as_deref()) {
            return;
        }
        let s = Settings::get(cx);
        let mut spawn = self.spawn.clone();
        spawn.cwd = want.or(spawn.cwd);
        self.spare = match TerminalView::prewarm(&self.reactor, &s.terminal, &s.theme, spawn) {
            Ok(p) => Some(p),
            Err(e) => {
                tracing::warn!("no se pudo precalentar un shell: {e}");
                None
            }
        };
    }

    /// Algún panel de la ventana tiene un proceso vivo (para confirmar ⌘Q).
    pub fn any_running(&self, cx: &App) -> bool {
        self.tabs.iter().any(|t| t.any_running(cx))
    }

    /// Terminal de la pestaña activa.
    pub fn terminal(&self) -> Option<&Entity<TerminalView>> {
        self.tabs.get(self.active).map(Tab::terminal)
    }

    /// `(etiqueta, texto)` de la pestaña activa para VoiceOver: el título y las filas visibles del terminal.
    pub fn a11y_snapshot(&self, cx: &App) -> Option<(String, String)> {
        let tab = self.tabs.get(self.active)?;
        let label = t!("a11y-terminal", title = self.tab_title_at(self.active, cx).to_string());
        Some((label, tab.terminal().read(cx).visible_text()))
    }

    pub fn tab_count(&self) -> usize {
        self.tabs.len()
    }

    /// Paneles de la pestaña activa.
    pub fn pane_count(&self) -> usize {
        self.tabs.get(self.active).map_or(0, |t| t.tree.len())
    }

    /// Cuántas veces una pestaña o panel adoptó el shell de reserva.
    pub fn prewarm_hits(&self) -> u32 {
        self.spare_hits
    }

    /// Vista de la barra izquierda: `tabs` o `wiki` (bench y pruebas).
    pub fn left_view(&self) -> &'static str {
        if self.left == LeftView::Wiki { "wiki" } else { "tabs" }
    }

    /// Filas del árbol de la wiki (raíces incluidas; bench y pruebas).
    pub fn wiki_item_count(&self) -> usize {
        self.wiki_item_count_impl()
    }

    /// Abre una nota en la pestaña activa (bench y pruebas).
    pub fn open_note(&mut self, path: std::path::PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.open_note_path(path, false, window, cx);
    }

    /// Bloques de cada nota abierta en la pestaña activa (bench y pruebas).
    pub fn note_block_counts(&self, cx: &App) -> Vec<usize> {
        self.tabs.get(self.active).map(|t| t.notes.values().map(|n| n.view.read(cx).block_count()).collect()).unwrap_or_default()
    }

    /// «Run all» en la primera nota de la pestaña activa (bench y pruebas).
    pub fn bench_run_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(view) = self.tabs.get(self.active).and_then(|t| t.notes.values().next()).map(|n| n.view.clone()) {
            view.update(cx, |v, cx| v.run_all(window, cx));
        }
    }

    /// Estado del «Run all» de la primera nota: `None` si no hay, o el aviso actual (bench y pruebas).
    pub fn bench_run_prompt(&self, cx: &App) -> Option<crate::note::RunPrompt> {
        self.tabs.get(self.active).and_then(|t| t.notes.values().next()).and_then(|n| n.view.read(cx).run_prompt())
    }

    /// Edita la primera nota de la pestaña activa: entra en edición y teclea `text` (bench y pruebas).
    pub fn bench_edit_note(&mut self, text: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = self.tabs.get(self.active).and_then(|t| t.notes.values().next()).map(|n| n.view.clone()) else { return };
        view.update(cx, |v, cx| match text {
            Some(t) => {
                v.set_editing(true, window, cx);
                v.type_text(t, cx);
            }
            None => v.set_editing(false, window, cx),
        });
    }

    /// Cambia la barra izquierda a la wiki o a las pestañas (bench y pruebas).
    pub fn set_left_wiki(&mut self, wiki: bool, window: &mut Window, cx: &mut Context<Self>) {
        if wiki {
            self.show_wiki(window, cx);
        } else {
            self.show_tabs(window, cx);
        }
    }

    /// Sección visible de la barra derecha (`agents`, `ports`) o `None` (bench y pruebas).
    pub fn right_panel(&self) -> Option<&'static str> {
        self.right.map(|p| match p {
            RightPanel::Agents => "agents",
            RightPanel::Ports => "ports",
        })
    }

    /// El panel activo está ampliado (zoom).
    pub fn is_zoomed(&self) -> bool {
        self.tabs.get(self.active).is_some_and(|t| t.zoomed.is_some())
    }

    /// Crea la vista de terminal de un panel (PTY incluido) y engancha sus eventos.
    fn spawn_pane(&mut self, spawn: SpawnOptions, window: &mut Window, cx: &mut Context<Self>) -> std::io::Result<(PaneId, Pane)> {
        let s = Settings::get(cx);
        let (terminal_settings, theme) = (s.terminal.clone(), s.theme.clone());
        let spare = self.take_spare(&spawn, cx);
        let adopted = spare.is_some();
        let terminal = TerminalView::spawn(&self.reactor, terminal_settings, theme, spawn, spare, window, cx)?;
        if adopted {
            self.schedule_prewarm(cx);
        }
        let pane_id = self.next_id;
        self.next_id += 1;
        let born = std::time::Instant::now();
        let title = cx.subscribe_in(&terminal, window, move |ws, _, ev, window, cx| {
            // Un shell que muere nada más nacer (dotfiles rotos) deja el aviso a la vista en vez de cerrarse.
            if matches!(ev, TerminalEvent::Exited) && ws.close_on_exit && born.elapsed() > std::time::Duration::from_secs(1) {
                cx.defer_in(window, move |ws, window, cx| ws.remove_pane(pane_id, window, cx));
                return;
            }
            if let TerminalEvent::SaveBlock { command, output } = ev {
                ws.open_save_dialog(command.clone(), output.clone(), window, cx);
                return;
            }
            if let TerminalEvent::TitleChanged = ev {
                ws.sync_window_title(pane_id, window, cx);
                ws.save_state(cx);
                ws.wiki_sync_roots(cx);
                if ws.spare.as_ref().is_some_and(|p| p.cwd() != ws.next_cwd(cx).as_deref()) {
                    ws.schedule_prewarm(cx);
                }
            }
            cx.notify();
        });
        // El foco (clic o atajo) decide el panel activo: atenúa los demás y recibe los atajos de panel.
        let focus = cx.on_focus_in(&terminal.focus_handle(cx), window, move |ws, _, cx| {
            if let Some(tab) = ws.tabs.iter_mut().find(|t| t.panes.contains_key(&pane_id)) {
                tab.active_pane = pane_id;
                tab.last_terminal = pane_id;
                ws.wiki_sync_roots(cx);
                cx.notify();
            }
        });
        Ok((pane_id, Pane { terminal, _subs: vec![title, focus] }))
    }

    fn add_tab(&mut self, spawn: SpawnOptions, window: &mut Window, cx: &mut Context<Self>) -> std::io::Result<()> {
        let (pane_id, pane) = self.spawn_pane(spawn, window, cx)?;
        let id = self.next_id;
        self.next_id += 1;
        let tab = Tab { id, name: None, tree: PaneTree::new(pane_id), panes: HashMap::from([(pane_id, pane)]), notes: HashMap::new(), active_pane: pane_id, last_terminal: pane_id, last_note: None, zoomed: None };
        // La pestaña nueva se coloca justo después de la activa.
        let at = if self.tabs.is_empty() { 0 } else { self.active + 1 };
        self.tabs.insert(at, tab);
        self.activate(at, window, cx);
        Ok(())
    }

    /// Abre una pestaña (⌘T) en el cwd de la activa o en `$HOME`, según `window.new_tab_cwd`.
    pub fn new_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let cwd = match Settings::get(cx).config.window.new_tab_cwd {
            NewTabCwd::Current => self.terminal().and_then(|t| t.read(cx).cwd_path().map(Into::into)),
            NewTabCwd::Home => None,
        };
        self.open_tab_in(cwd, window, cx);
    }

    fn open_tab_in(&mut self, cwd: Option<std::path::PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let mut spawn = self.spawn.clone();
        spawn.cwd = cwd.or(spawn.cwd);
        if let Err(e) = self.add_tab(spawn, window, cx) {
            tracing::error!("no se pudo abrir la pestaña: {e}");
        }
    }

    fn activate(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(ix) else { return };
        if let Some(prev) = self.tabs.get(self.active).filter(|p| p.id != tab.id) {
            for p in prev.panes.values() {
                p.terminal.update(cx, |t, _| t.release_render_state());
            }
        }
        self.active = ix;
        self.renaming = None;
        self.menu = None;
        self.bar_menu = None;
        window.focus(&tab.active_focus(cx));
        let id = tab.active_pane;
        self.wiki_sync_roots(cx);
        self.sync_window_title(id, window, cx);
        self.save_state(cx);
        if self.spare.as_ref().is_some_and(|p| p.cwd() != self.next_cwd(cx).as_deref()) {
            self.schedule_prewarm(cx);
        }
        cx.notify();
    }

    /// Título de la ventana = el de la pestaña activa, si cambió el panel activo de esa pestaña.
    fn sync_window_title(&self, pane: PaneId, window: &mut Window, cx: &App) {
        if self.tabs.get(self.active).is_some_and(|t| t.active_pane == pane) {
            window.set_window_title(&self.tab_title_at(self.active, cx));
        }
    }

    fn index_of(&self, id: u64) -> Option<usize> {
        self.tabs.iter().position(|t| t.id == id)
    }

    /// Ejecuta `f` ya, o tras confirmar si `running` y la configuración lo pide. Un solo aviso a la vez.
    fn confirm_then(&mut self, running: bool, window: &mut Window, cx: &mut Context<Self>, f: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static) {
        if !(running && Settings::get(cx).config.window.confirm_close_running) {
            return f(self, window, cx);
        }
        let (msg, ok, cancel) = (t!("confirm-close-running"), t!("confirm-ok"), t!("confirm-cancel"));
        let answer = window.prompt(PromptLevel::Warning, &msg, None, &[ok.as_str(), cancel.as_str()], cx);
        cx.spawn_in(window, async move |this, cx| {
            if answer.await == Ok(0) {
                let _ = this.update_in(cx, |ws, window, cx| f(ws, window, cx));
            }
        })
        .detach();
    }

    /// Cierra la pestaña `ix`; pide confirmación si hay un proceso vivo (salvo `force`).
    fn close_tab(&mut self, ix: usize, force: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(ix) else { return };
        if !force {
            let (id, running) = (tab.id, tab.any_running(cx));
            return self.confirm_then(running, window, cx, move |ws, window, cx| {
                if let Some(ix) = ws.index_of(id) {
                    ws.close_tab(ix, true, window, cx);
                }
            });
        }
        self.tabs.remove(ix);
        if self.tabs.is_empty() {
            // Última pestaña: se cierra la ventana (la app sigue viva, como en macOS).
            self.clear_agent_panes(cx);
            session::update(cx, self.key, None);
            window.remove_window();
            return;
        }
        let next = if ix < self.active { self.active - 1 } else { self.active.min(self.tabs.len() - 1) };
        self.activate(next, window, cx);
    }

    /// Cierra la pestaña activa sin confirmar (bench).
    pub fn close_active_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_tab(self.active, true, window, cx);
    }

    fn close_others(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let running = self.tabs.iter().filter(|t| t.id != id).any(|t| t.any_running(cx));
        self.confirm_then(running, window, cx, move |ws, window, cx| {
            let active_id = ws.tabs.iter().find(|t| t.id == id).map(|t| t.id);
            ws.tabs.retain(|t| t.id == id);
            if active_id.is_some() {
                ws.activate(0, window, cx);
            }
        });
    }

    fn duplicate(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.index_of(id) else { return };
        let cwd = self.tabs[ix].terminal().read(cx).cwd_path().map(Into::into);
        let name = self.tabs[ix].name.clone();
        self.active = ix;
        self.open_tab_in(cwd, window, cx);
        if let Some(t) = self.tabs.get_mut(self.active) {
            t.name = name;
        }
    }

    fn goto(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if ix < self.tabs.len() {
            self.activate(ix, window, cx);
        }
    }

    fn step(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let n = self.tabs.len() as isize;
        self.activate((self.active as isize + delta).rem_euclid(n) as usize, window, cx);
    }

    /// Mueve la pestaña `id` a la posición `to` (arrastrar y soltar o `⌘⌥↑/↓`).
    fn move_tab(&mut self, id: u64, to: usize, cx: &mut Context<Self>) {
        let Some(from) = self.index_of(id) else { return };
        let to = to.min(self.tabs.len() - 1);
        if from == to {
            return;
        }
        let active_id = self.tabs[self.active].id;
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        self.active = self.index_of(active_id).unwrap_or(0);
        self.save_state(cx);
        cx.notify();
    }

    fn move_active(&mut self, delta: isize, cx: &mut Context<Self>) {
        let to = self.active as isize + delta;
        if (0..self.tabs.len() as isize).contains(&to) {
            let id = self.tabs[self.active].id;
            self.move_tab(id, to as usize, cx);
        }
    }

    // --- Paneles ---------------------------------------------------------------------------------

    fn split(&mut self, axis: Axis, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(self.active) else { return };
        let (target, cwd) = (tab.active_pane, tab.terminal().read(cx).cwd_path().map(Into::into));
        let mut spawn = self.spawn.clone();
        spawn.cwd = cwd.or(spawn.cwd);
        let (new_id, pane) = match self.spawn_pane(spawn, window, cx) {
            Ok(p) => p,
            Err(e) => return tracing::error!("no se pudo dividir el panel: {e}"),
        };
        let tab = &mut self.tabs[self.active];
        if !tab.tree.split(target, axis, new_id) {
            return;
        }
        tab.panes.insert(new_id, pane);
        tab.active_pane = new_id;
        tab.last_terminal = new_id;
        tab.zoomed = None;
        window.focus(&tab.terminal().focus_handle(cx));
        self.save_state(cx);
        cx.notify();
    }

    /// Cierra el panel activo; si era el único, cierra la pestaña.
    fn close_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(self.active) else { return };
        let (tab_id, pane_id) = (tab.id, tab.active_pane);
        // Una nota se cierra sin más (la pestaña siempre conserva su terminal).
        if tab.notes.contains_key(&pane_id) {
            return self.remove_pane(pane_id, window, cx);
        }
        // El último terminal de la pestaña cierra la pestaña (las notas se van con ella).
        if tab.panes.len() <= 1 {
            return self.close_tab(self.active, false, window, cx);
        }
        let running = tab.terminal().read(cx).has_running_process();
        self.confirm_then(running, window, cx, move |ws, window, cx| {
            if ws.index_of(tab_id).is_some() {
                ws.remove_pane(pane_id, window, cx);
            }
        });
    }

    /// Quita un panel sin confirmar (su proceso ya terminó o el usuario confirmó); si era el único, cierra la pestaña.
    fn remove_pane(&mut self, pane_id: PaneId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.tabs.iter().position(|t| t.panes.contains_key(&pane_id) || t.notes.contains_key(&pane_id)) else { return };
        let tab = &mut self.tabs[ix];
        let is_note = tab.notes.contains_key(&pane_id);
        if tab.tree.len() <= 1 || (!is_note && tab.panes.len() <= 1) {
            return self.close_tab(ix, true, window, cx);
        }
        let Some(next) = tab.tree.close(pane_id) else { return };
        tab.panes.remove(&pane_id);
        tab.notes.remove(&pane_id);
        if tab.active_pane == pane_id {
            tab.active_pane = next;
        }
        if tab.last_terminal == pane_id {
            tab.last_terminal = if tab.panes.contains_key(&next) { next } else { tab.tree.leaves().into_iter().find(|l| tab.panes.contains_key(l)).unwrap_or(next) };
        }
        if tab.last_note == Some(pane_id) {
            tab.last_note = tab.tree.leaves().into_iter().find(|l| tab.notes.contains_key(l));
        }
        if tab.zoomed == Some(pane_id) {
            tab.zoomed = None;
        }
        if ix == self.active {
            window.focus(&self.tabs[ix].active_focus(cx));
        }
        self.save_state(cx);
        cx.notify();
    }

    fn focus_dir(&mut self, dir: Dir, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get_mut(self.active) else { return };
        // ⌘⌥↑/↓ también mueve pestañas: con un solo panel se interpreta así.
        if tab.tree.len() == 1 {
            match dir {
                Dir::Up => self.move_active(-1, cx),
                Dir::Down => self.move_active(1, cx),
                _ => {}
            }
            return;
        }
        if let Some(next) = tab.tree.neighbor(tab.active_pane, dir) {
            tab.active_pane = next;
            tab.zoomed = tab.zoomed.map(|_| next);
            if tab.panes.contains_key(&next) {
                tab.last_terminal = next;
            }
            window.focus(&tab.active_focus(cx));
            cx.notify();
        }
    }

    fn resize_dir(&mut self, dir: Dir, cx: &mut Context<Self>) {
        if self.tabs.get_mut(self.active).is_some_and(|t| t.tree.resize(t.active_pane, dir, RESIZE_STEP)) {
            self.save_state(cx);
            cx.notify();
        }
    }

    fn toggle_zoom(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.tabs.get_mut(self.active).filter(|t| t.tree.len() > 1) {
            tab.zoomed = if tab.zoomed.is_some() { None } else { Some(tab.active_pane) };
            cx.notify();
        }
    }

    fn pane_area(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let Some(tab) = self.tabs.get(self.active) else { return div().into_any_element() };
        let s = Settings::get(cx);
        let (th, dim) = (s.theme.clone(), s.config.terminal.dim_inactive_panes && tab.tree.len() > 1);
        match tab.zoomed.filter(|z| tab.panes.contains_key(z)) {
            Some(z) => self.pane_view(tab, z, &th, false, cx),
            None => self.node_view(tab, &tab.tree.root, &th, dim, cx),
        }
    }

    fn pane_view(&self, tab: &Tab, id: PaneId, th: &bt_config::theme::Theme, dim: bool, _: &mut Context<Self>) -> gpui::AnyElement {
        let inactive = dim && tab.active_pane != id;
        div()
            .size_full()
            .relative()
            .overflow_hidden()
            .child(match tab.notes.get(&id) {
                Some(n) => n.view.clone().into_any_element(),
                None => tab.panes[&id].terminal.clone().into_any_element(),
            })
            // Atenuación 70 %: velo del color de fondo sobre los paneles sin foco (no captura el ratón).
            .when(inactive, |d| d.child(div().absolute().top_0().left_0().size_full().bg(tint(th.bg, 0.3))))
            .into_any_element()
    }

    fn node_view(&self, tab: &Tab, node: &Node, th: &bt_config::theme::Theme, dim: bool, cx: &mut Context<Self>) -> gpui::AnyElement {
        let (split, axis, ratio, a, b) = match node {
            Node::Leaf(id) => return self.pane_view(tab, *id, th, dim, cx),
            Node::Split { id, axis, ratio, a, b } => (*id, *axis, *ratio, a, b),
        };
        let (first, second) = (self.node_view(tab, a, th, dim, cx), self.node_view(tab, b, th, dim, cx));
        let horizontal = axis == Axis::Horizontal;
        let line = th.border;
        let divider = div()
            .id(("divider", split as usize))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .when(horizontal, |d| d.w(px(5.)).h_full().cursor_col_resize())
            .when(!horizontal, |d| d.h(px(5.)).w_full().flex_col().cursor_row_resize())
            .child(div().when(horizontal, |d| d.w(px(1.)).h_full()).when(!horizontal, |d| d.h(px(1.)).w_full()).bg(rgb(line)))
            .on_drag(DividerDrag { split, axis }, |d, _, _, cx| cx.new(|_| d.clone()))
            // Doble clic: reparte a partes iguales.
            .on_mouse_down(MouseButton::Left, cx.listener(move |ws, ev: &gpui::MouseDownEvent, _, cx| {
                if let (2, Some(t)) = (ev.click_count, ws.tabs.get_mut(ws.active)) {
                    t.tree.equalize(split);
                    ws.save_state(cx);
                    cx.notify();
                }
            }));
        div()
            .id(("split", split as usize))
            .size_full()
            .flex()
            .when(!horizontal, |d| d.flex_col())
            .on_drag_move(cx.listener(move |ws, ev: &gpui::DragMoveEvent<DividerDrag>, _, cx| {
                let drag = ev.drag(cx);
                if drag.split != split {
                    return;
                }
                let (pos, b) = (ev.event.position, ev.bounds);
                let r = if drag.axis == Axis::Horizontal { (pos.x - b.left()) / b.size.width } else { (pos.y - b.top()) / b.size.height };
                if let Some(t) = ws.tabs.get_mut(ws.active) {
                    t.tree.set_ratio(split, r);
                    ws.save_state(cx);
                    cx.notify();
                }
            }))
            .child(div().when(horizontal, |d| d.w(gpui::relative(ratio)).h_full()).when(!horizontal, |d| d.h(gpui::relative(ratio)).w_full()).min_w_0().min_h_0().child(first))
            .child(divider)
            .child(div().flex_1().min_w_0().min_h_0().child(second))
            .into_any_element()
    }

    fn start_rename(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.index_of(id) else { return };
        self.menu = None;
        let current = self.tab_title_at(ix, cx);
        let input = cx.new(|cx| {
            let mut i = TextInput::new("", cx);
            i.set_text(&current, cx);
            i
        });
        let sub = cx.subscribe_in(&input, window, move |ws, _, ev: &InputEvent, window, cx| {
            if matches!(ev, InputEvent::Changed) {
                return;
            }
            if let (InputEvent::Submit(text), Some(ix)) = (ev, ws.index_of(id)) {
                let text = text.trim();
                ws.tabs[ix].name = (!text.is_empty()).then(|| SharedString::from(text.to_owned()));
            }
            ws.renaming = None;
            if let Some(t) = ws.terminal() {
                window.focus(&t.focus_handle(cx));
            }
            let pane = ws.tabs.get(ws.active).map(|t| t.active_pane);
            if let Some(pane) = pane {
                ws.sync_window_title(pane, window, cx);
            }
            ws.save_state(cx);
            cx.notify();
        });
        window.focus(&input.focus_handle(cx));
        self.renaming = Some((id, input, sub));
        cx.notify();
    }

    /// La configuración, el tema o el idioma cambiaron: se aplica sin reiniciar nada.
    fn settings_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let s = Settings::get(cx);
        window_background(window, s);
        let (terminal_settings, theme) = (s.terminal.clone(), s.theme.clone());
        // La reserva se creó con la configuración y el tema anteriores: se descarta y se repone.
        self.spare = None;
        self.schedule_prewarm(cx);
        for pane in self.tabs.iter().flat_map(|t| t.panes.values()) {
            let (ts, th) = (terminal_settings.clone(), theme.clone());
            pane.terminal.update(cx, |t, cx| t.apply_settings(ts, th, window, cx));
        }
        self.configure_agents(cx);
        self.show_toast_if_new(cx);
        cx.notify();
    }

    fn show_toast_if_new(&mut self, cx: &mut Context<Self>) {
        let Some(toast) = Settings::get(cx).toast.clone() else { return };
        if toast.id == self.toast_seen {
            return;
        }
        self.toast_seen = toast.id;
        self.show_toast(toast.message, cx);
    }

    /// Muestra un aviso abajo a la derecha (se apilan; cada uno caduca solo a los 3 s).
    pub(crate) fn show_toast(&mut self, message: SharedString, cx: &mut Context<Self>) {
        self.toasts.push(&message, std::time::Instant::now());
        // Un temporizador de un disparo por aviso: no mantiene frames vivos en reposo.
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(crate::toasts::LIFETIME + Duration::from_millis(50)).await;
            let _ = this.update(cx, |ws, cx| {
                if ws.toasts.expire(std::time::Instant::now()) {
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// Título de la pestaña: el del usuario, el de la sesión (OSC 0/2) o el proceso en primer plano.
    fn tab_title_at(&self, ix: usize, cx: &App) -> SharedString {
        let Some(tab) = self.tabs.get(ix) else { return t!("app-name").into() };
        if let Some(n) = &tab.name {
            return n.clone();
        }
        let t = tab.terminal().read(cx);
        [t.title(), t.process_name()].into_iter().find(|s| !s.is_empty()).cloned().unwrap_or_else(|| t!("tab-default-title").into())
    }

    fn titlebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let s = Settings::get(cx);
        let (th, o) = (s.theme.clone(), s.config.appearance.background_opacity);
        let (muted, fg, hover, accent) = (th.muted, th.fg, th.surface_hover, th.accent);
        let icon = |id: &'static str, glyph: &'static str, on: bool| {
            div()
                .id(id)
                .px_2()
                .rounded_sm()
                .text_size(px(14.))
                .text_color(rgb(if on { accent } else { muted }))
                .cursor_pointer()
                .hover(move |d| d.bg(rgb(hover)).text_color(rgb(fg)))
                // El clic no debe arrastrar la ventana.
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(glyph)
        };
        let right = self.right;
        div()
            .id("titlebar")
            .relative()
            .h(px(TITLEBAR_HEIGHT))
            .flex_none()
            .w_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(tint(th.surface, o))
            .border_b_1()
            .border_color(rgb(th.border))
            .text_size(px(12.))
            .text_color(rgb(th.muted))
            .on_mouse_down(MouseButton::Left, |ev, window, _| {
                if ev.click_count == 2 {
                    window.titlebar_double_click();
                } else {
                    window.start_window_move();
                }
            })
            .child(self.tab_title_at(self.active, cx))
            .child(
                div()
                    .absolute()
                    .right_2()
                    .flex()
                    .items_center()
                    .child(icon("tb-activity", "∿", self.activity.is_some()).on_click(cx.listener(|ws, _, _, cx| ws.toggle_activity(cx))))
                    .child(icon("tb-agents", "◉", right == Some(RightPanel::Agents)).on_click(cx.listener(|ws, _, window, cx| ws.toggle_right(RightPanel::Agents, window, cx))))
                    .child(icon("tb-ports", "⇄", right == Some(RightPanel::Ports)).on_click(cx.listener(|ws, _, window, cx| ws.toggle_right(RightPanel::Ports, window, cx)))),
            )
    }

    fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let s = Settings::get(cx);
        let (th, o) = (s.theme.clone(), s.config.appearance.background_opacity);
        let width = layout::width(cx, Side::Left);
        let rows: Vec<_> = (0..self.tabs.len()).map(|ix| self.tab_row(ix, &th, cx)).collect();
        div()
            .w(px(width))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .bg(tint(th.surface, o))
            .child(self.left_header(cx))
            .child(match self.left {
                LeftView::Tabs => div()
                    .id("tab-list")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|ws, ev: &gpui::MouseDownEvent, _, cx| {
                            ws.menu = None;
                            ws.bar_menu = Some(ev.position);
                            cx.notify();
                        }),
                    )
                    .children(rows)
                    .into_any_element(),
                LeftView::Wiki => self.wiki_panel(cx),
            })
    }

    /// Asa para ensanchar una barra lateral con el ratón; hace también de borde. Doble clic: vuelve a
    /// la anchura del config.
    fn sidebar_handle(&self, side: Side, cx: &mut Context<Self>) -> gpui::AnyElement {
        let s = Settings::get(cx);
        let (th, o) = (&s.theme, s.config.appearance.background_opacity);
        let (surface, line, accent) = (tint(th.surface, o), th.border, th.accent);
        div()
            .id(match side {
                Side::Left => "sidebar-handle-left",
                Side::Right => "sidebar-handle-right",
            })
            .flex_none()
            .w(px(4.))
            .h_full()
            .bg(surface)
            .cursor_col_resize()
            .when(side == Side::Left, |d| d.border_r_1())
            .when(side == Side::Right, |d| d.border_l_1())
            .border_color(rgb(line))
            .hover(move |d| d.border_color(rgb(accent)))
            .on_drag(SidebarDrag(side), |d, _, _, cx| cx.new(|_| d.clone()))
            .on_mouse_down(MouseButton::Left, cx.listener(move |_, ev: &gpui::MouseDownEvent, _, cx| {
                if ev.click_count == 2 {
                    layout::set_width(cx, side, None);
                    cx.notify();
                }
            }))
            .into_any_element()
    }

    fn drag_sidebar(&mut self, ev: &gpui::DragMoveEvent<SidebarDrag>, cx: &mut Context<Self>) {
        let side = ev.drag(cx).0;
        let (x, b) = (f32::from(ev.event.position.x), ev.bounds);
        let (left, right) = (f32::from(b.left()), f32::from(b.right()));
        // Lo que ocupa la barra del otro lado (con su asa): la zona de paneles no baja de un mínimo.
        let other = match side {
            Side::Left => self.right.map(|_| layout::width(cx, Side::Right) + 4.),
            Side::Right => self.sidebar.then(|| layout::width(cx, Side::Left) + 4.),
        }
        .unwrap_or(0.);
        let room = (right - left - other - MIN_PANE_AREA - 4.).max(0.);
        let w = match side {
            Side::Left => x - left,
            Side::Right => right - x,
        };
        let cur = layout::width(cx, side);
        layout::set_width(cx, side, Some(w.min(room)));
        if layout::width(cx, side) != cur {
            cx.notify();
        }
    }

    fn tab_row(&self, ix: usize, th: &bt_config::theme::Theme, cx: &mut Context<Self>) -> gpui::AnyElement {
        let tab = &self.tabs[ix];
        let (id, active) = (tab.id, ix == self.active);
        let title = self.tab_title_at(ix, cx);
        let sub = tab.terminal().read(cx).subtitle();
        let group: SharedString = format!("tab-{id}").into();
        let (hover, fg, muted, accent) = (th.surface_hover, th.fg, th.muted, th.accent);
        let label = match &self.renaming {
            Some((rid, input, _)) if *rid == id => div().flex_1().min_w_0().child(input.clone()).into_any_element(),
            _ => div()
                .flex_1()
                .min_w_0()
                .child(div().text_size(px(13.)).text_color(rgb(fg)).truncate().child(title.clone()))
                .when(!sub.is_empty(), |d| d.child(div().text_size(px(11.)).text_color(rgb(muted)).truncate().child(sub)))
                .into_any_element(),
        };
        div()
            .id(("tab", id as usize))
            .group(group.clone())
            .mx_2()
            .px_2()
            .py_1()
            .rounded_md()
            .flex()
            .items_center()
            .gap_1()
            .cursor_pointer()
            .when(active, |d| d.bg(rgb(hover)))
            .hover(move |d| d.bg(rgb(hover)))
            .drag_over::<DragTab>(move |d, _, _, _| d.border_t_2().border_color(rgb(accent)))
            .on_drag(DragTab { id, title: title.clone() }, |d, _, _, cx| cx.new(|_| d.clone()))
            .on_drop(cx.listener(move |ws, d: &DragTab, _, cx| {
                if let Some(to) = ws.index_of(id) {
                    ws.move_tab(d.id, to, cx);
                }
            }))
            .on_click(cx.listener(move |ws, _, window, cx| {
                if let Some(ix) = ws.index_of(id) {
                    ws.activate(ix, window, cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |ws, ev: &gpui::MouseDownEvent, _, cx| {
                    // El fondo de la barra tiene su propio menú: este no debe llegar a él.
                    cx.stop_propagation();
                    ws.bar_menu = None;
                    ws.menu = Some((id, ev.position));
                    cx.notify();
                }),
            )
            .child(label)
            .child(
                div()
                    .id(("tab-close", id as usize))
                    .flex_none()
                    .px_1()
                    .rounded_sm()
                    .text_size(px(12.))
                    .text_color(rgb(muted))
                    .invisible()
                    .group_hover(group, |d| d.visible())
                    .hover(move |d| d.text_color(rgb(fg)))
                    .on_click(cx.listener(move |ws, _, window, cx| {
                        cx.stop_propagation();
                        if let Some(ix) = ws.index_of(id) {
                            ws.close_tab(ix, false, window, cx);
                        }
                    }))
                    .child("×"),
            )
            .into_any_element()
    }

    /// Menú contextual de una pestaña (clic derecho): fondo transparente que lo cierra al pulsar fuera.
    fn context_menu(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let (id, pos) = self.menu?;
        let th = Settings::get(cx).theme.clone();
        let item = |key: &'static str, label: String, f: fn(&mut Workspace, u64, &mut Window, &mut Context<Workspace>)| {
            div()
                .id(key)
                .px_3()
                .py_1()
                .text_size(px(12.))
                .text_color(rgb(th.fg))
                .cursor_pointer()
                .hover(|d| d.bg(rgb(th.surface_hover)))
                .on_click(cx.listener(move |ws, _, window, cx| {
                    ws.menu = None;
                    f(ws, id, window, cx);
                    cx.notify();
                }))
                .child(label)
        };
        Some(
            div()
                .id("menu-backdrop")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .occlude()
                .on_mouse_down(MouseButton::Left, cx.listener(|ws, _, _, cx| {
                    ws.menu = None;
                    cx.notify();
                }))
                .on_mouse_down(MouseButton::Right, cx.listener(|ws, _, _, cx| {
                    ws.menu = None;
                    cx.notify();
                }))
                .child(
                    div()
                        .absolute()
                        .left(pos.x)
                        .top(pos.y)
                        .min_w(px(180.))
                        .py_1()
                        .rounded_md()
                        .bg(rgb(th.surface))
                        .border_1()
                        .border_color(rgb(th.border))
                        // Pulsar dentro del menú no debe llegar al fondo, que lo cierra antes de que el clic termine.
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                        .child(item("m-rename", t!("tab-rename"), |ws, id, w, cx| ws.start_rename(id, w, cx)))
                        .child(item("m-dup", t!("tab-duplicate"), |ws, id, w, cx| ws.duplicate(id, w, cx)))
                        .child(item("m-save-session", t!("session-save"), |ws, id, w, cx| ws.open_session_dialog(id, w, cx)))
                        .child(item("m-close", t!("tab-close"), |ws, id, w, cx| {
                            if let Some(ix) = ws.index_of(id) {
                                ws.close_tab(ix, false, w, cx);
                            }
                        }))
                        .child(item("m-others", t!("tab-close-others"), |ws, id, w, cx| ws.close_others(id, w, cx))),
                ),
        )
    }

    fn toast_view(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        if self.toasts.is_empty() {
            return None;
        }
        let th = Settings::get(cx).theme.clone();
        let items: Vec<gpui::AnyElement> = self
            .toasts
            .items()
            .iter()
            .map(|t| {
                let id = t.id;
                div()
                    .id(("toast", id as usize))
                    .max_w(px(420.))
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .bg(rgb(th.surface))
                    .border_1()
                    .border_color(rgb(th.warning))
                    .text_size(px(12.))
                    .text_color(rgb(th.fg))
                    .cursor_pointer()
                    .on_click(cx.listener(move |ws, _, _, cx| {
                        ws.toasts.dismiss(id);
                        cx.notify();
                    }))
                    .child(t.message.clone())
                    .into_any_element()
            })
            .collect();
        Some(div().absolute().right_3().bottom_3().flex().flex_col().gap_2().items_end().children(items))
    }
}

impl Focusable for Workspace {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Workspace {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = Settings::get(cx);
        let (th, o) = (s.theme.clone(), s.config.appearance.background_opacity);
        div()
            .track_focus(&self.focus)
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(tint(th.bg, o))
            .text_color(rgb(th.fg))
            .on_action(cx.listener(|ws, _: &ToggleSidebar, _, cx| {
                ws.sidebar = !ws.sidebar;
                cx.notify();
            }))
            // Una sola pestaña y un panel: cerrar el panel cierra la ventana (y la app).
            .on_action(cx.listener(|ws, _: &ToggleAgents, window, cx| ws.toggle_right(RightPanel::Agents, window, cx)))
            .on_action(cx.listener(|ws, _: &ToggleWiki, window, cx| ws.toggle_wiki(window, cx)))
            .on_action(cx.listener(|ws, _: &PanelTabs, window, cx| ws.panel_left(LeftView::Tabs, window, cx)))
            .on_action(cx.listener(|ws, _: &PanelWiki, window, cx| ws.panel_left(LeftView::Wiki, window, cx)))
            .on_action(cx.listener(|ws, _: &PanelPorts, window, cx| ws.panel_right(RightPanel::Ports, window, cx)))
            .on_action(cx.listener(|ws, _: &PanelAgents, window, cx| ws.panel_right(RightPanel::Agents, window, cx)))
            .on_action(cx.listener(|ws, _: &WikiNewNote, window, cx| ws.wiki_new(false, window, cx)))
            .on_action(cx.listener(|ws, _: &WikiNewFolder, window, cx| ws.wiki_new(true, window, cx)))
            .on_action(cx.listener(|ws, _: &WikiOpen, window, cx| ws.open_quick(false, window, cx)))
            .on_action(cx.listener(|ws, _: &WikiSearch, window, cx| ws.open_quick(true, window, cx)))
            .on_action(cx.listener(|ws, _: &OpenPalette, window, cx| ws.open_palette(window, cx)))
            .on_action(cx.listener(|ws, _: &ToggleActivity, _, cx| ws.toggle_activity(cx)))
            .on_action(cx.listener(|ws, _: &TogglePorts, window, cx| ws.toggle_right(RightPanel::Ports, window, cx)))
            .on_action(cx.listener(|ws, _: &JumpWaiting, _, cx| ws.jump_waiting(cx)))
            .on_action(cx.listener(|ws, _: &AgentsInstall, window, cx| ws.integrations(true, window, cx)))
            .on_action(cx.listener(|ws, _: &AgentsUninstall, window, cx| ws.integrations(false, window, cx)))
            .on_action(cx.listener(|ws, _: &NewTab, window, cx| ws.new_tab(window, cx)))
            .on_action(cx.listener(|ws, _: &SaveSession, window, cx| {
                if let Some(id) = ws.tabs.get(ws.active).map(|t| t.id) {
                    ws.open_session_dialog(id, window, cx);
                }
            }))
            .on_action(cx.listener(|ws, a: &crate::saved_sessions::LoadSession, window, cx| ws.load_session(&a.name, window, cx)))
            .on_action(cx.listener(|ws, a: &crate::saved_sessions::DeleteSession, window, cx| ws.delete_session(&a.name, window, cx)))
            // ⌘W cierra el panel activo (y la pestaña si era el último).
            .on_action(cx.listener(|ws, _: &ClosePane, window, cx| ws.close_pane(window, cx)))
            .on_action(cx.listener(|ws, _: &SplitRight, window, cx| ws.split(Axis::Horizontal, window, cx)))
            .on_action(cx.listener(|ws, _: &SplitDown, window, cx| ws.split(Axis::Vertical, window, cx)))
            .on_action(cx.listener(|ws, _: &FocusPaneLeft, window, cx| ws.focus_dir(Dir::Left, window, cx)))
            .on_action(cx.listener(|ws, _: &FocusPaneRight, window, cx| ws.focus_dir(Dir::Right, window, cx)))
            .on_action(cx.listener(|ws, _: &FocusPaneUp, window, cx| ws.focus_dir(Dir::Up, window, cx)))
            .on_action(cx.listener(|ws, _: &FocusPaneDown, window, cx| ws.focus_dir(Dir::Down, window, cx)))
            .on_action(cx.listener(|ws, _: &ResizePaneLeft, _, cx| ws.resize_dir(Dir::Left, cx)))
            .on_action(cx.listener(|ws, _: &ResizePaneRight, _, cx| ws.resize_dir(Dir::Right, cx)))
            .on_action(cx.listener(|ws, _: &ResizePaneUp, _, cx| ws.resize_dir(Dir::Up, cx)))
            .on_action(cx.listener(|ws, _: &ResizePaneDown, _, cx| ws.resize_dir(Dir::Down, cx)))
            .on_action(cx.listener(|ws, _: &ZoomPane, _, cx| ws.toggle_zoom(cx)))
            .on_action(cx.listener(|ws, _: &CloseTab, window, cx| ws.close_tab(ws.active, false, window, cx)))
            .on_action(cx.listener(|ws, _: &CloseOtherTabs, window, cx| {
                if let Some(id) = ws.tabs.get(ws.active).map(|t| t.id) {
                    ws.close_others(id, window, cx)
                }
            }))
            .on_action(cx.listener(|ws, _: &NextTab, window, cx| ws.step(1, window, cx)))
            .on_action(cx.listener(|ws, _: &PrevTab, window, cx| ws.step(-1, window, cx)))
            .on_action(cx.listener(|ws, _: &MoveTabUp, _, cx| ws.move_active(-1, cx)))
            .on_action(cx.listener(|ws, _: &MoveTabDown, _, cx| ws.move_active(1, cx)))
            .on_action(cx.listener(|ws, _: &GotoTab1, w, cx| ws.goto(0, w, cx)))
            .on_action(cx.listener(|ws, _: &GotoTab2, w, cx| ws.goto(1, w, cx)))
            .on_action(cx.listener(|ws, _: &GotoTab3, w, cx| ws.goto(2, w, cx)))
            .on_action(cx.listener(|ws, _: &GotoTab4, w, cx| ws.goto(3, w, cx)))
            .on_action(cx.listener(|ws, _: &GotoTab5, w, cx| ws.goto(4, w, cx)))
            .on_action(cx.listener(|ws, _: &GotoTab6, w, cx| ws.goto(5, w, cx)))
            .on_action(cx.listener(|ws, _: &GotoTab7, w, cx| ws.goto(6, w, cx)))
            .on_action(cx.listener(|ws, _: &GotoTab8, w, cx| ws.goto(7, w, cx)))
            // ⌘9 va a la última pestaña (como en los navegadores).
            .on_action(cx.listener(|ws, _: &GotoTab9, w, cx| ws.goto(ws.tabs.len().saturating_sub(1), w, cx)))
            .on_action(cx.listener(|_, _: &FontIncrease, _, cx| settings::adjust_font(cx, FontAdjust::Increase)))
            .on_action(cx.listener(|_, _: &FontDecrease, _, cx| settings::adjust_font(cx, FontAdjust::Decrease)))
            .on_action(cx.listener(|_, _: &FontReset, _, cx| settings::adjust_font(cx, FontAdjust::Reset)))
            .child(self.titlebar(cx))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .id("main-row")
                    .on_drag_move(cx.listener(|ws, ev: &gpui::DragMoveEvent<SidebarDrag>, _, cx| ws.drag_sidebar(ev, cx)))
                    .when(self.sidebar, |d| d.child(self.sidebar(cx)).child(self.sidebar_handle(Side::Left, cx)))
                    .child(div().flex_1().min_w_0().h_full().child(self.pane_area(cx)))
                    .when_some(self.right_bar(cx), |d, bar| d.child(self.sidebar_handle(Side::Right, cx)).child(bar)),
            )
            .children(self.context_menu(cx))
            .children(self.bar_menu_view(cx))
            .children(self.wiki_menu(cx))
            .children(self.activity_popover(cx))
            .children(self.quick_view(cx))
            .children(self.save_dialog_view(cx))
            .children(self.session_dialog_view(cx))
            .children(self.toast_view(cx))
    }
}
