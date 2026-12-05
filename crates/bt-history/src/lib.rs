//! Historial de comandos (§6.8): SQLite en un hilo propio y un índice en memoria para consultas
//! sin E/S. La UI nunca toca SQLite: `record` es instantáneo y el hilo escribe en segundo plano.

pub mod ignore;
pub mod import;
pub mod index;
pub mod search;
pub mod store;

use std::path::PathBuf;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, RwLock};

pub use ignore::IgnoreRules;
pub use import::Source;
pub use index::{Index, Unique};
pub use store::Entry;
use store::Store;

/// Cada cuántas escrituras se comprueba el tope de entradas.
const PRUNE_EVERY: usize = 500;

enum Msg {
    Add(Entry),
    Import(Vec<(Source, PathBuf)>),
    DeclineImport,
    Clear,
    Flush(Sender<()>),
}

pub struct HistoryOptions {
    /// Ruta de `history.db`; `None` = solo memoria (pruebas).
    pub path: Option<PathBuf>,
    pub max_entries: usize,
    pub ignore: Vec<String>,
    /// `$HOME`, para ofrecer la importación de los historiales de los shells.
    pub home: Option<PathBuf>,
}

pub struct History {
    index: Arc<RwLock<Index>>,
    rules: RwLock<IgnoreRules>,
    tx: Sender<Msg>,
    offer: Arc<Mutex<Option<Vec<(Source, PathBuf)>>>>,
}

impl History {
    pub fn open(opts: HistoryOptions) -> Self {
        let index = Arc::new(RwLock::new(Index::default()));
        let offer = Arc::new(Mutex::new(None));
        let (tx, rx) = mpsc::channel();
        let (i, o) = (index.clone(), offer.clone());
        let rules = RwLock::new(IgnoreRules::new(&opts.ignore));
        let spawned = std::thread::Builder::new().name("history".into()).spawn(move || worker(opts, i, o, rx));
        if let Err(e) = spawned {
            tracing::warn!("historial: no se pudo crear el hilo: {e}");
        }
        Self { index, rules, tx, offer }
    }

    /// Cambia las exclusiones (recarga de configuración).
    pub fn set_ignore(&self, patterns: &[String]) {
        *self.rules.write().unwrap_or_else(|e| e.into_inner()) = IgnoreRules::new(patterns);
    }

    /// Registra un comando terminado. `false` si una exclusión lo descarta.
    pub fn record(&self, e: Entry) -> bool {
        if self.rules.read().unwrap_or_else(|p| p.into_inner()).is_ignored(&e.command) {
            return false;
        }
        self.index.write().unwrap_or_else(|p| p.into_inner()).push(&e);
        let _ = self.tx.send(Msg::Add(e));
        true
    }

    /// Consulta el índice en memoria (sin E/S).
    pub fn with_index<R>(&self, f: impl FnOnce(&Index) -> R) -> R {
        f(&self.index.read().unwrap_or_else(|p| p.into_inner()))
    }

    /// Historiales de otros shells que se pueden importar, si aún no se decidió (una sola vez).
    pub fn take_import_offer(&self) -> Option<Vec<(Source, PathBuf)>> {
        self.offer.lock().unwrap_or_else(|p| p.into_inner()).take()
    }

    pub fn import(&self, sources: Vec<(Source, PathBuf)>) {
        let _ = self.tx.send(Msg::Import(sources));
    }

    pub fn decline_import(&self) {
        let _ = self.tx.send(Msg::DeclineImport);
    }

    /// Borra todo el historial.
    pub fn clear(&self) {
        self.index.write().unwrap_or_else(|p| p.into_inner()).clear();
        let _ = self.tx.send(Msg::Clear);
    }

    /// Espera a que el hilo haya escrito todo lo anterior (pruebas y cierre ordenado).
    pub fn flush(&self) {
        let (tx, rx) = mpsc::channel();
        if self.tx.send(Msg::Flush(tx)).is_ok() {
            let _ = rx.recv_timeout(std::time::Duration::from_secs(5));
        }
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

fn worker(opts: HistoryOptions, index: Arc<RwLock<Index>>, offer: Arc<Mutex<Option<Vec<(Source, PathBuf)>>>>, rx: mpsc::Receiver<Msg>) {
    let store = match &opts.path {
        Some(p) => Store::open(p),
        None => Store::in_memory(),
    };
    let mut store = match store {
        Ok(s) => Some(s),
        Err(e) => {
            tracing::warn!("historial: no se pudo abrir la base de datos ({e}); solo en memoria");
            None
        }
    };
    if let Some(s) = &store {
        match s.recent(index::MAX_INDEX) {
            Ok(rec) => index.write().unwrap_or_else(|p| p.into_inner()).prepend(&rec),
            Err(e) => tracing::warn!("historial: lectura inicial: {e}"),
        }
        let decided = s.meta("import_decided").ok().flatten().is_some();
        if !decided && let Some(home) = &opts.home {
            let found = import::available(home);
            if !found.is_empty() {
                *offer.lock().unwrap_or_else(|p| p.into_inner()) = Some(found);
            }
        }
    }
    let mut since_prune = 0;
    while let Ok(msg) = rx.recv() {
        match msg {
            Msg::Add(e) => {
                if let Some(s) = &store {
                    if let Err(err) = s.add(&e) {
                        tracing::warn!("historial: escritura: {err}");
                    }
                    since_prune += 1;
                    if since_prune >= PRUNE_EVERY {
                        since_prune = 0;
                        let _ = s.prune(opts.max_entries);
                    }
                }
            }
            Msg::Import(sources) => {
                let base = now_ms() - 365 * 24 * 3600 * 1000;
                let mut all = Vec::new();
                for (src, path) in sources {
                    match std::fs::read(&path) {
                        // Los historiales pueden tener bytes no UTF-8: se leen con pérdida.
                        Ok(bytes) => all.extend(import::parse(src, &String::from_utf8_lossy(&bytes), base)),
                        Err(e) => tracing::warn!("historial: {}: {e}", path.display()),
                    }
                }
                all.sort_by_key(|e| e.started_at);
                if let Some(s) = &mut store {
                    if let Err(e) = s.add_many(&all) {
                        tracing::warn!("historial: importación: {e}");
                    }
                    let _ = s.set_meta("import_decided", "1");
                    let _ = s.prune(opts.max_entries);
                }
                index.write().unwrap_or_else(|p| p.into_inner()).prepend(&all);
            }
            Msg::DeclineImport => {
                if let Some(s) = &store {
                    let _ = s.set_meta("import_decided", "0");
                }
            }
            Msg::Clear => {
                if let Some(s) = &store {
                    let _ = s.prune(0);
                }
            }
            Msg::Flush(ack) => {
                let _ = ack.send(());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("bt-history-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn entry(cmd: &str, cwd: &str, t: i64) -> Entry {
        Entry { command: cmd.into(), cwd: cwd.into(), exit_code: Some(0), started_at: t, duration_ms: 1, pane_id: "p".into(), shell: "zsh".into() }
    }

    fn opts(dir: &std::path::Path) -> HistoryOptions {
        HistoryOptions { path: Some(dir.join("history.db")), max_entries: 100_000, ignore: vec!["*password*".into()], home: None }
    }

    #[test]
    fn registra_persiste_y_excluye() {
        let d = tmp("persist");
        {
            let h = History::open(opts(&d));
            assert!(h.record(entry("git status", "/a", 1)));
            assert!(!h.record(entry(" secreto", "/a", 2)));
            assert!(!h.record(entry("mysql --password=1", "/a", 3)));
            assert_eq!(h.with_index(|i| i.suggest("git", "/a").map(str::to_owned)).as_deref(), Some("git status"));
            h.flush();
        }
        let h = History::open(opts(&d));
        h.flush();
        assert_eq!(h.with_index(|i| i.walk("/a", "").iter().map(|s| s.to_string()).collect::<Vec<_>>()), ["git status"]);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn importa_una_vez_con_confirmacion() {
        let d = tmp("import");
        let home = d.join("home");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(home.join(".bash_history"), "#1700000000\nls\nwhoami\n").unwrap();
        let o = |home: &PathBuf| HistoryOptions { home: Some(home.clone()), ..opts(&d) };
        let h = History::open(o(&home));
        h.flush();
        let offer = h.take_import_offer().expect("oferta de importación");
        assert_eq!(offer.len(), 1);
        h.import(offer);
        h.flush();
        assert_eq!(h.with_index(|i| i.walk("", "").iter().map(|s| s.to_string()).collect::<Vec<_>>()), ["whoami", "ls"]);
        drop(h);
        // Ya decidido: no se vuelve a ofrecer.
        let h = History::open(o(&home));
        h.flush();
        assert!(h.take_import_offer().is_none());
        assert_eq!(h.with_index(|i| i.len()), 2);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn rechazar_la_importacion_no_vuelve_a_preguntar() {
        let d = tmp("decline");
        let home = d.join("home");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(home.join(".bash_history"), "ls\n").unwrap();
        let o = |home: &PathBuf| HistoryOptions { home: Some(home.clone()), ..opts(&d) };
        let h = History::open(o(&home));
        h.flush();
        assert!(h.take_import_offer().is_some());
        h.decline_import();
        h.flush();
        drop(h);
        let h = History::open(o(&home));
        h.flush();
        assert!(h.take_import_offer().is_none());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn limpiar() {
        let d = tmp("clear");
        let h = History::open(opts(&d));
        h.record(entry("ls", "/", 1));
        h.clear();
        h.flush();
        assert!(h.with_index(|i| i.is_empty()));
        drop(h);
        let h = History::open(opts(&d));
        h.flush();
        assert!(h.with_index(|i| i.is_empty()));
        let _ = std::fs::remove_dir_all(&d);
    }
}
