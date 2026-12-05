//! Panel de tipo Nota (§3.7): vista de lectura de una nota markdown.
//!
//! La lista de bloques es una `gpui::list` (solo se pintan los visibles). El modelo (`bt-wiki`)
//! no depende de GPUI; aquí solo se traduce a elementos. Los enlaces salen como eventos para que
//! la ventana los resuelva (nota relativa, wikilink o URL).

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use bt_config::theme::Theme;
use bt_i18n::t;
use bt_wiki::exec::ExecBlock;
use bt_wiki::highlight::{self, Token};
use bt_wiki::markdown::{Align, Block, Link, Node, Span};
use bt_wiki::note::Note;
use gpui::{
    div, list, prelude::*, px, rgb, AnyElement, App, ClipboardItem, Context, Entity, EventEmitter, FocusHandle, Focusable, FontStyle, FontWeight, HighlightStyle,
    Hsla, InteractiveText, KeyDownEvent, ListAlignment, ListOffset, ListState, MouseButton, SharedString, StrikethroughStyle, StyledText, UnderlineStyle, Window,
};

use crate::note_editor::{EditorEvent, ExitEdit, NoteEditor, RunBlock, ToggleEdit};
use crate::widgets::input::{InputEvent, TextInput};
use bt_wiki::exec::ParamSpec;
use bt_wiki::runall::{Step, StepState};
use std::collections::HashMap;
use crate::settings::Settings;

/// Notas más grandes que esto no se muestran (un volcado de log no es una nota).
const MAX_BYTES: u64 = 4 * 1024 * 1024;
const CONTENT_WIDTH: f32 = 820.;

pub enum NoteEvent {
    /// Enlace pulsado; `new_pane` = `⌘`+clic (abrir en un panel nuevo).
    Link { link: Link, new_pane: bool },
    /// `esc`: devolver el foco al terminal.
    Blur,
    /// Botón de cerrar de la cabecera.
    Close,
    /// Enviar un comando a la terminal (`run` = pulsar Intro).
    Exec { command: String, run: bool },
    /// Ejecutar todos los pasos de la nota.
    RunAll(Vec<Step>),
    /// Orden del usuario sobre un «Run all» en curso.
    RunCtl(RunCtl),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunCtl {
    Confirm(bool),
    Retry,
    Continue,
    Abort,
}

/// Qué espera el «Run all» del usuario.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RunPrompt {
    None,
    Confirm(String),
    Stopped { label: String, code: i32 },
    Finished,
    Aborted,
    /// No se pudo empezar (terminal ocupada, sin integración…).
    Blocked(String),
}

/// Estado de «Run all» que la ventana empuja a la vista.
#[derive(Clone, Debug)]
pub struct RunView {
    pub states: Vec<(usize, StepState)>,
    pub prompt: RunPrompt,
    pub progress: (usize, usize),
}

#[derive(Clone, Copy)]
enum Req {
    Insert(usize),
    Run(usize),
    RunAll,
}

struct Form {
    req: Req,
    specs: Vec<ParamSpec>,
    inputs: Vec<Entity<TextInput>>,
    _subs: Vec<gpui::Subscription>,
}

enum Load {
    Ok,
    Missing,
    Failed(String),
}

pub struct NoteView {
    focus: FocusHandle,
    path: PathBuf,
    /// Ruta canónica: FSEvents informa de rutas reales (`/private/var/…`), no de las simbólicas.
    canon: PathBuf,
    project_dir: Option<PathBuf>,
    load: Load,
    note: Rc<Note>,
    list: ListState,
    /// Editor activo (`⌘E`); `None` = modo lectura.
    editor: Option<Entity<NoteEditor>>,
    _editor_sub: Option<gpui::Subscription>,
    /// Hay cambios sin guardar.
    dirty: bool,
    /// El fichero cambió fuera mientras había cambios sin guardar.
    conflict: bool,
    save_task: Option<gpui::Task<()>>,
    run: Option<RunView>,
    form: Option<Form>,
    /// Últimos valores de parámetros usados (en esta ejecución de la app).
    values: HashMap<String, String>,
}

impl EventEmitter<NoteEvent> for NoteView {}

impl NoteView {
    /// Una imagen terminó de cargar: su bloque cambia de alto y la lista debe volver a medirlo.
    pub(crate) fn images_changed(&mut self, cx: &mut Context<Self>) {
        for (ix, n) in self.note.nodes.iter().enumerate() {
            if matches!(n.block, Block::Image { .. }) {
                self.list.splice(ix..ix + 1, 1);
            }
        }
        cx.notify();
    }
}

impl Focusable for NoteView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl NoteView {
    pub fn new(path: PathBuf, project_dir: Option<PathBuf>, cx: &mut Context<Self>) -> Self {
        let mut v = Self {
            focus: cx.focus_handle(),
            canon: path.clone(),
            path,
            project_dir,
            load: Load::Missing,
            note: Rc::new(Note::default()),
            list: ListState::new(0, ListAlignment::Top, px(400.)),
            editor: None,
            _editor_sub: None,
            dirty: false,
            conflict: false,
            save_task: None,
            run: None,
            form: None,
            values: HashMap::new(),
        };
        v.reload(cx);
        v
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Ruta canónica (la que traen los eventos del watcher).
    pub fn canonical_path(&self) -> &Path {
        &self.canon
    }

    /// Bloques de la nota mostrada (bench y pruebas).
    pub fn block_count(&self) -> usize {
        self.note.nodes.len()
    }

    pub fn project_dir(&self) -> Option<&Path> {
        self.project_dir.as_deref()
    }

    /// Cambia de nota (enlace pulsado o nota renombrada).
    pub fn set_path(&mut self, path: PathBuf, project_dir: Option<PathBuf>, cx: &mut Context<Self>) {
        self.stop_editing(cx);
        self.path = path;
        self.project_dir = project_dir;
        self.reload(cx);
    }

    /// Vuelve a leer el fichero (cambio externo).
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        if let Some(ed) = self.editor.clone() {
            // Con el editor abierto, el disco manda solo si no hay cambios propios sin guardar.
            let disk = std::fs::read_to_string(&self.path).ok();
            if disk.as_deref() == Some(ed.read(cx).text()) {
                self.parse_into_note(ed.read(cx).text().to_owned(), cx);
            } else if self.dirty {
                self.conflict = true;
            } else if let Some(d) = disk {
                ed.update(cx, |e, cx| e.set_text(&d, cx));
                self.parse_into_note(d, cx);
            }
            cx.notify();
            return;
        }
        self.canon = self.path.canonicalize().unwrap_or_else(|_| self.path.clone());
        let read = match std::fs::metadata(&self.path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(Load::Missing),
            Err(e) => Err(Load::Failed(e.to_string())),
            Ok(m) if m.len() > MAX_BYTES => Err(Load::Failed(t!("note-too-large"))),
            Ok(_) => std::fs::read_to_string(&self.path).map_err(|e| Load::Failed(e.to_string())),
        };
        match read {
            Ok(src) => {
                self.note = Rc::new(Note::parse(&src));
                self.load = Load::Ok;
            }
            Err(l) => {
                self.note = Rc::new(Note::default());
                self.load = l;
            }
        }
        // Se conserva el desplazamiento si la nota sigue siendo larga (recarga tras un cambio externo).
        let top = self.list.logical_scroll_top();
        self.list.reset(self.note.nodes.len());
        if top.item_ix < self.note.nodes.len() {
            self.list.scroll_to(top);
        }
        cx.notify();
    }

    fn parse_into_note(&mut self, src: String, cx: &mut Context<Self>) {
        self.note = Rc::new(Note::parse(&src));
        self.load = Load::Ok;
        let top = self.list.logical_scroll_top();
        self.list.reset(self.note.nodes.len());
        if top.item_ix < self.note.nodes.len() {
            self.list.scroll_to(top);
        }
        cx.notify();
    }

    /// Entra o sale del modo edición (bench y pruebas).
    pub fn set_editing(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        if on != self.editor.is_some() {
            self.toggle_edit(&ToggleEdit, window, cx);
        }
    }

    /// Teclea texto en el editor abierto (bench y pruebas).
    pub fn type_text(&mut self, text: &str, cx: &mut Context<Self>) {
        if let Some(ed) = self.editor.clone() {
            ed.update(cx, |e, cx| e.type_text(text, cx));
        }
    }

    /// Lo empuja la ventana mientras corre un «Run all».
    pub fn set_run(&mut self, run: Option<RunView>, cx: &mut Context<Self>) {
        self.run = run;
        cx.notify();
    }

    /// Lanza «Run all» como el botón de la cabecera (bench y pruebas).
    pub fn run_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.request(Req::RunAll, window, cx);
    }

    pub fn run_prompt(&self) -> Option<RunPrompt> {
        self.run.as_ref().map(|r| r.prompt.clone())
    }

    pub fn is_running_all(&self) -> bool {
        self.run.as_ref().is_some_and(|r| !matches!(r.prompt, RunPrompt::Finished | RunPrompt::Aborted | RunPrompt::Blocked(_)))
    }

    /// Valores de parámetros ya conocidos para una especificación (recordados o por defecto).
    fn known(&self, specs: &[ParamSpec]) -> HashMap<String, String> {
        bt_wiki::exec::fill_defaults(specs, &self.values)
    }

    fn request(&mut self, req: Req, window: &mut Window, cx: &mut Context<Self>) {
        let note = self.note.clone();
        let specs = match req {
            Req::RunAll => note.run_all_params(),
            Req::Insert(i) | Req::Run(i) => note.exec.get(i).map(|b| note.params_of(b)).unwrap_or_default(),
        };
        let known = self.known(&specs);
        let missing = specs.iter().any(|p| !known.contains_key(&p.name));
        // Run all siempre enseña el formulario si hay parámetros (para confirmar, p. ej., env=prod).
        if specs.is_empty() || (!missing && !matches!(req, Req::RunAll)) {
            self.dispatch(req, known, cx);
            return;
        }
        let mut inputs = Vec::new();
        let mut subs = Vec::new();
        for p in &specs {
            let input = cx.new(|cx| {
                let mut i = TextInput::new(p.description.clone().unwrap_or_else(|| p.name.clone()), cx);
                if let Some(v) = known.get(&p.name) {
                    i.set_text(v, cx);
                }
                i
            });
            subs.push(cx.subscribe_in(&input, window, |this, inp, ev: &InputEvent, window, cx| match ev {
                // Intro vacía el campo al enviarlo: se devuelve su texto antes de leer el formulario.
                InputEvent::Submit(text) => {
                    inp.update(cx, |i, cx| i.set_text(text, cx));
                    this.submit_form(cx)
                }
                InputEvent::Cancel => this.close_form(window, cx),
                InputEvent::Changed => {}
            }));
            inputs.push(input);
        }
        if let Some(first) = inputs.first() {
            window.focus(&first.focus_handle(cx));
        }
        self.form = Some(Form { req, specs, inputs, _subs: subs });
        cx.notify();
    }

    fn close_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.form = None;
        window.focus(&self.focus);
        cx.notify();
    }

    fn submit_form(&mut self, cx: &mut Context<Self>) {
        let Some(form) = self.form.take() else { return };
        let mut values = HashMap::new();
        for (p, input) in form.specs.iter().zip(&form.inputs) {
            let v = input.read(cx).text().to_owned();
            if !v.is_empty() {
                values.insert(p.name.clone(), v);
            }
        }
        let values = bt_wiki::exec::fill_defaults(&form.specs, &values);
        self.dispatch(form.req, values, cx);
        cx.notify();
    }

    fn dispatch(&mut self, req: Req, values: HashMap<String, String>, cx: &mut Context<Self>) {
        self.values.extend(values.clone());
        let root = self.project_dir.clone();
        let note = self.note.clone();
        match req {
            Req::Insert(i) | Req::Run(i) => {
                let Some(b) = note.exec.get(i) else { return };
                cx.emit(NoteEvent::Exec { command: b.command(&values, root.as_deref()), run: matches!(req, Req::Run(_)) });
            }
            Req::RunAll => {
                let steps: Vec<Step> = note
                    .exec
                    .iter()
                    .filter(|b| !b.info.skip)
                    .map(|b| Step { block: b.index, label: note.exec_label(b), command: b.command(&values, root.as_deref()), confirm: b.info.confirm })
                    .collect();
                if !steps.is_empty() {
                    cx.emit(NoteEvent::RunAll(steps));
                }
            }
        }
    }

    /// `⌘⏎` en el editor: ejecuta el bloque bajo el cursor.
    fn run_block_at_cursor(&mut self, _: &RunBlock, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ed) = self.editor.clone() else { return };
        let at = ed.read(cx).cursor();
        if let Some(i) = self.note.exec_at(at).map(|b| b.index) {
            self.request(Req::Run(i), window, cx);
        }
    }

    pub fn is_editing(&self) -> bool {
        self.editor.is_some()
    }

    /// `⌘E`: alterna lectura/edición. Al salir se guarda lo pendiente.
    fn toggle_edit(&mut self, _: &ToggleEdit, window: &mut Window, cx: &mut Context<Self>) {
        if self.editor.is_some() {
            self.stop_editing(cx);
            window.focus(&self.focus);
            return;
        }
        if !matches!(self.load, Load::Ok) {
            return;
        }
        let src = std::fs::read_to_string(&self.path).unwrap_or_default();
        let ed = cx.new(|cx| NoteEditor::new(&src, cx));
        self._editor_sub = Some(cx.subscribe(&ed, |this, _, ev: &EditorEvent, cx| match ev {
            EditorEvent::Changed => this.text_changed(cx),
            EditorEvent::Save => this.save_now(cx),
        }));
        window.focus(ed.read(cx).focus());
        self.editor = Some(ed);
        cx.notify();
    }

    fn exit_edit(&mut self, _: &ExitEdit, window: &mut Window, cx: &mut Context<Self>) {
        self.stop_editing(cx);
        window.focus(&self.focus);
    }

    fn stop_editing(&mut self, cx: &mut Context<Self>) {
        if self.editor.is_none() {
            return;
        }
        if self.dirty && !self.conflict {
            self.save_now(cx);
        }
        self.editor = None;
        self._editor_sub = None;
        self.save_task = None;
        self.dirty = false;
        let had_conflict = std::mem::take(&mut self.conflict);
        if had_conflict {
            self.reload(cx);
        }
        cx.notify();
    }

    /// Cambió el texto: se previsualiza ya y se programa el autoguardado (debounce).
    fn text_changed(&mut self, cx: &mut Context<Self>) {
        self.dirty = true;
        if let Some(ed) = &self.editor {
            let src = ed.read(cx).text().to_owned();
            self.parse_into_note(src, cx);
        }
        if self.conflict {
            return;
        }
        let ms = Settings::get(cx).config.wiki.autosave_ms;
        self.save_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(std::time::Duration::from_millis(ms as u64)).await;
            this.update(cx, |t, cx| t.save_now(cx)).ok();
        }));
    }

    /// Guarda (atómico: temporal + renombrar). No pisa un conflicto sin resolver.
    fn save_now(&mut self, cx: &mut Context<Self>) {
        self.save_task = None;
        let Some(ed) = &self.editor else { return };
        if !self.dirty || self.conflict {
            return;
        }
        let text = ed.read(cx).text().to_owned();
        let tmp = self.path.with_extension("md.tmp");
        match std::fs::write(&tmp, &text).and_then(|_| std::fs::rename(&tmp, &self.path)) {
            Ok(()) => self.dirty = false,
            Err(e) => {
                tracing::warn!("{}: no se pudo guardar: {e}", self.path.display());
                std::fs::remove_file(&tmp).ok();
            }
        }
        cx.notify();
    }

    fn resolve_conflict(&mut self, keep_mine: bool, cx: &mut Context<Self>) {
        self.conflict = false;
        if keep_mine {
            self.dirty = true;
            self.save_now(cx);
        } else if let (Some(ed), Ok(d)) = (self.editor.clone(), std::fs::read_to_string(&self.path)) {
            self.dirty = false;
            ed.update(cx, |e, cx| e.set_text(&d, cx));
            self.parse_into_note(d, cx);
        }
        cx.notify();
    }

    fn on_key(&mut self, ev: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let m = ev.keystroke.modifiers;
        if self.editor.is_some() || m.platform || m.control || m.alt {
            return;
        }
        match ev.keystroke.key.as_str() {
            "escape" if self.is_running_all() => cx.emit(NoteEvent::RunCtl(RunCtl::Abort)),
            "escape" => cx.emit(NoteEvent::Blur),
            "up" => self.list.scroll_by(px(-48.)),
            "down" => self.list.scroll_by(px(48.)),
            "pageup" => self.list.scroll_by(px(-480.)),
            "pagedown" | "space" => self.list.scroll_by(px(480.)),
            "home" => self.list.scroll_to(ListOffset { item_ix: 0, offset_in_item: px(0.) }),
            "end" => self.list.scroll_to_reveal_item(self.note.nodes.len().saturating_sub(1)),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }
}

impl Render for NoteView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = Settings::get(cx);
        let th = s.theme.clone();
        let title = self.note.title(&self.path);
        let tags = self.note.frontmatter.tags.clone();
        let me = cx.entity();
        let editing = self.editor.clone();
        let body: AnyElement = match &self.load {
            Load::Ok if editing.is_some() => editing.clone().unwrap().into_any_element(),
            Load::Ok => {
                let note = self.note.clone();
                let me = me.clone();
                let status: Rc<HashMap<usize, StepState>> = Rc::new(self.run.as_ref().map(|r| r.states.iter().copied().collect()).unwrap_or_default());
                let base = self.path.parent().map(Path::to_path_buf).unwrap_or_default();
                list(self.list.clone(), move |ix, window, cx| {
                    let Some(node) = note.nodes.get(ix) else { return div().into_any_element() };
                    let exec = note.exec.iter().find(|b| b.node == ix);
                    let th = Settings::get(cx).theme.clone();
                    let mono: SharedString = Settings::get(cx).config.appearance.font_family.clone().into();
                    let block = if let Block::Image { src, alt } = &node.block {
                        image_block(src, alt, &base, &me, &th, window, cx)
                    } else {
                        render_block(ix, node, exec, exec.and_then(|b| status.get(&b.index).copied()), &me, &th, &mono)
                    };
                    div().w_full().flex().justify_center().px_4().pb_2().child(div().w_full().max_w(px(CONTENT_WIDTH)).child(block)).into_any_element()
                })
                .size_full()
                .into_any_element()
            }
            Load::Missing => message(&th, t!("note-missing", path = self.path.display().to_string())),
            Load::Failed(e) => message(&th, t!("note-error", error = e.clone())),
        };
        let (fg, muted, hover, border) = (th.fg, th.muted, th.surface_hover, th.border);
        div()
            .id("note")
            .key_context("Note")
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::toggle_edit))
            .on_action(cx.listener(Self::exit_edit))
            .on_action(cx.listener(Self::run_block_at_cursor))
            .on_key_down(cx.listener(Self::on_key))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, _| if this.editor.is_none() { window.focus(&this.focus) }))
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(th.bg))
            .text_color(rgb(fg))
            .child(
                div()
                    .flex_none()
                    .h(px(28.))
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .border_b_1()
                    .border_color(rgb(border))
                    .child(div().min_w_0().truncate().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).child(title))
                    .children(tags.into_iter().take(6).map(|tag| div().flex_none().text_size(px(11.)).text_color(rgb(muted)).child(["#", tag.as_str()].concat())))
                    .child(div().flex_1())
                    .when(self.note.exec.iter().any(|b| !b.info.skip) && !self.is_running_all() && self.editor.is_none(), |d| {
                        d.child(
                            div()
                                .id("note-run-all")
                                .flex_none()
                                .px_1()
                                .rounded_sm()
                                .text_size(px(11.))
                                .text_color(rgb(th.accent))
                                .cursor_pointer()
                                .hover(move |d| d.bg(rgb(hover)))
                                .on_click(cx.listener(|this, _, window, cx| this.request(Req::RunAll, window, cx)))
                                .child(t!("note-run-all")),
                        )
                    })
                    .when(self.dirty, |d| d.child(div().flex_none().text_size(px(11.)).text_color(rgb(muted)).child(t!("note-unsaved"))))
                    .child(
                        div()
                            .id("note-edit")
                            .flex_none()
                            .px_1()
                            .rounded_sm()
                            .text_size(px(11.))
                            .text_color(rgb(muted))
                            .cursor_pointer()
                            .hover(move |d| d.bg(rgb(hover)).text_color(rgb(fg)))
                            .on_click(cx.listener(|this, _, window, cx| this.toggle_edit(&ToggleEdit, window, cx)))
                            .child(if editing.is_some() { t!("note-read") } else { t!("note-edit") }),
                    )
                    .child(
                        div()
                            .id("note-close")
                            .flex_none()
                            .px_1()
                            .rounded_sm()
                            .text_size(px(12.))
                            .text_color(rgb(muted))
                            .cursor_pointer()
                            .hover(move |d| d.bg(rgb(hover)).text_color(rgb(fg)))
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(NoteEvent::Close)))
                            .child("×"),
                    ),
            )
            .when(self.conflict, |d| {
                let (warn, accent) = (th.warning, th.accent);
                let btn = |id: &'static str, label: String, keep: bool| {
                    div()
                        .id(id)
                        .flex_none()
                        .px_2()
                        .rounded_sm()
                        .text_color(rgb(accent))
                        .cursor_pointer()
                        .hover(move |d| d.bg(rgb(hover)))
                        .on_click(cx.listener(move |this, _, _, cx| this.resolve_conflict(keep, cx)))
                        .child(label)
                };
                d.child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_3()
                        .py_1()
                        .text_size(px(12.))
                        .border_b_1()
                        .border_color(rgb(border))
                        .text_color(rgb(warn))
                        .child(div().flex_1().child(t!("note-conflict")))
                        .child(btn("note-conflict-reload", t!("note-conflict-reload"), false))
                        .child(btn("note-conflict-keep", t!("note-conflict-keep"), true)),
                )
            })
            .when_some(self.run.clone().filter(|r| r.prompt != RunPrompt::None || r.progress.1 > 0), |d, r| {
                let accent = th.accent;
                let btn = |id: &'static str, label: String, ctl: RunCtl| {
                    div()
                        .id(id)
                        .flex_none()
                        .px_2()
                        .rounded_sm()
                        .text_color(rgb(accent))
                        .cursor_pointer()
                        .hover(move |d| d.bg(rgb(hover)))
                        .on_click(cx.listener(move |_, _, _, cx| cx.emit(NoteEvent::RunCtl(ctl))))
                        .child(label)
                };
                let (msg, color) = match &r.prompt {
                    RunPrompt::None => (t!("note-run-progress", done = r.progress.0.to_string(), total = r.progress.1.to_string()), th.fg),
                    RunPrompt::Confirm(l) => (t!("note-run-confirm", step = l.clone()), th.warning),
                    RunPrompt::Stopped { label, code } => (t!("note-run-failed", step = label.clone(), code = code.to_string()), th.error),
                    RunPrompt::Finished => (t!("note-run-done"), th.success),
                    RunPrompt::Aborted => (t!("note-run-aborted"), th.muted),
                    RunPrompt::Blocked(why) => (why.clone(), th.warning),
                };
                let buttons: Vec<gpui::AnyElement> = match &r.prompt {
                    RunPrompt::Confirm(_) => vec![btn("run-yes", t!("note-run-yes"), RunCtl::Confirm(true)).into_any_element(), btn("run-skip", t!("note-run-skip"), RunCtl::Confirm(false)).into_any_element(), btn("run-abort", t!("note-run-abort"), RunCtl::Abort).into_any_element()],
                    RunPrompt::Stopped { .. } => vec![btn("run-retry", t!("note-run-retry"), RunCtl::Retry).into_any_element(), btn("run-continue", t!("note-run-continue"), RunCtl::Continue).into_any_element(), btn("run-abort", t!("note-run-abort"), RunCtl::Abort).into_any_element()],
                    RunPrompt::None => vec![btn("run-abort", t!("note-run-abort"), RunCtl::Abort).into_any_element()],
                    _ => vec![btn("run-close", t!("note-run-close"), RunCtl::Abort).into_any_element()],
                };
                d.child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_3()
                        .py_1()
                        .text_size(px(12.))
                        .border_b_1()
                        .border_color(rgb(border))
                        .text_color(rgb(color))
                        .child(div().flex_1().min_w_0().truncate().child(msg))
                        .children(buttons),
                )
            })
            .when_some(self.form.as_ref(), |d, f| {
                let accent = th.accent;
                let rows = f.specs.iter().zip(&f.inputs).enumerate().map(|(n, (p, input))| {
                    let input = input.clone();
                    let chip_input = input.clone();
                    let chips: Vec<_> = p.options.iter().map(|o| {
                        let (o2, input) = (o.clone(), chip_input.clone());
                        div()
                            .id(("param-opt", n * 100 + p.options.iter().position(|x| x == o).unwrap_or(0)))
                            .px_1()
                            .rounded_sm()
                            .bg(rgb(hover))
                            .cursor_pointer()
                            .on_click(move |_, _, cx| input.update(cx, |i, cx| i.set_text(&o2, cx)))
                            .child(o.clone())
                    }).collect();
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(div().w(px(110.)).flex_none().truncate().text_color(rgb(muted)).child(p.name.clone()))
                        .child(div().flex_1().min_w_0().px_2().py_1().rounded_sm().border_1().border_color(rgb(border)).child(input))
                        .children(chips)
                });
                d.child(
                    div()
                        .flex_none()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .px_3()
                        .py_2()
                        .text_size(px(12.))
                        .border_b_1()
                        .border_color(rgb(border))
                        .bg(rgb(th.surface))
                        .children(rows)
                        .child(
                            div().flex().justify_end().gap_2().child(
                                div()
                                    .id("param-go")
                                    .px_2()
                                    .rounded_sm()
                                    .text_color(rgb(accent))
                                    .cursor_pointer()
                                    .hover(move |d| d.bg(rgb(hover)))
                                    .on_click(cx.listener(|this, _, _, cx| this.submit_form(cx)))
                                    .child(if matches!(f.req, Req::RunAll) { t!("note-run-all") } else { t!("note-run-form-go") }),
                            ),
                        ),
                )
            })
            .child(div().flex_1().min_h_0().pt_2().child(body))
    }
}

fn message(th: &Theme, text: String) -> AnyElement {
    div().size_full().flex().items_center().justify_center().px_4().text_size(px(13.)).text_color(rgb(th.muted)).child(text).into_any_element()
}

// --- Bloques ------------------------------------------------------------------------------------

pub(crate) fn token_style(th: &Theme, t: Token) -> HighlightStyle {
    let color = |c: u32| Some(Hsla::from(rgb(c)));
    match t {
        Token::Comment => HighlightStyle { color: color(th.muted), font_style: Some(FontStyle::Italic), ..Default::default() },
        Token::String => HighlightStyle { color: color(th.ansi[2]), ..Default::default() },
        Token::Variable => HighlightStyle { color: color(th.ansi[3]), ..Default::default() },
        Token::Keyword => HighlightStyle { color: color(th.ansi[5]), ..Default::default() },
        Token::Flag => HighlightStyle { color: color(th.ansi[6]), ..Default::default() },
        Token::Number => HighlightStyle { color: color(th.ansi[3]), ..Default::default() },
        Token::Param => HighlightStyle { color: color(th.accent), background_color: color(th.surface_hover), font_weight: Some(FontWeight::BOLD), ..Default::default() },
    }
}

/// Texto con estilo y rangos de los enlaces (con sus destinos, en el mismo orden).
struct Rich {
    text: StyledText,
    ranges: Vec<Range<usize>>,
    links: Vec<Link>,
}

fn rich(spans: &[Span], th: &Theme) -> Rich {
    let mut text = String::new();
    let (mut hl, mut ranges, mut links) = (Vec::new(), Vec::new(), Vec::new());
    for s in spans {
        let start = text.len();
        text.push_str(&s.text);
        let range = start..text.len();
        let st = s.style;
        if st.bold || st.italic || st.code || st.strike || s.link.is_some() {
            let accent = Hsla::from(rgb(th.accent));
            hl.push((
                range.clone(),
                HighlightStyle {
                    font_weight: st.bold.then_some(FontWeight::BOLD),
                    font_style: st.italic.then_some(FontStyle::Italic),
                    background_color: st.code.then(|| Hsla::from(rgb(th.code_bg))),
                    color: if s.link.is_some() { Some(accent) } else { st.code.then(|| Hsla::from(rgb(th.warning))) },
                    underline: s.link.is_some().then(|| UnderlineStyle { thickness: px(1.), color: Some(accent), wavy: false }),
                    strikethrough: st.strike.then(|| StrikethroughStyle { thickness: px(1.), color: None }),
                    ..Default::default()
                },
            ));
        }
        if let Some(l) = &s.link {
            ranges.push(range);
            links.push(l.clone());
        }
    }
    Rich { text: StyledText::new(SharedString::from(text)).with_highlights(hl), ranges, links }
}

/// Párrafo de texto; si hay enlaces, el texto es interactivo.
fn inline(id: (&'static str, usize), spans: &[Span], th: &Theme, me: &Entity<NoteView>) -> AnyElement {
    let Rich { text, ranges, links } = rich(spans, th);
    if links.is_empty() {
        return text.into_any_element();
    }
    let me = me.clone();
    InteractiveText::new(id, text)
        .on_click(ranges, move |i, window, cx| {
            let (link, new_pane) = (links[i].clone(), window.modifiers().platform);
            me.update(cx, |_, cx| cx.emit(NoteEvent::Link { link, new_pane }));
        })
        .into_any_element()
}

fn render_block(ix: usize, node: &Node, exec: Option<&ExecBlock>, status: Option<StepState>, me: &Entity<NoteView>, th: &Theme, mono: &SharedString) -> AnyElement {
    let (muted, border) = (th.muted, th.border);
    match &node.block {
        Block::Heading { level, spans } => {
            let size = match level {
                1 => 24.,
                2 => 20.,
                3 => 17.,
                _ => 15.,
            };
            div().mt_2().text_size(px(size)).font_weight(FontWeight::BOLD).child(inline(("note-h", ix), spans, th, me)).into_any_element()
        }
        Block::Paragraph(spans) => div().text_size(px(14.)).line_height(px(21.)).child(inline(("note-p", ix), spans, th, me)).into_any_element(),
        Block::ListItem { depth, number, task, spans } => {
            let marker = match (task, number) {
                (Some(true), _) => "☑".to_owned(),
                (Some(false), _) => "☐".to_owned(),
                (None, Some(n)) => format!("{n}."),
                (None, None) => "•".to_owned(),
            };
            div()
                .flex()
                .gap_2()
                .pl(px(8. + *depth as f32 * 18.))
                .text_size(px(14.))
                .line_height(px(21.))
                .child(div().flex_none().min_w(px(16.)).text_color(rgb(muted)).child(marker))
                .child(div().flex_1().min_w_0().child(inline(("note-li", ix), spans, th, me)))
                .into_any_element()
        }
        Block::Quote(spans) => div()
            .pl_3()
            .border_l_2()
            .border_color(rgb(th.accent))
            .text_color(rgb(muted))
            .text_size(px(14.))
            .line_height(px(21.))
            .child(inline(("note-q", ix), spans, th, me))
            .into_any_element(),
        Block::Rule => div().my_2().h(px(1.)).bg(rgb(border)).into_any_element(),
        Block::Table { aligns, head, rows } => {
            let cell = |i: usize, spans: &Vec<Span>, bold: bool| {
                let align = aligns.get(i).copied().unwrap_or(Align::Left);
                div()
                    .flex_1()
                    .min_w_0()
                    .px_2()
                    .py_1()
                    .text_size(px(13.))
                    .when(bold, |d| d.font_weight(FontWeight::BOLD))
                    .when(align == Align::Center, |d| d.text_center())
                    .when(align == Align::Right, |d| d.text_right())
                    .child(rich(spans, th).text)
            };
            div()
                .flex()
                .flex_col()
                .rounded_md()
                .border_1()
                .border_color(rgb(border))
                .child(div().flex().bg(rgb(th.surface_hover)).children(head.iter().enumerate().map(|(i, c)| cell(i, c, true))))
                .children(rows.iter().map(|r| div().flex().border_t_1().border_color(rgb(border)).children(r.iter().enumerate().map(|(i, c)| cell(i, c, false))).into_any_element()))
                .into_any_element()
        }
        Block::Code { lang, text } => code_block(ix, lang.as_deref(), text, exec, status, me, th, mono),
        // Las imágenes se pintan con `image_block` (necesita la ventana y la caché).
        Block::Image { .. } => div().into_any_element(),
    }
}

/// `![alt](src)`: la imagen reducida al ancho de la nota. Mientras carga o si falla, un recuadro con
/// texto; las URLs remotas no se descargan.
fn image_block(src: &str, alt: &str, base: &Path, me: &Entity<NoteView>, th: &Theme, window: &mut Window, cx: &mut App) -> AnyElement {
    for dropped in crate::images::take_dropped(cx) {
        let _ = window.drop_image(dropped);
    }
    let boxed = |text: String| div().px_3().py_2().rounded_md().border_1().border_color(rgb(th.border)).text_size(px(12.)).text_color(rgb(th.muted)).child(text).into_any_element();
    let Some(path) = crate::images::resolve_src(src, base) else {
        return boxed(t!("note-image-remote", name = if alt.is_empty() { src.to_owned() } else { alt.to_owned() }));
    };
    let weak = me.downgrade();
    let waiter: Rc<dyn Fn(&mut App)> = Rc::new(move |cx| {
        let _ = weak.update(cx, |v, cx| v.images_changed(cx));
    });
    match crate::images::lookup(cx, &path, (CONTENT_WIDTH * 2.) as u32, waiter) {
        crate::images::Lookup::Loading => boxed(t!("note-image-loading")),
        crate::images::Lookup::Failed => boxed(t!("note-image-failed", path = path.display().to_string())),
        crate::images::Lookup::Ready(img, (w, h)) => {
            // 1 px = 1 punto hasta el ancho de la nota; más grande se reduce (y se ve nítida en Retina).
            let lw = (w as f32).min(CONTENT_WIDTH);
            let lh = lw * h as f32 / w.max(1) as f32;
            div().child(gpui::img(gpui::ImageSource::Render(img)).w(px(lw)).h(px(lh)).rounded_md()).into_any_element()
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn code_block(ix: usize, lang: Option<&str>, text: &str, exec: Option<&ExecBlock>, status: Option<StepState>, me: &Entity<NoteView>, th: &Theme, mono: &SharedString) -> AnyElement {
    let (fg, muted, border, hover) = (th.fg, th.muted, th.border, th.surface_hover);
    let info = lang.map(bt_wiki::exec::parse_info);
    let hl_lang = highlight::lang_of(info.as_ref().map_or("", |i| i.lang.as_str()));
    let tokens: Vec<_> = highlight::highlight(hl_lang, text).into_iter().map(|(r, t)| (r, token_style(th, t))).collect();
    let label = match (&info, exec) {
        (Some(i), _) if i.title.is_some() => i.title.clone(),
        (Some(i), _) if !i.lang.is_empty() => Some(i.lang.clone()),
        _ => None,
    };
    let flags: Vec<&'static str> = info.iter().flat_map(|i| [i.confirm.then_some("confirm"), i.skip.then_some("skip")]).flatten().collect();
    let group: SharedString = format!("code-{ix}").into();
    let copy_text = text.to_owned();
    let exec_ix = exec.map(|b| b.index);
    let glyph = match status {
        Some(StepState::Running) => Some(('⏳', th.warning)),
        Some(StepState::Done) => Some(('✓', th.success)),
        Some(StepState::Failed(_)) => Some(('✗', th.error)),
        Some(StepState::Skipped) => Some(('⊘', th.muted)),
        _ => None,
    };
    let action_btn = |id: &'static str, label: String, req: fn(usize) -> Req| {
        let me = me.clone();
        div()
            .id((id, ix))
            .flex_none()
            .px_1()
            .rounded_sm()
            .cursor_pointer()
            .invisible()
            .group_hover(group.clone(), |d| d.visible())
            .hover(move |d| d.bg(rgb(hover)).text_color(rgb(fg)))
            .on_click(move |_, window, cx| {
                if let Some(i) = exec_ix {
                    me.update(cx, |v, cx| v.request(req(i), window, cx));
                }
            })
            .child(label)
    };
    div()
        .group(group.clone())
        .relative()
        .rounded_md()
        .bg(rgb(th.code_bg))
        .border_1()
        .border_color(rgb(border))
        // Los bloques ejecutables llevan una marca de acento a la izquierda.
        .when(exec.is_some(), |d| d.child(div().absolute().top_0().left_0().bottom_0().w(px(2.)).rounded_l_md().bg(rgb(th.accent))))
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .px_3()
                .pt_1()
                .text_size(px(10.))
                .text_color(rgb(muted))
                .child(div().flex_1().min_w_0().truncate().child(label.unwrap_or_default()))
                .children(flags.into_iter().map(|f| div().flex_none().px_1().rounded_sm().bg(rgb(hover)).child(f)))
                .children(glyph.map(|(g, c)| div().flex_none().text_size(px(12.)).text_color(rgb(c)).child(g.to_string())))
                .when(exec.is_some(), |d| {
                    d.child(action_btn("note-insert", t!("note-insert"), Req::Insert)).child(action_btn("note-run", t!("note-run"), Req::Run))
                })
                .child(
                    div()
                        .id(("note-copy", ix))
                        .flex_none()
                        .px_1()
                        .rounded_sm()
                        .text_size(px(12.))
                        .cursor_pointer()
                        .invisible()
                        .group_hover(group, |d| d.visible())
                        .hover(move |d| d.bg(rgb(hover)).text_color(rgb(fg)))
                        .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(copy_text.clone())))
                        .child("⧉"),
                ),
        )
        .child(
            div()
                .px_3()
                .pb_2()
                .font_family(mono.clone())
                .text_size(px(12.5))
                .line_height(px(18.))
                .child(StyledText::new(SharedString::from(text.to_owned())).with_highlights(tokens)),
        )
        .into_any_element()
}
