//! ballesterm: arranque y wiring de la app GPUI.

mod bench;
mod cli;
mod helper;
mod logs;

#[cfg(feature = "mimalloc")]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

use bt_term::Reactor;
use bt_i18n::t;
use bt_ui::workspace::{About, InstallCli, NewWindow, Quit, WorkspaceOptions};
use gpui::{actions, App, Application, Menu, MenuItem, OsAction};

actions!(privacy, [ToggleSecureInput]);

/// Desactiva el menú de acentos de macOS al mantener una tecla (`ApplePressAndHoldEnabled`) para
/// que la tecla se repita, como en cualquier terminal. Solo afecta a esta app y debe hacerse
/// antes de crear `NSApplication`.
fn disable_press_and_hold() {
    use std::ffi::{c_char, c_void};
    #[link(name = "objc")]
    unsafe extern "C" {
        fn objc_getClass(name: *const c_char) -> *mut c_void;
        fn sel_registerName(name: *const c_char) -> *mut c_void;
        fn objc_msgSend();
    }
    #[link(name = "Foundation", kind = "framework")]
    unsafe extern "C" {}
    // SAFETY: llamadas estándar al runtime de Objective-C con las firmas exactas de cada selector.
    unsafe {
        type Obj = *mut c_void;
        let send_obj: unsafe extern "C" fn(Obj, Obj) -> Obj = std::mem::transmute(objc_msgSend as *const ());
        let send_str: unsafe extern "C" fn(Obj, Obj, *const c_char) -> Obj = std::mem::transmute(objc_msgSend as *const ());
        let send_bool: unsafe extern "C" fn(Obj, Obj, bool, Obj) = std::mem::transmute(objc_msgSend as *const ());
        let defaults_cls = objc_getClass(c"NSUserDefaults".as_ptr());
        let string_cls = objc_getClass(c"NSString".as_ptr());
        if defaults_cls.is_null() || string_cls.is_null() {
            return;
        }
        let defaults = send_obj(defaults_cls, sel_registerName(c"standardUserDefaults".as_ptr()));
        let key = send_str(string_cls, sel_registerName(c"stringWithUTF8String:".as_ptr()), c"ApplePressAndHoldEnabled".as_ptr());
        if !defaults.is_null() && !key.is_null() {
            send_bool(defaults, sel_registerName(c"setBool:forKey:".as_ptr()), false, key);
        }
    }
}

fn main() {
    // CLI (`ballesterm open`, `--version`…): se resuelve antes de tocar GPUI o el PTY.
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(code) = cli::try_run(&args) {
        std::process::exit(code);
    }
    disable_press_and_hold();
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
    // Auxiliar (hooks de agentes y puertos). El bench no lo lanza: mide solo el núcleo. Debe
    // vivir hasta que `app.run` termine; al soltarlo se cierra su socket y el auxiliar sale.
    let (agent_tx, agent_rx) = bt_ui::agents::channel();
    let helper = if bench.is_none() { helper::start(agent_tx).map(std::sync::Arc::new) } else { None };
    let _helper_alive = helper.clone();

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
            if let Some(dir) = bench.as_ref().and_then(|b| b.wiki_dir()) {
                config.wiki.global_dir = dir.to_string_lossy().into_owned();
            }
            bt_ui::init(cx, config, None);
            bt_ui::workspace::install(cx, reactor.clone(), bench.as_ref().and_then(|b| b.session_path()));
        } else {
            let config = bt_config::Config::load();
            // Sesión: se lee antes de mover la configuración; el bench ni la lee ni la escribe.
            let session_path = bt_config::session::Session::default_path().filter(|_| config.window.restore_session);
            bt_ui::init(cx, config, bt_config::Config::default_path());
            bt_ui::settings::watch(cx);
            bt_ui::agents::install(cx, helper.clone(), agent_rx);
            bt_ui::workspace::install(cx, reactor.clone(), session_path);
            bt_ui::layout::init(cx, bt_config::layout::Layout::default_path());
            // Sesiones guardadas: la lectura va al pool de fondo; no se lee en el bench.
            bt_ui::saved_sessions::init(cx, bt_config::saved_sessions::SavedSessions::default_path());
        }
        cx.on_action(|_: &Quit, cx| bt_ui::workspace::quit(cx));
        cx.on_action(|_: &NewWindow, cx| {
            bt_ui::workspace::open_window(cx, WorkspaceOptions { spawn: Default::default(), empty: false, restore: None });
        });
        cx.on_action(|_: &InstallCli, cx| bt_ui::workspace::install_cli(cx));
        cx.on_action(|_: &ToggleSecureInput, cx| {
            bt_platform::secure_input::toggle();
            // Reescribe el menú para reflejar el estado.
            install_menus(cx);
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
                // Guardar, borrar o terminar de leer las sesiones guardadas reescribe el menú.
                bt_ui::saved_sessions::observe(cx, install_menus);
            });
        })
        .detach();

        let saved = if is_bench || !bt_ui::session::enabled(cx) {
            None
        } else {
            bt_config::session::Session::default_path().and_then(|p| bt_config::session::Session::load(&p))
        };
        // `ballesterm open` con la app cerrada: además de lo restaurado, una ventana en esa carpeta.
        let open_dir = if is_bench { None } else { cli::startup_dir() };
        let window = match (&bench, saved) {
            (None, Some(session)) => {
                let mut first = None;
                for w in session.windows {
                    let h = bt_ui::workspace::open_window(cx, WorkspaceOptions { spawn: Default::default(), empty: false, restore: Some(w) });
                    first = first.or(h);
                }
                if let Some(dir) = open_dir {
                    bt_ui::workspace::open_in(cx, dir);
                }
                first
            }
            _ => {
                let mut spawn = bench.as_ref().map(|b| b.spawn_options()).unwrap_or_default();
                spawn.cwd = open_dir.or(spawn.cwd);
                let opts = WorkspaceOptions {
                    spawn,
                    empty: bench.as_ref().is_some_and(|b| b.empty_window),
                    restore: None,
                };
                bt_ui::workspace::open_window(cx, opts)
            }
        }
        .expect("no se pudo abrir la ventana");
        cx.activate(true);
        if !is_bench {
            bt_ui::a11y::install(cx);
        }

        if let Some(b) = bench {
            bench::run(b, reactor.clone(), window, cx);
        }
    });
}

fn install_menus(cx: &mut App) {
    // Sesiones guardadas: «Guardar», una entrada por sesión (cargar) y el submenú de borrado.
    let sessions = bt_ui::saved_sessions::names(cx);
    let mut session_items = vec![MenuItem::action(t!("menu-session-save"), bt_ui::workspace::SaveSession), MenuItem::separator()];
    session_items.extend(sessions.iter().map(|n| MenuItem::action(n.clone(), bt_ui::saved_sessions::LoadSession { name: n.clone() })));
    if sessions.is_empty() {
        session_items.push(MenuItem::action(t!("menu-session-none"), gpui::NoAction));
    } else {
        session_items.push(MenuItem::separator());
        session_items.push(MenuItem::submenu(Menu {
            name: t!("menu-session-delete").into(),
            items: sessions.iter().map(|n| MenuItem::action(n.clone(), bt_ui::saved_sessions::DeleteSession { name: n.clone() })).collect(),
        }));
    }
    cx.set_menus(vec![
        Menu {
            name: "ballesterm".into(),
            items: vec![MenuItem::action(t!("menu-about"), About), MenuItem::action(t!("menu-install-cli"), InstallCli), MenuItem::action(if bt_platform::secure_input::is_on() { t!("menu-secure-input-off") } else { t!("menu-secure-input-on") }, ToggleSecureInput), MenuItem::separator(), MenuItem::action(t!("menu-quit"), Quit)],
        },
        Menu {
            name: t!("menu-edit").into(),
            items: vec![
                MenuItem::os_action(t!("menu-copy"), bt_ui::terminal::Copy, OsAction::Copy),
                MenuItem::os_action(t!("menu-paste"), bt_ui::terminal::Paste, OsAction::Paste),
                MenuItem::os_action(t!("menu-select-all"), bt_ui::terminal::SelectAll, OsAction::SelectAll),
            ],
        },
        Menu {
            name: t!("menu-view").into(),
            items: vec![
                MenuItem::action(t!("menu-panel-tabs"), bt_ui::workspace::PanelTabs),
                MenuItem::action(t!("menu-panel-wiki"), bt_ui::workspace::PanelWiki),
                MenuItem::separator(),
                MenuItem::action(t!("menu-panel-ports"), bt_ui::workspace::PanelPorts),
                MenuItem::action(t!("menu-panel-agents"), bt_ui::workspace::PanelAgents),
            ],
        },
        Menu { name: t!("menu-sessions").into(), items: session_items },
        Menu { name: t!("menu-shell").into(), items: vec![MenuItem::action(t!("menu-new-window"), NewWindow), MenuItem::action(t!("tab-new"), bt_ui::workspace::NewTab), MenuItem::action(t!("pane-split-right"), bt_ui::workspace::SplitRight), MenuItem::action(t!("pane-split-down"), bt_ui::workspace::SplitDown), MenuItem::action(t!("menu-close"), bt_ui::workspace::ClosePane)] },
    ]);
}
