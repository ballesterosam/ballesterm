//! ballesterm: arranque y wiring de la app GPUI.

mod bench;
mod logs;

#[cfg(feature = "mimalloc")]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

use bt_term::Reactor;
use bt_i18n::t;
use bt_ui::workspace::{About, NewWindow, Quit, WorkspaceOptions};
use gpui::{App, Application, Menu, MenuItem, OsAction};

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
    // Extrae los scripts de integración del shell en segundo plano (el primer spawn los necesita).
    if let Some(dir) = bt_config::support_dir() {
        let _ = std::thread::Builder::new().name("shell-scripts".into()).spawn(move || {
            let _ = bt_shell::ensure_scripts(&dir);
        });
    }
    let reactor = Reactor::start().expect("no se pudo arrancar el reactor PTY");

    let app = Application::new();
    // Clic en el Dock sin ventanas: abre una nueva (la app sigue viva al cerrar la última).
    app.on_reopen(|cx| {
        if cx.windows().is_empty() {
            bt_ui::workspace::open_window(cx, WorkspaceOptions { spawn: Default::default(), empty: false, restore: None });
        }
    });
    let is_bench = bench.is_some();
    app.run(move |cx: &mut App| {
        // El bench usa los valores por defecto: no depende del config.toml del usuario.
        if bench.is_some() {
            let mut config = bt_config::Config::default();
            config.terminal.prewarm = !bench.as_ref().is_some_and(|b| b.no_prewarm);
            bt_ui::init(cx, config, None);
            bt_ui::workspace::install(cx, reactor.clone(), bench.as_ref().and_then(|b| b.session_path()));
        } else {
            let config = bt_config::Config::load();
            // Sesión: se lee antes de mover la configuración; el bench ni la lee ni la escribe.
            let session_path = bt_config::session::Session::default_path().filter(|_| config.window.restore_session);
            bt_ui::init(cx, config, bt_config::Config::default_path());
            bt_ui::settings::watch(cx);
            bt_ui::workspace::install(cx, reactor.clone(), session_path);
        }
        cx.on_action(|_: &Quit, cx| bt_ui::workspace::quit(cx));
        cx.on_action(|_: &NewWindow, cx| {
            bt_ui::workspace::open_window(cx, WorkspaceOptions { spawn: Default::default(), empty: false, restore: None });
        });
        cx.on_action(|_: &About, cx| {
            let msg = format!("ballesterm {}", env!("CARGO_PKG_VERSION"));
            if let Some(w) = cx.active_window() {
                let _ = w.update(cx, |_, window, cx| {
                    // La respuesta no importa: se suelta el receptor.
                    drop(window.prompt(gpui::PromptLevel::Info, &msg, None, &["OK"], cx));
                });
            }
        });
        // El bench termina con su ventana; la app normal sigue viva sin ventanas (⌘Q la cierra).
        if is_bench {
            cx.on_window_closed(|cx| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
        }
        // Menú nativo: cuesta ~3,5 MB de RSS y 10–15 ms si se crea antes del primer frame (ADR 0002).
        // Se instala poco después, fuera del camino del arranque.
        cx.spawn(async |cx| {
            cx.background_executor().timer(std::time::Duration::from_millis(300)).await;
            let _ = cx.update(|cx| {
                install_menus(cx);
                // Un cambio de idioma en caliente reescribe el menú.
                cx.observe_global::<bt_ui::settings::Settings>(install_menus).detach();
            });
        })
        .detach();

        let saved = if is_bench || !bt_ui::session::enabled(cx) {
            None
        } else {
            bt_config::session::Session::default_path().and_then(|p| bt_config::session::Session::load(&p))
        };
        let window = match (&bench, saved) {
            (None, Some(session)) => {
                let mut first = None;
                for w in session.windows {
                    let h = bt_ui::workspace::open_window(cx, WorkspaceOptions { spawn: Default::default(), empty: false, restore: Some(w) });
                    first = first.or(h);
                }
                first
            }
            _ => {
                let opts = WorkspaceOptions {
                    spawn: bench.as_ref().map(|b| b.spawn_options()).unwrap_or_default(),
                    empty: bench.as_ref().is_some_and(|b| b.empty_window),
                    restore: None,
                };
                bt_ui::workspace::open_window(cx, opts)
            }
        }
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
            items: vec![MenuItem::action(t!("menu-about"), About), MenuItem::separator(), MenuItem::action(t!("menu-quit"), Quit)],
        },
        Menu {
            name: t!("menu-edit").into(),
            items: vec![
                MenuItem::os_action(t!("menu-copy"), bt_ui::terminal::Copy, OsAction::Copy),
                MenuItem::os_action(t!("menu-paste"), bt_ui::terminal::Paste, OsAction::Paste),
                MenuItem::os_action(t!("menu-select-all"), bt_ui::terminal::SelectAll, OsAction::SelectAll),
            ],
        },
        Menu { name: t!("menu-shell").into(), items: vec![MenuItem::action(t!("menu-new-window"), NewWindow), MenuItem::action(t!("tab-new"), bt_ui::workspace::NewTab), MenuItem::action(t!("pane-split-right"), bt_ui::workspace::SplitRight), MenuItem::action(t!("pane-split-down"), bt_ui::workspace::SplitDown), MenuItem::action(t!("menu-close"), bt_ui::workspace::ClosePane)] },
    ]);
}
