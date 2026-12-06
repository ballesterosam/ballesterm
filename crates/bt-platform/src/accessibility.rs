//! Preferencias de accesibilidad del sistema (§8).

/// «Reducir movimiento» de Ajustes del Sistema → Accesibilidad → Pantalla.
pub fn system_reduce_motion() -> bool {
    #[cfg(target_os = "macos")]
    {
        use objc2_app_kit::NSWorkspace;
        NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}
