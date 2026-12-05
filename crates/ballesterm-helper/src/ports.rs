//! Escáner de puertos (§6.10): activo solo con la sección Puertos visible. La construcción de la
//! lista (deduplicación, atribución a un panel, orden) es pura y está probada; la E/S (libproc y
//! la sonda HTTP a 127.0.0.1) va aparte.

use bt_ipc::proto::PortInfo;
use bt_ipc::FromHelper;
use bt_platform::ports::{Listener, Scanner};
use bt_platform::proc;
use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
use std::time::Duration;

#[derive(Clone, Default)]
struct Meta {
    name: String,
    cmd: String,
    cwd: String,
}

pub struct Ports {
    scanner: Scanner,
    watch: bool,
    interval_ms: u64,
    probe_ms: u64,
    last_ms: Option<u64>,
    meta: HashMap<i32, Meta>,
    web: HashMap<(i32, u16), bool>,
    last_sent: Option<(Vec<PortInfo>, Vec<PortInfo>)>,
}

impl Ports {
    pub fn new() -> Self {
        Ports { scanner: Scanner::default(), watch: false, interval_ms: 2000, probe_ms: 200, last_ms: None, meta: HashMap::new(), web: HashMap::new(), last_sent: None }
    }

    pub fn on_watch(&mut self, on: bool) {
        self.watch = on;
        // Al abrir la sección se escanea enseguida y se vuelve a enviar el resultado.
        if on {
            self.last_ms = None;
            self.last_sent = None;
        }
    }

    pub fn on_config(&mut self, interval_ms: u32, probe_ms: u32) {
        self.interval_ms = interval_ms.clamp(500, 60_000) as u64;
        self.probe_ms = probe_ms.clamp(20, 2000) as u64;
    }

    pub fn scan_now(&mut self) {
        self.last_ms = None;
    }

    pub fn due(&self, now: u64) -> bool {
        self.watch && self.last_ms.is_none_or(|t| now.saturating_sub(t) >= self.interval_ms)
    }

    /// Próximo escaneo (ms desde ahora); `None` si la sección no está visible.
    pub fn timeout(&self, now: u64) -> Option<u64> {
        self.watch.then(|| self.last_ms.map_or(0, |t| (t + self.interval_ms).saturating_sub(now)))
    }

    /// Escanea y devuelve el mensaje si la lista cambió (o es la primera tras abrir la sección).
    pub fn scan(&mut self, now: u64, panes: &[(String, u32)]) -> Option<FromHelper> {
        self.last_ms = Some(now);
        let listeners = self.scanner.scan();
        let live: HashSet<i32> = listeners.iter().map(|l| l.pid).collect();
        self.meta.retain(|pid, _| live.contains(pid));
        self.web.retain(|(pid, _), _| live.contains(pid));
        for l in &listeners {
            self.meta.entry(l.pid).or_insert_with(|| meta_of(l.pid));
        }
        self.classify(&listeners);
        let roots: HashMap<i32, String> = panes.iter().map(|(p, s)| (*s as i32, p.clone())).collect();
        let (web, other) = build(&listeners, &self.meta_names(), &self.web, &roots, proc_ppid);
        if self.last_sent.as_ref() == Some(&(web.clone(), other.clone())) {
            return None;
        }
        self.last_sent = Some((web.clone(), other.clone()));
        Some(FromHelper::Ports { web, other })
    }

    fn meta_names(&self) -> HashMap<i32, (String, String, String)> {
        self.meta.iter().map(|(p, m)| (*p, (m.name.clone(), m.cmd.clone(), m.cwd.clone()))).collect()
    }

    /// Sonda los puertos aún no clasificados, en paralelo (cada uno con su tope de tiempo).
    fn classify(&mut self, listeners: &[Listener]) {
        let todo: Vec<&Listener> = listeners.iter().filter(|l| !self.web.contains_key(&(l.pid, l.port))).collect();
        if todo.is_empty() {
            return;
        }
        let timeout = Duration::from_millis(self.probe_ms);
        let results: Vec<((i32, u16), bool)> = std::thread::scope(|s| {
            let handles: Vec<_> = todo.iter().map(|l| (l, s.spawn(move || probe_target(l.addr).is_some_and(|a| probe_http(a, l.port, timeout))))).collect();
            handles.into_iter().map(|(l, h)| ((l.pid, l.port), h.join().unwrap_or(false))).collect()
        });
        self.web.extend(results);
    }
}

fn proc_ppid(pid: i32) -> Option<i32> {
    bt_platform::ports::ppid(pid)
}

fn meta_of(pid: i32) -> Meta {
    let home = std::env::var("HOME").unwrap_or_default();
    let tilde = |s: String| if !home.is_empty() && s.starts_with(&home) { format!("~{}", &s[home.len()..]) } else { s };
    let argv = proc::argv(pid);
    let cmd = bt_agents::adapters::truncate(&tilde(argv.join(" ")), 200);
    Meta { name: proc::name(pid).unwrap_or_default(), cmd, cwd: proc::cwd(pid).map(|p| tilde(p.display().to_string())).unwrap_or_default() }
}

/// A qué dirección conectar para la sonda: solo loopback o «cualquiera» (nunca otra interfaz).
pub fn probe_target(bound: IpAddr) -> Option<IpAddr> {
    match bound {
        IpAddr::V4(a) if a.is_unspecified() => Some(IpAddr::V4(Ipv4Addr::LOCALHOST)),
        IpAddr::V4(a) if a.is_loopback() => Some(IpAddr::V4(a)),
        IpAddr::V6(a) if a.is_unspecified() => Some(IpAddr::V6(Ipv6Addr::LOCALHOST)),
        IpAddr::V6(a) if a.is_loopback() => Some(IpAddr::V6(a)),
        _ => None,
    }
}

/// `HEAD / HTTP/1.0`; cualquier respuesta que empiece por `HTTP/` es un servidor web.
pub fn probe_http(addr: IpAddr, port: u16, timeout: Duration) -> bool {
    let sock = SocketAddr::new(addr, port);
    let Ok(mut s) = TcpStream::connect_timeout(&sock, timeout) else { return false };
    let _ = s.set_read_timeout(Some(timeout));
    let _ = s.set_write_timeout(Some(timeout));
    if s.write_all(b"HEAD / HTTP/1.0\r\nHost: localhost\r\n\r\n").is_err() {
        return false;
    }
    let mut buf = [0u8; 5];
    let mut got = 0;
    while got < buf.len() {
        match s.read(&mut buf[got..]) {
            Ok(0) | Err(_) => break,
            Ok(n) => got += n,
        }
    }
    &buf[..got] == b"HTTP/"
}

/// Sube por la cadena de padres hasta encontrar el shell de un panel de ballesterm.
pub fn attribute(pid: i32, roots: &HashMap<i32, String>, ppid: impl Fn(i32) -> Option<i32>) -> Option<String> {
    let mut cur = pid;
    for _ in 0..64 {
        if let Some(p) = roots.get(&cur) {
            return Some(p.clone());
        }
        match ppid(cur) {
            Some(parent) if parent > 1 && parent != cur => cur = parent,
            _ => return None,
        }
    }
    None
}

/// Lista final: deduplicada por puerto (gana el pid más bajo), con atribución a panel y
/// separada en servidores web y resto, cada grupo por puerto.
pub fn build(
    listeners: &[Listener],
    meta: &HashMap<i32, (String, String, String)>,
    web: &HashMap<(i32, u16), bool>,
    roots: &HashMap<i32, String>,
    ppid: impl Fn(i32) -> Option<i32>,
) -> (Vec<PortInfo>, Vec<PortInfo>) {
    let mut seen = HashSet::new();
    let (mut w, mut o) = (Vec::new(), Vec::new());
    let mut sorted: Vec<&Listener> = listeners.iter().collect();
    sorted.sort_by_key(|l| (l.port, l.pid));
    for l in sorted {
        if !seen.insert(l.port) {
            continue;
        }
        let (name, cmd, cwd) = meta.get(&l.pid).cloned().unwrap_or_default();
        let info = PortInfo { port: l.port, pid: l.pid, name, cmd, cwd, pane: attribute(l.pid, roots, &ppid).unwrap_or_default() };
        if web.get(&(l.pid, l.port)).copied().unwrap_or(false) { w.push(info) } else { o.push(info) }
    }
    (w, o)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    fn l(port: u16, pid: i32) -> Listener {
        Listener { port, pid, addr: IpAddr::V4(Ipv4Addr::LOCALHOST) }
    }

    #[test]
    fn build_splits_web_from_other_dedupes_ports_and_sorts() {
        let listeners = [l(5432, 88), l(3000, 200), l(3000, 100), l(8080, 300), l(3000, 100)];
        let meta: HashMap<i32, (String, String, String)> = [(100, ("node".into(), "next dev".into(), "/w".into())), (88, ("postgres".into(), String::new(), String::new()))].into();
        let web: HashMap<(i32, u16), bool> = [((100, 3000), true), ((200, 3000), true), ((300, 8080), true)].into();
        let (w, o) = build(&listeners, &meta, &web, &HashMap::new(), |_| None);
        assert_eq!(w.iter().map(|p| (p.port, p.pid)).collect::<Vec<_>>(), [(3000, 100), (8080, 300)]);
        assert_eq!((w[0].name.as_str(), w[0].cmd.as_str(), w[0].cwd.as_str()), ("node", "next dev", "/w"));
        assert_eq!(o.iter().map(|p| (p.port, p.name.as_str())).collect::<Vec<_>>(), [(5432, "postgres")]);
    }

    #[test]
    fn unclassified_ports_count_as_not_web() {
        let (w, o) = build(&[l(9000, 1000)], &HashMap::new(), &HashMap::new(), &HashMap::new(), |_| None);
        assert!(w.is_empty());
        assert_eq!(o.len(), 1);
    }

    #[test]
    fn attribution_walks_the_parent_chain_to_a_pane_shell() {
        let roots: HashMap<i32, String> = [(10, "paneA".into()), (20, "paneB".into())].into();
        let parents: HashMap<i32, i32> = [(500, 400), (400, 10), (900, 800), (800, 1)].into();
        let pp = |p: i32| parents.get(&p).copied();
        assert_eq!(attribute(500, &roots, pp).as_deref(), Some("paneA"));
        assert_eq!(attribute(10, &roots, pp).as_deref(), Some("paneA"), "el propio shell");
        assert_eq!(attribute(900, &roots, pp), None, "no desciende de ningún panel");
        assert_eq!(attribute(7, &roots, pp), None);
        // Un ciclo no cuelga la búsqueda.
        let cyc: HashMap<i32, i32> = [(5, 6), (6, 5)].into();
        assert_eq!(attribute(5, &roots, |p| cyc.get(&p).copied()), None);
    }

    #[test]
    fn probe_only_targets_loopback_or_any() {
        assert_eq!(probe_target("0.0.0.0".parse().unwrap()), Some("127.0.0.1".parse().unwrap()));
        assert_eq!(probe_target("127.0.0.1".parse().unwrap()), Some("127.0.0.1".parse().unwrap()));
        assert_eq!(probe_target("::".parse().unwrap()), Some("::1".parse().unwrap()));
        assert_eq!(probe_target("::1".parse().unwrap()), Some("::1".parse().unwrap()));
        assert_eq!(probe_target("192.168.1.5".parse().unwrap()), None, "nunca otra interfaz");
        assert_eq!(probe_target("10.0.0.2".parse().unwrap()), None);
    }

    fn serve_once(reply: &'static [u8]) -> u16 {
        let srv = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = srv.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for conn in srv.incoming().flatten().take(4) {
                let mut conn = conn;
                let mut b = [0u8; 64];
                let _ = conn.read(&mut b);
                let _ = conn.write_all(reply);
            }
        });
        port
    }

    #[test]
    fn http_probe_recognises_web_servers_only() {
        let t = Duration::from_millis(300);
        let lo: IpAddr = "127.0.0.1".parse().unwrap();
        assert!(probe_http(lo, serve_once(b"HTTP/1.0 200 OK\r\n\r\n"), t));
        assert!(probe_http(lo, serve_once(b"HTTP/1.1 404 Not Found\r\n\r\n"), t));
        assert!(!probe_http(lo, serve_once(b"+OK redis ready\r\n"), t), "otro protocolo");
        assert!(!probe_http(lo, serve_once(b"HTT"), t), "respuesta truncada");
    }

    #[test]
    fn http_probe_times_out_on_a_silent_server_and_on_a_closed_port() {
        let silent = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = silent.local_addr().unwrap().port();
        let lo: IpAddr = "127.0.0.1".parse().unwrap();
        let t = std::time::Instant::now();
        assert!(!probe_http(lo, port, Duration::from_millis(150)));
        assert!(t.elapsed() < Duration::from_millis(600), "tardó {:?}", t.elapsed());
        drop(silent);
        assert!(!probe_http(lo, port, Duration::from_millis(150)));
    }

    #[test]
    fn scan_reports_a_real_web_server_and_a_raw_socket_then_stays_quiet_when_unchanged() {
        let web = serve_once(b"HTTP/1.0 200 OK\r\n\r\n");
        let raw = TcpListener::bind("127.0.0.1:0").unwrap();
        let raw_port = raw.local_addr().unwrap().port();
        let mut p = Ports::new();
        p.on_config(500, 300);
        p.on_watch(true);
        let me = std::process::id() as i32;
        let panes = vec![("pane-x".to_string(), me as u32)];
        let Some(FromHelper::Ports { web: w, other: o }) = p.scan(0, &panes) else { panic!("primer escaneo") };
        let hit = w.iter().find(|x| x.port == web).expect("servidor web");
        assert_eq!((hit.pid, hit.pane.as_str()), (me, "pane-x"), "el proceso es el «shell» del panel");
        assert!(!hit.name.is_empty());
        assert!(o.iter().any(|x| x.port == raw_port), "socket sin HTTP");
        assert!(p.scan(600, &panes).is_none(), "sin cambios no se reenvía");
        assert!(p.due(1100) && !p.due(400));
        p.on_watch(false);
        assert_eq!(p.timeout(0), None, "sin la sección visible no hay temporizador");
        assert!(!p.due(10_000));
        p.on_watch(true);
        assert!(p.scan(2000, &panes).is_some(), "al reabrir se reenvía aunque no haya cambios");
        drop(raw);
    }
}
