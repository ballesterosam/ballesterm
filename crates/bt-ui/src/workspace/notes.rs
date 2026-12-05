//! Paneles de Nota dentro de las pestañas (§3.7). Submódulo de `workspace`.

use super::*;
use crate::note::{NoteEvent, NoteView};
use bt_wiki::index::Index;
use bt_wiki::links;
use bt_wiki::markdown::Link;
use std::path::{Path, PathBuf};

impl Workspace {
    /// Raíz de proyecto a la que pertenece una nota (para el `cwd="…"` relativo de sus bloques).
    fn project_dir_of(&self, path: &Path) -> Option<PathBuf> {
        self.wiki_roots().iter().find(|r| path.starts_with(&r.dir)).and_then(|r| r.project_dir.clone())
    }

    /// Crea la vista de una nota y engancha sus eventos y su foco.
    pub(super) fn spawn_note_pane(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> (PaneId, NotePane) {
        let project_dir = self.project_dir_of(&path);
        let view = cx.new(|cx| NoteView::new(path, project_dir, cx));
        let pane_id = self.next_id;
        self.next_id += 1;
        let events = cx.subscribe_in(&view, window, move |ws, _, ev: &NoteEvent, window, cx| ws.note_event(pane_id, ev, window, cx));
        let focus = cx.on_focus_in(&view.focus_handle(cx), window, move |ws, _, cx| {
            if let Some(tab) = ws.tabs.iter_mut().find(|t| t.notes.contains_key(&pane_id)) {
                tab.active_pane = pane_id;
                tab.last_note = Some(pane_id);
                cx.notify();
            }
        });
        (pane_id, NotePane { view, _subs: vec![events, focus] })
    }

    /// Abre una nota en la pestaña activa: si ya está abierta, la enfoca; si hay una nota
    /// enfocada antes, la sustituye (salvo `new_pane`, `⌘`+clic); si no, panel nuevo junto al activo.
    pub(super) fn open_note_path(&mut self, path: PathBuf, new_pane: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(self.active) else { return };
        if let Some(id) = tab.notes.iter().find(|(_, n)| n.view.read(cx).path() == path).map(|(id, _)| *id) {
            return self.focus_note_pane(id, window, cx);
        }
        let reuse = if new_pane { None } else { tab.last_note.filter(|id| tab.notes.contains_key(id)) };
        if let Some(id) = reuse {
            let view = tab.notes[&id].view.clone();
            let project_dir = self.project_dir_of(&path);
            view.update(cx, |v, cx| v.set_path(path, project_dir, cx));
            self.focus_note_pane(id, window, cx);
            return;
        }
        let axis = match Settings::get(cx).config.wiki.open_in {
            bt_config::OpenIn::SplitDown => Axis::Vertical,
            _ => Axis::Horizontal,
        };
        let (id, pane) = self.spawn_note_pane(path, window, cx);
        let tab = &mut self.tabs[self.active];
        // La nota es el primer panel: la más cercana a la barra izquierda (o la de arriba).
        tab.tree.prepend(axis, id, 0.45);
        tab.notes.insert(id, pane);
        tab.active_pane = id;
        tab.last_note = Some(id);
        tab.zoomed = None;
        window.focus(&tab.active_focus(cx));
        self.save_state(cx);
        cx.notify();
    }

    fn focus_note_pane(&mut self, id: PaneId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get_mut(self.active) else { return };
        tab.active_pane = id;
        tab.last_note = Some(id);
        if tab.zoomed.is_some() {
            tab.zoomed = Some(id);
        }
        window.focus(&tab.active_focus(cx));
        self.save_state(cx);
        cx.notify();
    }

    fn note_event(&mut self, pane_id: PaneId, ev: &NoteEvent, window: &mut Window, cx: &mut Context<Self>) {
        match ev {
            NoteEvent::Blur => {
                if let Some(t) = self.tabs.get(self.active) {
                    window.focus(&t.terminal().focus_handle(cx));
                }
            }
            // Se cierra fuera del evento: la vista que lo emitió no puede soltarse dentro de su propio `update`.
            NoteEvent::Close => cx.defer_in(window, move |ws, window, cx| ws.remove_pane(pane_id, window, cx)),
            NoteEvent::Exec { .. } | NoteEvent::RunAll(_) | NoteEvent::RunCtl(_) => self.note_run_event(pane_id, ev, window, cx),
            NoteEvent::Link { link, new_pane } => {
                let from = self.tabs.iter().find_map(|t| t.notes.get(&pane_id)).map(|n| n.view.read(cx).path().to_path_buf());
                if let Some(from) = from {
                    self.open_link(&from, link, *new_pane, window, cx);
                }
            }
        }
    }

    /// Resuelve un enlace de una nota: wikilink, ruta relativa o URL.
    fn open_link(&mut self, from: &Path, link: &Link, new_pane: bool, window: &mut Window, cx: &mut Context<Self>) {
        if link.wiki {
            let root = self.wiki_roots().iter().position(|r| from.starts_with(&r.dir)).unwrap_or(0);
            let found = self.wiki_index().resolve_wikilink(&link.target, root).map(|d| d.path.clone());
            return match found {
                Some(p) => self.open_note_path(p, new_pane, window, cx),
                None => self.show_toast(t!("note-link-missing", name = link.target.trim().to_owned()).into(), cx),
            };
        }
        if links::is_external(&link.target) {
            let t = link.target.trim();
            // Solo esquemas de red y correo: nada de `file:` ni esquemas de aplicaciones desde una nota.
            if ["http://", "https://", "mailto:"].iter().any(|s| t.to_ascii_lowercase().starts_with(s)) {
                cx.open_url(t);
            } else if !t.starts_with('#') {
                self.show_toast(t!("note-link-external", url = t.to_owned()).into(), cx);
            }
            return;
        }
        match links::resolve_relative(from, &link.target) {
            Some(p) if p.is_file() && bt_wiki::tree::is_note(&p) => self.open_note_path(p, new_pane, window, cx),
            Some(p) if p.is_file() => cx.open_with_system(&p),
            _ => self.show_toast(t!("note-link-missing", name = link.target.trim().to_owned()).into(), cx),
        }
    }

    /// Índice de notas (para wikilinks, ⌘P y ⌘⇧F): se construye la primera vez que hace falta y
    /// se mantiene al día con los avisos del watcher.
    pub(super) fn wiki_index(&mut self) -> &Index {
        if self.wiki_index_slot().is_none() {
            let mut idx = Index::default();
            idx.rebuild(self.wiki_roots().iter().map(|r| r.dir.clone()).collect());
            *self.wiki_index_slot() = Some(idx);
        }
        self.wiki_index_slot().as_ref().expect("índice recién creado")
    }

    /// Cambios en disco: las notas abiertas que cambiaron se recargan y el índice se actualiza.
    pub(super) fn notes_changed(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) {
        if let Some(idx) = self.wiki_index_slot() {
            for p in paths {
                if bt_wiki::tree::is_note(p) {
                    idx.refresh(p);
                } else if !p.exists() {
                    idx.remove_dir(p);
                }
            }
        }
        let views: Vec<Entity<NoteView>> = self
            .tabs
            .iter()
            .flat_map(|t| t.notes.values())
            .filter(|n| {
                let v = n.view.read(cx);
                paths.iter().any(|p| p == v.canonical_path() || p == v.path())
            })
            .map(|n| n.view.clone())
            .collect();
        for v in views {
            v.update(cx, |v, cx| v.reload(cx));
        }
    }

    /// Una nota o carpeta cambió de ruta (renombrada o movida): las notas abiertas la siguen.
    pub(super) fn wiki_path_moved(&mut self, from: &Path, to: &Path, cx: &mut Context<Self>) {
        let moved: Vec<(Entity<NoteView>, PathBuf)> = self
            .tabs
            .iter()
            .flat_map(|t| t.notes.values())
            .filter_map(|n| {
                let p = n.view.read(cx).path().to_path_buf();
                p.strip_prefix(from).ok().map(|rest| (n.view.clone(), if rest.as_os_str().is_empty() { to.to_path_buf() } else { to.join(rest) }))
            })
            .collect();
        for (view, new_path) in moved {
            let project_dir = self.project_dir_of(&new_path);
            view.update(cx, |v, cx| v.set_path(new_path, project_dir, cx));
        }
        self.save_state(cx);
    }
}
