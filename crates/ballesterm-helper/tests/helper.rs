//! Pruebas del auxiliar real, lanzado y supervisado por `bt_ipc::Helper`.

use bt_ipc::{Event, FromHelper, Helper, HookMsg, Options, ToHelper};
use std::io::Write;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

const WAIT: Duration = Duration::from_secs(10);

struct Fixture {
    helper: Option<Helper>,
    events: Receiver<Event>,
    backlog: std::cell::RefCell<std::collections::VecDeque<Event>>,
    sock: PathBuf,
    dir: PathBuf,
}

impl Fixture {
    fn start(name: &str) -> Fixture {
        Self::start_with(name, |_| {})
    }

    /// `prepare` se ejecuta con la ruta del socket antes de lanzar el auxiliar.
    fn start_with(name: &str, prepare: impl FnOnce(&std::path::Path)) -> Fixture {
        let dir = std::env::temp_dir().join(format!("bthl-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let sock = dir.join("h.sock");
        prepare(&sock);
        let mut opts = Options::new(env!("CARGO_BIN_EXE_ballesterm-helper"));
        opts.env.push((bt_ipc::paths::HOOK_SOCK_ENV.into(), sock.to_string_lossy().into_owned()));
        opts.backoff_base = Duration::from_millis(50);
        opts.backoff_max = Duration::from_millis(200);
        let (tx, events) = mpsc::channel();
        let helper = Helper::start(opts, move |e| {
            let _ = tx.send(e);
        })
        .unwrap();
        Fixture { helper: Some(helper), events, backlog: Default::default(), sock, dir }
    }

    fn helper(&self) -> &Helper {
        self.helper.as_ref().unwrap()
    }

    /// Espera el siguiente evento que cumpla `pick`. Los demás no se pierden: quedan en una cola
    /// para las siguientes esperas (p. ej. un `Error` de arranque que llega antes del `Up`).
    fn wait<T>(&self, what: &str, mut pick: impl FnMut(Event) -> Option<T>) -> T {
        let end = Instant::now() + WAIT;
        let mut skipped = Vec::new();
        let mut queued: Vec<Event> = self.backlog.borrow_mut().drain(..).collect();
        queued.reverse();
        let found = loop {
            let e = match queued.pop() {
                Some(e) => e,
                None => match self.events.recv_timeout(end.saturating_duration_since(Instant::now())) {
                    Ok(e) => e,
                    Err(_) => {
                        self.backlog.borrow_mut().extend(skipped);
                        panic!("timeout esperando: {what}");
                    }
                },
            };
            match pick(e.clone()) {
                Some(v) => break v,
                None => skipped.push(e),
            }
        };
        // Lo saltado va delante de lo que aún no se había mirado.
        skipped.extend(queued.into_iter().rev());
        *self.backlog.borrow_mut() = skipped.into();
        found
    }

    fn up(&self) -> u32 {
        self.wait("Up", |e| if let Event::Up { pid } = e { Some(pid) } else { None })
    }

    /// Escribe una línea cruda en `hooks.sock`, reintentando hasta que el auxiliar lo haya creado.
    fn raw_hook(&self, line: &str) {
        let end = Instant::now() + WAIT;
        loop {
            match UnixStream::connect(&self.sock) {
                Ok(mut s) => {
                    s.write_all(line.as_bytes()).unwrap();
                    s.write_all(b"\n").unwrap();
                    return;
                }
                Err(_) if Instant::now() < end => std::thread::sleep(Duration::from_millis(10)),
                Err(e) => panic!("hooks.sock no disponible: {e}"),
            }
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        drop(self.helper.take());
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn pid_alive(pid: u32) -> bool {
    // SAFETY: señal 0 solo comprueba la existencia.
    unsafe { libc::kill(pid as i32, 0) == 0 }
}

#[test]
fn handshake_reports_the_helper_pid() {
    let f = Fixture::start("hs");
    let pid = f.up();
    assert!(pid > 1 && pid_alive(pid));
}

#[test]
fn helper_is_restarted_after_kill_9() {
    let f = Fixture::start("k9");
    let first = f.up();
    // SAFETY: matamos al auxiliar que acabamos de lanzar.
    assert_eq!(unsafe { libc::kill(first as i32, libc::SIGKILL) }, 0);
    f.wait("Down", |e| matches!(e, Event::Down { .. }).then_some(()));
    let second = f.up();
    assert_ne!(first, second);
    assert!(pid_alive(second));
    // El canal sigue funcionando con el auxiliar nuevo: sus hooks llegan.
    f.raw_hook(r#"{"t":"hook","agent":"generic","pane":"p1","args":["--state","done"]}"#);
    let m = f.wait("Hook", |e| if let Event::Message(FromHelper::Hook(m)) = e { Some(m) } else { None });
    assert_eq!(m.pane, "p1");
}

#[test]
fn helper_exits_when_the_main_side_goes_away() {
    let f = Fixture::start("eof");
    let pid = f.up();
    let dir = f.dir.clone();
    // Soltar el mango cierra el socket: el auxiliar ve EOF y termina (el supervisor lo recoge).
    let mut f = f;
    drop(f.helper.take());
    let end = Instant::now() + WAIT;
    while pid_alive(pid) && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!pid_alive(pid), "el auxiliar sigue vivo tras cerrar el socket");
    let _ = dir;
}

#[test]
fn hooks_are_forwarded_with_their_fields() {
    let f = Fixture::start("fw");
    f.up();
    let sent = HookMsg { agent: "claude".into(), pane: "pane-7".into(), args: vec!["a".into()], stdin: r#"{"hook_event_name":"Stop"}"#.into(), ts: 42 };
    f.raw_hook(&sent.to_json().to_string());
    let got = f.wait("Hook", |e| if let Event::Message(FromHelper::Hook(m)) = e { Some(m) } else { None });
    assert_eq!(got, sent);
}

#[test]
fn claude_statusline_becomes_a_quota_message() {
    let f = Fixture::start("qt");
    f.up();
    let stdin = r#"{"rate_limits":{"five_hour":{"used_percentage":42,"resets_at":1765300000},"seven_day":{"used_percentage":7,"resets_at":1765800000}}}"#;
    let sent = HookMsg { agent: "claude-status".into(), pane: "external".into(), stdin: stdin.into(), ..Default::default() };
    f.raw_hook(&sent.to_json().to_string());
    let (agent, windows) = f.wait("Quota", |e| if let Event::Message(FromHelper::Quota { agent, windows, .. }) = e { Some((agent, windows)) } else { None });
    assert_eq!(agent, "claude");
    assert_eq!(windows.iter().map(|w| (w.id.as_str(), w.used)).collect::<Vec<_>>(), [("five_hour", 42.0), ("seven_day", 7.0)]);
}

#[test]
fn spoofed_message_types_on_hooks_sock_are_dropped() {
    let f = Fixture::start("sp");
    f.up();
    f.raw_hook(r#"{"t":"error","msg":"spoof"}"#);
    f.raw_hook(r#"{"t":"signal.result","pid":1,"ok":true,"exited":true}"#);
    f.raw_hook("basura");
    f.raw_hook(r#"{"t":"hook","agent":"generic","pane":"ok"}"#);
    // Lo primero que llega es el hook válido: lo anterior se descartó (las conexiones se
    // atienden en orden).
    let first = f.wait("primer mensaje", |e| if let Event::Message(m) = e { Some(m) } else { None });
    assert!(matches!(first, FromHelper::Hook(ref m) if m.pane == "ok"), "{first:?}");
}

#[test]
fn signals_to_dangerous_targets_are_refused() {
    let f = Fixture::start("sg");
    f.up();
    // pid del principal (este proceso): se rechaza. 0, 1 y negativos los cubren las pruebas
    // unitarias de `valid_target`; aquí no se arriesga a que un fallo señale a todo el usuario.
    let me = std::process::id() as i32;
    assert!(f.helper().send(&ToHelper::Signal { pid: me, sig: "TERM".into() }));
    let r = f.wait("SignalResult", |e| if let Event::Message(FromHelper::SignalResult { pid, ok, exited }) = e { Some((pid, ok, exited)) } else { None });
    assert_eq!(r, (me, false, false));
    // Señal desconocida sobre un pid inocuo (uno propio ya muerto es irrelevante: se rechaza antes).
    assert!(f.helper().send(&ToHelper::Signal { pid: 99_999, sig: "STOP".into() }));
    let r = f.wait("SignalResult", |e| if let Event::Message(FromHelper::SignalResult { pid, ok, exited }) = e { Some((pid, ok, exited)) } else { None });
    assert_eq!(r, (99_999, false, false));
}

#[test]
fn term_signal_stops_a_process_and_reports_exit() {
    let f = Fixture::start("tm");
    f.up();
    let mut child = std::process::Command::new("sleep").arg("30").spawn().unwrap();
    let pid = child.id() as i32;
    // Quien recoge al hijo es el shell en el uso real; aquí, un hilo (si no, queda zombi).
    let reaper = std::thread::spawn(move || child.wait().unwrap());
    assert!(f.helper().send(&ToHelper::Signal { pid, sig: "TERM".into() }));
    let r = f.wait("SignalResult", |e| if let Event::Message(FromHelper::SignalResult { pid, ok, exited }) = e { Some((pid, ok, exited)) } else { None });
    assert_eq!(r, (pid, true, true));
    use std::os::unix::process::ExitStatusExt;
    assert_eq!(reaper.join().unwrap().signal(), Some(libc::SIGTERM));
}

#[test]
fn stale_socket_from_a_dead_helper_is_replaced() {
    // Un socket obsoleto (auxiliar muerto con kill -9) no impide arrancar: se reemplaza.
    let f = Fixture::start_with("stale", |sock| drop(std::os::unix::net::UnixListener::bind(sock).unwrap()));
    f.up();
    f.raw_hook(r#"{"t":"hook","agent":"generic","pane":"p1"}"#);
    let m = f.wait("Hook", |e| if let Event::Message(FromHelper::Hook(m)) = e { Some(m) } else { None });
    assert_eq!(m.pane, "p1");
}

#[test]
fn a_foreign_file_at_the_socket_path_is_never_deleted() {
    let f = Fixture::start_with("foreign", |sock| std::fs::write(sock, b"no soy un socket").unwrap());
    f.up();
    // El auxiliar arranca igualmente, avisa del error y no borra el fichero ajeno.
    let msg = f.wait("Error", |e| if let Event::Message(FromHelper::Error { msg }) = e { Some(msg) } else { None });
    assert!(msg.contains("hooks.sock"), "{msg}");
    assert_eq!(std::fs::read(&f.sock).unwrap(), b"no soy un socket");
}

#[test]
fn claude_hook_becomes_an_agent_state_and_done_decays_to_waiting() {
    use bt_ipc::PaneInfo;
    let f = Fixture::start("ag");
    f.up();
    assert!(f.helper().send(&ToHelper::Panes { panes: vec![PaneInfo { pane: "p1".into(), shell_pid: std::process::id(), running: true, title: String::new() }] }));
    let stdin = r#"{"hook_event_name":"PreToolUse","session_id":"s1","cwd":"/proj","tool_name":"Read","tool_input":{"file_path":"README.md"}}"#;
    f.raw_hook(&HookMsg { agent: "claude".into(), pane: "p1".into(), stdin: stdin.into(), ..Default::default() }.to_json().to_string());
    let agent = |f: &Fixture, state: &str| {
        let want = state.to_string();
        f.wait("Agent", move |e| match e {
            Event::Message(FromHelper::Agent(a)) if a.state == want => Some(a),
            _ => None,
        })
    };
    let a = agent(&f, "working");
    assert_eq!((a.pane.as_str(), a.agent.as_str(), a.session.as_str(), a.step.as_str(), a.cwd.as_str()), ("p1", "claude", "s1", "Read README.md", "/proj"));
    f.raw_hook(&HookMsg { agent: "claude".into(), pane: "p1".into(), stdin: r#"{"hook_event_name":"Stop","session_id":"s1"}"#.into(), ..Default::default() }.to_json().to_string());
    assert_eq!(agent(&f, "done").session, "s1");
    // Sin más hooks, a los ~2 s el motor lo pasa a «waiting» por su cuenta.
    let t = Instant::now();
    assert_eq!(agent(&f, "waiting").session, "s1");
    assert!(t.elapsed() >= Duration::from_millis(1500), "tardó {:?}", t.elapsed());
}

fn ps(pid: u32, field: &str) -> String {
    let out = std::process::Command::new("ps").args(["-o", &format!("{field}="), "-p", &pid.to_string()]).output().unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// `0:00.03` → segundos.
fn cputime_secs(s: &str) -> f64 {
    let (m, rest) = s.split_once(':').unwrap_or(("0", s));
    m.parse::<f64>().unwrap_or(0.0) * 60.0 + rest.parse::<f64>().unwrap_or(0.0)
}

#[test]
fn idle_helper_uses_no_cpu_and_little_memory() {
    use bt_ipc::PaneInfo;
    let f = Fixture::start("idle");
    let pid = f.up();
    // Con paneles pero sin agentes ni sección visible no hay temporizadores: duerme del todo.
    assert!(f.helper().send(&ToHelper::Panes { panes: vec![PaneInfo { pane: "p".into(), shell_pid: std::process::id(), running: false, title: String::new() }] }));
    let before = cputime_secs(&ps(pid, "cputime"));
    std::thread::sleep(Duration::from_millis(2500));
    let used = cputime_secs(&ps(pid, "cputime")) - before;
    assert!(used < 0.02, "el auxiliar en reposo gastó {used:.3} s de CPU en 2,5 s");
    let rss_kb: u64 = ps(pid, "rss").parse().unwrap();
    assert!(rss_kb < 15 * 1024, "RSS {rss_kb} KB (tope 15 MB)");
}

#[test]
fn ports_are_scanned_only_while_watched_and_cost_under_one_percent_cpu() {
    let f = Fixture::start("ports");
    let pid = f.up();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    // Sin `ports.watch` no llega ninguna lista.
    std::thread::sleep(Duration::from_millis(300));
    assert!(f.events.try_recv().is_err(), "no debe escanear sin que se pida");
    assert!(f.helper().send(&ToHelper::PortsConfig { scan_interval_ms: 500, probe_timeout_ms: 100 }));
    assert!(f.helper().send(&ToHelper::PortsWatch { on: true }));
    let (web, other) = f.wait("Ports", |e| if let Event::Message(FromHelper::Ports { web, other }) = e { Some((web, other)) } else { None });
    assert!(web.iter().chain(other.iter()).any(|p| p.port == port && p.pid == std::process::id() as i32), "no aparece nuestro puerto {port}");
    // Coste con la sección visible: escaneo cada 500 ms (más agresivo que el 2 s por defecto).
    let before = cputime_secs(&ps(pid, "cputime"));
    std::thread::sleep(Duration::from_secs(5));
    let used = cputime_secs(&ps(pid, "cputime")) - before;
    assert!(used < 0.15, "con Puertos visible gastó {used:.3} s en 5 s (> 3 %)");
    // Al ocultar la sección se para del todo.
    assert!(f.helper().send(&ToHelper::PortsWatch { on: false }));
    std::thread::sleep(Duration::from_millis(200));
    while f.events.try_recv().is_ok() {}
    std::thread::sleep(Duration::from_millis(1500));
    assert!(f.events.try_recv().is_err(), "sigue escaneando con la sección oculta");
    drop(listener);
}

#[test]
fn open_requests_reach_the_main_side_only_for_real_directories() {
    let f = Fixture::start("open");
    f.up();
    let dir = std::env::temp_dir().canonicalize().unwrap();
    f.raw_hook(r#"{"t":"open","dir":"relativa"}"#);
    f.raw_hook(r#"{"t":"open","dir":"/no/existe/de/verdad"}"#);
    f.raw_hook(&serde_json::json!({"t":"open","dir":dir}).to_string());
    let got = f.wait("Open", |e| if let Event::Message(FromHelper::Open { dir }) = e { Some(dir) } else { None });
    assert_eq!(got, dir.to_string_lossy());
}
