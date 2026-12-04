//! Creación del PTY y lanzamiento del shell con `posix_spawn` (§6.5).
//!
//! En macOS, `POSIX_SPAWN_SETSID` se aplica antes que las file actions, así que abrir el
//! esclavo con `addopen` lo convierte en terminal controladora sin necesidad de `fork`.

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
}

/// `<sys/spawn.h>`; el crate libc no lo exporta.
const POSIX_SPAWN_SETSID: libc::c_int = 0x0400;

pub struct Pty {
    pub master: OwnedFd,
    pub pid: libc::pid_t,
}

fn cstr(s: impl AsRef<OsStr>) -> io::Result<CString> {
    CString::new(s.as_ref().as_bytes()).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))
}

fn check(r: libc::c_int) -> io::Result<()> {
    if r == 0 { Ok(()) } else { Err(io::Error::from_raw_os_error(r)) }
}

pub fn spawn(opts: &SpawnOptions, size: TermSize) -> io::Result<Pty> {
    let mut master: RawFd = -1;
    let mut slave: RawFd = -1;
    let mut name = [0 as libc::c_char; 128];
    let mut ws = size.winsize();
    // SAFETY: punteros válidos; termios nulo = valores por defecto.
    let r = unsafe { libc::openpty(&mut master, &mut slave, name.as_mut_ptr(), ptr::null_mut(), &mut ws) };
    if r != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: openpty devolvió fds válidos que pasan a ser nuestros.
    let master = unsafe { OwnedFd::from_raw_fd(master) };
    let slave = unsafe { OwnedFd::from_raw_fd(slave) };
    set_cloexec(master.as_raw_fd())?;
    set_nonblocking(master.as_raw_fd())?;

    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into());
    let (program, argv0) = match &opts.program {
        Some(p) => (p.clone(), p.clone()),
        None => {
            let base = Path::new(&shell).file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            (shell.clone(), format!("-{base}"))
        }
    };
    let program_c = cstr(&program)?;
    let mut argv_c = vec![cstr(&argv0)?];
    for a in &opts.args {
        argv_c.push(cstr(a)?);
    }
    let mut argv: Vec<*mut libc::c_char> = argv_c.iter().map(|c| c.as_ptr() as *mut _).collect();
    argv.push(ptr::null_mut());

    let envp_c = build_env(&opts.env)?;
    let mut envp: Vec<*mut libc::c_char> = envp_c.iter().map(|c| c.as_ptr() as *mut _).collect();
    envp.push(ptr::null_mut());

    // SAFETY: name es la ruta NUL-terminada del esclavo que rellenó openpty.
    let slave_path = unsafe { std::ffi::CStr::from_ptr(name.as_ptr()) }.to_owned();

    unsafe {
        let mut fa: libc::posix_spawn_file_actions_t = ptr::null_mut();
        check(libc::posix_spawn_file_actions_init(&mut fa))?;
        let mut attr: libc::posix_spawnattr_t = ptr::null_mut();
        check(libc::posix_spawnattr_init(&mut attr))?;
        let result = (|| -> io::Result<libc::pid_t> {
            check(libc::posix_spawn_file_actions_addopen(&mut fa, 0, slave_path.as_ptr(), libc::O_RDWR, 0))?;
            check(libc::posix_spawn_file_actions_adddup2(&mut fa, 0, 1))?;
            check(libc::posix_spawn_file_actions_adddup2(&mut fa, 0, 2))?;
            if let Some(cwd) = &opts.cwd {
                let cwd_c = cstr(cwd.as_os_str())?;
                check(libc::posix_spawn_file_actions_addchdir_np(&mut fa, cwd_c.as_ptr()))?;
            }
            // Señales por defecto y máscara vacía en el hijo.
            let mut all: libc::sigset_t = 0;
            libc::sigfillset(&mut all);
            let mut none: libc::sigset_t = 0;
            libc::sigemptyset(&mut none);
            check(libc::posix_spawnattr_setsigdefault(&mut attr, &all))?;
            check(libc::posix_spawnattr_setsigmask(&mut attr, &none))?;
            let flags = POSIX_SPAWN_SETSID
                | libc::POSIX_SPAWN_CLOEXEC_DEFAULT
                | libc::POSIX_SPAWN_SETSIGDEF
                | libc::POSIX_SPAWN_SETSIGMASK;
            check(libc::posix_spawnattr_setflags(&mut attr, flags as libc::c_short))?;
            let mut pid: libc::pid_t = 0;
            check(libc::posix_spawnp(&mut pid, program_c.as_ptr(), &fa, &attr, argv.as_ptr(), envp.as_ptr()))?;
            Ok(pid)
        })();
        libc::posix_spawn_file_actions_destroy(&mut fa);
        libc::posix_spawnattr_destroy(&mut attr);
        drop(slave);
        Ok(Pty { master, pid: result? })
    }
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
