//! Almacén de la sesión restaurable: cada ventana publica su estado; el guardado se agrupa
//! (debounce) y escribe en el pool de fondo. Sin temporizadores en reposo: solo uno de disparo
//! tras un cambio.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

use bt_config::session::{Session, WindowState};
use gpui::{App, AppContext as _, BorrowAppContext as _, Global, Task};

const DEBOUNCE: Duration = Duration::from_millis(500);

#[derive(Default)]
struct Store {
    path: Option<PathBuf>,
    windows: BTreeMap<u64, WindowState>,
    next_key: u64,
    task: Option<Task<()>>,
}

impl Global for Store {}

/// Activa el almacén. `path = None`: desactivado (bench o `restore_session = false`).
pub fn init(cx: &mut App, path: Option<PathBuf>) {
    cx.set_global(Store { path, ..Default::default() });
}

pub fn enabled(cx: &App) -> bool {
    cx.try_global::<Store>().is_some_and(|s| s.path.is_some())
}

/// Clave única de una ventana nueva.
pub fn next_key(cx: &mut App) -> u64 {
    if !cx.has_global::<Store>() {
        cx.set_global(Store::default());
    }
    cx.update_global::<Store, _>(|s, _| {
        s.next_key += 1;
        s.next_key
    })
}

/// Publica el estado de una ventana (`None` = la ventana se cerró de verdad: se guarda ya).
pub fn update(cx: &mut App, key: u64, state: Option<WindowState>) {
    if !enabled(cx) {
        return;
    }
    let closed = state.is_none();
    cx.update_global::<Store, _>(|s, cx| {
        match state {
            Some(st) => {
                s.windows.insert(key, st);
            }
            None => {
                s.windows.remove(&key);
            }
        }
        if closed {
            s.task = None;
            s.write(cx);
        } else {
            // Un único temporizador de un disparo; una nueva petición sustituye al anterior.
            s.task = Some(cx.spawn(async move |cx| {
                cx.background_executor().timer(DEBOUNCE).await;
                let _ = cx.update(|cx| cx.update_global::<Store, _>(|s, cx| s.write(cx)));
            }));
        }
    });
}

/// Guarda ya y de forma síncrona (⌘Q): el proceso va a terminar.
pub fn flush(cx: &mut App) {
    if !enabled(cx) {
        return;
    }
    let s = cx.global::<Store>();
    if let Some(path) = &s.path {
        let _ = Session::new(s.windows.values().cloned().collect()).save(path);
    }
}

impl Store {
    fn write(&mut self, cx: &mut App) {
        let Some(path) = self.path.clone() else { return };
        let session = Session::new(self.windows.values().cloned().collect());
        cx.background_spawn(async move {
            if let Err(e) = session.save(&path) {
                tracing::warn!("no se pudo guardar la sesión: {e}");
            }
        })
        .detach();
    }
}
