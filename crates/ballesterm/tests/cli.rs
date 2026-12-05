//! `ballesterm open` y compañía, ejecutando el binario de verdad (sin abrir la app).

use std::io::{BufRead, BufReader};
use std::os::unix::net::UnixListener;
use std::process::Command;

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_ballesterm"))
}

#[test]
fn version_and_help_exit_cleanly_without_starting_the_app() {
    for flag in ["--version", "--help"] {
        let out = bin().arg(flag).output().unwrap();
        assert!(out.status.success(), "{flag}");
        assert!(String::from_utf8_lossy(&out.stdout).contains("ballesterm"));
    }
}

#[test]
fn open_of_a_missing_path_fails_with_a_message() {
    let out = bin().args(["open", "/no/existe/de/verdad"]).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("ballesterm:"));
}

#[test]
fn open_sends_the_resolved_directory_to_the_running_app() {
    let dir = std::env::temp_dir().canonicalize().unwrap().join(format!("bt-cli-open-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    std::fs::write(dir.join("sub/f.txt"), "").unwrap();
    let sock = dir.join("s.sock");
    let listener = UnixListener::bind(&sock).unwrap();
    // Un fichero resuelve a su carpeta; la ruta relativa se resuelve contra el directorio actual.
    let status = bin().current_dir(&dir).env("BALLESTERM_HOOK_SOCK", &sock).args(["open", "sub/f.txt"]).status().unwrap();
    assert!(status.success());
    let (conn, _) = listener.accept().unwrap();
    let mut line = String::new();
    BufReader::new(conn).read_line(&mut line).unwrap();
    let v: serde_json::Value = serde_json::from_str(&line).unwrap();
    assert_eq!(v["t"], "open");
    assert_eq!(v["dir"], dir.join("sub").to_str().unwrap());
    let _ = std::fs::remove_dir_all(&dir);
}
