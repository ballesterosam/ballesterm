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
    for (k, v) in extra {
        out.push(cstr(format!("{k}={v}"))?);
    }
    Ok(out)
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
