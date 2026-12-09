//! Barra izquierda: vista de Wiki (§3.7), el árbol de notas global y de proyecto. Vive como
//! submódulo de `workspace` para usar sus campos privados.
//!
//! Rendimiento: el árbol se lee en el pool de fondo; el watcher de FSEvents (un hilo, 0 CPU en
//! reposo) avisa con las rutas y se agrupan las ráfagas 30 ms antes de releer. Sin temporizadores
//! periódicos.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use super::*;
use bt_config::watch::ConfigWatcher;
use bt_wiki::roots::{self, Root, RootKind};
use bt_wiki::tree::{self, Entry, Kind};
use bt_wiki::ops;
use gpui::{AnyElement, KeyDownEvent};

/// Qué muestra la barra izquierda.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LeftView {
    Tabs,
    Wiki,
}

/// Nota o carpeta arrastrada en el árbol (también hace de vista del fantasma).
#[derive(Clone)]
struct DragWiki {
    path: PathBuf,
    title: SharedString,
}

impl Render for DragWiki {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let th = &Settings::get(cx).theme;
        div().px_2().py_1().rounded_md().bg(rgb(th.surface_hover)).border_1().border_color(rgb(th.accent)).text_size(px(13.)).text_color(rgb(th.fg)).child(self.title.clone())
    }
}

enum EditKind {
    NewNote(PathBuf),
    NewFolder(PathBuf),
    Rename(PathBuf),
}

/// Campo de texto en curso (nombre de una nota o carpeta nueva, o renombrado).
struct Edit {
    kind: EditKind,
    input: Entity<TextInput>,
    _sub: Subscription,
}

/// Fila visible del árbol.
#[derive(Clone)]
enum Item {
    Root { dir: PathBuf, title: String, expanded: bool },
    Entry { depth: usize, path: PathBuf, name: String, dir: bool, expanded: bool },
}

impl Item {
    fn path(&self) -> &Path {
        match self {
            Item::Root { dir, .. } => dir,
            Item::Entry { path, .. } => path,
        }
    }

    fn is_dir(&self) -> bool {
        matches!(self, Item::Root { .. } | Item::Entry { dir: true, .. })
    }

    fn expanded(&self) -> bool {
        match self {
            Item::Root { expanded, .. } | Item::Entry { expanded, .. } => *expanded,
        }
    }
}

pub(super) struct WikiState {
    roots: Vec<Root>,
    trees: Vec<Vec<Entry>>,
    collapsed: HashSet<PathBuf>,
    sel: Option<PathBuf>,
    focus: FocusHandle,
    edit: Option<Edit>,
    /// Menú contextual: ruta de destino y posición del clic.
    menu: Option<(PathBuf, Point<Pixels>)>,
    /// cwd con el que se calcularon las raíces (para no repetir el trabajo).
    cwd: Option<PathBuf>,
    /// Se abrió la vista de Wiki alguna vez: solo entonces se lee el disco y se vigila.
    pub(super) loaded: bool,
    /// Índice de notas (wikilinks, ⌘P, ⌘⇧F): `None` hasta que hace falta o si cambian las raíces.
    index: Option<bt_wiki::index::Index>,
    scanning: bool,
    rescan_again: bool,
    watchers: Vec<ConfigWatcher>,
    watch_task: Option<Task<()>>,
}

impl WikiState {
    pub(super) fn new(cx: &mut App) -> Self {
        Self {
            roots: Vec::new(),
            trees: Vec::new(),
            collapsed: HashSet::new(),
            sel: None,
            focus: cx.focus_handle(),
            edit: None,
            menu: None,
            cwd: None,
            loaded: false,
            index: None,
            scanning: false,
            rescan_again: false,
            watchers: Vec::new(),
            watch_task: None,
        }
    }
}

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

fn display_name(e: &Entry) -> String {
    match e.kind {
        Kind::Dir => e.name.clone(),
        Kind::Note => e.name.strip_suffix(".md").or_else(|| e.name.strip_suffix(".MD")).unwrap_or(&e.name).to_owned(),
    }
}

impl Workspace {
    // --- Raíces, lectura y vigilancia ------------------------------------------------------------

    /// Raíces según la configuración y el cwd del panel activo: proyecto (si existe) y global.
    fn compute_wiki_roots(&self, cx: &App) -> Vec<Root> {
        let cfg = &Settings::get(cx).config.wiki;
        let home = home();
        let mut out = Vec::new();
        if let Some(cwd) = self.terminal().and_then(|t| t.read(cx).cwd_path()) {
            out.extend(roots::find_project(cwd, home.as_deref(), &cfg.project_dir));
        }
        if let Some(g) = cfg.global_root(home.as_deref())
            && !out.iter().any(|r| r.dir == g)
        {
            out.push(roots::global(g));
        }
        out
    }

    /// Vuelve a calcular las raíces; si cambiaron, relee el árbol y reinicia la vigilancia.
    pub(super) fn wiki_sync_roots(&mut self, cx: &mut Context<Self>) {
        if !self.wiki.loaded {
            return;
        }
        let cwd = self.terminal().and_then(|t| t.read(cx).cwd_path().map(Path::to_path_buf));
        if cwd == self.wiki.cwd && !self.wiki.roots.is_empty() {
            return;
        }
        self.wiki.cwd = cwd;
        let roots = self.compute_wiki_roots(cx);
        let same = roots.len() == self.wiki.roots.len() && roots.iter().zip(&self.wiki.roots).all(|(a, b)| a.dir == b.dir);
        if same {
            return;
        }
        self.wiki.roots = roots;
        self.wiki.index = None;
        self.wiki_restart_watch(cx);
        self.wiki_rescan(cx);
        cx.notify();
    }

    /// Tras crear algo: si la carpeta de la wiki no existía no estaba vigilada, así que se vuelve
    /// a vigilar y se relee el árbol (y se selecciona lo nuevo).
    pub(super) fn wiki_created(&mut self, path: &Path, cx: &mut Context<Self>) {
        self.wiki.sel = Some(path.to_path_buf());
        self.wiki.index = None;
        self.wiki_restart_watch(cx);
        self.wiki_rescan(cx);
    }

    fn wiki_restart_watch(&mut self, cx: &mut Context<Self>) {
        self.wiki.watchers.clear();
        self.wiki.watch_task = None;
        let (tx, mut rx) = futures::channel::mpsc::unbounded::<Vec<PathBuf>>();
        for r in &self.wiki.roots {
            if !r.dir.is_dir() {
                continue;
            }
            let tx = tx.clone();
            match bt_config::watch::watch_paths(&r.dir, move |p| {
                let _ = tx.unbounded_send(p);
            }) {
                Ok(w) => self.wiki.watchers.push(w),
                Err(e) => tracing::warn!("no se pudo vigilar {}: {e}", r.dir.display()),
            }
        }
        if self.wiki.watchers.is_empty() {
            return;
        }
        self.wiki.watch_task = Some(cx.spawn(async move |this, cx| {
            use futures::StreamExt;
            while let Some(mut paths) = rx.next().await {
                // Las ráfagas (guardado atómico, git checkout) se agrupan antes de releer.
                cx.background_executor().timer(Duration::from_millis(30)).await;
                while let Ok(more) = rx.try_recv() {
                    paths.extend(more);
                }
                if this.update(cx, |ws, cx| ws.wiki_changed(paths, cx)).is_err() {
                    break;
                }
            }
        }));
    }

    /// Cambios en disco (de la propia app o de fuera): se relee el árbol.
    fn wiki_changed(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        self.notes_changed(&paths, cx);
        self.wiki_rescan(cx);
    }

    /// Relee el árbol de todas las raíces en el pool de fondo; los cambios que llegan mientras
    /// se lee se atienden con una sola lectura más.
    fn wiki_rescan(&mut self, cx: &mut Context<Self>) {
        if self.wiki.scanning {
            self.wiki.rescan_again = true;
            return;
        }
        self.wiki.scanning = true;
        let dirs: Vec<PathBuf> = self.wiki.roots.iter().map(|r| r.dir.clone()).collect();
        cx.spawn(async move |this, cx| {
            let scanned = cx.background_executor().spawn(async move { dirs.iter().map(|d| (d.clone(), tree::scan(d))).collect::<Vec<_>>() }).await;
            let _ = this.update(cx, |ws, cx| {
                ws.wiki.scanning = false;
                // Las raíces pudieron cambiar mientras se leía: solo vale lo que sigue siendo raíz.
                ws.wiki.trees = ws.wiki.roots.iter().map(|r| scanned.iter().find(|(d, _)| *d == r.dir).map(|(_, t)| t.clone()).unwrap_or_default()).collect();
                if std::mem::take(&mut ws.wiki.rescan_again) {
                    ws.wiki_rescan(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    // --- Mostrar / ocultar ------------------------------------------------------------------------

    /// `⌘⇧E`: muestra la wiki y enfoca el árbol; con el foco ya en el árbol, devuelve el foco al terminal.
    pub(super) fn toggle_wiki(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let focused = self.wiki.focus.contains_focused(window, cx);
        if self.sidebar && self.left == LeftView::Wiki && focused {
            return self.wiki_blur(window, cx);
        }
        self.show_wiki(window, cx);
    }

    pub(super) fn show_wiki(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar = true;
        self.left = LeftView::Wiki;
        if !self.wiki.loaded {
            self.wiki.loaded = true;
        }
        self.wiki_sync_roots(cx);
        window.focus(&self.wiki.focus);
        self.save_state(cx);
        cx.notify();
    }

    /// Menú «Ver»: abre la barra izquierda en la vista pedida, o la cierra si ya la muestra.
    pub(super) fn panel_left(&mut self, view: LeftView, window: &mut Window, cx: &mut Context<Self>) {
        if self.sidebar && self.left == view {
            if view == LeftView::Wiki {
                self.wiki_blur(window, cx);
            }
            self.sidebar = false;
            self.save_state(cx);
            return cx.notify();
        }
        match view {
            LeftView::Wiki => self.show_wiki(window, cx),
            LeftView::Tabs => {
                self.sidebar = true;
                self.show_tabs(window, cx);
                cx.notify();
            }
        }
    }

    pub(super) fn show_tabs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.left = LeftView::Tabs;
        self.wiki.edit = None;
        self.wiki.menu = None;
        self.wiki_blur(window, cx);
        self.save_state(cx);
    }

    fn wiki_blur(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(t) = self.tabs.get(self.active) {
            window.focus(&t.terminal().focus_handle(cx));
        }
        cx.notify();
    }

    // --- Elementos del árbol y selección ----------------------------------------------------------

    pub(super) fn wiki_item_count_impl(&self) -> usize {
        self.wiki_items().len()
    }

    fn wiki_items(&self) -> Vec<Item> {
        let mut out = Vec::new();
        for (r, entries) in self.wiki.roots.iter().zip(&self.wiki.trees) {
            let expanded = !self.wiki.collapsed.contains(&r.dir);
            let title = match r.kind {
                RootKind::Project => t!("wiki-root-project", name = r.name.clone()),
                RootKind::Global => t!("wiki-root-global"),
            };
            out.push(Item::Root { dir: r.dir.clone(), title, expanded });
            if expanded {
                for row in tree::flatten(entries, &self.wiki.collapsed) {
                    out.push(Item::Entry { depth: row.depth + 1, path: row.entry.path.clone(), name: display_name(row.entry), dir: row.entry.kind == Kind::Dir, expanded: row.expanded });
                }
            }
        }
        out
    }

    /// Carpeta donde crear: la seleccionada (o la carpeta de la nota seleccionada); sin selección,
    /// la raíz de proyecto si existe y si no la global.
    fn wiki_target_dir(&self) -> Option<PathBuf> {
        if let Some(sel) = &self.wiki.sel {
            return Some(if sel.is_dir() { sel.clone() } else { sel.parent()?.to_path_buf() });
        }
        self.wiki.roots.first().map(|r| r.dir.clone())
    }

    fn wiki_toggle(&mut self, path: &Path) {
        if !self.wiki.collapsed.remove(path) {
            self.wiki.collapsed.insert(path.to_path_buf());
        }
    }

    // --- Operaciones ------------------------------------------------------------------------------

    pub(super) fn wiki_new(&mut self, folder: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.show_wiki(window, cx);
        let Some(dir) = self.wiki_target_dir() else { return self.show_toast(t!("wiki-no-root").into(), cx) };
        self.wiki_new_in(folder, dir, window, cx);
    }

    fn wiki_new_in(&mut self, folder: bool, dir: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.wiki.menu = None;
        self.wiki.collapsed.remove(&dir);
        let placeholder = if folder { t!("wiki-folder-placeholder") } else { t!("wiki-note-placeholder") };
        let kind = if folder { EditKind::NewFolder(dir) } else { EditKind::NewNote(dir) };
        self.wiki_edit(kind, placeholder, "", window, cx);
    }

    fn wiki_rename(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.wiki.menu = None;
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let shown = if path.is_dir() { name } else { name.strip_suffix(".md").map(str::to_owned).unwrap_or(name) };
        self.wiki_edit(EditKind::Rename(path), String::new(), &shown, window, cx);
    }

    fn wiki_edit(&mut self, kind: EditKind, placeholder: String, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| {
            let mut i = TextInput::new(placeholder, cx);
            i.set_text(text, cx);
            i
        });
        let sub = cx.subscribe_in(&input, window, |ws, _, ev: &InputEvent, window, cx| match ev {
            InputEvent::Submit(text) => ws.wiki_commit(text.clone(), window, cx),
            InputEvent::Cancel => {
                ws.wiki.edit = None;
                window.focus(&ws.wiki.focus);
                cx.notify();
            }
            InputEvent::Changed => {}
        });
        window.focus(&input.focus_handle(cx));
        self.wiki.edit = Some(Edit { kind, input, _sub: sub });
        cx.notify();
    }

    fn wiki_commit(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = &self.wiki.edit else { return };
        let result = match &edit.kind {
            EditKind::NewNote(dir) => ops::create_note(dir, &text),
            EditKind::NewFolder(dir) => ops::create_folder(dir, &text),
            EditKind::Rename(path) => ops::rename(path, &text),
        };
        match result {
            Ok(path) => {
                if let Some(Edit { kind: EditKind::Rename(old), .. }) = self.wiki.edit.take() {
                    if self.wiki.sel.as_ref() == Some(&old) {
                        self.wiki.sel = Some(path.clone());
                    }
                    self.wiki_path_moved(&old, &path, cx);
                } else {
                    let is_note = bt_wiki::tree::is_note(&path);
                    self.wiki.edit = None;
                    self.wiki.sel = Some(path.clone());
                    if is_note {
                        // Una nota nueva se abre enseguida (el foco pasa al panel de Nota).
                        self.wiki_created(&path, cx);
                        self.open_note_path(path, false, window, cx);
                        cx.notify();
                        return;
                    }
                }
                window.focus(&self.wiki.focus);
                self.wiki_rescan(cx);
            }
            // El campo sigue abierto para corregir el nombre.
            Err(e) => {
                let msg = match e.kind() {
                    std::io::ErrorKind::AlreadyExists => t!("wiki-exists", name = text.trim().to_owned()),
                    std::io::ErrorKind::InvalidInput => t!("wiki-invalid-name"),
                    _ => t!("wiki-error", error = e.to_string()),
                };
                self.show_toast(msg.into(), cx);
            }
        }
        cx.notify();
    }

    fn wiki_trash(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.wiki.menu = None;
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        match bt_platform::files::trash(&path) {
            Ok(()) => {
                if self.wiki.sel.as_ref().is_some_and(|s| s.starts_with(&path)) {
                    self.wiki.sel = None;
                }
                self.show_toast(t!("wiki-trashed", name = name).into(), cx);
                self.wiki_rescan(cx);
            }
            Err(e) => self.show_toast(t!("wiki-error", error = e.to_string()).into(), cx),
        }
        cx.notify();
    }

    /// Raíz (índice en `wiki.roots`) a la que pertenece una ruta.
    fn wiki_root_of(&self, path: &Path) -> Option<usize> {
        self.wiki.roots.iter().position(|r| path.starts_with(&r.dir))
    }

    /// Mueve una nota o carpeta a la otra wiki (proyecto ↔ global) conservando su subcarpeta.
    fn wiki_move_to_other_root(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.wiki.menu = None;
        let Some(src) = self.wiki_root_of(&path) else { return };
        let kind = self.wiki.roots[src].kind;
        let Some(dst) = self.wiki.roots.iter().find(|r| r.kind != kind).map(|r| r.dir.clone()) else { return };
        let rel_parent = path.strip_prefix(&self.wiki.roots[src].dir).ok().and_then(Path::parent).map(Path::to_path_buf).unwrap_or_default();
        let dest_dir = dst.join(rel_parent);
        if let Err(e) = std::fs::create_dir_all(&dest_dir) {
            return self.show_toast(t!("wiki-error", error = e.to_string()).into(), cx);
        }
        self.wiki_move(&path, &dest_dir, cx);
    }

    /// Crea la carpeta de la wiki del proyecto actual y la añade como raíz.
    pub(super) fn wiki_create_project(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.wiki_project_candidate(cx) else { return };
        let dir = root.join(&Settings::get(cx).config.wiki.project_dir);
        match std::fs::create_dir_all(&dir) {
            Ok(()) => {
                self.wiki.cwd = None;
                self.wiki_sync_roots(cx);
                self.wiki.collapsed.remove(&dir);
                self.show_toast(t!("wiki-project-created", dir = dir.display().to_string()).into(), cx);
            }
            Err(e) => self.show_toast(t!("wiki-error", error = e.to_string()).into(), cx),
        }
        cx.notify();
    }

    /// Carpeta donde se crearía la wiki del proyecto, si el cwd actual no tiene una.
    fn wiki_project_candidate(&self, cx: &App) -> Option<PathBuf> {
        if self.wiki.roots.iter().any(|r| r.kind == roots::RootKind::Project) {
            return None;
        }
        let cwd = self.terminal().and_then(|t| t.read(cx).cwd_path().map(Path::to_path_buf))?;
        roots::project_candidate(&cwd, home().as_deref())
    }

    fn wiki_move(&mut self, from: &Path, dest_dir: &Path, cx: &mut Context<Self>) {
        match ops::move_into(from, dest_dir) {
            Ok(to) => {
                if self.wiki.sel.as_deref() == Some(from) {
                    self.wiki.sel = Some(to.clone());
                }
                self.wiki.collapsed.remove(dest_dir);
                self.wiki_path_moved(from, &to, cx);
                self.wiki_rescan(cx);
            }
            Err(e) => {
                let name = from.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let msg = if e.kind() == std::io::ErrorKind::AlreadyExists { t!("wiki-exists", name = name) } else { t!("wiki-error", error = e.to_string()) };
                self.show_toast(msg.into(), cx);
            }
        }
        cx.notify();
    }

    // --- Teclado ----------------------------------------------------------------------------------

    fn wiki_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let m = ev.keystroke.modifiers;
        let key = ev.keystroke.key.as_str();
        let items = self.wiki_items();
        let cur = self.wiki.sel.as_ref().and_then(|s| items.iter().position(|i| i.path() == s));
        if m.platform && key == "backspace" {
            if let Some(Item::Entry { path, .. }) = cur.and_then(|c| items.get(c)) {
                self.wiki_trash(path.clone(), cx);
            }
            return cx.stop_propagation();
        }
        if m.platform || m.control || m.alt {
            return;
        }
        match key {
            "up" => {
                let ix = cur.map_or(0, |c| c.saturating_sub(1));
                self.wiki.sel = items.get(ix).map(|i| i.path().to_path_buf());
            }
            "down" => {
                let ix = cur.map_or(0, |c| (c + 1).min(items.len().saturating_sub(1)));
                self.wiki.sel = items.get(ix).map(|i| i.path().to_path_buf());
            }
            "left" => match cur.and_then(|c| items.get(c)) {
                Some(i) if i.is_dir() && i.expanded() => self.wiki_toggle(i.path()),
                Some(i) => {
                    // Sube a la carpeta que lo contiene.
                    if let Some(parent) = i.path().parent().filter(|p| items.iter().any(|x| x.path() == *p)) {
                        self.wiki.sel = Some(parent.to_path_buf());
                    }
                }
                None => {}
            },
            "right" => {
                if let Some(i) = cur.and_then(|c| items.get(c)).filter(|i| i.is_dir() && !i.expanded()) {
                    self.wiki_toggle(i.path());
                }
            }
            "enter" => match cur.and_then(|c| items.get(c)) {
                Some(i) if i.is_dir() => self.wiki_toggle(i.path()),
                Some(i) => self.wiki_open(i.path().to_path_buf(), false, window, cx),
                None => {}
            },
            "f2" => {
                if let Some(Item::Entry { path, .. }) = cur.and_then(|c| items.get(c)) {
                    self.wiki_rename(path.clone(), window, cx);
                }
            }
            "escape" => self.wiki_blur(window, cx),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// Abre una nota en un panel de Nota (`new_pane`: `⌘`+clic, panel nuevo).
    fn wiki_open(&mut self, path: PathBuf, new_pane: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.wiki.sel = Some(path.clone());
        self.open_note_path(path, new_pane, window, cx);
    }

    pub(super) fn wiki_roots(&self) -> &[Root] {
        &self.wiki.roots
    }

    pub(super) fn wiki_index_slot(&mut self) -> &mut Option<bt_wiki::index::Index> {
        &mut self.wiki.index
    }

    // --- Vista ------------------------------------------------------------------------------------

    /// Cabecera de la barra izquierda: dos pestañas (Tabs | Wiki) y el botón «+» de la vista actual.
    pub(super) fn left_header(&self, cx: &mut Context<Self>) -> AnyElement {
        let th = Settings::get(cx).theme.clone();
        let (fg, muted, hover, accent) = (th.fg, th.muted, th.surface_hover, th.accent);
        let tab = |id: &'static str, label: String, on: bool| {
            div()
                .id(id)
                .px_2()
                .py_0p5()
                .rounded_sm()
                .text_size(px(12.))
                .text_color(rgb(if on { fg } else { muted }))
                .cursor_pointer()
                .border_b_2()
                .border_color(if on { Hsla::from(rgb(accent)) } else { gpui::transparent_black() })
                .hover(move |d| d.bg(rgb(hover)).text_color(rgb(fg)))
                .child(label)
        };
        let wiki = self.left == LeftView::Wiki;
        div()
            .flex()
            .items_center()
            .justify_between()
            .px_2()
            .pt_2()
            .pb_1()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(tab("left-tabs", t!("left-tab-tabs"), !wiki).on_click(cx.listener(|ws, _, window, cx| ws.show_tabs(window, cx))))
                    .child(tab("left-wiki", t!("left-tab-wiki"), wiki).on_click(cx.listener(|ws, _, window, cx| ws.show_wiki(window, cx)))),
            )
            .child(
                div()
                    .id("left-plus")
                    .px_1()
                    .rounded_sm()
                    .text_size(px(14.))
                    .text_color(rgb(muted))
                    .cursor_pointer()
                    .hover(move |d| d.bg(rgb(hover)).text_color(rgb(fg)))
                    .on_click(cx.listener(move |ws, _, window, cx| if wiki { ws.wiki_new(false, window, cx) } else { ws.new_tab(window, cx) }))
                    .child("+"),
            )
            .into_any_element()
    }

    pub(super) fn wiki_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let th = Settings::get(cx).theme.clone();
        let items = self.wiki_items();
        let (fg, muted) = (th.fg, th.muted);
        let rows: Vec<AnyElement> = items.iter().enumerate().map(|(ix, it)| self.wiki_row(ix, it, &th, cx)).collect();
        let empty = self.wiki.trees.iter().all(Vec::is_empty);
        let bar = self.wiki_edit_bar(&th);
        div()
            .id("wiki-panel")
            .key_context("WikiTree")
            .track_focus(&self.wiki.focus)
            .on_key_down(cx.listener(|ws, ev: &KeyDownEvent, window, cx| ws.wiki_key(ev, window, cx)))
            .on_mouse_down(MouseButton::Left, cx.listener(|ws, _, window, _| window.focus(&ws.wiki.focus)))
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .text_color(rgb(fg))
            .children(bar)
            .children(self.wiki_project_candidate(cx).map(|c| {
                let name = c.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let (accent, hover) = (th.accent, th.surface_hover);
                div()
                    .id("wiki-create-project")
                    .mx_2()
                    .mb_1()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .text_size(px(12.))
                    .text_color(rgb(accent))
                    .cursor_pointer()
                    .hover(move |d| d.bg(rgb(hover)))
                    .on_click(cx.listener(|ws, _, _, cx| ws.wiki_create_project(cx)))
                    .child(t!("wiki-create-project", name = name))
            }))
            .child(div().id("wiki-list").flex().flex_col().flex_1().min_h_0().overflow_y_scroll().children(rows).when(empty, |d| {
                d.child(div().px_3().py_3().text_size(px(12.)).text_color(rgb(muted)).child(t!("wiki-empty")))
            }))
            .into_any_element()
    }

    /// Barra con el campo de nombre de una nota o carpeta nueva (el renombrado va en la propia fila).
    fn wiki_edit_bar(&self, th: &bt_config::theme::Theme) -> Option<AnyElement> {
        let edit = self.wiki.edit.as_ref()?;
        let (dir, folder) = match &edit.kind {
            EditKind::NewNote(d) => (d, false),
            EditKind::NewFolder(d) => (d, true),
            EditKind::Rename(_) => return None,
        };
        let name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let label = if folder { t!("wiki-new-folder-in", dir = name) } else { t!("wiki-new-note-in", dir = name) };
        Some(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .mx_2()
                .mb_1()
                .px_2()
                .py_1()
                .rounded_md()
                .bg(rgb(th.surface_hover))
                .child(div().text_size(px(10.)).text_color(rgb(th.muted)).truncate().child(label))
                .child(edit.input.clone())
                .into_any_element(),
        )
    }

    fn wiki_row(&self, ix: usize, it: &Item, th: &bt_config::theme::Theme, cx: &mut Context<Self>) -> AnyElement {
        let (fg, muted, hover, accent) = (th.fg, th.muted, th.surface_hover, th.accent);
        let path = it.path().to_path_buf();
        let selected = self.wiki.sel.as_ref() == Some(&path);
        let (depth, label, glyph, is_root) = match it {
            Item::Root { title, expanded, .. } => (0, title.clone(), if *expanded { "▾" } else { "▸" }, true),
            Item::Entry { depth, name, dir, expanded, .. } => (*depth, name.clone(), if *dir { if *expanded { "▾" } else { "▸" } } else { "·" }, false),
        };
        // Carpeta (o raíz) donde cae lo que se arrastra encima; una nota usa su carpeta.
        let drop_dir = if it.is_dir() { path.clone() } else { path.parent().map(Path::to_path_buf).unwrap_or_default() };
        let renaming = matches!(&self.wiki.edit, Some(Edit { kind: EditKind::Rename(p), .. }) if *p == path);
        let content: AnyElement = match (&self.wiki.edit, renaming) {
            (Some(e), true) => div().flex_1().min_w_0().child(e.input.clone()).into_any_element(),
            _ => div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(if is_root { 11. } else { 13. }))
                .text_color(rgb(if is_root { muted } else { fg }))
                .child(label.clone())
                .into_any_element(),
        };
        let (click_path, menu_path, drag_path, drop_to) = (path.clone(), path.clone(), path.clone(), drop_dir);
        let is_dir = it.is_dir();
        let row = div()
            .id(("wiki-row", ix))
            .mx_2()
            .pl(px(6. + depth as f32 * 12.))
            .pr_2()
            .py_0p5()
            .rounded_md()
            .flex()
            .items_center()
            .gap_1()
            .cursor_pointer()
            .when(selected, |d| d.bg(rgb(hover)))
            .hover(move |d| d.bg(rgb(hover)))
            .child(div().flex_none().w(px(10.)).text_size(px(10.)).text_color(rgb(muted)).child(glyph))
            .child(content)
            .on_click(cx.listener(move |ws, ev: &gpui::ClickEvent, window, cx| {
                ws.wiki.sel = Some(click_path.clone());
                window.focus(&ws.wiki.focus);
                if is_dir {
                    ws.wiki_toggle(&click_path);
                } else {
                    ws.wiki_open(click_path.clone(), ev.modifiers().platform, window, cx);
                }
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |ws, ev: &gpui::MouseDownEvent, _, cx| {
                    ws.wiki.sel = Some(menu_path.clone());
                    ws.wiki.menu = Some((menu_path.clone(), ev.position));
                    cx.notify();
                }),
            )
            .drag_over::<DragWiki>(move |d, _, _, _| d.border_1().border_color(rgb(accent)))
            .on_drop(cx.listener(move |ws, d: &DragWiki, _, cx| ws.wiki_move(&d.path, &drop_to, cx)));
        if is_root {
            row.into_any_element()
        } else {
            row.on_drag(DragWiki { path: drag_path, title: label.into() }, |d, _, _, cx| cx.new(|_| d.clone())).into_any_element()
        }
    }

    /// Menú contextual de una fila del árbol (clic derecho): fondo transparente que lo cierra al pulsar fuera.
    pub(super) fn wiki_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (path, pos) = self.wiki.menu.clone()?;
        let th = Settings::get(cx).theme.clone();
        let is_root = self.wiki.roots.iter().any(|r| r.dir == path);
        let is_dir = path.is_dir();
        let item = |key: &'static str, label: String, f: fn(&mut Workspace, PathBuf, &mut Window, &mut Context<Workspace>)| {
            let path = path.clone();
            div()
                .id(key)
                .px_3()
                .py_1()
                .text_size(px(12.))
                .text_color(rgb(th.fg))
                .cursor_pointer()
                .hover(|d| d.bg(rgb(th.surface_hover)))
                .on_click(cx.listener(move |ws, _, window, cx| {
                    ws.wiki.menu = None;
                    f(ws, path.clone(), window, cx);
                    cx.notify();
                }))
                .child(label)
        };
        let close = |ws: &mut Workspace, _: &gpui::MouseDownEvent, _: &mut Window, cx: &mut Context<Workspace>| {
            ws.wiki.menu = None;
            cx.notify();
        };
        let mut menu = div()
            .absolute()
            .left(pos.x)
            .top(pos.y)
            .min_w(px(190.))
            .py_1()
            .rounded_md()
            .bg(rgb(th.surface))
            .border_1()
            .border_color(rgb(th.border))
            // Pulsar dentro del menú no debe llegar al fondo, que lo cierra antes de que el clic termine.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation());
        if is_dir {
            menu = menu
                .child(item("wm-note", t!("wiki-new-note"), |ws, p, w, cx| ws.wiki_new_in(false, p, w, cx)))
                .child(item("wm-folder", t!("wiki-new-folder"), |ws, p, w, cx| ws.wiki_new_in(true, p, w, cx)));
        }
        let other = self.wiki_root_of(&path).filter(|_| !is_root).and_then(|i| {
            let kind = self.wiki.roots[i].kind;
            self.wiki.roots.iter().any(|r| r.kind != kind).then_some(kind)
        });
        match other {
            Some(roots::RootKind::Project) => menu = menu.child(item("wm-to-global", t!("wiki-move-global"), |ws, p, _, cx| ws.wiki_move_to_other_root(p, cx))),
            Some(roots::RootKind::Global) => menu = menu.child(item("wm-to-project", t!("wiki-move-project"), |ws, p, _, cx| ws.wiki_move_to_other_root(p, cx))),
            None => {}
        }
        if !is_root {
            menu = menu.child(item("wm-rename", t!("wiki-rename"), |ws, p, w, cx| ws.wiki_rename(p, w, cx)));
            menu = menu.child(item("wm-trash", t!("wiki-trash"), |ws, p, _, cx| ws.wiki_trash(p, cx)));
        }
        menu = menu.child(item("wm-reveal", t!("wiki-reveal"), |_, p, _, _| bt_platform::files::reveal(&p)));
        Some(
            div()
                .id("wiki-menu-backdrop")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .occlude()
                .on_mouse_down(MouseButton::Left, cx.listener(close))
                .on_mouse_down(MouseButton::Right, cx.listener(close))
                .child(menu)
                .into_any_element(),
        )
    }
}
