//! ballesterm: arranque y wiring de la app GPUI.

mod bench;
mod logs;

#[cfg(feature = "mimalloc")]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

use bt_term::Reactor;
use bt_ui::terminal::TerminalSettings;
use bt_ui::workspace::{self, Workspace, WorkspaceOptions, TITLEBAR_HEIGHT};
use gpui::{
    actions, point, prelude::*, px, size, App, Application, Bounds, KeyBinding, Menu, MenuItem, OsAction, TitlebarOptions,
    WindowBounds, WindowOptions,
};

actions!(app, [Quit, About]);

fn main() {
    let bench = bench::Args::parse();
    if bench.is_none() {
        logs::init();
    }
    if std::env::var_os("BALLESTERM_TEST_PANIC").is_some() {
        panic!("BALLESTERM_TEST_PANIC: panic provocado para probar el crash log");
    }
    if bench.is_some() {
        bt_term::marks::enable();
    }
    bt_term::pty::prefetch_system_lang();
    let reactor = Reactor::start().expect("no se pudo arrancar el reactor PTY");

    Application::new().run(move |cx: &mut App| {
        bt_ui::init(cx);
        workspace::bind_keys(cx);
        cx.bind_keys([KeyBinding::new("cmd-q", Quit, None)]);
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.on_action(|_: &About, cx| {
            let msg = format!("ballesterm {}", env!("CARGO_PKG_VERSION"));
            if let Some(w) = cx.active_window() {
                let _ = w.update(cx, |_, window, cx| {
                    // La respuesta no importa: se suelta el receptor.
                    drop(window.prompt(gpui::PromptLevel::Info, &msg, None, &["OK"], cx));
                });
            }
        });
        // La única ventana se cierra con ⌘W: sin ventanas, la app termina.
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        // Menú nativo: cuesta ~3,5 MB de RSS y 10–15 ms si se crea antes del primer frame (ADR 0002).
        // Se instala poco después, fuera del camino del arranque.
        cx.spawn(async |cx| {
            cx.background_executor().timer(std::time::Duration::from_millis(300)).await;
            let _ = cx.update(install_menus);
        })
        .detach();

        // El bench usa los valores por defecto: no depende del config.toml del usuario.
        let config = if bench.is_some() { bt_config::Config::default() } else { bt_config::Config::load() };
        let opts = WorkspaceOptions {
            spawn: bench.as_ref().map(|b| b.spawn_options()).unwrap_or_default(),
            settings: std::rc::Rc::new(TerminalSettings::from_config(&config)),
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
            bench::run(b, reactor.clone(), window, cx);
        }
    });
}

fn install_menus(cx: &mut App) {
    cx.set_menus(vec![
        Menu {
            name: "ballesterm".into(),
            items: vec![MenuItem::action("About ballesterm", About), MenuItem::separator(), MenuItem::action("Quit ballesterm", Quit)],
        },
        Menu {
            name: "Edit".into(),
            items: vec![
                MenuItem::os_action("Copy", bt_ui::terminal::Copy, OsAction::Copy),
                MenuItem::os_action("Paste", bt_ui::terminal::Paste, OsAction::Paste),
                MenuItem::os_action("Select All", bt_ui::terminal::SelectAll, OsAction::SelectAll),
            ],
        },
        Menu { name: "Shell".into(), items: vec![MenuItem::action("Close", bt_ui::workspace::ClosePane)] },
    ]);
}
