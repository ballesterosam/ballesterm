//! Árbol de procesos con libproc/sysctl.

use std::path::PathBuf;

/// `PROC_PPID_ONLY` de `<sys/proc_info.h>`: lista los procesos con ese padre.
const PROC_PPID_ONLY: u32 = 6;

/// Hijos directos de `pid`.
pub fn children(pid: i32) -> Vec<i32> {
    if pid <= 0 {
        return Vec::new();
    }
    // Primero se pregunta el tamaño necesario; el árbol puede cambiar entre las dos llamadas.
    // SAFETY: con buffer nulo `proc_listpids` solo devuelve el tamaño en bytes.
    let need = unsafe { libc::proc_listpids(PROC_PPID_ONLY, pid as u32, std::ptr::null_mut(), 0) };
    if need <= 0 {
        return Vec::new();
    }
    let mut buf = vec![0i32; need as usize / 4 + 8];
    // SAFETY: búfer válido del tamaño indicado.
    let got = unsafe { libc::proc_listpids(PROC_PPID_ONLY, pid as u32, buf.as_mut_ptr().cast(), (buf.len() * 4) as i32) };
    if got <= 0 {
        return Vec::new();
    }
    buf.truncate(got as usize / 4);
    buf.retain(|&p| p > 0);
    buf
}

/// Descendientes de `root` (sin incluirlo) hasta `max_depth` niveles y `max_nodes` procesos.
pub fn descendants(root: i32, max_depth: usize, max_nodes: usize) -> Vec<i32> {
    let mut out = Vec::new();
    let mut level = vec![root];
    for _ in 0..max_depth {
        let mut next = Vec::new();
        for p in level {
            for c in children(p) {
                if !out.contains(&c) {
                    out.push(c);
                    next.push(c);
                    if out.len() >= max_nodes {
                        return out;
                    }
                }
            }
        }
        if next.is_empty() {
            break;
        }
        level = next;
    }
    out
}

/// Nombre corto del proceso (`zsh`, `node`…).
pub fn name(pid: i32) -> Option<String> {
    let mut buf = [0u8; 256];
    // SAFETY: búfer válido del tamaño indicado.
    let n = unsafe { libc::proc_name(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
    (n > 0).then(|| String::from_utf8_lossy(&buf[..n as usize]).into_owned())
}

/// Ruta del ejecutable.
pub fn exe_path(pid: i32) -> Option<PathBuf> {
    let mut buf = vec![0u8; 4096];
    // SAFETY: búfer válido del tamaño indicado.
    let n = unsafe { libc::proc_pidpath(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
    if n <= 0 {
        return None;
    }
    use std::os::unix::ffi::OsStrExt;
    Some(PathBuf::from(std::ffi::OsStr::from_bytes(&buf[..n as usize])))
}

/// Argumentos del proceso (`KERN_PROCARGS2`). Vacío si no se puede leer (otro usuario, zombi).
pub fn argv(pid: i32) -> Vec<String> {
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
    let mut size: libc::size_t = 0;
    // SAFETY: mib válido; con buffer nulo `sysctl` devuelve el tamaño necesario.
    if unsafe { libc::sysctl(mib.as_mut_ptr(), 3, std::ptr::null_mut(), &mut size, std::ptr::null_mut(), 0) } != 0 || size == 0 {
        return Vec::new();
    }
    let mut buf = vec![0u8; size + 256];
    let mut len = buf.len();
    // SAFETY: búfer válido de `len` bytes.
    if unsafe { libc::sysctl(mib.as_mut_ptr(), 3, buf.as_mut_ptr().cast(), &mut len, std::ptr::null_mut(), 0) } != 0 {
        return Vec::new();
    }
    parse_procargs(&buf[..len])
}

/// Interpreta el búfer de `KERN_PROCARGS2`: `argc` (i32), ruta del ejecutable, ceros de relleno y
/// los `argc` argumentos separados por NUL (después viene el entorno, que se ignora).
pub fn parse_procargs(buf: &[u8]) -> Vec<String> {
    let Some(head) = buf.get(..4) else { return Vec::new() };
    let argc = i32::from_ne_bytes([head[0], head[1], head[2], head[3]]).max(0) as usize;
    let mut rest = &buf[4..];
    // Ruta del ejecutable y relleno de NUL.
    let Some(end) = rest.iter().position(|&b| b == 0) else { return Vec::new() };
    rest = &rest[end..];
    let start = rest.iter().position(|&b| b != 0).unwrap_or(rest.len());
    rest = &rest[start..];
    rest.split(|&b| b == 0).take(argc).map(|a| String::from_utf8_lossy(a).into_owned()).collect()
}

/// Directorio de trabajo del proceso.
pub fn cwd(pid: i32) -> Option<PathBuf> {
    // SAFETY: estructura de C, válida a cero.
    let mut info: libc::proc_vnodepathinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_vnodepathinfo>() as libc::c_int;
    // SAFETY: estructura del tamaño indicado; el kernel la rellena.
    let n = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDVNODEPATHINFO, 0, (&raw mut info).cast(), size) };
    if n != size {
        return None;
    }
    // SAFETY: `vip_path` es un array de c_char contiguo.
    let bytes: &[u8] = unsafe { std::slice::from_raw_parts(info.pvi_cdir.vip_path.as_ptr().cast(), std::mem::size_of_val(&info.pvi_cdir.vip_path)) };
    let len = bytes.iter().position(|&b| b == 0)?;
    use std::os::unix::ffi::OsStrExt;
    (len > 0).then(|| PathBuf::from(std::ffi::OsStr::from_bytes(&bytes[..len])))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};

    #[test]
    fn parses_procargs_layout() {
        let mut b = 3i32.to_ne_bytes().to_vec();
        b.extend_from_slice(b"/usr/bin/node\0\0\0\0node\0/x/cli.js\0--flag\0HOME=/root\0");
        assert_eq!(parse_procargs(&b), ["node", "/x/cli.js", "--flag"]);
        assert!(parse_procargs(&[]).is_empty());
        assert!(parse_procargs(&[1, 0, 0, 0, b'a']).is_empty());
    }

    #[test]
    fn sees_own_process_and_children() {
        let me = std::process::id() as i32;
        assert!(name(me).is_some());
        assert_eq!(cwd(me).unwrap(), std::env::current_dir().unwrap());
        assert!(!argv(me).is_empty());
        let mut child = Command::new("sleep").arg("5").stdout(Stdio::null()).spawn().unwrap();
        let cpid = child.id() as i32;
        assert!(children(me).contains(&cpid));
        assert!(descendants(me, 3, 100).contains(&cpid));
        assert_eq!(argv(cpid), ["sleep", "5"]);
        assert_eq!(name(cpid).as_deref(), Some("sleep"));
        child.kill().unwrap();
        child.wait().unwrap();
    }

    #[test]
    fn descendants_respect_limits() {
        let me = std::process::id() as i32;
        assert!(descendants(me, 0, 10).is_empty());
        assert!(descendants(-5, 3, 10).is_empty());
    }
}
