//! Configuración viva: `config.toml` + temas, como global de GPUI (§6.13).
//!
//! Recarga en caliente: el watcher de `bt-config` avisa; la lectura y el parseo corren en el pool de
//! fondo (nunca bloquean la UI) y el resultado se aplica en el hilo principal. Un error de parseo
//! conserva la última configuración válida y muestra un toast. Cada `set_global::<Settings>` avisa a
//! los observadores (ventanas, menú) que se redibujan sin reiniciar.

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use bt_config::theme::{self, Theme};
use bt_config::Config;
use bt_i18n::{t, Lang};
use futures::StreamExt;
use gpui::{App, BorrowAppContext, Global, SharedString};

use crate::terminal::TerminalSettings;

const DEBOUNCE: Duration = Duration::from_millis(120);
const FONT_STEP: f32 = 1.0;

#[derive(Clone, Debug)]
pub struct Toast {
    /// Distingue avisos sucesivos con el mismo texto.
    pub id: u64,
    pub message: SharedString,
}

pub struct Settings {
    pub config: Config,
    pub terminal: Rc<TerminalSettings>,
    pub theme: Arc<Theme>,
    pub toast: Option<Toast>,
    custom_themes: Vec<Theme>,
    /// Ajuste de tamaño de fuente en vuelo (⌘+ / ⌘− / ⌘0); no se escribe en el config.
    font_delta: f32,
    toast_seq: u64,
    config_path: Option<PathBuf>,
}

impl Global for Settings {}

impl Settings {
    pub fn get(cx: &App) -> &Settings {
        cx.global::<Settings>()
    }

    fn terminal_settings(config: &Config, font_delta: f32) -> Rc<TerminalSettings> {
        let mut c = config.clone();
        c.appearance.font_size = (c.appearance.font_size + font_delta).clamp(6.0, 72.0);
        Rc::new(TerminalSettings::from_config(&c))
    }

    fn resolve_theme(config: &Config, custom: &[Theme], cx: &App) -> Arc<Theme> {
        Arc::new(theme::resolve(&config.appearance, crate::theme::is_dark(cx.window_appearance()), custom))
    }
}

fn apply_language(config: &Config) {
    bt_i18n::set_language(Lang::resolve(&config.language, &bt_term::pty::system_lang()));
}

/// Instala la configuración inicial. `path = None` (bench) no carga temas ni vigila nada.
pub fn init(cx: &mut App, config: Config, path: Option<PathBuf>) {
    apply_language(&config);
    bt_platform::secure_input::set(config.privacy.secure_keyboard_entry);
    let custom = path.as_deref().and_then(theme::themes_dir).map(|d| theme::load_custom(&d).0).unwrap_or_default();
    let theme = Settings::resolve_theme(&config, &custom, cx);
    crate::theme::set(cx, theme.clone());
    let warnings = crate::keymap::bind_all(cx, &config.keybindings);
    for w in &warnings {
        tracing::warn!("{w}");
    }
    let toast = warnings.first().map(|w| Toast { id: 1, message: w.clone().into() });
    cx.set_global(Settings {
        terminal: Settings::terminal_settings(&config, 0.0),
        config,
        theme,
        toast_seq: u64::from(toast.is_some()),
        toast,
        custom_themes: custom,
        font_delta: 0.0,
        config_path: path,
    });
}

/// Vigila `config.toml` y `themes/` y aplica los cambios. Sin efecto si no hay ruta.
pub fn watch(cx: &mut App) {
    let Some(path) = Settings::get(cx).config_path.clone() else { return };
    let Some(dir) = path.parent().map(PathBuf::from) else { return };
    let (tx, mut rx) = futures::channel::mpsc::unbounded::<()>();
    let watcher = match bt_config::watch::watch(&dir, move || {
        let _ = tx.unbounded_send(());
    }) {
        Ok(w) => w,
        Err(e) => {
            tracing::warn!("no se pudo vigilar {}: {e}", dir.display());
            return;
        }
    };
    cx.spawn(async move |cx| {
        let _watcher = watcher; // vive mientras viva la tarea
        while rx.next().await.is_some() {
            // Los editores escriben en ráfagas: se espera a que se calme y se vacía el canal.
            cx.background_executor().timer(DEBOUNCE).await;
            while rx.try_recv().is_ok() {}
            let (p, d) = (path.clone(), dir.join("themes"));
            let loaded = cx.background_executor().spawn(async move { (Config::try_load_from(&p), theme::load_custom(&d)) }).await;
            if cx.update(|cx| apply_reload(cx, loaded)).is_err() {
                break;
            }
        }
    })
    .detach();
}

fn apply_reload(cx: &mut App, (config, (themes, theme_errors)): (Result<Config, String>, (Vec<Theme>, Vec<String>))) {
    let cur = cx.global::<Settings>();
    let (mut config_now, mut custom, mut delta, mut toast_seq, path) =
        (cur.config.clone(), cur.custom_themes.clone(), cur.font_delta, cur.toast_seq, cur.config_path.clone());
    let mut message = None;
    match config {
        Ok(new) => {
            if new.appearance.font_size != config_now.appearance.font_size {
                delta = 0.0;
            }
            config_now = new;
        }
        // Se conserva la última configuración válida.
        Err(e) => message = Some(t!("config-error", message = e)),
    }
    custom = if themes != custom { themes } else { custom };
    if message.is_none() {
        message = theme_errors.into_iter().next().map(|e| t!("theme-error", message = e));
    }
    if message.is_none() {
        // El primer aviso de atajos (id desconocido, conflicto…) se muestra como toast.
        message = bt_input::actions::resolve(&config_now.keybindings).warnings.into_iter().next();
    }
    let unchanged = {
        let cur = cx.global::<Settings>();
        cur.config == config_now && cur.custom_themes == custom && message.is_none()
    };
    if unchanged {
        return;
    }
    apply_language(&config_now);
    if cx.global::<Settings>().config.privacy != config_now.privacy {
        bt_platform::secure_input::set(config_now.privacy.secure_keyboard_entry);
    }
    crate::keymap::bind_all(cx, &config_now.keybindings);
    let theme = Settings::resolve_theme(&config_now, &custom, cx);
    crate::theme::set(cx, theme.clone());
    let toast = message.map(|m| {
        toast_seq += 1;
        Toast { id: toast_seq, message: m.into() }
    });
    cx.set_global(Settings {
        terminal: Settings::terminal_settings(&config_now, delta),
        config: config_now,
        theme,
        toast,
        custom_themes: custom,
        font_delta: delta,
        toast_seq,
        config_path: path,
    });
}

#[derive(Clone, Copy)]
pub enum FontAdjust {
    Increase,
    Decrease,
    Reset,
}

/// ⌘+ / ⌘− / ⌘0: cambia el tamaño de fuente en vuelo.
pub fn adjust_font(cx: &mut App, adj: FontAdjust) {
    cx.update_global::<Settings, _>(|s, _| {
        s.font_delta = match adj {
            FontAdjust::Increase => s.font_delta + FONT_STEP,
            FontAdjust::Decrease => s.font_delta - FONT_STEP,
            FontAdjust::Reset => 0.0,
        };
        s.terminal = Settings::terminal_settings(&s.config, s.font_delta);
    });
}

/// Nombres de todos los temas (de fábrica y personalizados) para la paleta.
pub fn theme_names(cx: &App) -> Vec<String> {
    let mut names: Vec<String> = theme::builtin().into_iter().map(|t| t.name).collect();
    for t in &cx.global::<Settings>().custom_themes {
        if !names.iter().any(|n| n.eq_ignore_ascii_case(&t.name)) {
            names.push(t.name.clone());
        }
    }
    names
}

/// Nombre de tema configurado ahora (`system` o un nombre).
pub fn theme_setting(cx: &App) -> String {
    cx.global::<Settings>().config.appearance.theme.clone()
}

/// Aplica un tema por nombre en vuelo (vista previa de la paleta). No escribe en `config.toml`: la
/// siguiente recarga del fichero vuelve al tema configurado.
pub fn apply_theme_name(cx: &mut App, name: &str) {
    let cur = cx.global::<Settings>();
    if cur.config.appearance.theme == name {
        return;
    }
    let mut config = cur.config.clone();
    config.appearance.theme = name.to_owned();
    let theme = Settings::resolve_theme(&config, &cur.custom_themes, cx);
    crate::theme::set(cx, theme.clone());
    cx.update_global::<Settings, _>(|s, _| {
        s.terminal = Settings::terminal_settings(&config, s.font_delta);
        s.config = config;
        s.theme = theme;
    });
}

/// El aspecto del sistema cambió: si el tema es `system`, se vuelve a elegir.
pub fn system_appearance_changed(cx: &mut App) {
    let cur = cx.global::<Settings>();
    if !cur.config.appearance.theme.eq_ignore_ascii_case("system") {
        return;
    }
    let theme = Settings::resolve_theme(&cur.config, &cur.custom_themes, cx);
    if *theme == *cur.theme {
        return;
    }
    crate::theme::set(cx, theme.clone());
    cx.update_global::<Settings, _>(|s, _| s.theme = theme);
}
