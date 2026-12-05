//! Resolución de enlaces entre notas (§3.7): markdown relativos y `[[wikilinks]]`.

use std::path::{Component, Path, PathBuf};

/// ¿Es un enlace que no apunta a una nota local (URL con esquema o ancla)?
pub fn is_external(target: &str) -> bool {
    let t = target.trim();
    t.starts_with('#') || t.starts_with("//") || t.split_once(':').is_some_and(|(scheme, _)| {
        scheme.len() > 1 && scheme.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    })
}

/// Ruta de la nota a la que apunta un enlace markdown relativo escrito en `from`.
/// Sin tocar el disco: quita `#ancla` y `?consulta`, decodifica `%20` y normaliza `.`/`..`;
/// añade `.md` si el destino no tiene extensión. `None` si el enlace es externo o está vacío.
pub fn resolve_relative(from: &Path, target: &str) -> Option<PathBuf> {
    if is_external(target) {
        return None;
    }
    let t = target.split(['#', '?']).next().unwrap_or("").trim();
    if t.is_empty() {
        return None;
    }
    let decoded = percent_decode(t);
    let base = if decoded.starts_with('/') { PathBuf::new() } else { from.parent()?.to_path_buf() };
    let mut out = PathBuf::new();
    for c in base.join(&decoded).components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    if out.extension().is_none() {
        out.as_mut_os_string().push(".md");
    }
    Some(out)
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() && let (Some(h), Some(l)) = ((b[i + 1] as char).to_digit(16), (b[i + 2] as char).to_digit(16)) {
            out.push((h * 16 + l) as u8);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn externos() {
        for t in ["https://x.dev/a", "mailto:a@b.c", "#seccion", "//cdn/x", "file:///x"] {
            assert!(is_external(t), "{t}");
        }
        for t in ["guia.md", "../a/b", "c:ruta", "dir/nota.md#x", "a b.md"] {
            assert!(!is_external(t), "{t}");
        }
    }

    #[test]
    fn relativos() {
        let from = Path::new("/w/ops/deploy.md");
        let r = |t| resolve_relative(from, t);
        assert_eq!(r("rollback.md"), Some("/w/ops/rollback.md".into()));
        assert_eq!(r("../guia.md#paso-2"), Some("/w/guia.md".into()));
        assert_eq!(r("./sub/x"), Some("/w/ops/sub/x.md".into()));
        assert_eq!(r("mi%20nota.md"), Some("/w/ops/mi nota.md".into()));
        assert_eq!(r("/abs/n.md"), Some("/abs/n.md".into()));
        assert_eq!(r("https://x"), None);
        assert_eq!(r("#solo-ancla"), None);
        assert_eq!(r(""), None);
        // No se puede salir de la raíz del sistema de ficheros.
        assert_eq!(r("../../../../x.md"), Some("/x.md".into()));
    }

    #[test]
    fn porcentaje_invalido_se_deja() {
        assert_eq!(percent_decode("100%"), "100%");
        assert_eq!(percent_decode("a%zzb"), "a%zzb");
        assert_eq!(percent_decode("%C3%A1"), "á");
    }
}
