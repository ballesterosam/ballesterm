//! Internacionalización (§6.14): Fluent embebido con `include_str!`, inglés y español.
//! Sin dependencias de GPUI. Todo texto visible pasa por `t!("id")`.

use std::sync::RwLock;

use fluent_bundle::concurrent::FluentBundle;
use fluent_bundle::FluentResource;
pub use fluent_bundle::{FluentArgs, FluentValue};
use unic_langid::LanguageIdentifier;

const EN: &str = include_str!("../../../assets/locales/en/main.ftl");
const ES: &str = include_str!("../../../assets/locales/es/main.ftl");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    En,
    Es,
}

impl Lang {
    pub fn code(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::Es => "es",
        }
    }

    /// `config.language` (`system` | `en` | `es`) y el locale del sistema (`es_ES.UTF-8`, `en-US`…).
    pub fn resolve(config: &str, system: &str) -> Lang {
        let pick = |s: &str| match s.trim().get(..2).map(str::to_ascii_lowercase).as_deref() {
            Some("es") => Some(Lang::Es),
            Some("en") => Some(Lang::En),
            _ => None,
        };
        if config.eq_ignore_ascii_case("system") { pick(system).unwrap_or(Lang::En) } else { pick(config).unwrap_or(Lang::En) }
    }
}

struct State {
    lang: Lang,
    bundle: FluentBundle<FluentResource>,
    /// Inglés como reserva si falta un id en el idioma activo.
    fallback: FluentBundle<FluentResource>,
}

static STATE: RwLock<Option<State>> = RwLock::new(None);

fn make_bundle(lang: Lang) -> FluentBundle<FluentResource> {
    let id: LanguageIdentifier = lang.code().parse().expect("idioma válido");
    let mut b = FluentBundle::new_concurrent(vec![id]);
    b.set_use_isolating(false);
    let src = if lang == Lang::Es { ES } else { EN };
    let res = FluentResource::try_new(src.to_owned()).unwrap_or_else(|(r, _)| r);
    let _ = b.add_resource(res);
    b
}

/// Cambia el idioma activo (la UI se redibuja a continuación).
pub fn set_language(lang: Lang) {
    *STATE.write().unwrap() = Some(State { lang, bundle: make_bundle(lang), fallback: make_bundle(Lang::En) });
}

pub fn language() -> Lang {
    STATE.read().unwrap().as_ref().map_or(Lang::En, |s| s.lang)
}

pub fn translate(id: &str, args: Option<&FluentArgs>) -> String {
    if STATE.read().unwrap().is_none() {
        set_language(Lang::En);
    }
    let guard = STATE.read().unwrap();
    let s = guard.as_ref().expect("inicializado");
    for b in [&s.bundle, &s.fallback] {
        if let Some(pattern) = b.get_message(id).and_then(|m| m.value()) {
            let mut errs = Vec::new();
            return b.format_pattern(pattern, args, &mut errs).into_owned();
        }
    }
    id.to_owned()
}

/// `t!("id")` o `t!("id", name = valor, …)`.
#[macro_export]
macro_rules! t {
    ($id:expr) => {
        $crate::translate($id, None)
    };
    ($id:expr, $($k:ident = $v:expr),+ $(,)?) => {{
        let mut args = $crate::FluentArgs::new();
        $( args.set(stringify!($k), $crate::FluentValue::from($v)); )+
        $crate::translate($id, Some(&args))
    }};
}

/// Tiempo relativo según el idioma («hace 3 min» / «3 min ago»).
pub fn relative_time(secs: u64) -> String {
    match secs {
        0..=59 => translate("time-now", None),
        60..=3599 => t!("time-minutes", n = secs / 60),
        3600..=86399 => t!("time-hours", n = secs / 3600),
        _ => t!("time-days", n = secs / 86400),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    use std::sync::Mutex;

    // El estado es global: los tests que lo cambian se serializan.
    static LOCK: Mutex<()> = Mutex::new(());

    fn ids(src: &str) -> BTreeSet<String> {
        src.lines().filter(|l| !l.starts_with('#') && !l.starts_with(' ')).filter_map(|l| l.split_once(" =").map(|(k, _)| k.trim().to_owned())).collect()
    }

    #[test]
    fn en_and_es_have_same_ids() {
        assert_eq!(ids(EN), ids(ES));
        assert!(!ids(EN).is_empty());
    }

    #[test]
    fn switches_language_and_formats() {
        let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        set_language(Lang::En);
        assert_eq!(t!("tab-new"), "New tab");
        assert_eq!(relative_time(180), "3 min ago");
        set_language(Lang::Es);
        assert_eq!(t!("tab-new"), "Nueva pestaña");
        assert_eq!(relative_time(180), "hace 3 min");
        assert_eq!(translate("no-existe", None), "no-existe");
    }

    #[test]
    fn resolve_language() {
        assert_eq!(Lang::resolve("system", "es_ES.UTF-8"), Lang::Es);
        assert_eq!(Lang::resolve("system", "fr_FR.UTF-8"), Lang::En);
        assert_eq!(Lang::resolve("es", "en_US.UTF-8"), Lang::Es);
        assert_eq!(Lang::resolve("zz", "es_ES"), Lang::En);
    }
}
