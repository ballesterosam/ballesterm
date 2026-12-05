//! Escenarios autoconducidos para `ballesterm-bench` (§5.1). Cada uno imprime una línea JSON
//! por stdout con sus métricas y cierra la app.

use std::fmt::Write as _;
use std::sync::atomic::Ordering;
use std::time::Duration;

use bt_term::{marks, Reactor, SessionConfig, SpawnOptions, TermSession, TermSize};
use bt_ui::terminal::FrameStats;
use bt_ui::Workspace;
use gpui::{App, AsyncApp, WindowHandle};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Scenario {
    Latency,
    Throughput,
    IdleRss,
    Startup,
    Scroll,
    NewTab,
    Panes,
    Session,
    AgentsPanel,
    Ports,
    HelperIdle,
    Wiki,
    Soak,
}

pub struct Args {
    pub scenario: Scenario,
    pub empty_window: bool,
    pub keys: usize,
    pub file: Option<String>,
    pub no_prewarm: bool,
    pub idle_secs: u64,
    /// Sesiones en total (1 visible + el resto sin vista) para medir el coste marginal.
    pub sessions: usize,
    /// Duración del escenario `soak` en segundos (24 h = 86400).
    pub soak_secs: u64,
}

impl Args {
    pub fn parse() -> Option<Self> {
        let argv: Vec<String> = std::env::args().collect();
        let get = |flag: &str| argv.iter().position(|a| a == flag).and_then(|i| argv.get(i + 1)).cloned();
        let scenario = match get("--bench")?.as_str() {
            "latency" => Scenario::Latency,
            "throughput" => Scenario::Throughput,
            "idle-rss" => Scenario::IdleRss,
            "startup" => Scenario::Startup,
            "scroll" => Scenario::Scroll,
            "new-tab" => Scenario::NewTab,
            "panes" => Scenario::Panes,
            "session" => Scenario::Session,
            "agents-panel" => Scenario::AgentsPanel,
            "ports" => Scenario::Ports,
            "helper-idle" => Scenario::HelperIdle,
            "wiki" => Scenario::Wiki,
            "soak" => Scenario::Soak,
            other => {
                eprintln!("escenario desconocido: {other}");
                std::process::exit(2);
            }
        };
        Some(Self {
            scenario,
            empty_window: argv.iter().any(|a| a == "--empty-window"),
            keys: get("--keys").and_then(|v| v.parse().ok()).unwrap_or(500),
            file: get("--file"),
            no_prewarm: argv.iter().any(|a| a == "--no-prewarm"),
            idle_secs: get("--idle-secs").and_then(|v| v.parse().ok()).unwrap_or(10),
            sessions: get("--sessions").and_then(|v| v.parse().ok()).unwrap_or(1),
            soak_secs: get("--soak-secs").and_then(|v| v.parse().ok()).unwrap_or(600),
        })
    }

    /// Carpeta de la wiki global del escenario `wiki` (no toca la wiki real del usuario).
    pub fn wiki_dir(&self) -> Option<std::path::PathBuf> {
        (self.scenario == Scenario::Wiki).then(|| std::env::temp_dir().join(format!("ballesterm-bench-wiki-{}", std::process::id())))
    }

    /// Fichero de sesión temporal del escenario `session` (los demás no tocan la sesión).
    pub fn session_path(&self) -> Option<std::path::PathBuf> {
        (self.scenario == Scenario::Session).then(|| std::env::temp_dir().join(format!("ballesterm-bench-session-{}.json", std::process::id())))
    }

    pub fn spawn_options(&self) -> SpawnOptions {
        // Programas deterministas: sin dotfiles del usuario.
        let (program, args) = match self.scenario {
            Scenario::Latency => ("/bin/cat".to_owned(), vec![]),
            Scenario::Throughput => ("/bin/cat".to_owned(), vec![self.file.clone().expect("--file obligatorio")]),
            Scenario::IdleRss | Scenario::Startup | Scenario::NewTab | Scenario::Panes | Scenario::Session | Scenario::AgentsPanel | Scenario::Ports | Scenario::HelperIdle | Scenario::Wiki | Scenario::Soak => ("/bin/zsh".to_owned(), vec!["-f".to_owned()]),
            // 10 000 líneas en el historial y después espera sin salir.
            Scenario::Scroll => ("/bin/sh".to_owned(), vec!["-c".to_owned(), "seq 1 10000; exec cat".to_owned()]),
        };
        // cwd del harness: el fichero de datos se pasa con ruta relativa.
        SpawnOptions { program: Some(program), args, cwd: std::env::current_dir().ok(), ..Default::default() }
    }
}

pub fn run(args: Args, reactor: Reactor, window: WindowHandle<Workspace>, cx: &mut App) {
    let start_ns = marks::now_ns();
    // Sesiones extra sin vista (zsh -f), vivas hasta el final del escenario.
    // (idle-rss con ventana abre pestañas de verdad; el resto de casos usa sesiones sueltas.)
    let real_tabs = args.scenario == Scenario::IdleRss && !args.empty_window;
    let extra: Vec<TermSession> = (1..if real_tabs { 1 } else { args.sessions })
        .filter_map(|_| {
            let spawn = SpawnOptions { program: Some("/bin/zsh".into()), args: vec!["-f".into()], ..Default::default() };
            let cfg = SessionConfig::new(spawn, TermSize { cols: 120, rows: 40, cell_width: 9, cell_height: 18 });
            TermSession::spawn(&reactor, bt_term::next_session_id(), &cfg, std::sync::Arc::new(|_, _| {})).ok()
        })
        .collect();
    cx.spawn(async move |cx| {
        let _extra = extra;
        let mut out = Metrics::default();
        match args.scenario {
            Scenario::Scroll => scroll(window, cx, &mut out).await,
            Scenario::Latency => latency(&args, window, cx, &mut out).await,
            Scenario::Throughput => throughput(window, cx, start_ns, &mut out).await,
            Scenario::IdleRss => idle_rss(&args, window, cx, &mut out).await,
            Scenario::Startup => startup(window, cx, &mut out).await,
            Scenario::NewTab => new_tab(window, cx, &mut out).await,
            Scenario::Panes => panes(window, cx, &mut out).await,
            Scenario::Session => session(window, cx, &mut out).await,
            Scenario::AgentsPanel => right_bar("agents", window, cx, &mut out).await,
            Scenario::Ports => right_bar("ports", window, cx, &mut out).await,
            Scenario::HelperIdle => helper_idle(window, cx, &mut out).await,
            Scenario::Wiki => wiki(&args, window, cx, &mut out).await,
            Scenario::Soak => soak(&args, window, cx, &mut out).await,
        }
        println!("{}", out.to_json(args.scenario, args.empty_window, args.sessions));
        let _ = cx.update(|cx| cx.quit());
    })
    .detach();
}

#[derive(Default)]
struct Metrics(Vec<(&'static str, f64)>);

impl Metrics {
    fn add(&mut self, k: &'static str, v: f64) {
        self.0.push((k, v));
    }

    fn to_json(&self, s: Scenario, empty: bool, sessions: usize) -> String {
        let name = match s {
            Scenario::Latency => "latency",
            Scenario::Throughput => "throughput",
            Scenario::IdleRss if empty => "idle-rss-empty",
            Scenario::IdleRss if sessions > 1 => "idle-rss-10",
            Scenario::IdleRss => "idle-rss",
            Scenario::Startup => "startup",
            Scenario::Scroll => "scroll",
            Scenario::NewTab => "new-tab",
            Scenario::Panes => "panes",
            Scenario::Session => "session",
            Scenario::AgentsPanel => "agents-panel",
            Scenario::Ports => "ports",
            Scenario::HelperIdle => "helper-idle",
            Scenario::Wiki => "wiki",
            Scenario::Soak => "soak",
        };
        let mut j = format!("{{\"scenario\":\"{name}\",\"metrics\":{{");
        for (i, (k, v)) in self.0.iter().enumerate() {
            let _ = write!(j, "{}\"{k}\":{v:.4}", if i > 0 { "," } else { "" });
        }
        j.push_str("}}");
        j
    }
}

async fn sleep(cx: &AsyncApp, d: Duration) {
    cx.background_executor().timer(d).await;
}

fn stats(window: WindowHandle<Workspace>, cx: &mut AsyncApp) -> Option<std::sync::Arc<FrameStats>> {
    window.read_with(cx, |ws, cx| ws.terminal().map(|t| t.read(cx).stats.clone())).ok().flatten()
}

async fn wait_first_paint(window: WindowHandle<Workspace>, cx: &mut AsyncApp) -> std::sync::Arc<FrameStats> {
    let s = stats(window, cx).expect("sin terminal");
    while s.first_content_paint_ns.load(Ordering::Relaxed) == 0 && s.frames.load(Ordering::Relaxed) == 0 {
        sleep(cx, Duration::from_millis(5)).await;
    }
    s
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return f64::NAN;
    }
    let i = ((sorted.len() - 1) as f64 * p).round() as usize;
    sorted[i]
}

async fn latency(args: &Args, window: WindowHandle<Workspace>, cx: &mut AsyncApp, out: &mut Metrics) {
    let s = wait_first_paint(window, cx).await;
    sleep(cx, Duration::from_millis(300)).await;
    for i in 0..args.keys {
        // Una línea por cada 60 teclas para no medir solo el wrap.
        let key: &[u8] = if i % 60 == 59 { b"\r" } else { b"x" };
        let _ = window.update(cx, |ws, _, cx| ws.terminal().unwrap().read(cx).session().write(key));
        sleep(cx, Duration::from_millis(20)).await;
    }
    sleep(cx, Duration::from_millis(100)).await;
    let samples = std::mem::take(&mut *s.samples.lock().unwrap());
    let mut paint: Vec<f64> = samples.iter().map(|x| x.paint_ns as f64 / 1e6).collect();
    let mut echo: Vec<f64> = samples.iter().map(|x| x.echo_ns as f64 / 1e6).collect();
    paint.sort_by(f64::total_cmp);
    echo.sort_by(f64::total_cmp);
    out.add("samples", paint.len() as f64);
    out.add("key_to_paint_p50_ms", percentile(&paint, 0.50));
    out.add("key_to_paint_p95_ms", percentile(&paint, 0.95));
    out.add("key_to_paint_p99_ms", percentile(&paint, 0.99));
    out.add("key_to_paint_max_ms", paint.last().copied().unwrap_or(f64::NAN));
    out.add("key_to_echo_p50_ms", percentile(&echo, 0.50));
    out.add("key_to_echo_p99_ms", percentile(&echo, 0.99));
}

async fn throughput(window: WindowHandle<Workspace>, cx: &mut AsyncApp, start_ns: u64, out: &mut Metrics) {
    let s = stats(window, cx).expect("sin terminal");
    // Los primeros frames de cualquier ventana tienen un hueco de ~40 ms (presentación de la ventana
    // en AppKit, también sin salida; ADR 0002). El hueco que importa es el de la salida masiva.
    let mut open_gap = None;
    loop {
        if open_gap.is_none() && s.frames.load(Ordering::Relaxed) >= 4 {
            open_gap = Some(s.max_frame_gap_ns.swap(0, Ordering::Relaxed));
        }
        let done = window.read_with(cx, |ws, cx| ws.terminal().unwrap().read(cx).session().has_exited()).unwrap_or(true);
        if done {
            break;
        }
        sleep(cx, Duration::from_millis(2)).await;
    }
    let end = marks::now_ns();
    out.add("total_s", (end - start_ns) as f64 / 1e9);
    out.add("frames", s.frames.load(Ordering::Relaxed) as f64);
    out.add("max_frame_gap_ms", s.max_frame_gap_ns.load(Ordering::Relaxed) as f64 / 1e6);
    out.add("window_open_gap_ms", open_gap.unwrap_or(0) as f64 / 1e6);
}

async fn idle_rss(args: &Args, window: WindowHandle<Workspace>, cx: &mut AsyncApp, out: &mut Metrics) {
    let s = if args.empty_window {
        sleep(cx, Duration::from_millis(500)).await;
        None
    } else {
        Some(wait_first_paint(window, cx).await)
    };
    // Pestañas reales (cada una con su vista y su PTY) hasta `--sessions` en total.
    for _ in 1..args.sessions.min(if args.empty_window { 1 } else { usize::MAX }) {
        let _ = window.update(cx, |ws, window, cx| ws.new_tab(window, cx));
        sleep(cx, Duration::from_millis(100)).await;
    }
    sleep(cx, Duration::from_secs(2)).await;
    let f0 = s.as_ref().map_or(0, |s| s.frames.load(Ordering::Relaxed));
    sleep(cx, Duration::from_secs(args.idle_secs)).await;
    let f1 = s.as_ref().map_or(0, |s| s.frames.load(Ordering::Relaxed));
    let (footprint, threads) = self_usage();
    out.add("phys_footprint_mb", footprint as f64 / (1024.0 * 1024.0));
    out.add("threads", threads as f64);
    out.add("idle_frames", (f1 - f0) as f64);
}

/// Scroll del historial con el trackpad (píxeles): 10 000 líneas impresas, 5 000 en el scrollback.
async fn scroll(window: WindowHandle<Workspace>, cx: &mut AsyncApp, out: &mut Metrics) {
    let s = wait_first_paint(window, cx).await;
    // Espera a que el historial esté lleno.
    loop {
        let full = window
            .read_with(cx, |ws, cx| {
                let t = ws.terminal().unwrap().read(cx).session().term().lock();
                use bt_term::alacritty_terminal::grid::Dimensions;
                t.total_lines() - t.screen_lines() >= 4_900
            })
            .unwrap_or(false);
        if full {
            break;
        }
        sleep(cx, Duration::from_millis(10)).await;
    }
    sleep(cx, Duration::from_millis(300)).await;
    let f0 = s.frames.load(Ordering::Relaxed);
    let shaped0 = s.rows_shaped.load(Ordering::Relaxed);
    let copied0 = s.rows_copied.load(Ordering::Relaxed);
    s.max_frame_gap_ns.store(0, Ordering::Relaxed);
    s.last_paint_ns.store(0, Ordering::Relaxed);
    let t0 = marks::now_ns();
    const STEPS: usize = 300;
    for i in 0..STEPS {
        // Tres páginas por evento hacia arriba y después de vuelta: muchas filas nuevas por frame.
        let dy = if i < STEPS / 2 { 600. } else { -600. };
        // Mismo camino que el trackpad (scroll fraccional por píxel).
        let _ = window.update(cx, |ws, _, cx| {
            let t = ws.terminal().unwrap().clone();
            t.update(cx, |v, cx| {
                let lh = v.line_height().unwrap_or(18.);
                v.scroll_history(dy, true, lh, cx);
            });
        });
        sleep(cx, Duration::from_millis(8)).await;
    }
    sleep(cx, Duration::from_millis(100)).await;
    let frames = s.frames.load(Ordering::Relaxed) - f0;
    out.add("scroll_s", (marks::now_ns() - t0) as f64 / 1e9);
    out.add("frames", frames as f64);
    out.add("max_frame_gap_ms", s.max_frame_gap_ns.load(Ordering::Relaxed) as f64 / 1e6);
    out.add("rows_shaped_per_frame", (s.rows_shaped.load(Ordering::Relaxed) - shaped0) as f64 / frames.max(1) as f64);
    out.add("rows_copied_per_frame", (s.rows_copied.load(Ordering::Relaxed) - copied0) as f64 / frames.max(1) as f64);
}

async fn startup(window: WindowHandle<Workspace>, cx: &mut AsyncApp, out: &mut Metrics) {
    let s = stats(window, cx).expect("sin terminal");
    while s.first_content_paint_ns.load(Ordering::Relaxed) == 0 {
        sleep(cx, Duration::from_millis(1)).await;
    }
    let t0 = std::env::var("BALLESTERM_BENCH_T0").ok().and_then(|v| v.parse::<u64>().ok());
    let first = s.first_content_paint_ns.load(Ordering::Relaxed);
    out.add("to_first_prompt_ms", t0.map_or(f64::NAN, |t0| first.saturating_sub(t0) as f64 / 1e6));
}

/// `phys_footprint` (lo que muestra Activity Monitor) y número de hilos del proceso.
fn self_usage() -> (u64, i32) {
    let pid = std::process::id() as libc::c_int;
    let mut ri: libc::rusage_info_v2 = unsafe { std::mem::zeroed() };
    // SAFETY: buffer del tamaño correcto para RUSAGE_INFO_V2.
    let r = unsafe { libc::proc_pid_rusage(pid, libc::RUSAGE_INFO_V2, (&mut ri as *mut libc::rusage_info_v2).cast()) };
    let footprint = if r == 0 { ri.ri_phys_footprint } else { 0 };
    let mut ti: libc::proc_taskinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_taskinfo>() as libc::c_int;
    // SAFETY: ídem para PROC_PIDTASKINFO.
    let n = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTASKINFO, 0, (&mut ti as *mut libc::proc_taskinfo).cast(), size) };
    (footprint, if n == size { ti.pti_threadnum } else { -1 })
}

/// Pestaña nueva: acción (⌘T) → primer contenido pintado de la pestaña. Sin integración de shell no
/// hay marca `133;B`; el primer frame con contenido es lo más cercano que se puede medir aquí.
async fn new_tab(window: WindowHandle<Workspace>, cx: &mut AsyncApp, out: &mut Metrics) {
    wait_first_paint(window, cx).await;
    sleep(cx, Duration::from_millis(500)).await;
    let (mut ms, mut prompt) = (Vec::new(), Vec::new());
    for _ in 0..20 {
        let t0 = marks::now_ns();
        let _ = window.update(cx, |ws, window, cx| ws.new_tab(window, cx));
        let Some(s) = stats(window, cx) else { continue };
        let mut waited = 0;
        while s.first_content_paint_ns.load(Ordering::Relaxed) == 0 && waited < 2000 {
            sleep(cx, Duration::from_millis(1)).await;
            waited += 1;
        }
        let first = s.first_content_paint_ns.load(Ordering::Relaxed);
        ms.push(first.saturating_sub(t0) as f64 / 1e6);
        // Hasta que el shell de la pestaña nueva imprime su prompt (lo que ve el usuario).
        while !window.read_with(cx, |ws, cx| ws.terminal().is_some_and(|t| t.read(cx).has_prompt())).unwrap_or(true) && marks::now_ns() - t0 < 2_000_000_000 {
            sleep(cx, Duration::from_millis(1)).await;
        }
        prompt.push((marks::now_ns() - t0) as f64 / 1e6);
        sleep(cx, Duration::from_millis(200)).await;
        let _ = window.update(cx, |ws, window, cx| ws.close_active_tab(window, cx));
        // Tiempo humano entre pestañas: la reserva se repone a los ~400 ms.
        sleep(cx, Duration::from_millis(700)).await;
    }
    ms.sort_by(|a, b| a.partial_cmp(b).unwrap());
    out.add("new_tab_p50_ms", percentile(&ms, 0.5));
    out.add("new_tab_p95_ms", percentile(&ms, 0.95));
    let hits = window.read_with(cx, |ws, _| ws.prewarm_hits()).unwrap_or(0);
    out.add("prewarm_hits", hits as f64);
    out.add("new_tab_max_ms", ms.last().copied().unwrap_or(f64::NAN));
    prompt.sort_by(|a, b| a.partial_cmp(b).unwrap());
    out.add("new_tab_prompt_p50_ms", percentile(&prompt, 0.5));
    out.add("new_tab_prompt_p95_ms", percentile(&prompt, 0.95));
}

/// Conduce los atajos de panel por el despacho de acciones de GPUI (extremo a extremo): divide,
/// mueve el foco, amplía, redimensiona y cierra, comprobando el número de paneles en cada paso.
/// Después mide que no queden frames en reposo.
async fn panes(window: WindowHandle<Workspace>, cx: &mut AsyncApp, out: &mut Metrics) {
    use bt_ui::workspace::*;
    wait_first_paint(window, cx).await;
    sleep(cx, Duration::from_millis(300)).await;
    let mut failures = 0u32;
    let mut step = |name: &str, want: usize, zoom: Option<bool>, got: (usize, bool)| {
        if got.0 != want || zoom.is_some_and(|z| z != got.1) {
            eprintln!("panes: «{name}»: paneles {} (esperado {want}), zoom {}", got.0, got.1);
            failures += 1;
        }
    };
    macro_rules! act {
        ($a:expr) => {{
            let _ = window.update(cx, |_, window, cx| window.dispatch_action(Box::new($a), cx));
            sleep(cx, Duration::from_millis(150)).await;
            window.read_with(cx, |ws, _| (ws.pane_count(), ws.is_zoomed())).unwrap_or((0, false))
        }};
    }
    let t0 = marks::now_ns();
    let g = act!(SplitRight);
    step("split right", 2, Some(false), g);
    let split_ms = (marks::now_ns() - t0) as f64 / 1e6 - 150.0;
    let g = act!(SplitDown);
    step("split down", 3, Some(false), g);
    let g = act!(FocusPaneLeft);
    step("focus left", 3, None, g);
    let g = act!(ResizePaneRight);
    step("resize", 3, None, g);
    let g = act!(ZoomPane);
    step("zoom on", 3, Some(true), g);
    let g = act!(ZoomPane);
    step("zoom off", 3, Some(false), g);
    let g = act!(ClosePane);
    step("close 1", 2, None, g);
    let g = act!(ClosePane);
    step("close 2", 1, None, g);
    let s = stats(window, cx).expect("sin terminal");
    sleep(cx, Duration::from_secs(1)).await;
    let f0 = s.frames.load(Ordering::Relaxed);
    sleep(cx, Duration::from_secs(3)).await;
    let f1 = s.frames.load(Ordering::Relaxed);
    let (footprint, threads) = self_usage();
    out.add("failures", failures as f64);
    out.add("split_ms", split_ms);
    out.add("idle_frames", (f1 - f0) as f64);
    out.add("phys_footprint_mb", footprint as f64 / (1024.0 * 1024.0));
    out.add("threads", threads as f64);
}

/// Barra derecha: abre la sección (`agents` o `ports`), comprueba que se muestra, que se puede
/// cambiar a la otra y volver, y que con ella abierta no hay frames en reposo.
async fn right_bar(which: &'static str, window: WindowHandle<Workspace>, cx: &mut AsyncApp, out: &mut Metrics) {
    use bt_ui::workspace::*;
    let s = wait_first_paint(window, cx).await;
    sleep(cx, Duration::from_millis(300)).await;
    let mut failures = 0u32;
    let toggle = |agents: bool| -> Box<dyn gpui::Action> { if agents { Box::new(ToggleAgents) } else { Box::new(TogglePorts) } };
    let t0 = marks::now_ns();
    let _ = window.update(cx, |_, w, cx| w.dispatch_action(toggle(which == "agents"), cx));
    let mut open_ms = f64::NAN;
    for _ in 0..200 {
        if window.read_with(cx, |ws, _| ws.right_panel()).ok().flatten() == Some(which) {
            open_ms = (marks::now_ns() - t0) as f64 / 1e6;
            break;
        }
        sleep(cx, Duration::from_millis(5)).await;
    }
    if open_ms.is_nan() {
        eprintln!("{which}: la sección no se abrió");
        failures += 1;
    }
    // Deja pintar un frame (el foco pasó al panel y las acciones se despachan desde él).
    sleep(cx, Duration::from_millis(300)).await;
    // Cambiar a la otra sección y volver.
    for (agents, want) in [(which != "agents", if which == "agents" { "ports" } else { "agents" }), (which == "agents", which)] {
        let _ = window.update(cx, |_, w, cx| w.dispatch_action(toggle(agents), cx));
        sleep(cx, Duration::from_millis(150)).await;
        if window.read_with(cx, |ws, _| ws.right_panel()).ok().flatten() != Some(want) {
            let got = window.read_with(cx, |ws, _| ws.right_panel()).ok().flatten();
            eprintln!("{which}: esperaba la sección {want}, hay {got:?}");
            failures += 1;
        }
    }
    sleep(cx, Duration::from_secs(1)).await;
    let f0 = s.frames.load(Ordering::Relaxed);
    sleep(cx, Duration::from_secs(3)).await;
    let f1 = s.frames.load(Ordering::Relaxed);
    let (footprint, threads) = self_usage();
    out.add("failures", failures as f64);
    out.add("open_ms", open_ms);
    out.add("idle_frames", (f1 - f0) as f64);
    out.add("phys_footprint_mb", footprint as f64 / (1024.0 * 1024.0));
    out.add("threads", threads as f64);
}

/// Wiki: abre el árbol sobre 200 notas, comprueba que un cambio externo se refleja en < 500 ms
/// (criterio de la fase 5), que se puede volver a las pestañas y que en reposo no hay frames.
async fn wiki(args: &Args, window: WindowHandle<Workspace>, cx: &mut AsyncApp, out: &mut Metrics) {
    use bt_ui::workspace::*;
    let dir = args.wiki_dir().expect("wiki_dir");
    for f in 0..10 {
        let d = dir.join(format!("carpeta-{f}"));
        let _ = std::fs::create_dir_all(&d);
        for n in 0..20 {
            let _ = std::fs::write(d.join(format!("nota-{n}.md")), format!("# Nota {n}\n\n```sh\necho {n}\n```\n"));
        }
    }
    let s = wait_first_paint(window, cx).await;
    sleep(cx, Duration::from_millis(300)).await;
    let view = |cx: &mut AsyncApp| window.read_with(cx, |ws, _| (ws.left_view(), ws.wiki_item_count())).unwrap_or(("?", 0));
    let mut failures = 0u32;
    let t0 = marks::now_ns();
    let _ = window.update(cx, |_, w, cx| w.dispatch_action(Box::new(ToggleWiki), cx));
    let mut open_ms = f64::NAN;
    for _ in 0..400 {
        let (v, n) = view(cx);
        // Raíz global + 10 carpetas (plegadas o no; las notas aparecen al desplegar).
        if v == "wiki" && n >= 11 {
            open_ms = (marks::now_ns() - t0) as f64 / 1e6;
            break;
        }
        sleep(cx, Duration::from_millis(5)).await;
    }
    if open_ms.is_nan() {
        eprintln!("wiki: el árbol no se abrió ({:?})", view(cx));
        failures += 1;
    }
    sleep(cx, Duration::from_millis(500)).await;
    // Cambio externo: una carpeta nueva debe aparecer en el árbol en < 500 ms.
    let before = view(cx).1;
    let t1 = marks::now_ns();
    let _ = std::fs::create_dir_all(dir.join("externa"));
    let mut reflect_ms = f64::NAN;
    for _ in 0..400 {
        if view(cx).1 > before {
            reflect_ms = (marks::now_ns() - t1) as f64 / 1e6;
            break;
        }
        sleep(cx, Duration::from_millis(2)).await;
    }
    if reflect_ms.is_nan() || reflect_ms >= 500.0 {
        eprintln!("wiki: el cambio externo no se reflejó en < 500 ms ({reflect_ms} ms)");
        failures += 1;
    }
    // Panel de Nota: abrir una nota, ver que se pinta y que un cambio externo la recarga en < 500 ms.
    let note = dir.join("carpeta-0/nota-0.md");
    let panes_before = window.read_with(cx, |ws, _| ws.pane_count()).unwrap_or(0);
    let t2 = marks::now_ns();
    let _ = window.update(cx, |ws, w, cx| ws.open_note(note.clone(), w, cx));
    let mut note_open_ms = f64::NAN;
    let mut blocks = 0;
    for _ in 0..400 {
        let (panes, counts) = window.read_with(cx, |ws, cx| (ws.pane_count(), ws.note_block_counts(cx))).unwrap_or((0, vec![]));
        if panes == panes_before + 1 && counts.first().is_some_and(|b| *b > 0) {
            note_open_ms = (marks::now_ns() - t2) as f64 / 1e6;
            blocks = counts[0];
            break;
        }
        sleep(cx, Duration::from_millis(5)).await;
    }
    if note_open_ms.is_nan() {
        eprintln!("wiki: la nota no se abrió");
        failures += 1;
    }
    sleep(cx, Duration::from_millis(500)).await;
    let t3 = marks::now_ns();
    let _ = std::fs::write(&note, "# Nota 0\n\nUn párrafo nuevo.\n\nOtro más.\n\n```sh\necho {{x}}\n```\n");
    let mut note_reload_ms = f64::NAN;
    for _ in 0..400 {
        if window.read_with(cx, |ws, cx| ws.note_block_counts(cx)).unwrap_or_default().first().is_some_and(|b| *b != blocks) {
            note_reload_ms = (marks::now_ns() - t3) as f64 / 1e6;
            break;
        }
        sleep(cx, Duration::from_millis(2)).await;
    }
    if note_reload_ms.is_nan() || note_reload_ms >= 500.0 {
        eprintln!("wiki: la nota no se recargó en < 500 ms ({note_reload_ms} ms)");
        failures += 1;
    }
    // Editar: entrar en edición, teclear y comprobar el autoguardado (< autosave + 300 ms) y el render en reposo.
    let marker = "BENCH-EDIT-MARK";
    let _ = window.update(cx, |ws, w, cx| ws.bench_edit_note(Some(marker), w, cx));
    let t4 = marks::now_ns();
    let mut autosave_ms = f64::NAN;
    while marks::now_ns() - t4 < 3_000_000_000 {
        if std::fs::read_to_string(&note).is_ok_and(|c| c.contains(marker)) {
            autosave_ms = (marks::now_ns() - t4) as f64 / 1e6;
            break;
        }
        sleep(cx, Duration::from_millis(5)).await;
    }
    if autosave_ms.is_nan() || autosave_ms > 900.0 {
        eprintln!("wiki: el autoguardado no llegó a disco a tiempo ({autosave_ms} ms)");
        failures += 1;
    }
    sleep(cx, Duration::from_millis(300)).await;
    let _ = window.update(cx, |ws, w, cx| ws.bench_edit_note(None, w, cx));
    // ⌘P y ⌘⇧F sobre el índice (200 notas): abrir el overlay, escribir y obtener resultados.
    let mut quick_ms = f64::NAN;
    for (text_mode, query, min) in [(false, "nota", 10usize), (true, "echo", 10usize)] {
        let t = marks::now_ns();
        let n = window.update(cx, |ws, w, cx| ws.bench_quick(text_mode, query, w, cx)).unwrap_or(0);
        let ms = (marks::now_ns() - t) as f64 / 1e6;
        quick_ms = if quick_ms.is_nan() { ms } else { quick_ms.max(ms) };
        if n < min {
            eprintln!("wiki: la búsqueda {query:?} devolvió {n} resultados (mínimo {min})");
            failures += 1;
        }
    }
    sleep(cx, Duration::from_millis(100)).await;
    // ⌘K: todas las acciones sin consulta y resultados con consulta; abrir y filtrar es rápido.
    let mut palette_ms = f64::NAN;
    for (query, min) in [("", 50usize), ("tab", 3usize), ("nota", 3usize)] {
        let t = marks::now_ns();
        let n = window.update(cx, |ws, w, cx| ws.bench_palette(query, w, cx)).unwrap_or(0);
        let ms = (marks::now_ns() - t) as f64 / 1e6;
        palette_ms = if palette_ms.is_nan() { ms } else { palette_ms.max(ms) };
        if n < min {
            eprintln!("wiki: la paleta con {query:?} devolvió {n} resultados (mínimo {min})");
            failures += 1;
        }
    }
    // Previsualización de rutas (§3.8): lectura + resaltado de un fichero de 20 000 líneas, con la
    // vista centrada en una línea lejana, y de un directorio de 1000 entradas.
    // Fuera de la carpeta de la wiki (vigilada): crear ficheros ahí provocaría recargas del árbol.
    let pv_dir = std::env::temp_dir().join(format!("ballesterm-bench-preview-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&pv_dir);
    let big = pv_dir.join("big.sh");
    let _ = std::fs::write(&big, (0..20_000).map(|i| format!("export VAR_{i}=\"valor {i}\" # comentario\n")).collect::<String>());
    let many = pv_dir.join("many");
    let _ = std::fs::create_dir_all(&many);
    for i in 0..1000 {
        let _ = std::fs::write(many.join(format!("f{i}.txt")), "x");
    }
    let mut preview_ms = 0f64;
    for _ in 0..10 {
        for (path, line) in [(&big, None), (&big, Some(12_000)), (&many, None)] {
            let t = marks::now_ns();
            let ok = bt_ui::preview::inspect(path, line).is_some();
            preview_ms = preview_ms.max((marks::now_ns() - t) as f64 / 1e6);
            if !ok {
                eprintln!("wiki: la previsualización de {} falló", path.display());
                failures += 1;
            }
        }
    }
    // Imágenes en notas (6f): una nota con 20 imágenes grandes. La caché global no puede pasar de su
    // presupuesto (32 MB) y las imágenes visibles deben cargarse.
    let mut md = String::from("# Imágenes\n\n");
    for i in 0..20u8 {
        let p = pv_dir.join(format!("img{i}.png"));
        // Una sola codificación (el montón de la propia generación no debe contar como memoria de imágenes).
        if i == 0 {
            let _ = image::RgbaImage::from_pixel(2400, 1600, image::Rgba([40, 90, 200, 255])).save(&p);
        } else {
            let _ = std::fs::copy(pv_dir.join("img0.png"), &p);
        }
        md.push_str(&format!("Figura {i}\n\n![fig {i}]({})\n\n", p.display()));
    }
    let imgs_note = dir.join("imagenes.md");
    let _ = std::fs::write(&imgs_note, md);
    sleep(cx, Duration::from_millis(300)).await;
    let rss0 = self_usage().0;
    let _ = window.update(cx, |ws, w, cx| ws.open_note(imgs_note.clone(), w, cx));
    sleep(cx, Duration::from_millis(1500)).await;
    let images_bytes = window.update(cx, |_, _, cx| bt_ui::images::cached_bytes(cx)).unwrap_or(0);
    let images_rss_mb = self_usage().0.saturating_sub(rss0) as f64 / (1024.0 * 1024.0);
    if images_rss_mb > 160.0 {
        eprintln!("wiki: las imágenes añadieron {images_rss_mb:.0} MB de memoria (máximo 160)");
        failures += 1;
    }
    if images_bytes == 0 || images_bytes > bt_ui::images::BUDGET_BYTES {
        eprintln!("wiki: la caché de imágenes tiene {images_bytes} bytes (debe estar entre 1 y {})", bt_ui::images::BUDGET_BYTES);
        failures += 1;
    }
    let _ = std::fs::remove_dir_all(&pv_dir);
    // Run all: un runbook de tres pasos con el segundo fallando debe parar ahí (si la terminal tiene
    // integración de shell; si no, el aviso «bloqueado» es el comportamiento correcto y no cuenta).
    let runbook = dir.join("runbook.md");
    let _ = std::fs::write(&runbook, "# Runbook\n\n```sh\necho uno\n```\n\n```sh\nfalse\n```\n\n```sh\necho tres\n```\n");
    let _ = window.update(cx, |ws, w, cx| ws.open_note(runbook.clone(), w, cx));
    sleep(cx, Duration::from_millis(400)).await;
    let _ = window.update(cx, |ws, w, cx| ws.bench_run_all(w, cx));
    let t5 = marks::now_ns();
    let mut run_all_ms = f64::NAN;
    let mut outcome = String::from("sin respuesta");
    while marks::now_ns() - t5 < 8_000_000_000 {
        match window.read_with(cx, |ws, cx| ws.bench_run_prompt(cx)).ok().flatten() {
            Some(bt_ui::RunPrompt::Stopped { code, .. }) => {
                outcome = format!("parado con código {code}");
                if code == 1 {
                    run_all_ms = (marks::now_ns() - t5) as f64 / 1e6;
                }
                break;
            }
            Some(bt_ui::RunPrompt::Blocked(why)) => {
                outcome = format!("bloqueado: {why}");
                run_all_ms = -1.0;
                break;
            }
            Some(bt_ui::RunPrompt::Finished) => {
                outcome = "terminó sin parar".into();
                break;
            }
            _ => sleep(cx, Duration::from_millis(10)).await,
        }
    }
    eprintln!("wiki: run all → {outcome}");
    if run_all_ms.is_nan() {
        failures += 1;
    }
    // Volver a las pestañas y a la wiki.
    for (wiki, want) in [(false, "tabs"), (true, "wiki")] {
        let _ = window.update(cx, |ws, w, cx| ws.set_left_wiki(wiki, w, cx));
        sleep(cx, Duration::from_millis(150)).await;
        if view(cx).0 != want {
            eprintln!("wiki: esperaba la vista {want}");
            failures += 1;
        }
    }
    sleep(cx, Duration::from_secs(1)).await;
    let f0 = s.frames.load(Ordering::Relaxed);
    sleep(cx, Duration::from_secs(3)).await;
    let f1 = s.frames.load(Ordering::Relaxed);
    let (footprint, threads) = self_usage();
    let _ = std::fs::remove_dir_all(&dir);
    out.add("failures", failures as f64);
    out.add("open_ms", open_ms);
    out.add("reflect_ms", reflect_ms);
    out.add("note_open_ms", note_open_ms);
    out.add("note_reload_ms", note_reload_ms);
    out.add("autosave_ms", autosave_ms);
    out.add("run_all_ms", run_all_ms);
    out.add("quick_ms", quick_ms);
    out.add("palette_ms", palette_ms);
    out.add("preview_ms", preview_ms);
    out.add("images_cache_mb", images_bytes as f64 / (1024.0 * 1024.0));
    out.add("images_rss_mb", images_rss_mb);
    out.add("idle_frames", (f1 - f0) as f64);
    out.add("phys_footprint_mb", footprint as f64 / (1024.0 * 1024.0));
    out.add("threads", threads as f64);
}

/// Auxiliar en reposo: lo lanza el propio escenario (el bench normal no lo hace) y mide su RSS y
/// la CPU que gasta con la app inactiva y ninguna sección visible. Presupuesto: ≤ 15 MB y ≈ 0 CPU.
async fn helper_idle(window: WindowHandle<Workspace>, cx: &mut AsyncApp, out: &mut Metrics) {
    wait_first_paint(window, cx).await;
    let (tx, rx) = std::sync::mpsc::channel();
    let helper = crate::helper::locate().and_then(|path| {
        bt_ipc::Helper::start(bt_ipc::Options::new(path), move |e| {
            if let bt_ipc::Event::Up { pid } = e {
                let _ = tx.send(pid);
            }
        })
        .ok()
    });
    let mut failures = 0u32;
    let mut pid = None;
    for _ in 0..400 {
        if let Ok(p) = rx.try_recv() {
            pid = Some(p as i32);
            break;
        }
        sleep(cx, Duration::from_millis(10)).await;
    }
    let (mut rss_mb, mut cpu_ms) = (f64::NAN, f64::NAN);
    match pid {
        Some(pid) => {
            sleep(cx, Duration::from_secs(2)).await;
            let c0 = bt_platform::stats::cpu_ns(pid).unwrap_or(0);
            sleep(cx, Duration::from_secs(5)).await;
            let c1 = bt_platform::stats::cpu_ns(pid).unwrap_or(0);
            rss_mb = bt_platform::stats::footprint_bytes(pid).unwrap_or(0) as f64 / (1024.0 * 1024.0);
            cpu_ms = c1.saturating_sub(c0) as f64 / 1e6;
            if rss_mb > 15.0 || cpu_ms > 50.0 {
                eprintln!("helper-idle: {rss_mb:.1} MB, {cpu_ms:.1} ms de CPU en 5 s");
                failures += 1;
            }
        }
        None => {
            eprintln!("helper-idle: el auxiliar no arrancó");
            failures += 1;
        }
    }
    drop(helper);
    out.add("failures", failures as f64);
    out.add("helper_rss_mb", rss_mb);
    out.add("helper_cpu_ms_5s", cpu_ms);
}

/// Sesión de extremo a extremo: monta pestañas y paneles, espera al guardado con debounce, lee el
/// fichero y restaura en una ventana nueva; el estado restaurado debe ser igual al guardado.
async fn session(window: WindowHandle<Workspace>, cx: &mut AsyncApp, out: &mut Metrics) {
    use bt_ui::workspace::*;
    wait_first_paint(window, cx).await;
    sleep(cx, Duration::from_millis(300)).await;
    let act = async |cx: &mut AsyncApp, f: &dyn Fn(&mut gpui::Window, &mut App)| {
        let _ = window.update(cx, |_, w, cx| f(w, cx));
        sleep(cx, Duration::from_millis(150)).await;
    };
    act(cx, &|w, cx| w.dispatch_action(Box::new(SplitRight), cx)).await;
    act(cx, &|w, cx| w.dispatch_action(Box::new(SplitDown), cx)).await;
    act(cx, &|w, cx| w.dispatch_action(Box::new(ResizePaneRight), cx)).await;
    act(cx, &|w, cx| w.dispatch_action(Box::new(NewTab), cx)).await;
    act(cx, &|w, cx| w.dispatch_action(Box::new(NewTab), cx)).await;
    act(cx, &|w, cx| w.dispatch_action(Box::new(SplitDown), cx)).await;
    act(cx, &|w, cx| w.dispatch_action(Box::new(GotoTab1), cx)).await;
    // Las rutas de los paneles se leen unos 300 ms después del arranque de cada shell.
    sleep(cx, Duration::from_millis(900)).await;
    let mut want = window.read_with(cx, |ws, cx| ws.snapshot(cx)).expect("ventana");
    want.bounds = None;
    let path = std::env::temp_dir().join(format!("ballesterm-bench-session-{}.json", std::process::id()));
    let loaded = bt_config::session::Session::load(&path);
    let mut failures = u32::from(loaded.is_none());
    let restored = loaded.and_then(|s| s.windows.into_iter().next());
    if let Some(mut saved) = restored.clone() {
        saved.bounds = None;
        if saved != want {
            eprintln!("session: lo guardado no coincide con la ventana\n guardado: {saved:?}\n ventana:  {want:?}");
            failures += 1;
        }
    }
    // Restaura en una ventana nueva y compara su estado.
    if let Some(st) = restored {
        let w2 = cx.update(|cx| bt_ui::workspace::open_window(cx, WorkspaceOptions { spawn: SpawnOptions { program: Some("/bin/zsh".into()), args: vec!["-f".into()], ..Default::default() }, empty: false, restore: Some(st) })).ok().flatten();
        sleep(cx, Duration::from_millis(1200)).await;
        match w2.and_then(|w| w.read_with(cx, |ws, cx| ws.snapshot(cx)).ok()) {
            Some(mut got) => {
                got.bounds = None;
                if got != want {
                    eprintln!("session: la restauración difiere\n restaurado: {got:?}\n esperado:   {want:?}");
                    failures += 1;
                }
            }
            None => failures += 1,
        }
    }
    // Un fichero corrupto no debe impedir el arranque.
    let _ = std::fs::write(&path, "{ corrupto");
    if bt_config::session::Session::load(&path).is_some() {
        failures += 1;
    }
    let _ = std::fs::remove_file(&path);
    out.add("failures", failures as f64);
    out.add("tabs", want.tabs.len() as f64);
}

/// Soak (§10.4): mantiene 10 pestañas, genera salida, rota pestañas y registra el `phys_footprint`
/// cada 10 s en stderr. Tras un calentamiento del 10 % de la duración (mínimo 60 s) compara la
/// **mediana del primer tercio** de las muestras con la del **último tercio** (una sola muestra
/// oscila ±2 MB con el asignador): `failures` = 1 si crece más de un 10 %.
async fn soak(args: &Args, window: WindowHandle<Workspace>, cx: &mut AsyncApp, out: &mut Metrics) {
    const TABS: usize = 10;
    const SAMPLE_S: u64 = 10;
    wait_first_paint(window, cx).await;
    for _ in 1..TABS {
        let _ = window.update(cx, |ws, window, cx| ws.new_tab(window, cx));
        sleep(cx, Duration::from_millis(150)).await;
    }
    let mb = || self_usage().0 as f64 / (1024.0 * 1024.0);
    let warmup = (args.soak_secs / 10).max(60).min(args.soak_secs);
    let t0 = marks::now_ns();
    let elapsed = || (marks::now_ns() - t0) / 1_000_000_000;
    let (mut samples, mut cycle) = (Vec::<f64>::new(), 0u64);
    eprintln!("soak: t_s,footprint_mb");
    while elapsed() < args.soak_secs {
        cycle += 1;
        let _ = window.update(cx, |ws, _, cx| {
            if let Some(t) = ws.terminal() {
                t.read(cx).session().write(b"seq 1 20000\r");
            }
        });
        if cycle % 3 == 0 {
            let _ = window.update(cx, |ws, window, cx| ws.close_active_tab(window, cx));
            let _ = window.update(cx, |ws, window, cx| ws.new_tab(window, cx));
        }
        sleep(cx, Duration::from_secs(SAMPLE_S)).await;
        let (t, m) = (elapsed(), mb());
        eprintln!("soak: {t},{m:.2}");
        if t >= warmup {
            samples.push(m);
        }
    }
    let median = |v: &[f64]| {
        let mut v = v.to_vec();
        v.sort_by(f64::total_cmp);
        v.get(v.len() / 2).copied().unwrap_or(f64::NAN)
    };
    let third = samples.len() / 3;
    let (baseline, last) = if third == 0 { (f64::NAN, f64::NAN) } else { (median(&samples[..third]), median(&samples[samples.len() - third..])) };
    let growth = if baseline.is_nan() || baseline <= 0.0 { 0.0 } else { (last - baseline) / baseline * 100.0 };
    out.add("baseline_mb", baseline);
    out.add("final_mb", last);
    out.add("peak_mb", samples.iter().copied().fold(0.0, f64::max));
    out.add("growth_pct", growth);
    out.add("failures", f64::from(growth > 10.0));
}
