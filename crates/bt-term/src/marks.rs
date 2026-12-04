//! Marcas de tiempo para `ballesterm-bench`.
//!
//! Se activan en tiempo de ejecución (`enable()`); desactivadas cuestan una lectura atómica
//! relajada, así el binario medido es el mismo que se usa a diario.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

static ENABLED: AtomicBool = AtomicBool::new(false);

pub fn enable() {
    ENABLED.store(true, Relaxed);
}

#[inline]
pub fn enabled() -> bool {
    ENABLED.load(Relaxed)
}

/// Reloj monótono común a todos los procesos (`CLOCK_UPTIME_RAW`), en ns.
/// El harness y la app lo comparten para medir el arranque.
#[inline]
pub fn now_ns() -> u64 {
    let mut ts = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: ts es válido.
    unsafe { libc::clock_gettime(libc::CLOCK_UPTIME_RAW, &mut ts) };
    ts.tv_sec as u64 * 1_000_000_000 + ts.tv_nsec as u64
}

/// Marcas de una sesión: escritura → eco leído por el reactor → frame pintado.
#[derive(Default)]
pub struct SessionMarks {
    /// Momento de la última escritura medida.
    pub write_ns: AtomicU64,
    /// Valor de `processed_seq` en el momento de la escritura.
    pub write_seq: AtomicU64,
    /// Primera lectura del reactor tras la escritura.
    pub echo_ns: AtomicU64,
    pub echo_pending: AtomicBool,
    /// Se incrementa cada vez que el reactor alimenta `Term` con bytes nuevos.
    pub processed_seq: AtomicU64,
}
