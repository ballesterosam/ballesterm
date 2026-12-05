//! Servidor de hooks: `$TMPDIR/ballesterm-$UID/hooks.sock` (§6.1). `ballesterm-hook` escribe una
//! línea JSON por conexión; aquí se valida y se reenvía al principal.

use crate::Input;
use bt_ipc::{FromHelper, HookMsg};
use std::io::{self, BufReader};
use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Al soltarlo se retira el socket, pero solo si sigue siendo el que creamos (un auxiliar
/// relanzado pudo sustituirlo).
pub struct Guard {
    path: PathBuf,
    ino: u64,
}

impl Drop for Guard {
    fn drop(&mut self) {
        if std::fs::symlink_metadata(&self.path).is_ok_and(|m| m.file_type().is_socket() && m.ino() == self.ino) {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

pub fn start(tx: std::sync::mpsc::Sender<Input>) -> io::Result<Guard> {
    let path = bt_ipc::paths::hooks_socket_path();
    let (listener, guard) = bind(&path)?;
    std::thread::Builder::new().name("hooks".into()).spawn(move || serve(listener, tx))?;
    Ok(guard)
}

fn bind(path: &Path) -> io::Result<(UnixListener, Guard)> {
    let dir = path.parent().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "ruta sin carpeta"))?;
    std::fs::create_dir_all(dir)?;
    // SAFETY: getuid no tiene precondiciones.
    let uid = unsafe { libc::getuid() };
    let meta = std::fs::symlink_metadata(dir)?;
    if !meta.is_dir() || meta.uid() != uid {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "la carpeta del socket no es nuestra"));
    }
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    // Un socket obsoleto de un auxiliar que murió con `kill -9`. Nunca se borra otra cosa.
    if let Ok(m) = std::fs::symlink_metadata(path) {
        if !m.file_type().is_socket() {
            return Err(io::Error::new(io::ErrorKind::AlreadyExists, "hay un fichero que no es un socket"));
        }
        std::fs::remove_file(path)?;
    }
    let listener = UnixListener::bind(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    let ino = std::fs::symlink_metadata(path)?.ino();
    Ok((listener, Guard { path: path.to_path_buf(), ino }))
}

fn serve(listener: UnixListener, tx: std::sync::mpsc::Sender<Input>) {
    for conn in listener.incoming() {
        let Ok(conn) = conn else { continue };
        let input = match read_line_msg(&conn) {
            Some(Incoming::Hook(h)) => Input::Hook(h),
            Some(Incoming::Open(dir)) => Input::Open(dir),
            None => continue,
        };
        if tx.send(input).is_err() {
            return;
        }
    }
}

enum Incoming {
    Hook(HookMsg),
    Open(String),
}

/// Lee y valida una línea de hook. `None` si el cliente tarda más de 200 ms o manda algo que
/// no es un hook (o un `open`) bien formado.
fn read_line_msg(conn: &UnixStream) -> Option<Incoming> {
    // No se comprueba el uid del par con `getpeereid`: falla si el hook ya cerró la conexión
    // (lo normal, escribe y sale). El acceso lo limitan la carpeta 0700 y el socket 0600.
    // El timeout es de mejor esfuerzo: en macOS `setsockopt` falla (EINVAL) si el hook ya cerró
    // la conexión, y en ese caso la lectura no puede colgarse (devuelve lo escrito y EOF).
    let _ = conn.set_read_timeout(Some(Duration::from_millis(200)));
    let mut r = BufReader::new(conn);
    let mut buf = Vec::new();
    bt_ipc::read_line(&mut r, &mut buf).ok()??;
    parse_hook(&buf).map(Incoming::Hook).or_else(|| parse_open(&buf).map(Incoming::Open))
}

/// `{"t":"open","dir":"/ruta"}`: ruta absoluta de una carpeta existente.
pub fn parse_open(line: &[u8]) -> Option<String> {
    let FromHelper::Open { dir } = serde_json::from_slice::<FromHelper>(line).ok()? else { return None };
    let p = Path::new(&dir);
    (dir.len() <= 4096 && !dir.contains('\0') && p.is_absolute() && p.is_dir()).then_some(dir)
}

/// Solo se aceptan líneas `{"t":"hook",…}`: un cliente no puede hacerse pasar por el auxiliar
/// enviando otros tipos de mensaje (`error`, `signal.result`…).
pub fn parse_hook(line: &[u8]) -> Option<HookMsg> {
    let FromHelper::Hook(msg) = serde_json::from_slice::<FromHelper>(line).ok()? else { return None };
    let ident = |s: &str, max: usize| !s.is_empty() && s.len() <= max && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'));
    (ident(&msg.agent, 32) && ident(&msg.pane, 64)).then_some(msg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_a_wellformed_hook() {
        let m = parse_hook(br#"{"t":"hook","v":1,"agent":"claude","pane":"9f-ab","args":["x"],"stdin":"{}","ts":1}"#).unwrap();
        assert_eq!((m.agent.as_str(), m.pane.as_str(), m.ts), ("claude", "9f-ab", 1));
    }

    #[test]
    fn rejects_other_message_types() {
        assert!(parse_hook(br#"{"t":"error","msg":"spoof"}"#).is_none());
        assert!(parse_hook(br#"{"t":"signal.result","pid":1,"ok":true,"exited":true}"#).is_none());
        assert!(parse_hook(br#"{"t":"hello","v":1,"pid":1}"#).is_none());
    }

    #[test]
    fn open_needs_an_existing_absolute_directory() {
        assert_eq!(parse_open(br#"{"t":"open","dir":"/tmp"}"#).as_deref(), Some("/tmp"));
        assert!(parse_open(br#"{"t":"open","dir":"tmp"}"#).is_none());
        assert!(parse_open(br#"{"t":"open","dir":"/no/existe/seguro"}"#).is_none());
        assert!(parse_open(br#"{"t":"open","dir":"/etc/hosts"}"#).is_none());
        assert!(parse_open(br#"{"t":"hook","agent":"a","pane":"p"}"#).is_none());
    }

    #[test]
    fn rejects_bad_identifiers_and_garbage() {
        assert!(parse_hook(b"garbage").is_none());
        assert!(parse_hook(br#"{"t":"hook","agent":"","pane":"p"}"#).is_none());
        assert!(parse_hook(br#"{"t":"hook","agent":"a b","pane":"p"}"#).is_none());
        assert!(parse_hook(br#"{"t":"hook","agent":"a","pane":"../x"}"#).is_none());
        let long = "p".repeat(65);
        assert!(parse_hook(format!(r#"{{"t":"hook","agent":"a","pane":"{long}"}}"#).as_bytes()).is_none());
    }
}
