use std::sync::mpsc;
use std::sync::Arc;
use std::time::Duration;

use bt_term::alacritty_terminal::grid::Dimensions;
use bt_term::alacritty_terminal::index::{Column, Line};
use bt_term::{Reactor, SessionConfig, SessionEvent, SpawnOptions, TermSession, TermSize};

const SIZE: TermSize = TermSize { cols: 80, rows: 24, cell_width: 8, cell_height: 16 };

fn row_text(s: &TermSession, line: i32) -> String {
    let term = s.term().lock();
    let row = &term.grid()[Line(line)];
    (0..term.columns()).map(|c| row[Column(c)].c).collect::<String>().trim_end().to_owned()
}

fn spawn(program: &str, args: &[&str]) -> (TermSession, mpsc::Receiver<SessionEvent>) {
    let reactor = Reactor::start().unwrap();
    let (tx, rx) = mpsc::channel();
    let tx = std::sync::Mutex::new(tx);
    let notifier = Arc::new(move |_, ev| {
        let _ = tx.lock().unwrap().send(ev);
    });
    let cfg = SessionConfig {
        spawn: SpawnOptions {
            program: Some(program.into()),
            args: args.iter().map(|s| s.to_string()).collect(),
            ..Default::default()
        },
        size: SIZE,
        scrollback: 100,
    };
    (TermSession::spawn(&reactor, 1, cfg, notifier).unwrap(), rx)
}

fn wait_exit(rx: &mpsc::Receiver<SessionEvent>) -> Option<i32> {
    loop {
        match rx.recv_timeout(Duration::from_secs(5)).expect("timeout") {
            SessionEvent::Exited(code) => return code,
            _ => {}
        }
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
    let (s, rx) = spawn("/bin/sh", &["-c", "stty size; test -t 0 && [ \"$(ps -o tpgid= -p $$)\" -eq $$ ] && echo ctty"]);
    wait_exit(&rx);
    assert_eq!(row_text(&s, 0), "24 80");
    assert_eq!(row_text(&s, 1), "ctty");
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
