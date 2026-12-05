use std::sync::mpsc;
use std::sync::Arc;
use std::time::Duration;

use bt_term::alacritty_terminal::grid::Dimensions;
use bt_term::alacritty_terminal::index::{Column, Line};
use bt_term::{MarkKind, Reactor, SessionConfig, SessionEvent, SpawnOptions, TermSession, TermSize};

const SIZE: TermSize = TermSize { cols: 80, rows: 24, cell_width: 8, cell_height: 16 };

fn row_text(s: &TermSession, line: i32) -> String {
    let term = s.term().lock();
    let row = &term.grid()[Line(line)];
    (0..term.columns()).map(|c| row[Column(c)].c).collect::<String>().trim_end().to_owned()
}

fn config(program: &str, args: &[&str]) -> SessionConfig {
    let spawn = SpawnOptions {
        program: Some(program.into()),
        args: args.iter().map(|s| s.to_string()).collect(),
        ..Default::default()
    };
    let mut cfg = SessionConfig::new(spawn, SIZE);
    cfg.scrollback = 100;
    cfg
}

fn spawn_with(cfg: SessionConfig) -> (TermSession, mpsc::Receiver<SessionEvent>) {
    spawn_on(&Reactor::start().unwrap(), cfg)
}

fn spawn_on(reactor: &Reactor, cfg: SessionConfig) -> (TermSession, mpsc::Receiver<SessionEvent>) {
    let (tx, rx) = mpsc::channel();
    let tx = std::sync::Mutex::new(tx);
    let notifier = Arc::new(move |_, ev| {
        let _ = tx.lock().unwrap().send(ev);
    });
    (TermSession::spawn(reactor, bt_term::next_session_id(), &cfg, notifier).unwrap(), rx)
}

fn spawn(program: &str, args: &[&str]) -> (TermSession, mpsc::Receiver<SessionEvent>) {
    spawn_with(config(program, args))
}

fn wait_exit(rx: &mpsc::Receiver<SessionEvent>) -> Option<i32> {
    loop {
        if let SessionEvent::Exited(code) = rx.recv_timeout(Duration::from_secs(5)).expect("timeout") { return code }
    }
}

#[test]
fn echo_reaches_grid_and_exit_code() {
    let (s, rx) = spawn("/bin/sh", &["-c", "printf 'hola\\033[31m rojo\\033[0m'; exit 3"]);
    assert_eq!(wait_exit(&rx), Some(3));
    assert_eq!(row_text(&s, 0), "hola rojo");
}

#[test]
fn has_controlling_tty_and_size() {
    let (s, rx) = spawn("/bin/sh", &["-c", "stty size; test -t 0 && [ \"$(ps -o tpgid= -p $$)\" -eq $$ ] && echo ctty; test -w /dev/tty && echo devtty"]);
    wait_exit(&rx);
    assert_eq!(row_text(&s, 0), "24 80");
    assert_eq!(row_text(&s, 1), "ctty");
    assert_eq!(row_text(&s, 2), "devtty");
}

#[test]
fn write_is_echoed_by_tty() {
    let (s, rx) = spawn("/bin/cat", &[]);
    s.write(b"abc\n");
    s.write(&[4]); // ^D
    wait_exit(&rx);
    assert_eq!(row_text(&s, 0), "abc");
    assert_eq!(row_text(&s, 1), "abc");
}

/// Script que hace una consulta, lee la respuesta (sin eco, modo raw) y la imprime en hex.
fn query(seq: &str) -> String {
    // min 0 time 5: `read` vuelve con la respuesta o a los 0,5 s.
    format!("stty raw -echo min 0 time 5; printf '{seq}'; dd bs=64 count=1 2>/dev/null | od -An -c | tr -s ' \\n' ' '; stty sane")
}

fn screen(s: &TermSession) -> String {
    (0..SIZE.rows as i32).map(|l| row_text(s, l)).collect::<Vec<_>>().join("\n")
}

#[test]
fn answers_background_color_query() {
    let (s, rx) = spawn("/bin/sh", &["-c", &query("\\033]11;?\\007")]);
    wait_exit(&rx);
    // Catppuccin Mocha: fondo 1e1e2e.
    assert!(screen(&s).contains("r g b : 1 e 1 e / 1 e 1 e / 2 e 2 e"), "{}", screen(&s));
}

#[test]
fn answers_text_area_size_query() {
    let (s, rx) = spawn("/bin/sh", &["-c", &query("\\033[14t")]);
    wait_exit(&rx);
    // 24 × 16 = 384 px de alto, 80 × 8 = 640 de ancho.
    assert!(screen(&s).contains("[ 4 ; 3 8 4 ; 6 4 0 t"), "{}", screen(&s));
}

#[test]
fn environment_has_lang_and_pane_id() {
    let (s, rx) = spawn("/bin/sh", &["-c", "echo \"$LANG\"; echo \"$BALLESTERM_PANE_ID\"; echo \"$TERM_PROGRAM\""]);
    wait_exit(&rx);
    assert!(row_text(&s, 0).contains("UTF-8"));
    assert_eq!(row_text(&s, 1), s.pane_id());
    assert_eq!(row_text(&s, 2), "ballesterm");
}

#[test]
fn emits_shell_marks_when_enabled() {
    let mut cfg = config("/bin/sh", &["-c", "printf '\\033]133;A\\007$ \\033]133;B\\033\\\\'; printf '\\033]7;file://h/tmp\\007'"]);
    cfg.shell_marks = true;
    let (_s, rx) = spawn_with(cfg);
    let mut marks = Vec::new();
    loop {
        match rx.recv_timeout(Duration::from_secs(5)).expect("timeout") {
            SessionEvent::ShellMark(m) => marks.push(m.kind),
            SessionEvent::Exited(_) => break,
            _ => {}
        }
    }
    assert_eq!(marks, vec![MarkKind::PromptStart, MarkKind::CommandStart, MarkKind::Cwd("/tmp".into())]);
}

#[test]
fn osc52_only_when_enabled() {
    let script = "printf '\\033]52;c;aG9sYQ==\\007'";
    let (_s, rx) = spawn("/bin/sh", &["-c", script]);
    let mut got = None;
    loop {
        match rx.recv_timeout(Duration::from_secs(5)).expect("timeout") {
            SessionEvent::ClipboardStore(t) => got = Some(t),
            SessionEvent::Exited(_) => break,
            _ => {}
        }
    }
    assert_eq!(got, None);
    let mut cfg = config("/bin/sh", &["-c", script]);
    cfg.osc52 = true;
    let (_s, rx) = spawn_with(cfg);
    loop {
        match rx.recv_timeout(Duration::from_secs(5)).expect("timeout") {
            SessionEvent::ClipboardStore(t) => got = Some(t),
            SessionEvent::Exited(_) => break,
            _ => {}
        }
    }
    assert_eq!(got.as_deref(), Some("hola"));
}

#[test]
fn resize_reflows_and_notifies_process() {
    let (s, rx) = spawn("/bin/sh", &["-c", "trap 'stty size; exit 0' WINCH; while :; do sleep 0.05; done"]);
    std::thread::sleep(Duration::from_millis(200));
    let small = TermSize { cols: 40, rows: 10, ..SIZE };
    s.resize_term(small);
    assert_eq!(s.term().lock().columns(), 40);
    s.notify_resize();
    wait_exit(&rx);
    assert_eq!(row_text(&s, 0), "10 40");
}

#[test]
fn drop_hangs_up_shell() {
    // El reactor debe seguir vivo para recoger el proceso (en la app vive siempre).
    let reactor = Reactor::start().unwrap();
    let (s, _rx) = spawn_on(&reactor, config("/bin/sh", &["-c", "sleep 30"]));
    let pid = s.pid();
    drop(s);
    let start = std::time::Instant::now();
    // SAFETY: kill(pid, 0) solo comprueba si existe.
    while unsafe { libc::kill(pid, 0) } == 0 {
        assert!(start.elapsed() < Duration::from_secs(5), "el shell sigue vivo");
        std::thread::sleep(Duration::from_millis(20));
    }
}


/// Regresión: zsh, dash y ksh no recuperan la ctty por su cuenta (bash sí) y `sudo` fallaba.
#[test]
fn every_shell_has_controlling_tty() {
    for sh in ["/bin/zsh", "/bin/dash", "/bin/ksh", "/bin/sh"] {
        let (s, rx) = spawn(sh, &["-c", "[ \"$(ps -o tpgid= -p $$)\" -eq $$ ] && echo ctty"]);
        wait_exit(&rx);
        assert_eq!(row_text(&s, 0), "ctty", "{sh}");
    }
}

#[test]
fn sudo_can_prompt_in_interactive_zsh() {
    let (s, _rx) = spawn("/bin/zsh", &["-f", "-i"]);
    std::thread::sleep(std::time::Duration::from_millis(600));
    s.write(b"sudo -k; sudo true\n");
    std::thread::sleep(std::time::Duration::from_millis(800));
    let screen = screen(&s);
    assert!(screen.contains("Password:") && !screen.contains("terminal is required"), "{screen}");
    s.write(&[3]);
}
