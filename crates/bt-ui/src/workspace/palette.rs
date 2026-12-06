//! Paleta de comandos (⌘K, §3.11): acciones con su atajo, pestañas abiertas, notas de la wiki y
//! temas con vista previa en vivo. Reutiliza el overlay de `quick` (⌘P).

use super::quick::{Item, Kind, Quick};
use super::*;
use crate::widgets::input::{InputEvent, TextInput};
use nucleo_matcher::pattern::{AtomKind, CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};

/// Con la consulta vacía se listan todas las acciones; con consulta, las mejores.
const MAX_PALETTE: usize = 200;
/// Notas que puede aportar la paleta (el resto está en ⌘P).
const MAX_NOTES: usize = 8;

/// `cmd-shift-d` → `⌘⇧D`.
pub(super) fn pretty_keys(keys: &str) -> String {
    keys.split_whitespace()
        .map(|stroke| {
            let (mods, key) = match stroke.strip_suffix("--") {
                Some(m) => (m, "-"),
                None => stroke.rsplit_once('-').unwrap_or(("", stroke)),
            };
            let mut s = String::new();
            for m in mods.split('-').filter(|m| !m.is_empty()) {
                s.push_str(match m {
                    "cmd" | "super" | "platform" | "secondary" => "⌘",
                    "shift" => "⇧",
                    "alt" | "option" => "⌥",
                    "ctrl" | "control" => "⌃",
                    other => other,
                });
            }
            s.push_str(&match key {
                "enter" => "⏎".to_owned(),
                "up" => "↑".to_owned(),
                "down" => "↓".to_owned(),
                "left" => "←".to_owned(),
                "right" => "→".to_owned(),
                "backspace" => "⌫".to_owned(),
                "tab" => "⇥".to_owned(),
                k => k.to_uppercase(),
            });
            s
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Id de la cadena traducida de una acción: `tab.new` → `act-tab-new`.
pub(super) fn action_label_id(id: &str) -> String {
    format!("act-{}", id.replace(['.', '_'], "-"))
}

/// Acciones que la paleta puede lanzar: (id, etiqueta, primer atajo efectivo).
pub(super) fn palette_actions(overrides: &std::collections::BTreeMap<String, String>) -> Vec<(&'static str, String, String)> {
    let resolved = bt_input::actions::resolve(overrides);
    bt_input::actions::ACTIONS
        .iter()
        .filter(|d| d.id != "app.palette" && crate::keymap::action_by_id(d.id).is_some())
        .map(|d| {
            let key = resolved.bindings.iter().find(|b| b.action == d.id).map(|b| pretty_keys(&b.keys)).unwrap_or_default();
            (d.id, bt_i18n::translate(&action_label_id(d.id), None), key)
        })
        .collect()
}

/// Puntúa `texts` contra la consulta; `None` si no coincide. Con consulta vacía todo vale 0.
struct Scorer {
    matcher: Matcher,
    pattern: Option<Pattern>,
    buf: Vec<char>,
}

impl Scorer {
    fn new(query: &str) -> Self {
        let q = query.trim();
        let pattern = (!q.is_empty()).then(|| Pattern::new(q, CaseMatching::Smart, Normalization::Smart, AtomKind::Fuzzy));
        Self { matcher: Matcher::new(Config::DEFAULT), pattern, buf: Vec::new() }
    }

    fn score(&mut self, text: &str) -> Option<u32> {
        match &self.pattern {
            None => Some(0),
            Some(p) => p.score(Utf32Str::new(text, &mut self.buf), &mut self.matcher),
        }
    }
}

/// Resultados ordenados: sin consulta, en el orden de origen; con consulta, por puntuación.
pub(super) fn rank(query: &str, mut items: Vec<(Item, u32)>) -> Vec<Item> {
    if !query.trim().is_empty() {
        items.sort_by_key(|i| std::cmp::Reverse(i.1));
    }
    items.into_iter().take(MAX_PALETTE).map(|(i, _)| i).collect()
}

impl Workspace {
    pub(super) fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.wiki_ensure_loaded(cx);
        let input = cx.new(|cx| TextInput::new(t!("palette-placeholder"), cx));
        let sub = cx.subscribe_in(&input, window, |ws, _, ev: &InputEvent, window, cx| match ev {
            InputEvent::Changed => ws.quick_refresh(cx),
            InputEvent::Submit(_) => ws.quick_accept(window, cx),
            InputEvent::Cancel => ws.close_quick(window, cx),
        });
        window.focus(&input.focus_handle(cx));
        let actions = palette_actions(&Settings::get(cx).config.keybindings);
        self.quick = Some(Quick { text_mode: false, palette: true, restore_theme: Some(settings::theme_setting(cx)), actions, input, items: Vec::new(), sel: 0, _sub: sub });
        self.quick_refresh(cx);
    }

    pub(super) fn palette_refresh(&mut self, cx: &mut Context<Self>) {
        let Some(q) = &self.quick else { return };
        let query = q.input.read(cx).text().to_owned();
        let mut scorer = Scorer::new(&query);
        let mut found: Vec<(Item, u32)> = Vec::new();
        for (id, label, keys) in &q.actions {
            if let Some(s) = scorer.score(label) {
                found.push((Item::new(Kind::Action(id), label.clone(), keys.clone()), s));
            }
        }
        for ix in 0..self.tabs.len() {
            let title = self.tab_title_at(ix, cx).to_string();
            if let Some(s) = scorer.score(&title) {
                found.push((Item::new(Kind::Tab(ix), title, t!("palette-kind-tab")), s));
            }
        }
        for name in settings::theme_names(cx) {
            let label = t!("palette-theme", name = name.clone());
            if let Some(s) = scorer.score(&label) {
                found.push((Item::new(Kind::Theme(name), label, t!("palette-kind-theme")), s));
            }
        }
        if !query.trim().is_empty() {
            for d in self.wiki_index().find_notes(&query, MAX_NOTES) {
                let mut it = Item::new(Kind::Note, d.title.clone(), d.rel.clone());
                it.set_path(d.path.clone());
                found.push((it, 0));
            }
        }
        let items = rank(&query, found);
        if let Some(q) = &mut self.quick {
            q.items = items;
            q.sel = 0;
        }
        // Escribir nunca cambia el tema: la vista previa solo se activa al moverse con ↑/↓.
        self.palette_restore(cx);
        cx.notify();
    }

    /// Vuelve al tema configurado al abrir la paleta.
    fn palette_restore(&mut self, cx: &mut Context<Self>) {
        if let Some(name) = self.quick.as_ref().and_then(|q| q.restore_theme.clone()) {
            settings::apply_theme_name(cx, &name);
        }
    }

    /// Vista previa en vivo (solo al navegar con ↑/↓): el tema seleccionado se aplica; si se sale de un tema, se restaura.
    pub(super) fn palette_preview(&mut self, cx: &mut Context<Self>) {
        let Some(q) = &self.quick else { return };
        if !q.palette {
            return;
        }
        let target = match q.items.get(q.sel).map(|i| i.kind()) {
            Some(Kind::Theme(name)) => Some(name.clone()),
            _ => q.restore_theme.clone(),
        };
        if let Some(name) = target {
            settings::apply_theme_name(cx, &name);
        }
    }

    /// Abre la paleta, escribe `query` y devuelve cuántos resultados salen; la cierra (bench y pruebas).
    pub fn bench_palette(&mut self, query: &str, window: &mut Window, cx: &mut Context<Self>) -> usize {
        self.open_palette(window, cx);
        if let Some(q) = &self.quick {
            q.input.update(cx, |i, cx| i.set_text(query, cx));
        }
        self.quick_refresh(cx);
        let n = self.quick.as_ref().map_or(0, |q| q.items.len());
        self.close_quick(window, cx);
        n
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_pretty() {
        assert_eq!(pretty_keys("cmd-shift-d"), "⌘⇧D");
        assert_eq!(pretty_keys("cmd--"), "⌘-");
        assert_eq!(pretty_keys("cmd-shift-enter"), "⌘⇧⏎");
        assert_eq!(pretty_keys("ctrl-tab"), "⌃⇥");
        assert_eq!(pretty_keys("cmd-k cmd-s"), "⌘K ⌘S");
    }

    #[test]
    fn every_action_with_an_implementation_has_a_label() {
        for (id, label, _) in palette_actions(&Default::default()) {
            assert_ne!(label, action_label_id(id), "falta la traducción de {id}");
        }
    }

    #[test]
    fn fuzzy_ranks_best_first() {
        let mut s = Scorer::new("nt");
        let a = s.score("New tab").unwrap();
        assert!(a > 0 && s.score("Zoom pane").is_none());
        let items = vec![(Item::new(Kind::Tab(0), "b".into(), String::new()), 1), (Item::new(Kind::Tab(1), "a".into(), String::new()), 9)];
        assert_eq!(rank("x", items)[0].title(), "a");
    }
}
