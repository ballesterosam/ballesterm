//! Almacén en memoria de las sesiones guardadas con nombre (`sessions.json`). La lectura inicial y
//! cada escritura van al pool de fondo; los menús leen siempre esta caché, nunca el disco. Sin
//! temporizadores: solo el trabajo de fondo que dispara un cambio.

use std::path::PathBuf;

use bt_config::saved_sessions::SavedSessions;
use bt_config::session::TabState;
use gpui::{App, AppContext as _, BorrowAppContext as _, Global, Task};

/// Carga una sesión guardada en una pestaña nueva de la ventana activa.
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = workspace, no_json)]
pub struct LoadSession {
    pub name: String,
}

/// Borra una sesión guardada.
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = workspace, no_json)]
pub struct DeleteSession {
    pub name: String,
}

#[derive(Default)]
struct Store {
    path: Option<PathBuf>,
    data: SavedSessions,
    task: Option<Task<()>>,
}

impl Global for Store {}

/// Activa el almacén y lee el fichero en segundo plano. `path = None`: desactivado (bench).
/// Al terminar la lectura se notifica el global, de modo que los menús se reconstruyen.
pub fn init(cx: &mut App, path: Option<PathBuf>) {
    cx.set_global(Store { path: path.clone(), ..Default::default() });
    let Some(path) = path else { return };
    let load = cx.background_spawn(async move { SavedSessions::load(&path) });
    cx.spawn(async move |cx| {
        let loaded = load.await;
        let _ = cx.update(|cx| {
            cx.update_global::<Store, _>(|s, _| {
                // Si ya se guardó algo mientras se leía, lo nuevo manda sobre lo leído.
                for item in loaded.items {
                    if !s.data.contains(&item.name) {
                        s.data.items.push(item);
                    }
                }
            });
        });
    })
    .detach();
}

/// Avisa cuando cambia la lista (guardar, borrar o terminar la lectura inicial).
pub fn observe(cx: &mut App, f: impl FnMut(&mut App) + 'static) {
    cx.observe_global::<Store>(f).detach();
}

pub fn enabled(cx: &App) -> bool {
    cx.try_global::<Store>().is_some_and(|s| s.path.is_some())
}

pub fn names(cx: &App) -> Vec<String> {
    cx.try_global::<Store>().map(|s| s.data.names().map(str::to_owned).collect()).unwrap_or_default()
}

pub fn contains(cx: &App, name: &str) -> bool {
    cx.try_global::<Store>().is_some_and(|s| s.data.contains(name.trim()))
}

pub fn get(cx: &App, name: &str) -> Option<TabState> {
    cx.try_global::<Store>()?.data.get(name).cloned()
}

/// Guarda o sobrescribe una sesión. `false` si no hay almacén o la pestaña no se puede guardar.
pub fn save(cx: &mut App, name: &str, tab: &TabState) -> bool {
    if !enabled(cx) {
        return false;
    }
    cx.update_global::<Store, _>(|s, cx| {
        let ok = s.data.upsert(name, tab);
        if ok {
            s.write(cx);
        }
        ok
    })
}

pub fn remove(cx: &mut App, name: &str) -> bool {
    if !enabled(cx) {
        return false;
    }
    cx.update_global::<Store, _>(|s, cx| {
        let ok = s.data.remove(name);
        if ok {
            s.write(cx);
        }
        ok
    })
}

impl Store {
    fn write(&mut self, cx: &mut App) {
        let Some(path) = self.path.clone() else { return };
        let data = self.data.clone();
        // La última escritura sustituye a la pendiente; una en curso termina entera.
        self.task = Some(cx.background_spawn(async move {
            if let Err(e) = data.save(&path) {
                tracing::warn!("no se pudieron guardar las sesiones: {e}");
            }
        }));
    }
}
