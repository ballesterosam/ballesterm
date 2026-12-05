//! Integración de shells reales en un PTY sin interfaz (§10.3): secuencia A/B/C/D, cwd y código de salida.
//! Los shells que no estén instalados se saltan. Dotfiles de prueba en un HOME temporal.

use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use bt_term::{MarkKind, Reactor, SessionConfig, SessionEvent, SpawnOptions, TermSession, TermSize};

const SIZE: TermSize = TermSize { cols: 100, rows: 30, cell_width: 8, cell_height: 16 };

fn find(shell: &str) -> Option<String> {
    ["/bin", "/usr/bin", "/opt/homebrew/bin", "/usr/local/bin"]
        .iter()
        .map(|d| format!("{d}/{shell}"))
        .find(|p| Path::new(p).exists())
}

fn temp_home(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("bt-shell-it-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

struct Run {
    session: TermSession,
    rx: mpsc::Receiver<SessionEvent>,
    marks: Vec<MarkKind>,
}

fn start(shell: &str, home: &Path) -> Run {
    let spawn = SpawnOptions {
        shell: Some(shell.into()),
        cwd: Some(home.to_path_buf()),
        env: vec![
            ("HOME".into(), home.to_string_lossy().into()),
            ("ZDOTDIR".into(), String::new()), // sin ZDOTDIR heredado
            ("XDG_CONFIG_HOME".into(), home.join(".config").to_string_lossy().into()),
            ("PATH".into(), "/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin".into()),
        ],
        integration_dir: Some(home.join("support")),
        ..Default::default()
    };
    let mut cfg = SessionConfig::new(spawn, SIZE);
    cfg.shell_marks = true;
    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    let notifier = Arc::new(move |_, ev| {
        let _ = tx.lock().unwrap().send(ev);
    });
    let session = TermSession::spawn(&Reactor::start().unwrap(), bt_term::next_session_id(), &cfg, notifier).unwrap();
    Run { session, rx, marks: Vec::new() }
}

impl Run {
    /// Recoge marcas hasta que `done` se cumpla o pasen 10 s.
    fn until(&mut self, what: &str, done: impl Fn(&[MarkKind]) -> bool) {
        let end = Instant::now() + Duration::from_secs(10);
        while !done(&self.marks) {
            let left = end.saturating_duration_since(Instant::now());
            match self.rx.recv_timeout(left) {
                Ok(SessionEvent::ShellMark(m)) => self.marks.push(m.kind),
                Ok(_) => {}
                Err(_) => panic!("timeout esperando {what}; marcas: {:?}", self.marks),
            }
        }
    }
}

fn count(marks: &[MarkKind], f: impl Fn(&MarkKind) -> bool) -> usize {
    marks.iter().filter(|m| f(m)).count()
}

fn exit_codes(marks: &[MarkKind]) -> Vec<Option<i32>> {
    marks.iter().filter_map(|m| if let MarkKind::CommandFinished(c) = m { Some(*c) } else { None }).collect()
}

fn check_shell(shell: &str, name: &str, setup: impl Fn(&Path)) {
    let Some(path) = find(shell) else {
        eprintln!("{shell} no está instalado: se salta");
        return;
    };
    let home = temp_home(&format!("{shell}-{name}"));
    setup(&home);
    let mut r = start(&path, &home);
    // Primer prompt: A y B.
    r.until("primer prompt", |m| {
        count(m, |k| matches!(k, MarkKind::PromptStart)) >= 1 && count(m, |k| matches!(k, MarkKind::CommandStart)) >= 1
    });
    r.until("alias list", |m| m.iter().any(|k| matches!(k, MarkKind::Vscode(b'P', _))));
    let aliases = r.session.with_blocks(|s| s.aliases().to_vec());
    assert!(aliases.iter().any(|a| a == "cd"), "{shell}: sin `cd` en {} nombres", aliases.len());
    // Las funciones privadas (completado: `_git`, `_arguments`…) no van en la lista.
    assert!(!aliases.iter().any(|a| a == "_git" || a == "_arguments"), "{shell}: funciones privadas en la lista");
    r.session.write(b"true\r");
    r.until("exit 0", |m| exit_codes(m) == [Some(0)] && count(m, |k| matches!(k, MarkKind::CommandStart)) >= 2);
    r.session.write(b"false\r");
    r.until("exit 1", |m| exit_codes(m) == [Some(0), Some(1)] && count(m, |k| matches!(k, MarkKind::CommandStart)) >= 3);
    r.session.write(b"sh -c 'exit 42'\r");
    r.until("exit 42", |m| exit_codes(m) == [Some(0), Some(1), Some(42)] && count(m, |k| matches!(k, MarkKind::CommandStart)) >= 4);
    // C llega una vez por comando, siempre antes de su D.
    assert_eq!(count(&r.marks, |k| matches!(k, MarkKind::CommandExecuted)), 3, "{:?}", r.marks);
    assert!(r.marks.iter().any(|m| matches!(m, MarkKind::Cwd(_))), "sin OSC 7: {:?}", r.marks);
    let first_c = r.marks.iter().position(|m| matches!(m, MarkKind::CommandExecuted)).unwrap();
    let first_d = r.marks.iter().position(|m| matches!(m, MarkKind::CommandFinished(_))).unwrap();
    assert!(first_c < first_d);
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn zsh_empty_dotfiles() {
    check_shell("zsh", "empty", |_| {});
}

#[test]
fn bash_empty_dotfiles() {
    check_shell("bash", "empty", |_| {});
}

#[test]
fn fish_empty_dotfiles() {
    check_shell("fish", "empty", |_| {});
}

/// Carpeta con `ohmyzsh/` y `powerlevel10k/` (variable `BT_THEMES_DIR`); sin ella, se saltan.
fn themes() -> Option<PathBuf> {
    std::env::var_os("BT_THEMES_DIR").map(PathBuf::from).filter(|d| d.join("ohmyzsh").is_dir())
}

#[test]
fn zsh_oh_my_zsh() {
    let Some(t) = themes() else { return eprintln!("BT_THEMES_DIR sin definir: se salta") };
    check_shell("zsh", "omz", |home| {
        let rc = format!(
            "export ZSH={omz}\nZSH_THEME=robbyrussell\nDISABLE_AUTO_UPDATE=true\nplugins=(git)\nsource $ZSH/oh-my-zsh.sh\n",
            omz = t.join("ohmyzsh").display()
        );
        std::fs::write(home.join(".zshrc"), rc).unwrap();
    });
}

#[test]
fn zsh_powerlevel10k() {
    let Some(t) = themes() else { return eprintln!("BT_THEMES_DIR sin definir: se salta") };
    if !t.join("powerlevel10k").is_dir() {
        return;
    }
    check_shell("zsh", "p10k", |home| {
        let rc = format!(
            "typeset -g POWERLEVEL9K_DISABLE_CONFIGURATION_WIZARD=true\nsource {}/powerlevel10k/powerlevel10k.zsh-theme\n",
            t.display()
        );
        std::fs::write(home.join(".zshrc"), rc).unwrap();
    });
}

/// Texto de la fila con línea absoluta `abs` (None si ya salió del historial).
fn abs_row_text(s: &TermSession, abs: u64) -> Option<String> {
    use bt_term::alacritty_terminal::grid::Dimensions;
    use bt_term::alacritty_terminal::index::{Column, Line};
    let term = s.term().lock();
    let line = abs as i64 - term.grid().total_scrolled() as i64;
    if line < -(term.history_size() as i64) {
        return None;
    }
    let row = &term.grid()[Line(line as i32)];
    Some((0..term.columns()).map(|c| row[Column(c)].c).collect::<String>().trim_end().to_owned())
}

#[test]
fn absolute_lines_survive_scrolling() {
    for scrollback in [5000usize, 100] {
        let Some(path) = find("zsh") else { return };
        let home = temp_home(&format!("abs-{scrollback}"));
        let spawn = SpawnOptions {
            shell: Some(path),
            cwd: Some(home.clone()),
            env: vec![("HOME".into(), home.to_string_lossy().into()), ("ZDOTDIR".into(), String::new())],
            integration_dir: Some(home.join("support")),
            ..Default::default()
        };
        let mut cfg = SessionConfig::new(spawn, SIZE);
        cfg.shell_marks = true;
        cfg.scrollback = scrollback;
        let (tx, rx) = mpsc::channel();
        let tx = Mutex::new(tx);
        let notifier = Arc::new(move |_, ev| {
            let _ = tx.lock().unwrap().send(ev);
        });
        let session = TermSession::spawn(&Reactor::start().unwrap(), bt_term::next_session_id(), &cfg, notifier).unwrap();
        let mut r = Run { session, rx, marks: Vec::new() };
        r.until("prompt", |m| count(m, |k| matches!(k, MarkKind::CommandStart)) >= 1);
        for (i, cmd) in ["echo FIRST", "seq 1 400", "echo SECOND", "seq 1 90 | tr '\\n' ' '; echo; echo THIRD"].iter().enumerate() {
            r.session.write(format!("{cmd}\r").as_bytes());
            r.until(cmd, |m| exit_codes(m).len() == i + 1 && count(m, |k| matches!(k, MarkKind::CommandStart)) >= i + 2);
        }
        let blocks: Vec<_> = r.session.with_blocks(|s| s.blocks().iter().cloned().collect());
        // Con scrollback 100 los dos primeros ya no están; los últimos deben apuntar a su salida.
        let third = blocks.iter().find(|b| b.command.contains("THIRD")).expect("bloque THIRD");
        // `end` es la fila donde queda el cursor al terminar: THIRD está justo encima.
        assert_eq!(abs_row_text(&r.session, third.end.unwrap() - 1).as_deref(), Some("THIRD"), "scrollback {scrollback}: {third:?}");
        let second = blocks.iter().find(|b| b.command == "echo SECOND").expect("bloque SECOND");
        assert_eq!(abs_row_text(&r.session, second.output_start.unwrap()).as_deref(), Some("SECOND"));
        // Texto de la salida de un bloque por líneas absolutas (copiar salida).
        assert_eq!(r.session.text_between(second.output_start.unwrap(), second.end.unwrap()).as_deref(), Some("SECOND"));
        if scrollback == 5000 {
            let first = blocks.iter().find(|b| b.command == "echo FIRST").expect("bloque FIRST");
            assert_eq!(abs_row_text(&r.session, first.output_start.unwrap()).as_deref(), Some("FIRST"));
            assert_eq!(first.exit_code, Some(0));
            assert_eq!(r.session.text_between(first.output_start.unwrap(), first.end.unwrap()).as_deref(), Some("FIRST"));
            // Limpiar el panel: sin bloques ni historial.
            r.session.clear_history();
            assert!(r.session.with_blocks(|s| s.blocks().is_empty()));
            assert_eq!(r.session.scroll_info().1, 0);
        } else {
            assert!(blocks.len() <= 100);
            // El bloque que ya salió del historial no tiene texto.
            assert_eq!(r.session.text_between(0, 3), None);
        }
        let _ = std::fs::remove_dir_all(&home);
    }
}
