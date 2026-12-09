//! Pruebas del binario `ballesterm-hook` contra un socket falso.

use bt_ipc::{FromHelper, HookMsg};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

fn sock_dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("bth-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn hook(sock: &std::path::Path, pane: Option<&str>) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_ballesterm-hook"));
    c.env(bt_ipc::paths::HOOK_SOCK_ENV, sock).env_remove("BALLESTERM_PANE_ID");
    if let Some(p) = pane {
        c.env("BALLESTERM_PANE_ID", p);
    }
    c.stdout(Stdio::piped()).stderr(Stdio::piped());
    c
}

fn receive(l: &UnixListener) -> HookMsg {
    let (conn, _) = l.accept().unwrap();
    let mut line = String::new();
    BufReader::new(conn).read_line(&mut line).unwrap();
    match serde_json::from_str::<FromHelper>(&line).unwrap() {
        FromHelper::Hook(m) => m,
        other => panic!("{other:?}"),
    }
}

#[test]
fn sends_argv_and_stdin_as_one_json_line() {
    let dir = sock_dir("a");
    let sock = dir.join("h.sock");
    let l = UnixListener::bind(&sock).unwrap();
    let mut child = hook(&sock, Some("pane-1")).args(["claude", "--x", "y"]).stdin(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(b"{\"hook_event_name\":\"Stop\"}").unwrap();
    let m = receive(&l);
    assert_eq!(m.agent, "claude");
    assert_eq!(m.pane, "pane-1");
    assert_eq!(m.args, ["--x", "y"]);
    assert_eq!(m.stdin, "{\"hook_event_name\":\"Stop\"}");
    assert!(m.ts > 1_700_000_000);
    assert!(child.wait().unwrap().success());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn argv_only_agents_do_not_wait_for_stdin() {
    let dir = sock_dir("b");
    let sock = dir.join("h.sock");
    let l = UnixListener::bind(&sock).unwrap();
    // stdin abierto y mudo (como una tubería que el agente no cierra): no debe esperarlo. Si lo
    // esperase tardaría ≥ 150 ms siempre; con la máquina cargada una ejecución suelta puede
    // tardar eso por otras causas, así que se toma el mínimo de varias.
    let mut best = Duration::MAX;
    for _ in 0..5 {
        let t = Instant::now();
        let mut child = hook(&sock, Some("p")).args(["codex", "{\"type\":\"agent-turn-complete\"}"]).stdin(Stdio::piped()).spawn().unwrap();
        let m = receive(&l);
        assert!(child.wait().unwrap().success());
        best = best.min(t.elapsed());
        assert_eq!(m.agent, "codex");
        assert_eq!(m.args, ["{\"type\":\"agent-turn-complete\"}"]);
        assert_eq!(m.stdin, "");
        drop(child.stdin.take());
    }
    assert!(best < Duration::from_millis(140), "mejor tiempo {best:?}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn stdin_flag_forces_reading_stdin_for_any_agent() {
    let dir = sock_dir("c");
    let sock = dir.join("h.sock");
    let l = UnixListener::bind(&sock).unwrap();
    let mut child = hook(&sock, Some("p")).args(["opencode", "--stdin"]).stdin(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(b"hola").unwrap();
    let m = receive(&l);
    assert_eq!(m.stdin, "hola");
    assert!(m.args.is_empty(), "--stdin no se reenvía como argumento");
    let _ = child.wait();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn exits_zero_silently_when_there_is_no_socket() {
    let dir = sock_dir("d");
    let out = hook(&dir.join("nope.sock"), Some("p")).args(["generic", "--state", "done"]).output().unwrap();
    assert!(out.status.success());
    assert!(out.stdout.is_empty() && out.stderr.is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn does_nothing_outside_ballesterm() {
    let dir = sock_dir("e");
    let sock = dir.join("h.sock");
    let l = UnixListener::bind(&sock).unwrap();
    l.set_nonblocking(true).unwrap();
    let out = hook(&sock, None).args(["claude"]).output().unwrap();
    assert!(out.status.success());
    assert!(l.accept().is_err(), "sin BALLESTERM_PANE_ID no debe conectar");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn statusline_works_outside_ballesterm_and_prints_nothing() {
    let dir = sock_dir("s");
    let sock = dir.join("h.sock");
    let l = UnixListener::bind(&sock).unwrap();
    let mut child = hook(&sock, None).args(["claude-status"]).stdin(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(b"{\"rate_limits\":{}}").unwrap();
    let m = receive(&l);
    assert_eq!((m.agent.as_str(), m.pane.as_str(), m.stdin.as_str()), ("claude-status", "external", "{\"rate_limits\":{}}"));
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success() && out.stdout.is_empty());
    // Sin ballesterm abierto (sin socket) sale enseguida.
    let out = hook(&dir.join("none.sock"), None).args(["claude-status"]).stdin(Stdio::null()).output().unwrap();
    assert!(out.status.success() && out.stdout.is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn no_arguments_is_still_a_clean_exit() {
    let dir = sock_dir("f");
    let out = hook(&dir.join("x.sock"), Some("p")).output().unwrap();
    assert!(out.status.success());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn exits_fast() {
    let dir = sock_dir("g");
    let sock = dir.join("h.sock");
    let l = UnixListener::bind(&sock).unwrap();
    // El presupuesto real (< 5 ms) se mide en release con `scripts/check-hook.sh`; aquí, un tope
    // laxo sobre el mejor de varios intentos (en depuración y con la máquina cargada, una
    // ejecución suelta puede tardar mucho por motivos ajenos al hook).
    let mut best = Duration::MAX;
    for _ in 0..8 {
        let t = Instant::now();
        let status = hook(&sock, Some("p")).args(["generic", "--state", "working"]).status().unwrap();
        assert!(status.success());
        best = best.min(t.elapsed());
    }
    assert!(best < Duration::from_millis(100), "mejor tiempo {best:?}");
    drop(l);
    let _ = std::fs::remove_dir_all(dir);
}
