//! Consumo de un proceso (§3.9): memoria física (`phys_footprint`, lo que muestra el Monitor de
//! Actividad) y tiempo de CPU acumulado.

/// Memoria física en bytes.
pub fn footprint_bytes(pid: i32) -> Option<u64> {
    rusage(pid).map(|r| r.ri_phys_footprint)
}

/// Tiempo de CPU (usuario + sistema) acumulado, en nanosegundos.
pub fn cpu_ns(pid: i32) -> Option<u64> {
    let r = rusage(pid)?;
    Some(ticks_to_ns(r.ri_user_time.saturating_add(r.ri_system_time)))
}

fn rusage(pid: i32) -> Option<libc::rusage_info_v4> {
    // SAFETY: estructura de bytes sin invariantes; el kernel la rellena entera si devuelve 0.
    let mut info: libc::rusage_info_v4 = unsafe { std::mem::zeroed() };
    let buf = &mut info as *mut libc::rusage_info_v4 as *mut libc::rusage_info_t;
    // SAFETY: `buf` apunta a un buffer del tamaño de `rusage_info_v4` (flavor 4).
    let rc = unsafe { libc::proc_pid_rusage(pid, libc::RUSAGE_INFO_V4, buf) };
    (rc == 0).then_some(info)
}

/// Los tiempos de `proc_pid_rusage` vienen en unidades de `mach_absolute_time`.
fn ticks_to_ns(t: u64) -> u64 {
    let (numer, denom) = timebase();
    ((t as u128 * numer as u128) / denom.max(1) as u128) as u64
}

// `libc` marca `mach_timebase_info` como obsoleto a favor de `mach2`; no merece otra dependencia.
#[allow(deprecated)]
fn timebase() -> (u32, u32) {
    use std::sync::OnceLock;
    static TB: OnceLock<(u32, u32)> = OnceLock::new();
    *TB.get_or_init(|| {
        let mut info = libc::mach_timebase_info { numer: 0, denom: 0 };
        // SAFETY: `info` es un destino válido.
        if unsafe { libc::mach_timebase_info(&mut info) } == 0 && info.denom != 0 { (info.numer, info.denom) } else { (1, 1) }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn own_process_has_plausible_numbers() {
        let pid = std::process::id() as i32;
        let mem = footprint_bytes(pid).expect("footprint");
        assert!(mem > 1 << 20 && mem < 64 << 30, "{mem}");
        let a = cpu_ns(pid).unwrap();
        let mut x = 0u64;
        let t = std::time::Instant::now();
        while t.elapsed().as_millis() < 30 {
            x = x.wrapping_add(1);
        }
        std::hint::black_box(x);
        let b = cpu_ns(pid).unwrap();
        assert!(b > a && b - a >= 10_000_000, "la CPU gastada debe verse: {}", b - a);
    }

    #[test]
    fn unknown_pid_is_none() {
        assert!(footprint_bytes(i32::MAX).is_none());
    }
}
