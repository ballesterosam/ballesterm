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

impl Guard {
    /// `true` si en la ruta sigue nuestro socket (otro proceso pudo borrarlo o sustituirlo).
    fn owns(&self) -> bool {
        std::fs::symlink_metadata(&self.path).is_ok_and(|m| m.file_type().is_socket() && m.ino() == self.ino)
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        if self.owns() {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// Cada cuánto, como mucho, se comprueba que el socket sigue siendo nuestro. Solo se mira al
/// despertar por otra cosa: la comprobación nunca despierta al auxiliar en reposo.
const CHECK_EVERY_MS: u64 = 2000;

/// El socket de hooks y su vigilancia: si otro ballesterm lo sustituye y luego muere sin
/// retirarlo, los hooks irían a un socket sin nadie escuchando. `check` lo recupera.
pub struct Server {
    path: PathBuf,
    tx: std::sync::mpsc::Sender<Input>,
    guard: Option<Guard>,
    last_check: Option<u64>,
    /// Ya se avisó al principal del fallo actual (no se repite hasta recuperarse).
    reported: bool,
}

impl Server {
    /// Crea el socket. El error, si lo hay, es para avisar al principal; `check` reintenta.
    pub fn start(tx: std::sync::mpsc::Sender<Input>) -> (Self, Option<io::Error>) {
        Self::start_at(bt_ipc::paths::hooks_socket_path(), tx)
    }

    fn start_at(path: PathBuf, tx: std::sync::mpsc::Sender<Input>) -> (Self, Option<io::Error>) {
        let mut s = Server { path, tx, guard: None, last_check: None, reported: false };
        let err = s.bind().err();
        s.reported = err.is_some();
        (s, err)
    }

    /// Recupera el socket si ya no es el nuestro. Devuelve un error solo la primera vez que falla
    /// (hasta que vuelva a funcionar). `now` en ms; como mucho una comprobación cada
    /// `CHECK_EVERY_MS`.
    pub fn check(&mut self, now: u64) -> Option<io::Error> {
        if self.last_check.is_some_and(|t| now.saturating_sub(t) < CHECK_EVERY_MS) {
            return None;
        }
        self.last_check = Some(now);
        if self.guard.as_ref().is_some_and(Guard::owns) {
            return None;
        }
        match self.bind() {
            Ok(()) => {
                self.reported = false;
                None
            }
            Err(e) => (!std::mem::replace(&mut self.reported, true)).then_some(e),
        }
    }

    fn bind(&mut self) -> io::Result<()> {
        // El socket anterior ya no está en la ruta: nadie podrá conectarse a él. Su hilo se queda
        // bloqueado en `accept` (dormido, sin CPU); soltar el guardián no borra nada ajeno.
        self.guard = None;
        let (listener, guard) = bind(&self.path)?;
        let tx = self.tx.clone();
        std::thread::Builder::new().name("hooks".into()).spawn(move || serve(listener, tx))?;
        self.guard = Some(guard);
        Ok(())
    }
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
    // Un socket obsoleto de un auxiliar que murió con `kill -9`. Nunca se borra otra cosa, ni el
    // de otro ballesterm que siga abierto (si responde, es suyo).
    if let Ok(m) = std::fs::symlink_metadata(path) {
        if !m.file_type().is_socket() {
            return Err(io::Error::new(io::ErrorKind::AlreadyExists, "hay un fichero que no es un socket"));
        }
        if UnixStream::connect(path).is_ok() {
            return Err(io::Error::new(io::ErrorKind::AddrInUse, "lo atiende otro ballesterm"));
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

    /// Carpeta temporal propia (sin dependencias); corta para no pasar del límite de 104 bytes
    /// de las rutas de socket.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let p = PathBuf::from(format!("/tmp/bth-{}-{n}", std::process::id()));
            std::fs::create_dir_all(&p).unwrap();
            TempDir(p)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn send_hook(path: &Path, agent: &str) {
        let mut c = UnixStream::connect(path).expect("conectar");
        let line = format!(r#"{{"t":"hook","v":1,"agent":"{agent}","pane":"p","args":[],"stdin":"","ts":1}}"#);
        std::io::Write::write_all(&mut c, format!("{line}\n").as_bytes()).unwrap();
    }

    fn recv_agent(rx: &std::sync::mpsc::Receiver<Input>) -> String {
        match rx.recv_timeout(Duration::from_secs(2)).expect("hook recibido") {
            Input::Hook(h) => h.agent,
            _ => panic!("no es un hook"),
        }
    }

    #[test]
    fn a_second_server_does_not_steal_a_live_socket_and_takes_over_when_it_goes() {
        let dir = TempDir::new();
        let path = dir.0.join("hooks.sock");
        let (tx1, rx1) = std::sync::mpsc::channel();
        let (first, err) = Server::start_at(path.clone(), tx1);
        assert!(err.is_none());
        let (tx2, rx2) = std::sync::mpsc::channel();
        let (mut second, err) = Server::start_at(path.clone(), tx2);
        assert_eq!(err.map(|e| e.kind()), Some(io::ErrorKind::AddrInUse));
        assert!(second.check(10_000).is_none(), "el fallo solo se avisa una vez");
        // La sonda de `bind` no llega como hook: el primero sigue recibiendo los de verdad.
        send_hook(&path, "uno");
        assert_eq!(recv_agent(&rx1), "uno");
        drop(first);
        assert!(!path.exists(), "el primero retira su socket al salir");
        assert!(second.check(10_000).is_none(), "respeta el intervalo entre comprobaciones");
        assert!(second.check(12_000).is_none());
        send_hook(&path, "dos");
        assert_eq!(recv_agent(&rx2), "dos");
    }

    #[test]
    fn recovers_when_its_socket_is_replaced_by_a_dead_one() {
        let dir = TempDir::new();
        let path = dir.0.join("hooks.sock");
        let (tx, rx) = std::sync::mpsc::channel();
        let (mut server, err) = Server::start_at(path.clone(), tx);
        assert!(err.is_none());
        // Otro proceso lo sustituye y muere sin retirarlo: queda un socket sin nadie escuchando.
        std::fs::remove_file(&path).unwrap();
        drop(UnixListener::bind(&path).unwrap());
        assert!(UnixStream::connect(&path).is_err());
        assert!(server.check(0).is_none());
        send_hook(&path, "tres");
        assert_eq!(recv_agent(&rx), "tres");
        assert!(server.check(5_000).is_none(), "sigue siendo el suyo: no se toca");
        send_hook(&path, "cuatro");
        assert_eq!(recv_agent(&rx), "cuatro");
    }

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
