//! Línea de órdenes: `ballesterm open [ruta]`, `--version` y `--help`. Se atiende antes de
//! arrancar GPUI, así que no cuesta nada al arranque normal.

use std::path::PathBuf;

/// Variable con la que el CLI lanza la app cuando no estaba abierta.
pub const OPEN_DIR_ENV: &str = "BALLESTERM_OPEN_DIR";

/// `Some(código)` si la orden se resolvió aquí (hay que salir); `None` para arrancar la app.
pub fn try_run(args: &[String]) -> Option<i32> {
    match args.first().map(String::as_str) {
        Some("open") => Some(open(args.get(1).map(String::as_str))),
        Some("--version" | "-V") => {
            println!("ballesterm {}", env!("CARGO_PKG_VERSION"));
            Some(0)
        }
        Some("--help" | "-h") => {
            println!("ballesterm {}\n\nUSO:\n  ballesterm                abre la app\n  ballesterm open [ruta]    abre una ventana en esa carpeta (o la del fichero); sin ruta, la actual", env!("CARGO_PKG_VERSION"));
            Some(0)
        }
        _ => None,
    }
}

fn open(arg: Option<&str>) -> i32 {
    let cwd = match std::env::current_dir() {
        Ok(c) => c,
        Err(e) => return fail(&format!("directorio actual: {e}")),
    };
    let dir = match bt_platform::cli::open_target(arg, &cwd) {
        Ok(d) => d,
        Err(e) => return fail(&e),
    };
    // App en marcha: se lo pedimos por el socket del auxiliar.
    if bt_ipc::send_open(&dir).is_ok() {
        return 0;
    }
    // No hay app: se lanza ella misma (desacoplada de esta terminal) y abre ahí su ventana.
    use std::os::unix::process::CommandExt;
    let exe = std::env::current_exe().and_then(std::fs::canonicalize);
    let spawned = exe.and_then(|exe| {
        std::process::Command::new(exe).env(OPEN_DIR_ENV, &dir).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).process_group(0).spawn()
    });
    match spawned {
        Ok(_) => 0,
        Err(e) => fail(&format!("no se pudo lanzar ballesterm: {e}")),
    }
}

fn fail(msg: &str) -> i32 {
    eprintln!("ballesterm: {msg}");
    1
}

/// Carpeta pedida por `ballesterm open` al lanzar la app.
pub fn startup_dir() -> Option<PathBuf> {
    let d = PathBuf::from(std::env::var_os(OPEN_DIR_ENV).filter(|v| !v.is_empty())?);
    d.is_dir().then_some(d)
}
