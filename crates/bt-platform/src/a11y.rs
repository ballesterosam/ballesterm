//! VoiceOver (§8). GPUI no ofrece API de accesibilidad: su vista de ventana (`GPUIView`) es una
//! `NSView` sin rol. Se le añaden en tiempo de ejecución los métodos mínimos de `NSAccessibility`
//! para exponerla como **área de texto de solo lectura** con el texto visible del terminal activo.
//!
//! Alcance: un único elemento por ventana (no hay árbol de elementos por barra, pestaña o panel) y
//! lectura bajo demanda (sin avisos de salida nueva). Todo ocurre en el hilo principal y solo
//! cuando un lector de pantalla consulta la ventana: sin VoiceOver no hay coste.

use std::cell::RefCell;

/// `(etiqueta, texto)` de la ventana con foco, o `None` si no hay.
pub type Provider = Box<dyn Fn() -> Option<(String, String)>>;

thread_local! {
    static PROVIDER: RefCell<Option<Provider>> = const { RefCell::new(None) };
}

#[cfg(target_os = "macos")]
mod mac {
    use std::ffi::{c_char, c_void};

    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject, Bool, Sel};
    use objc2::sel;
    use objc2_foundation::NSString;

    use super::PROVIDER;

    unsafe extern "C" {
        fn class_addMethod(cls: *const c_void, name: Sel, imp: *const c_void, types: *const c_char) -> Bool;
    }

    fn ns(s: &str) -> *mut AnyObject {
        Retained::autorelease_return(NSString::from_str(s)).cast()
    }

    extern "C" fn is_element(_: *mut AnyObject, _: Sel) -> Bool {
        Bool::YES
    }

    extern "C" fn role(_: *mut AnyObject, _: Sel) -> *mut AnyObject {
        ns("AXTextArea")
    }

    extern "C" fn label(_: *mut AnyObject, _: Sel) -> *mut AnyObject {
        let l = PROVIDER.with(|p| p.borrow().as_ref().and_then(|f| f()).map(|(l, _)| l));
        ns(&l.unwrap_or_else(|| "Terminal".into()))
    }

    extern "C" fn value(_: *mut AnyObject, _: Sel) -> *mut AnyObject {
        let v = PROVIDER.with(|p| p.borrow().as_ref().and_then(|f| f()).map(|(_, v)| v));
        ns(&v.unwrap_or_default())
    }

    /// Añade los métodos a `GPUIView` (los que la clase ya tuviera no se tocan).
    pub fn install_methods() -> bool {
        let Some(cls) = AnyClass::get(c"GPUIView") else { return false };
        let cls: *const c_void = (cls as *const AnyClass).cast();
        let add = |name: Sel, imp: *const c_void, types: &'static std::ffi::CStr| {
            // SAFETY: `cls` es una clase válida y `imp` coincide con la codificación de tipos.
            unsafe { class_addMethod(cls, name, imp, types.as_ptr()) }.as_bool()
        };
        add(sel!(isAccessibilityElement), is_element as *const c_void, c"B@:");
        add(sel!(accessibilityRole), role as *const c_void, c"@@:");
        add(sel!(accessibilityLabel), label as *const c_void, c"@@:");
        add(sel!(accessibilityValue), value as *const c_void, c"@@:");
        true
    }
}

/// Instala el proveedor y los métodos de accesibilidad. Llamar una vez, desde el hilo principal,
/// después de crear la primera ventana. Devuelve `false` si no se encontró la clase de vista.
pub fn install(provider: Provider) -> bool {
    PROVIDER.with(|p| *p.borrow_mut() = Some(provider));
    #[cfg(target_os = "macos")]
    {
        mac::install_methods()
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_the_gpui_view_class_install_reports_false_but_keeps_the_provider() {
        // En las pruebas no existe `GPUIView`.
        assert!(!install(Box::new(|| Some(("l".into(), "v".into())))));
        let got = PROVIDER.with(|p| p.borrow().as_ref().and_then(|f| f()));
        assert_eq!(got, Some(("l".to_owned(), "v".to_owned())));
    }
}
