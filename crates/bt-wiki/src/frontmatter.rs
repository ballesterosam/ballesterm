//! Frontmatter de las notas (§3.7): `title`, `tags` y `params`.
//!
//! Subconjunto mínimo de YAML escrito a mano (sin `serde_yaml`: una dependencia más y ~100 KB de
//! binario para leer cuatro claves). Admite mapas por sangría, mapas y listas en línea (`{ a: 1 }`,
//! `[a, b]`), listas con `- `, escalares con comillas simples o dobles y comentarios `# …`.
//! Todo lo que no se entiende se ignora: una nota nunca falla por tener un frontmatter raro.

use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    Str(String),
    List(Vec<Value>),
    Map(Vec<(String, Value)>),
}

impl Value {
    fn as_str(&self) -> Option<&str> {
        match self {
            Value::Str(s) => Some(s),
            _ => None,
        }
    }

    fn get(&self, key: &str) -> Option<&Value> {
        match self {
            Value::Map(m) => m.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    /// Lista de cadenas; un escalar suelto cuenta como lista de uno (`tags: deploy`).
    fn strings(&self) -> Vec<String> {
        match self {
            Value::Str(s) if !s.is_empty() => vec![s.clone()],
            Value::List(l) => l.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect(),
            _ => Vec::new(),
        }
    }
}

/// Metadatos opcionales de un parámetro `{{nombre}}`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ParamMeta {
    pub description: Option<String>,
    pub default: Option<String>,
    pub options: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Frontmatter {
    pub title: Option<String>,
    pub tags: Vec<String>,
    pub params: BTreeMap<String, ParamMeta>,
}

/// Separa el frontmatter del cuerpo. Devuelve el frontmatter y el desplazamiento (en bytes) donde
/// empieza el cuerpo; sin bloque `---` válido, `(vacío, 0)`.
pub fn split(src: &str) -> (Frontmatter, usize) {
    let src_body = src.strip_prefix('\u{feff}').unwrap_or(src);
    let bom = src.len() - src_body.len();
    let Some(first) = line_end(src_body, 0) else { return (Frontmatter::default(), 0) };
    if src_body[..first.0].trim_end() != "---" {
        return (Frontmatter::default(), 0);
    }
    let mut pos = first.1;
    let start = pos;
    while pos < src_body.len() {
        let (end, next) = line_end(src_body, pos).unwrap_or((src_body.len(), src_body.len()));
        let line = src_body[pos..end].trim_end();
        if line == "---" || line == "..." {
            return (parse(&src_body[start..pos]), bom + next);
        }
        pos = next;
    }
    (Frontmatter::default(), 0)
}

/// `(fin del texto de la línea, inicio de la siguiente)` desde `pos`.
fn line_end(s: &str, pos: usize) -> Option<(usize, usize)> {
    if pos >= s.len() {
        return None;
    }
    Some(match s[pos..].find('\n') {
        Some(i) => (pos + i, pos + i + 1),
        None => (s.len(), s.len()),
    })
}

pub fn parse(yaml: &str) -> Frontmatter {
    let root = parse_value(yaml);
    let mut fm = Frontmatter::default();
    if let Some(t) = root.get("title").and_then(Value::as_str).filter(|t| !t.is_empty()) {
        fm.title = Some(t.to_owned());
    }
    if let Some(t) = root.get("tags") {
        fm.tags = t.strings();
    }
    if let Some(Value::Map(params)) = root.get("params") {
        for (name, v) in params {
            let meta = ParamMeta {
                description: v.get("description").and_then(Value::as_str).map(str::to_owned),
                default: v.get("default").and_then(Value::as_str).map(str::to_owned),
                options: v.get("options").map(Value::strings).unwrap_or_default(),
            };
            fm.params.insert(name.clone(), meta);
        }
    }
    fm
}

struct Line<'a> {
    indent: usize,
    text: &'a str,
}

/// Mapa de nivel superior de un documento YAML (devuelve `Map` vacío si no hay nada).
fn parse_value(yaml: &str) -> Value {
    let lines: Vec<Line> = yaml
        .lines()
        .filter_map(|l| {
            let text = strip_comment(l.trim_end());
            let trimmed = text.trim_start();
            (!trimmed.is_empty()).then(|| Line { indent: text.len() - trimmed.len(), text: trimmed })
        })
        .collect();
    let mut i = 0;
    block(&lines, &mut i, 0)
}

/// Quita un comentario `# …` (solo si va tras un espacio o al principio y fuera de comillas).
fn strip_comment(l: &str) -> &str {
    let mut quote: Option<char> = None;
    let mut prev_space = true;
    for (i, c) in l.char_indices() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None if c == '"' || c == '\'' => quote = Some(c),
            None if c == '#' && prev_space => return l[..i].trim_end(),
            None => {}
        }
        prev_space = c.is_whitespace();
    }
    l
}

/// Bloque (mapa o lista) cuyas líneas tienen sangría ≥ `min`; avanza `i`.
fn block(lines: &[Line], i: &mut usize, min: usize) -> Value {
    let Some(first) = lines.get(*i) else { return Value::Map(Vec::new()) };
    let indent = first.indent;
    if indent < min {
        return Value::Map(Vec::new());
    }
    if first.text.starts_with("- ") || first.text == "-" {
        let mut items = Vec::new();
        while let Some(l) = lines.get(*i) {
            if l.indent != indent || !(l.text.starts_with("- ") || l.text == "-") {
                break;
            }
            items.push(flow_or_scalar(l.text[1..].trim()));
            *i += 1;
        }
        return Value::List(items);
    }
    let mut map = Vec::new();
    while let Some(l) = lines.get(*i) {
        if l.indent != indent {
            break;
        }
        let Some((key, rest)) = split_key(l.text) else {
            *i += 1;
            continue;
        };
        *i += 1;
        let value = if rest.is_empty() {
            match lines.get(*i) {
                Some(n) if n.indent > indent || (n.indent == indent && n.text.starts_with("- ")) => block(lines, i, n.indent),
                _ => Value::Str(String::new()),
            }
        } else {
            flow_or_scalar(rest)
        };
        map.push((key, value));
    }
    Value::Map(map)
}

/// `clave: resto` (la clave puede ir entre comillas). `None` si no hay `:` de separación.
fn split_key(text: &str) -> Option<(String, &str)> {
    let (key, rest) = if text.starts_with(['"', '\'']) {
        let q = text.chars().next()?;
        let end = text[1..].find(q)? + 1;
        let after = text[end + 1..].strip_prefix(':')?;
        (text[1..end].to_owned(), after)
    } else {
        let mut idx = None;
        for (i, c) in text.char_indices() {
            if c == ':' && text[i + 1..].chars().next().is_none_or(char::is_whitespace) {
                idx = Some(i);
                break;
            }
        }
        let i = idx?;
        (text[..i].trim().to_owned(), &text[i + 1..])
    };
    Some((key, rest.trim()))
}

fn flow_or_scalar(s: &str) -> Value {
    let s = s.trim();
    if s.starts_with('{') || s.starts_with('[') {
        let mut p = Flow { s: s.as_bytes(), src: s, pos: 0 };
        if let Some(v) = p.value() {
            return v;
        }
    }
    Value::Str(unquote(s))
}

fn unquote(s: &str) -> String {
    let s = s.trim();
    for q in ['"', '\''] {
        if let Some(inner) = s.strip_prefix(q).and_then(|r| r.strip_suffix(q)) {
            return if q == '"' { inner.replace("\\\"", "\"").replace("\\\\", "\\") } else { inner.replace("''", "'") };
        }
    }
    s.to_owned()
}

/// Parser de colecciones en línea: `{ a: 1, b: [x, y] }`.
struct Flow<'a> {
    s: &'a [u8],
    src: &'a str,
    pos: usize,
}

impl Flow<'_> {
    fn ws(&mut self) {
        while self.s.get(self.pos).is_some_and(u8::is_ascii_whitespace) {
            self.pos += 1;
        }
    }

    fn value(&mut self) -> Option<Value> {
        self.ws();
        match *self.s.get(self.pos)? {
            b'{' => {
                self.pos += 1;
                let mut map = Vec::new();
                loop {
                    self.ws();
                    match *self.s.get(self.pos)? {
                        b'}' => {
                            self.pos += 1;
                            return Some(Value::Map(map));
                        }
                        b',' => self.pos += 1,
                        _ => {
                            let key = self.scalar(b":,}")?;
                            self.ws();
                            if self.s.get(self.pos) == Some(&b':') {
                                self.pos += 1;
                                let v = self.value()?;
                                map.push((key, v));
                            } else {
                                map.push((key, Value::Str(String::new())));
                            }
                        }
                    }
                }
            }
            b'[' => {
                self.pos += 1;
                let mut items = Vec::new();
                loop {
                    self.ws();
                    match *self.s.get(self.pos)? {
                        b']' => {
                            self.pos += 1;
                            return Some(Value::List(items));
                        }
                        b',' => self.pos += 1,
                        _ => items.push(self.value()?),
                    }
                }
            }
            _ => Some(Value::Str(self.scalar(b",}]")?)),
        }
    }

    /// Escalar hasta uno de `stops` (fuera de comillas).
    fn scalar(&mut self, stops: &[u8]) -> Option<String> {
        self.ws();
        let start = self.pos;
        if let Some(&q) = self.s.get(self.pos).filter(|c| **c == b'"' || **c == b'\'') {
            self.pos += 1;
            while let Some(&c) = self.s.get(self.pos) {
                if c == b'\\' && q == b'"' {
                    self.pos += 2;
                    continue;
                }
                self.pos += 1;
                if c == q {
                    // `''` dentro de comillas simples es una comilla literal.
                    if q == b'\'' && self.s.get(self.pos) == Some(&b'\'') {
                        self.pos += 1;
                        continue;
                    }
                    return Some(unquote(&self.src[start..self.pos]));
                }
            }
            return None;
        }
        while let Some(c) = self.s.get(self.pos) {
            if stops.contains(c) {
                break;
            }
            self.pos += 1;
        }
        Some(self.src[start..self.pos].trim().to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOTE: &str = "---\ntitle: Desplegar a staging          # opcional\ntags: [deploy, aws]\nparams:\n  env:     { description: \"Entorno\", default: \"staging\", options: [staging, prod] }\n  version: { description: \"Tag de la imagen\" }\n---\n\n# Desplegar\n";

    #[test]
    fn spec_example() {
        let (fm, off) = split(NOTE);
        assert_eq!(fm.title.as_deref(), Some("Desplegar a staging"));
        assert_eq!(fm.tags, ["deploy", "aws"]);
        assert_eq!(
            fm.params["env"],
            ParamMeta { description: Some("Entorno".into()), default: Some("staging".into()), options: vec!["staging".into(), "prod".into()] }
        );
        assert_eq!(fm.params["version"].description.as_deref(), Some("Tag de la imagen"));
        assert!(fm.params["version"].default.is_none());
        assert_eq!(&NOTE[off..], "\n# Desplegar\n");
    }

    #[test]
    fn sin_frontmatter() {
        for s in ["# Hola\n", "", "---\nsin cierre\n", "texto\n---\ntitle: x\n---\n"] {
            let (fm, off) = split(s);
            assert_eq!((fm, off), (Frontmatter::default(), 0), "{s:?}");
        }
    }

    #[test]
    fn formas_en_bloque() {
        let src = "---\ntitle: 'It''s'\ntags:\n  - a\n  - \"b c\"\nparams:\n  env:\n    description: Entorno\n    default: prod\n    options:\n      - staging\n      - prod\n---\ncuerpo";
        let (fm, off) = split(src);
        assert_eq!(fm.title.as_deref(), Some("It's"));
        assert_eq!(fm.tags, ["a", "b c"]);
        assert_eq!(fm.params["env"].options, ["staging", "prod"]);
        assert_eq!(fm.params["env"].default.as_deref(), Some("prod"));
        assert_eq!(&src[off..], "cuerpo");
    }

    #[test]
    fn tolerante_con_basura_crlf_y_bom() {
        let src = "\u{feff}---\r\ntitle: Hola\r\n:::basura\r\ntags: solo\r\n---\r\nx";
        let (fm, off) = split(src);
        assert_eq!(fm.title.as_deref(), Some("Hola"));
        assert_eq!(fm.tags, ["solo"]);
        assert_eq!(&src[off..], "x");
        // Colección en línea sin cerrar: no hay pánico y el escalar se conserva.
        let fm = parse("params:\n  a: { description: \"x\"\n");
        assert!(fm.params.contains_key("a"));
    }

    #[test]
    fn comentarios_y_comillas() {
        let fm = parse("title: \"a # b\" # nota\ntags: [x#y, \"p, q\"]\n");
        assert_eq!(fm.title.as_deref(), Some("a # b"));
        assert_eq!(fm.tags, ["x#y", "p, q"]);
    }
}
