//! ballesterm: arranque y wiring de la app GPUI.

mod bench;

#[cfg(feature = "mimalloc")]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

use bt_term::Reactor;
use bt_ui::workspace::{self, Workspace, WorkspaceOptions, TITLEBAR_HEIGHT};
use gpui::{
    actions, point, prelude::*, px, size, App, Application, Bounds, KeyBinding, TitlebarOptions, WindowBounds, WindowOptions,
};

actions!(app, [Quit]);

fn main() {
    let bench = bench::Args::parse();
    if bench.is_some() {
        bt_term::marks::enable();
    }
    let reactor = Reactor::start().expect("no se pudo arrancar el reactor PTY");

    Application::new().run(move |cx: &mut App| {
        bt_ui::init(cx);
        workspace::bind_keys(cx);
        cx.bind_keys([KeyBinding::new("cmd-q", Quit, None)]);
        cx.on_action(|_: &Quit, cx| cx.quit());

        let opts = WorkspaceOptions {
            spawn: bench.as_ref().map(|b| b.spawn_options()).unwrap_or_default(),
            empty: bench.as_ref().is_some_and(|b| b.empty_window),
        };
        let bounds = Bounds::centered(None, size(px(1280.), px(800.)), cx);
        let window = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: Some(TitlebarOptions {
                        title: Some("ballesterm".into()),
                        appears_transparent: true,
                        traffic_light_position: Some(point(px(10.), px((TITLEBAR_HEIGHT - 12.) / 2.))),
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
            )
            .expect("no se pudo abrir la ventana");
        cx.activate(true);

        if let Some(b) = bench {
            bench::run(b, window, cx);
        }
    });
}
