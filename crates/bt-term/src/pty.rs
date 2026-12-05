//! Creación del PTY y lanzamiento del shell (§6.5).
//!
//! `posix_spawn` + `SETSID` no deja al hijo con terminal controladora (el `open` del esclavo
//! no la adquiere), así que se lanza con `fork`/`exec` (`pre_exec`): `setsid` + `TIOCSCTTY`.

use std::ffi::{CString, OsStr};
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::ptr;

/// Tamaño del terminal en celdas y píxeles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TermSize {
    pub cols: u16,
    pub rows: u16,
    pub cell_width: u16,
    pub cell_height: u16,
}

impl TermSize {
    pub fn winsize(&self) -> libc::winsize {
        libc::winsize {
            ws_row: self.rows,
            ws_col: self.cols,
            ws_xpixel: self.cols.saturating_mul(self.cell_width),
            ws_ypixel: self.rows.saturating_mul(self.cell_height),
        }
    }
}

/// Qué lanzar dentro del PTY.
#[derive(Clone, Debug, Default)]
pub struct SpawnOptions {
    /// Programa; `None` = `$SHELL` (o `/bin/zsh`) como login shell.
    pub program: Option<String>,
    pub args: Vec<String>,
    pub cwd: Option<std::path::PathBuf>,
    /// Variables extra (se añaden a las heredadas).
    pub env: Vec<(String, String)>,
    /// Carpeta de soporte de la app: si está, se inyecta la integración con el shell (§6.6)
    /// cuando el shell (`program` o el por defecto) es zsh, bash o fish.
    pub integration_dir: Option<std::path::PathBuf>,
    /// Shell a usar en lugar de `$SHELL` (pruebas y ajuste `shell.program`).
    pub shell: Option<String>,
}

pub struct Pty {
    pub master: OwnedFd,
    pub pid: libc::pid_t,
}

fn cstr(s: impl AsRef<OsStr>) -> io::Result<CString> {
    CString::new(s.as_ref().as_bytes()).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))
}


pub fn spawn(opts: &SpawnOptions, size: TermSize) -> io::Result<Pty> {
    let mut master: RawFd = -1;
    let mut slave: RawFd = -1;
    let mut name = [0 as libc::c_char; 128];
    let mut ws = size.winsize();
    // `openpty` falla de forma intermitente en macOS cuando se llama a la vez desde varios hilos
    // (errno basura, p. ej. -6): se reintenta unas veces antes de rendirse.
    let mut attempt = 0;
    loop {
        // SAFETY: punteros válidos; termios nulo = valores por defecto.
        let r = unsafe { libc::openpty(&mut master, &mut slave, name.as_mut_ptr(), ptr::null_mut(), &mut ws) };
        if r == 0 {
            break;
        }
        attempt += 1;
        if attempt >= 8 {
            return Err(io::Error::last_os_error());
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    // SAFETY: openpty devolvió fds válidos que pasan a ser nuestros.
    let master = unsafe { OwnedFd::from_raw_fd(master) };
    let slave = unsafe { OwnedFd::from_raw_fd(slave) };
    set_cloexec(master.as_raw_fd())?;
    set_nonblocking(master.as_raw_fd())?;

    let shell = opts.shell.clone().or_else(|| std::env::var("SHELL").ok()).unwrap_or_else(|| "/bin/zsh".into());
    let (program, argv0) = match &opts.program {
        Some(p) => (p.clone(), p.clone()),
        None => {
            let base = Path::new(&shell).file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            (shell.clone(), format!("-{base}"))
        }
    };
    let injection = opts.integration_dir.as_ref().and_then(|dir| {
        bt_shell::prepare(opts.program.as_deref().unwrap_or(&shell), dir, |k| std::env::var(k).ok())
            .inspect_err(|e| tracing::warn!("integración con el shell desactivada: {e}"))
            .ok()
            .flatten()
    });
    let (argv0, mut extra_args) = match &injection {
        Some(i) => (i.argv0.clone().unwrap_or(argv0), i.args.clone()),
        None => (argv0, Vec::new()),
    };
    extra_args.extend(opts.args.iter().cloned());
    let mut env = opts.env.clone();
    if let Some(i) = &injection {
        env.extend(i.env.iter().cloned());
    }
    let envp_c = build_env(&env)?;

    use std::os::unix::ffi::OsStringExt;
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};
    let dup = |fd: &OwnedFd| fd.try_clone().map(Stdio::from);
    let mut cmd = Command::new(&program);
    cmd.arg0(&argv0).args(&extra_args).env_clear();
    for kv in &envp_c {
        let bytes = kv.as_bytes();
        if let Some(eq) = bytes.iter().position(|&b| b == b'=') {
            cmd.env(std::ffi::OsString::from_vec(bytes[..eq].to_vec()), std::ffi::OsString::from_vec(bytes[eq + 1..].to_vec()));
        }
    }
    if let Some(cwd) = &opts.cwd {
        cmd.current_dir(cwd);
    }
    cmd.stdin(dup(&slave)?).stdout(dup(&slave)?).stderr(dup(&slave)?);
    // SAFETY: solo se llama a funciones async-signal-safe (signal, setsid, ioctl, close).
    unsafe {
        cmd.pre_exec(|| {
            for sig in 1..32 {
                libc::signal(sig, libc::SIG_DFL);
            }
            // Sesión nueva y terminal controladora explícita: abrir el esclavo no basta en macOS
            // (zsh, dash o ksh se quedan sin ctty y `sudo` no puede abrir /dev/tty).
            if libc::setsid() < 0 || libc::ioctl(0, libc::TIOCSCTTY as _, 0) < 0 {
                return Err(io::Error::last_os_error());
            }
            for fd in 3..256 {
                libc::close(fd);
            }
            Ok(())
        });
    }
    let child = cmd.spawn()?;
    let pid = child.id() as libc::pid_t;
    // El hijo se recoge por pid (waitpid en la sesión); soltar `Child` no lo espera ni lo mata.
    drop(child);
    drop(slave);
    Ok(Pty { master, pid })
}

fn build_env(extra: &[(String, String)]) -> io::Result<Vec<CString>> {
    const OVERRIDES: [(&str, &str); 4] = [
        ("TERM", "xterm-256color"),
        ("COLORTERM", "truecolor"),
        ("TERM_PROGRAM", "ballesterm"),
        ("BALLESTERM", "1"),
    ];
    let mut out = Vec::new();
    let overridden = |k: &OsStr| {
        OVERRIDES.iter().any(|(o, _)| k == OsStr::new(o)) || extra.iter().any(|(o, _)| k == OsStr::new(o))
    };
    for (k, v) in std::env::vars_os() {
        if !overridden(&k) {
            let mut kv = k.as_bytes().to_vec();
            kv.push(b'=');
            kv.extend_from_slice(v.as_bytes());
            out.push(CString::new(kv).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?);
        }
    }
    let version = env!("CARGO_PKG_VERSION");
    for (k, v) in OVERRIDES.iter().copied().chain([("TERM_PROGRAM_VERSION", version)]) {
        out.push(cstr(format!("{k}={v}"))?);
    }
    // Al lanzar desde Finder no hay LANG: sin él, zsh y muchas herramientas no usan UTF-8 (§6.6).
    let has_lang = std::env::var_os("LANG").is_some_and(|v| !v.is_empty())
        || extra.iter().any(|(k, _)| k == "LANG");
    if !has_lang {
        out.push(cstr(format!("LANG={}", system_lang()))?);
    }
    for (k, v) in extra {
        out.push(cstr(format!("{k}={v}"))?);
    }
    Ok(out)
}

static SYSTEM_LANG: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// `LANG` a partir del locale del sistema (`es_ES` → `es_ES.UTF-8`); `en_US.UTF-8` si no se puede.
pub fn system_lang() -> String {
    SYSTEM_LANG.get_or_init(|| lang_from_identifier(&cf_locale_identifier().unwrap_or_default())).clone()
}

/// Sin `LANG` en el entorno (lanzado desde Finder), calcula `system_lang()` en un hilo efímero
/// mientras arranca la UI: la primera consulta a CoreFoundation cuesta 3–10 ms.
pub fn prefetch_system_lang() {
    if std::env::var_os("LANG").is_none_or(|v| v.is_empty()) {
        let _ = std::thread::Builder::new().name("lang-prefetch".into()).spawn(|| {
            let _ = system_lang();
        });
    }
}

fn lang_from_identifier(id: &str) -> String {
    // "es_ES@rg=eszzzz" → "es_ES"; "en" (sin región) no es un locale POSIX válido.
    let base = id.split('@').next().unwrap_or("").replace('-', "_");
    let valid = base.len() >= 5
        && base.split_once('_').is_some_and(|(l, r)| {
            (2..=3).contains(&l.len()) && r.len() == 2 && l.bytes().all(|b| b.is_ascii_lowercase()) && r.bytes().all(|b| b.is_ascii_uppercase())
        });
    if valid { format!("{base}.UTF-8") } else { "en_US.UTF-8".into() }
}

#[allow(non_camel_case_types)]
type CFTypeRef = *const libc::c_void;

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFLocaleCopyCurrent() -> CFTypeRef;
    fn CFLocaleGetIdentifier(locale: CFTypeRef) -> CFTypeRef;
    fn CFStringGetCString(s: CFTypeRef, buf: *mut libc::c_char, size: libc::c_long, encoding: u32) -> u8;
    fn CFRelease(cf: CFTypeRef);
}

fn cf_locale_identifier() -> Option<String> {
    const UTF8: u32 = 0x0800_0100;
    // SAFETY: API de CoreFoundation; el locale se libera y el identificador no es nuestro (Get).
    unsafe {
        let loc = CFLocaleCopyCurrent();
        if loc.is_null() {
            return None;
        }
        let id = CFLocaleGetIdentifier(loc);
        let mut buf = [0 as libc::c_char; 64];
        let ok = !id.is_null() && CFStringGetCString(id, buf.as_mut_ptr(), buf.len() as _, UTF8) != 0;
        CFRelease(loc);
        ok.then(|| std::ffi::CStr::from_ptr(buf.as_ptr()).to_string_lossy().into_owned())
    }
}

/// UUID v4 aleatorio (`arc4random_buf`), para `BALLESTERM_PANE_ID`.
pub fn random_uuid() -> String {
    let mut b = [0u8; 16];
    // SAFETY: búfer válido.
    unsafe { libc::arc4random_buf(b.as_mut_ptr().cast(), b.len()) };
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..])
}

pub fn set_nonblocking(fd: RawFd) -> io::Result<()> {
    // SAFETY: fd válido.
    unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFL);
        if flags < 0 || libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) < 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

fn set_cloexec(fd: RawFd) -> io::Result<()> {
    // SAFETY: fd válido.
    if unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub fn resize(fd: RawFd, size: TermSize) -> io::Result<()> {
    let ws = size.winsize();
    // SAFETY: fd válido, ws vive durante la llamada.
    if unsafe { libc::ioctl(fd, libc::TIOCSWINSZ, &ws) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lang_identifiers() {
        assert_eq!(lang_from_identifier("es_ES"), "es_ES.UTF-8");
        assert_eq!(lang_from_identifier("es_ES@rg=eszzzz"), "es_ES.UTF-8");
        assert_eq!(lang_from_identifier("en-GB"), "en_GB.UTF-8");
        assert_eq!(lang_from_identifier("en"), "en_US.UTF-8");
        assert_eq!(lang_from_identifier(""), "en_US.UTF-8");
        assert!(system_lang().ends_with(".UTF-8"));
    }

    #[test]
    fn uuid_format() {
        let u = random_uuid();
        assert_eq!(u.len(), 36);
        assert_eq!(&u[14..15], "4");
        assert_ne!(u, random_uuid());
    }
}
