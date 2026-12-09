//! Anchura de las barras laterales ajustada con el ratón, compartida por todas las ventanas y
//! persistida en `layout.json`. El guardado se agrupa (debounce) y escribe en el pool de fondo.

use std::path::PathBuf;
use std::time::Duration;

use bt_config::layout::{Layout, LEFT_RANGE, RIGHT_RANGE};
use gpui::{App, AppContext as _, BorrowAppContext as _, Global, Task};

use crate::settings::Settings;

const DEBOUNCE: Duration = Duration::from_millis(400);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

#[derive(Default)]
struct Store {
    path: Option<PathBuf>,
    layout: Layout,
    task: Option<Task<()>>,
}

impl Global for Store {}

/// Lee `layout.json` (unos bytes: se lee al vuelo). `path = None`: ni se lee ni se escribe (bench).
pub fn init(cx: &mut App, path: Option<PathBuf>) {
    let layout = path.as_deref().map(Layout::load).unwrap_or_default();
    cx.set_global(Store { path, layout, task: None });
}

/// Anchura vigente: la ajustada con el ratón o, si no hay, la del config.
pub fn width(cx: &App, side: Side) -> f32 {
    let w = &Settings::get(cx).config.window;
    let l = cx.try_global::<Store>().map(|s| s.layout).unwrap_or_default();
    match side {
        Side::Left => l.left_sidebar_width.unwrap_or(w.left_sidebar_width),
        Side::Right => l.right_sidebar_width.unwrap_or(w.right_sidebar_width),
    }
}

/// Fija la anchura (`None` = vuelve a la del config) y programa el guardado.
pub fn set_width(cx: &mut App, side: Side, width: Option<f32>) {
    if !cx.has_global::<Store>() {
        cx.set_global(Store::default());
    }
    cx.update_global::<Store, _>(|s, cx| {
        let (slot, range) = match side {
            Side::Left => (&mut s.layout.left_sidebar_width, LEFT_RANGE),
            Side::Right => (&mut s.layout.right_sidebar_width, RIGHT_RANGE),
        };
        let new = width.map(|w| w.clamp(range.0, range.1).round());
        if *slot == new {
            return;
        }
        *slot = new;
        let Some(path) = s.path.clone() else { return };
        // Un único temporizador de un disparo; una nueva petición sustituye al anterior.
        s.task = Some(cx.spawn(async move |cx| {
            cx.background_executor().timer(DEBOUNCE).await;
            let _ = cx.update(|cx| {
                let layout = cx.global::<Store>().layout;
                cx.background_spawn(async move {
                    if let Err(e) = layout.save(&path) {
                        tracing::warn!("no se pudo guardar la disposición: {e}");
                    }
                })
                .detach();
            });
        }));
    });
}

/// Guarda ya y de forma síncrona (⌘Q): el proceso va a terminar.
pub fn flush(cx: &mut App) {
    let Some(s) = cx.try_global::<Store>() else { return };
    if let (Some(path), Some(_)) = (&s.path, &s.task) {
        let _ = s.layout.save(path);
    }
}
