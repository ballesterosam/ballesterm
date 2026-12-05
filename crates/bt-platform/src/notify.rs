//! Notificaciones del sistema e insignia del Dock (§3.9, §6.3).
//!
//! Decisión: las notificaciones usan `osascript` (`display notification`) con el texto pasado
//! como argumentos —nunca interpolado en el script, así que un nombre de carpeta o un paso
//! malicioso no puede inyectar AppleScript—. `UNUserNotificationCenter` exige un bundle firmado
//! y un delegado para el clic; `osascript` funciona con la firma ad hoc y sin permisos previos.
//! Coste: no hay clic que enfoque la sesión (para eso está `⌘⇧J`).

use std::process::{Command, Stdio};

const SCRIPT: [&str; 3] = ["on run argv", "display notification (item 1 of argv) with title (item 2 of argv)", "end run"];

/// Argumentos de `osascript` para una notificación (separado para poder probarlo).
pub fn osascript_args(title: &str, body: &str) -> Vec<String> {
    let mut a: Vec<String> = SCRIPT.iter().flat_map(|l| ["-e".to_string(), (*l).to_string()]).collect();
    a.push(clip(body));
    a.push(clip(title));
    a
}

/// Un texto razonable y sin saltos de línea.
fn clip(s: &str) -> String {
    let one: String = s.chars().map(|c| if c.is_control() { ' ' } else { c }).take(200).collect();
    // Un argumento que empiece por `-` se confundiría con una opción de osascript.
    if one.starts_with('-') { format!(" {one}") } else { one }
}

/// Lanza la notificación sin esperar (el proceso lo recoge un hilo). Falla en silencio.
pub fn notify(title: &str, body: &str) {
    let Ok(mut child) = Command::new("/usr/bin/osascript").args(osascript_args(title, body)).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() else {
        return;
    };
    let _ = std::thread::Builder::new().name("notify-wait".into()).spawn(move || {
        let _ = child.wait();
    });
}

/// Número en la insignia del Dock (`None` la quita). Debe llamarse desde el hilo principal.
#[cfg(target_os = "macos")]
pub fn set_badge(n: Option<u32>) {
    use objc2_app_kit::NSApplication;
    use objc2_foundation::{MainThreadMarker, NSString};
    let Some(mtm) = MainThreadMarker::new() else { return };
    let app = NSApplication::sharedApplication(mtm);
    let label = n.map(|n| NSString::from_str(&n.to_string()));
    app.dockTile().setBadgeLabel(label.as_deref());
}

#[cfg(not(target_os = "macos"))]
pub fn set_badge(_: Option<u32>) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_passed_as_arguments_never_inside_the_script() {
        let a = osascript_args("t\" & (do shell script \"x\") & \"", "b\nc");
        assert_eq!(a.iter().filter(|x| *x == "-e").count(), 3);
        assert!(a[..6].iter().all(|x| !x.contains("do shell script")));
        assert_eq!(a[6], "b c");
        assert!(a[7].contains("do shell script"), "el texto va como argumento, inerte");
    }

    #[test]
    fn leading_dash_is_neutralised_and_long_text_clipped() {
        assert_eq!(clip("-e foo"), " -e foo");
        assert_eq!(clip(&"x".repeat(500)).chars().count(), 200);
    }
}
