//! Escaneo de ⌘F sobre un emulador real (scrollback + pantalla) con un proceso que imprime líneas.

use std::sync::atomic::AtomicU64;
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

use bt_term::{Reactor, SessionConfig, SessionEvent, SpawnOptions, TermSession, TermSize};
use bt_ui::terminal::find::{scan, Matcher};

#[test]
fn encuentra_en_historial_y_pantalla() {
    let spawn = SpawnOptions {
        program: Some("/bin/sh".into()),
        args: vec!["-c".into(), "echo needle-first; seq 1 3000; echo 'Needle: 日本 needle'".into()],
        ..Default::default()
    };
    let mut cfg = SessionConfig::new(spawn, TermSize { cols: 80, rows: 24, cell_width: 8, cell_height: 16 });
    cfg.scrollback = 10_000;
    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    let notifier = Arc::new(move |_, ev| {
        let _ = tx.lock().unwrap().send(ev);
    });
    let session = TermSession::spawn(&Reactor::start().unwrap(), bt_term::next_session_id(), &cfg, notifier).unwrap();
    loop {
        if let SessionEvent::Exited(_) = rx.recv_timeout(Duration::from_secs(10)).expect("timeout") {
            break;
        }
    }
    let latest = AtomicU64::new(1);
    let ms = scan(session.term(), &Matcher::new("needle", false, false).unwrap().unwrap(), &latest, 1);
    assert_eq!(ms.len(), 3, "{ms:?}");
    assert!(ms.windows(2).all(|w| w[0] < w[1]), "ordenadas");
    // La primera línea ya salió de la pantalla: está en el historial, con fila absoluta 0.
    assert_eq!(ms[0].abs, 0);
    assert_eq!((ms[0].col, ms[0].width), (0, 6));
    // En la última, `needle` va tras «Needle: 日本 »: 8 + 2 columnas por carácter ancho.
    assert_eq!((ms[2].col, ms[2].width), (13, 6), "{ms:?}");
    // Con mayúsculas, solo coinciden las minúsculas.
    let cs = scan(session.term(), &Matcher::new("needle", false, true).unwrap().unwrap(), &latest, 1);
    assert_eq!(cs.len(), 2);
    // Números: regex sobre el historial completo.
    let re = scan(session.term(), &Matcher::new(r"^2999$", true, true).unwrap().unwrap(), &latest, 1);
    assert_eq!(re.len(), 1);
    // Una búsqueda superada se abandona: devuelve lo que llevara (aquí, nada).
    let stale = scan(session.term(), &Matcher::new("needle", false, false).unwrap().unwrap(), &latest, 99);
    assert!(stale.is_empty());
}
