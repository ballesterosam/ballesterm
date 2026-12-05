//! Puertos TCP en escucha del usuario con libproc (§6.10): `proc_listpids` de los procesos del
//! usuario, `PROC_PIDLISTFDS` por proceso y `PROC_PIDFDSOCKETINFO` por socket.
//!
//! `libc` no trae `socket_fdinfo`; se lee por desplazamientos del búfer de 792 bytes que rellena
//! el kernel (`PROC_PIDFDSOCKETINFO_SIZE`). El test abre sockets reales y comprueba la lectura,
//! así que una disposición equivocada (otra versión de macOS) se detecta en CI local.

use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::time::{Duration, Instant};

const PROC_UID_ONLY: u32 = 4;
const PROC_PIDFDSOCKETINFO: libc::c_int = 3;
const SOCKET_FDINFO_SIZE: usize = 792;
const FDINFO_SIZE: usize = std::mem::size_of::<libc::proc_fdinfo>();

// Desplazamientos dentro de `socket_fdinfo` (`proc_fileinfo` de 24 bytes + `socket_info`).
const OFF_FAMILY: usize = 24 + 160; // soi_family
const OFF_KIND: usize = 24 + 232; // soi_kind
const OFF_PROTO: usize = 24 + 240; // unión soi_proto
const SOCKINFO_TCP: i32 = 2;
const TSI_S_LISTEN: i32 = 1;
// Dentro de `in_sockinfo` (80 bytes), al inicio de `tcp_sockinfo`:
const IN_LPORT: usize = 4;
const IN_VFLAG: usize = 24;
const IN_LADDR: usize = 48;
const TCP_STATE: usize = 80;

/// Un socket TCP en escucha de un proceso.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listener {
    pub port: u16,
    pub pid: i32,
    pub addr: IpAddr,
}

fn rd_i32(b: &[u8], off: usize) -> Option<i32> {
    Some(i32::from_ne_bytes(b.get(off..off + 4)?.try_into().ok()?))
}

/// Interpreta un `socket_fdinfo`: `Some` solo para TCP (IPv4/IPv6) en estado LISTEN.
pub fn parse_socket(b: &[u8]) -> Option<(u16, IpAddr)> {
    if b.len() < SOCKET_FDINFO_SIZE || rd_i32(b, OFF_KIND)? != SOCKINFO_TCP {
        return None;
    }
    if rd_i32(b, OFF_PROTO + TCP_STATE)? != TSI_S_LISTEN {
        return None;
    }
    let family = rd_i32(b, OFF_FAMILY)?;
    if family != libc::AF_INET && family != libc::AF_INET6 {
        return None;
    }
    // El puerto va en orden de red dentro de un i32.
    let lport = rd_i32(b, OFF_PROTO + IN_LPORT)? as u32 as u16;
    let port = u16::from_be(lport);
    let vflag = *b.get(OFF_PROTO + IN_VFLAG)?;
    let laddr = b.get(OFF_PROTO + IN_LADDR..OFF_PROTO + IN_LADDR + 16)?;
    let addr = if vflag & 1 != 0 && vflag & 2 == 0 {
        // `in4in6_addr`: tres palabras de relleno y la dirección IPv4.
        IpAddr::V4(Ipv4Addr::new(laddr[12], laddr[13], laddr[14], laddr[15]))
    } else {
        let mut o = [0u8; 16];
        o.copy_from_slice(laddr);
        IpAddr::V6(Ipv6Addr::from(o))
    };
    (port != 0).then_some((port, addr))
}

/// Pids de los procesos del usuario.
fn user_pids() -> Vec<i32> {
    // SAFETY: con buffer nulo devuelve el tamaño necesario.
    let uid = unsafe { libc::getuid() };
    let need = unsafe { libc::proc_listpids(PROC_UID_ONLY, uid, std::ptr::null_mut(), 0) };
    if need <= 0 {
        return Vec::new();
    }
    let mut buf = vec![0i32; need as usize / 4 + 64];
    // SAFETY: búfer válido del tamaño indicado.
    let got = unsafe { libc::proc_listpids(PROC_UID_ONLY, uid, buf.as_mut_ptr().cast(), (buf.len() * 4) as i32) };
    if got <= 0 {
        return Vec::new();
    }
    buf.truncate(got as usize / 4);
    buf.retain(|&p| p > 0);
    buf
}

/// Instante de arranque del proceso (identifica a un proceso aunque se reutilice el pid).
fn start_time(pid: i32) -> Option<u64> {
    // SAFETY: estructura de C, válida a cero.
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
    // SAFETY: estructura del tamaño indicado; el kernel la rellena.
    let n = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, (&raw mut info).cast(), size) };
    (n == size).then(|| info.pbi_start_tvsec * 1_000_000 + info.pbi_start_tvusec)
}

/// Padre del proceso.
pub fn ppid(pid: i32) -> Option<i32> {
    // SAFETY: estructura de C, válida a cero.
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
    // SAFETY: estructura del tamaño indicado; el kernel la rellena.
    let n = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, (&raw mut info).cast(), size) };
    (n == size).then_some(info.pbi_ppid as i32)
}

/// Sockets en escucha de un proceso.
fn listeners_of(pid: i32) -> Vec<Listener> {
    // SAFETY: con buffer nulo devuelve el tamaño necesario.
    let need = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDLISTFDS, 0, std::ptr::null_mut(), 0) };
    if need <= 0 {
        return Vec::new();
    }
    let count = need as usize / FDINFO_SIZE + 8;
    // SAFETY: `proc_fdinfo` es una estructura de C válida a cero.
    let mut fds: Vec<libc::proc_fdinfo> = vec![unsafe { std::mem::zeroed() }; count];
    // SAFETY: búfer válido del tamaño indicado.
    let got = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDLISTFDS, 0, fds.as_mut_ptr().cast(), (fds.len() * FDINFO_SIZE) as i32) };
    if got <= 0 {
        return Vec::new();
    }
    fds.truncate(got as usize / FDINFO_SIZE);
    let mut out = Vec::new();
    let mut buf = [0u8; SOCKET_FDINFO_SIZE];
    for fd in fds.iter().filter(|f| f.proc_fdtype == libc::PROX_FDTYPE_SOCKET as u32) {
        // SAFETY: búfer válido de 792 bytes.
        let n = unsafe { libc::proc_pidfdinfo(pid, fd.proc_fd, PROC_PIDFDSOCKETINFO, buf.as_mut_ptr().cast(), buf.len() as i32) };
        if n as usize != SOCKET_FDINFO_SIZE {
            continue;
        }
        if let Some((port, addr)) = parse_socket(&buf) {
            out.push(Listener { port, pid, addr });
        }
    }
    out
}

/// Escáner con caché por `(pid, instante de arranque)` (§6.10): solo se reconsultan los fd de los
/// procesos nuevos y, cada `full_every`, todos.
pub struct Scanner {
    known: HashMap<(i32, u64), Vec<Listener>>,
    last_full: Option<Instant>,
    full_every: Duration,
}

impl Default for Scanner {
    fn default() -> Self {
        Scanner { known: HashMap::new(), last_full: None, full_every: Duration::from_secs(10) }
    }
}

impl Scanner {
    pub fn scan(&mut self) -> Vec<Listener> {
        let full = self.last_full.is_none_or(|t| t.elapsed() >= self.full_every);
        if full {
            self.last_full = Some(Instant::now());
        }
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for pid in user_pids() {
            let Some(start) = start_time(pid) else { continue };
            let key = (pid, start);
            seen.insert(key);
            if full || !self.known.contains_key(&key) {
                self.known.insert(key, listeners_of(pid));
            }
            out.extend(self.known[&key].iter().cloned());
        }
        self.known.retain(|k, _| seen.contains(k));
        out.sort_by_key(|l| (l.port, l.pid));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{TcpListener, TcpStream};

    #[test]
    fn sizes_match_the_kernel_struct() {
        assert_eq!(FDINFO_SIZE, 8);
        const { assert!(OFF_PROTO + TCP_STATE + 4 <= SOCKET_FDINFO_SIZE) };
    }

    #[test]
    fn finds_our_own_listening_sockets_v4_and_v6() {
        let v4 = TcpListener::bind("127.0.0.1:0").unwrap();
        let any = TcpListener::bind("0.0.0.0:0").unwrap();
        let v6 = TcpListener::bind("[::1]:0").ok();
        let me = std::process::id() as i32;
        let found = listeners_of(me);
        let has = |p: u16| found.iter().find(|l| l.port == p);
        let p4 = v4.local_addr().unwrap().port();
        assert_eq!(has(p4).map(|l| l.addr), Some(IpAddr::V4(Ipv4Addr::LOCALHOST)), "{found:?}");
        assert_eq!(has(any.local_addr().unwrap().port()).map(|l| l.addr), Some(IpAddr::V4(Ipv4Addr::UNSPECIFIED)));
        if let Some(v6) = &v6 {
            assert_eq!(has(v6.local_addr().unwrap().port()).map(|l| l.addr), Some(IpAddr::V6(Ipv6Addr::LOCALHOST)));
        }
        assert!(found.iter().all(|l| l.pid == me));
    }

    #[test]
    fn connected_and_closed_sockets_are_not_listeners() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let client = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let (server, _) = l.accept().unwrap();
        let me = std::process::id() as i32;
        let found = listeners_of(me);
        // El cliente y el socket aceptado están establecidos: solo el de escucha cuenta.
        assert_eq!(found.iter().filter(|x| x.port == port).count(), 1, "{found:?}");
        drop((client, server, l));
        assert!(listeners_of(me).iter().all(|x| x.port != port));
    }

    #[test]
    fn scanner_sees_new_listeners_and_forgets_closed_ones() {
        let mut s = Scanner::default();
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let me = std::process::id() as i32;
        assert!(s.scan().iter().any(|x| x.port == port && x.pid == me));
        // Con la caché (sin escaneo completo) un socket nuevo de un proceso ya conocido no se ve
        // hasta el siguiente completo; el proceso nuevo sí. Forzamos el completo.
        s.last_full = None;
        drop(l);
        assert!(!s.scan().iter().any(|x| x.port == port));
    }

    #[test]
    fn short_or_foreign_buffers_are_rejected() {
        assert!(parse_socket(&[0u8; 10]).is_none());
        assert!(parse_socket(&[0u8; SOCKET_FDINFO_SIZE]).is_none(), "tipo 0 no es TCP");
    }

    #[test]
    fn ppid_of_self_is_our_parent() {
        let me = std::process::id() as i32;
        // SAFETY: getppid no tiene precondiciones.
        assert_eq!(ppid(me), Some(unsafe { libc::getppid() }));
        assert_eq!(ppid(-1), None);
    }
}
