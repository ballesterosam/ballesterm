//! Nombre y directorio de trabajo de un proceso (libproc), para el título de la pestaña.

use std::path::PathBuf;

/// Nombre corto del proceso (`zsh`, `vim`…).
pub fn name(pid: libc::pid_t) -> Option<String> {
    let mut buf = [0u8; 256];
    // SAFETY: búfer válido del tamaño indicado.
    let n = unsafe { libc::proc_name(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
    (n > 0).then(|| String::from_utf8_lossy(&buf[..n as usize]).into_owned())
}

/// Directorio de trabajo actual del proceso.
pub fn cwd(pid: libc::pid_t) -> Option<PathBuf> {
    let mut info: libc::proc_vnodepathinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_vnodepathinfo>() as libc::c_int;
    // SAFETY: estructura del tamaño indicado; el kernel la rellena.
    let n = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDVNODEPATHINFO, 0, (&raw mut info).cast(), size) };
    if n != size {
        return None;
    }
    // SAFETY: `vip_path` es un array de c_char contiguo de MAXPATHLEN bytes.
    let bytes: &[u8] = unsafe {
        std::slice::from_raw_parts(info.pvi_cdir.vip_path.as_ptr().cast(), std::mem::size_of_val(&info.pvi_cdir.vip_path))
    };
    let len = bytes.iter().position(|&b| b == 0)?;
    use std::os::unix::ffi::OsStrExt;
    (len > 0).then(|| PathBuf::from(std::ffi::OsStr::from_bytes(&bytes[..len])))
}

#[cfg(test)]
mod tests {
    #[test]
    fn self_info() {
        let pid = std::process::id() as libc::pid_t;
        assert!(super::name(pid).is_some());
        assert_eq!(super::cwd(pid).unwrap(), std::env::current_dir().unwrap());
    }
}
