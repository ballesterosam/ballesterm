//! Secure Keyboard Entry (§F63): `EnableSecureEventInput` impide que otras apps lean las teclas
//! (contraseñas). Es del proceso entero; se enciende/apaga de forma idempotente.

use std::sync::atomic::{AtomicBool, Ordering};

static ON: AtomicBool = AtomicBool::new(false);

#[cfg(target_os = "macos")]
#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn EnableSecureEventInput() -> i32;
    fn DisableSecureEventInput() -> i32;
}

/// Activa o desactiva el modo. Devuelve el estado resultante.
pub fn set(enabled: bool) -> bool {
    if ON.swap(enabled, Ordering::SeqCst) == enabled {
        return enabled;
    }
    #[cfg(target_os = "macos")]
    // SAFETY: llamadas sin argumentos; el contador interno de macOS queda equilibrado por el `swap`.
    unsafe {
        if enabled {
            EnableSecureEventInput();
        } else {
            DisableSecureEventInput();
        }
    }
    enabled
}

pub fn is_on() -> bool {
    ON.load(Ordering::SeqCst)
}

/// Invierte el estado y lo devuelve.
pub fn toggle() -> bool {
    set(!is_on())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_es_idempotente_y_toggle_invierte() {
        assert!(!set(false));
        assert!(set(true));
        assert!(set(true));
        assert!(is_on());
        assert!(!toggle());
        assert!(!is_on());
    }
}
