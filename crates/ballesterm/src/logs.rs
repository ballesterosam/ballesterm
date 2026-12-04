//! Logs y crash logs (§6.15): `~/Library/Logs/ballesterm/`, rotación diaria con 7 ficheros como
//! máximo, nivel `warn` por defecto (`BALLESTERM_LOG` lo cambia) y `crash-<fecha>.log` ante un panic.
//!
//! La escritura es síncrona y sin hilo propio: con nivel `warn` casi nunca se escribe, y así no se
//! añade un hilo más al proceso (§5: ≤ 16 hilos).

use std::io::Write;
use std::path::{Path, PathBuf};

pub fn dir() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Logs/ballesterm"))
}

pub fn init() {
    let Some(dir) = dir() else { return };
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    install_panic_hook(dir.clone());
    let appender = tracing_appender::rolling::Builder::new()
        .rotation(tracing_appender::rolling::Rotation::DAILY)
        .filename_prefix("ballesterm")
        .filename_suffix("log")
        .max_log_files(7)
        .build(&dir);
    let Ok(appender) = appender else { return };
    let filter = tracing_subscriber::EnvFilter::try_from_env("BALLESTERM_LOG").unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn"));
    let subscriber = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::sync::Mutex::new(appender))
        .with_ansi(false)
        .finish();
    let _ = tracing::subscriber::set_global_default(subscriber);
}

fn install_panic_hook(dir: PathBuf) {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = write_crash(&dir, info);
        default(info);
    }));
}

fn write_crash(dir: &Path, info: &std::panic::PanicHookInfo<'_>) -> std::io::Result<PathBuf> {
    let path = dir.join(format!("crash-{}.log", timestamp("%Y-%m-%d-%H%M%S")));
    let mut f = std::fs::File::create(&path)?;
    let thread = std::thread::current();
    writeln!(f, "ballesterm {} · {}", env!("CARGO_PKG_VERSION"), timestamp("%Y-%m-%d %H:%M:%S %z"))?;
    writeln!(f, "thread '{}' {info}", thread.name().unwrap_or("<unnamed>"))?;
    writeln!(f, "\n{}", std::backtrace::Backtrace::force_capture())?;
    Ok(path)
}

/// Hora local con `strftime` (sin dependencias de fechas).
fn timestamp(fmt: &str) -> String {
    let fmt = std::ffi::CString::new(fmt).unwrap_or_default();
    let mut buf = [0 as libc::c_char; 64];
    // SAFETY: llamadas libc con búferes válidos.
    unsafe {
        let t = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&t, &mut tm);
        let n = libc::strftime(buf.as_mut_ptr(), buf.len(), fmt.as_ptr(), &tm);
        String::from_utf8_lossy(std::slice::from_raw_parts(buf.as_ptr().cast(), n)).into_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crash_file_is_written() {
        let dir = std::env::temp_dir().join(format!("bt-crash-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let d = dir.clone();
        let prev = std::panic::take_hook();
        let written = std::sync::Arc::new(std::sync::Mutex::new(None));
        let w = written.clone();
        std::panic::set_hook(Box::new(move |info| {
            *w.lock().unwrap() = write_crash(&d, info).ok();
        }));
        let _ = std::panic::catch_unwind(|| panic!("prueba"));
        std::panic::set_hook(prev);
        let path = written.lock().unwrap().clone().expect("sin crash log");
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("prueba"));
        assert!(path.file_name().unwrap().to_str().unwrap().starts_with("crash-"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn timestamp_format() {
        assert_eq!(timestamp("%Y").len(), 4);
    }
}
