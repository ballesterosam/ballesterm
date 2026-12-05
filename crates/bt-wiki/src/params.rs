//! Parámetros `{{nombre}}` de los bloques ejecutables (§3.7).
//!
//! - `{{nombre}}` inserta el valor tal cual.
//! - `{{nombre:valor}}` añade un valor por defecto.
//! - `{{nombre|q}}` lo inserta entre comillas simples, escapado para el shell
//!   (se combina con el valor por defecto: `{{nombre:valor|q}}`).
//! - `\{{` es un literal `{{`.

use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Seg {
    Lit(String),
    Param { name: String, default: Option<String>, quote: bool },
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Template(pub Vec<Seg>);

fn valid_name(n: &str) -> bool {
    !n.is_empty() && n.len() <= 64 && n.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

impl Template {
    pub fn parse(src: &str) -> Template {
        let mut segs = Vec::new();
        let mut lit = String::new();
        let mut rest = src;
        while let Some(i) = rest.find("{{") {
            if rest[..i].ends_with('\\') {
                // `\{{` → `{{` literal.
                lit.push_str(&rest[..i - 1]);
                lit.push_str("{{");
                rest = &rest[i + 2..];
                continue;
            }
            lit.push_str(&rest[..i]);
            let after = &rest[i + 2..];
            match after.find("}}").and_then(|j| parse_param(&after[..j]).map(|p| (j, p))) {
                Some((j, seg)) => {
                    if !lit.is_empty() {
                        segs.push(Seg::Lit(std::mem::take(&mut lit)));
                    }
                    segs.push(seg);
                    rest = &after[j + 2..];
                }
                None => {
                    lit.push_str("{{");
                    rest = after;
                }
            }
        }
        lit.push_str(rest);
        if !lit.is_empty() {
            segs.push(Seg::Lit(lit));
        }
        Template(segs)
    }

    /// Nombres de los parámetros, sin repetir y en orden de aparición.
    pub fn names(&self) -> Vec<&str> {
        let mut out: Vec<&str> = Vec::new();
        for s in &self.0 {
            if let Seg::Param { name, .. } = s
                && !out.contains(&name.as_str()) {
                    out.push(name);
                }
        }
        out
    }

    /// Sustituye los parámetros: valor dado → valor por defecto → vacío.
    pub fn render(&self, values: &HashMap<String, String>) -> String {
        let mut out = String::new();
        for s in &self.0 {
            match s {
                Seg::Lit(t) => out.push_str(t),
                Seg::Param { name, default, quote } => {
                    let v = values.get(name).map(String::as_str).or(default.as_deref()).unwrap_or("");
                    if *quote {
                        out.push_str(&shell_quote(v));
                    } else {
                        out.push_str(v);
                    }
                }
            }
        }
        out
    }
}

fn parse_param(inner: &str) -> Option<Seg> {
    let (body, quote) = match inner.strip_suffix("|q") {
        Some(b) => (b, true),
        None => (inner, false),
    };
    let (name, default) = match body.split_once(':') {
        Some((n, d)) => (n.trim(), Some(d.to_owned())),
        None => (body.trim(), None),
    };
    valid_name(name).then(|| Seg::Param { name: name.to_owned(), default, quote })
}

/// `'…'` con las comillas simples internas escapadas como `'\''` (válido en sh, bash, zsh y fish).
pub fn shell_quote(v: &str) -> String {
    let mut out = String::with_capacity(v.len() + 2);
    out.push('\'');
    for c in v.chars() {
        if c == '\'' {
            out.push_str("'\\''");
        } else {
            out.push(c);
        }
    }
    out.push('\'');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vals(p: &[(&str, &str)]) -> HashMap<String, String> {
        p.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn sustitucion_basica() {
        let t = Template::parse("./deploy.sh --env {{env}} --version {{version|q}}");
        assert_eq!(t.names(), ["env", "version"]);
        assert_eq!(t.render(&vals(&[("env", "prod"), ("version", "v1.2")])), "./deploy.sh --env prod --version 'v1.2'");
    }

    #[test]
    fn valores_por_defecto() {
        let t = Template::parse("echo {{a:hola}} {{b:x y|q}} {{c}}");
        assert_eq!(t.render(&vals(&[])), "echo hola 'x y' ");
        assert_eq!(t.render(&vals(&[("a", "adiós"), ("b", "z")])), "echo adiós 'z' ");
        // Un valor vacío dado por el usuario gana al valor por defecto.
        assert_eq!(t.render(&vals(&[("a", "")])), "echo  'x y' ");
    }

    #[test]
    fn escapado_de_comillas() {
        assert_eq!(shell_quote("it's"), "'it'\\''s'");
        assert_eq!(shell_quote(""), "''");
        assert_eq!(shell_quote("$(rm -rf /); `x`"), "'$(rm -rf /); `x`'");
        let t = Template::parse("echo {{m|q}}");
        assert_eq!(t.render(&vals(&[("m", "a'b")])), "echo 'a'\\''b'");
    }

    #[test]
    fn literal_escapado_y_basura() {
        let t = Template::parse(r"awk '\{{print}}' {{x}} {{ }} {{a b}} {{sin cierre");
        assert_eq!(t.render(&vals(&[("x", "1")])), "awk '{{print}}' 1 {{ }} {{a b}} {{sin cierre");
        assert_eq!(t.names(), ["x"]);
        assert_eq!(Template::parse("").render(&vals(&[])), "");
        assert_eq!(Template::parse("{{{x}}}").render(&vals(&[("x", "1")])), "{{{x}}}");
    }

    #[test]
    fn nombres_unicos_en_orden() {
        let t = Template::parse("{{b}} {{a}} {{b}}");
        assert_eq!(t.names(), ["b", "a"]);
    }

    #[test]
    fn el_valor_no_se_reinterpreta() {
        // Un valor que contiene `{{x}}` no se vuelve a expandir.
        let t = Template::parse("{{a}} {{x}}");
        assert_eq!(t.render(&vals(&[("a", "{{x}}"), ("x", "!")])), "{{x}} !");
    }
}
