//! Previsualización de archivos (§3.8): detección de rutas y URLs en la salida del terminal y
//! lectura acotada del contenido. Sin GPUI: la lectura (`inspect`) corre en el pool de fondo y la
//! detección (`target_at`) solo se ejecuta al mover el ratón, nunca en reposo.

use std::io::Read;
use std::ops::Range;
use std::path::{Path, PathBuf};

use bt_wiki::highlight::{self, Lang, Token};

/// Líneas y bytes máximos del contenido mostrado (§3.8).
pub const MAX_LINES: usize = 200;
pub const MAX_BYTES: usize = 64 * 1024;
/// Entradas de un directorio.
pub const MAX_ENTRIES: usize = 30;
/// Lo máximo que se lee de un fichero para centrar la vista en una línea lejana.
const READ_CAP: usize = 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Url(String),
    Path { raw: String, line: Option<u32>, col: Option<u32> },
}

/// Lo que hay bajo el ratón: columnas `[c0, c1]` (inclusive) de la fila y a qué apunta.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    pub c0: usize,
    pub c1: usize,
    pub target: Target,
}

fn is_url_delim(c: char) -> bool {
    c.is_whitespace() || matches!(c, '"' | '\'' | '`' | '<' | '>' | '(' | ')' | '\0')
}

fn is_path_delim(c: char) -> bool {
    is_url_delim(c) || matches!(c, '[' | ']' | '{' | '}' | ',' | ';' | '|' | '=' | '*' | '?')
}

/// Rango `[a, b)` del token que contiene `col`, delimitado por `delim`.
fn token_range(cells: &[char], col: usize, delim: fn(char) -> bool) -> Option<Range<usize>> {
    if col >= cells.len() || delim(cells[col]) {
        return None;
    }
    let mut a = col;
    while a > 0 && !delim(cells[a - 1]) {
        a -= 1;
    }
    let mut b = col + 1;
    while b < cells.len() && !delim(cells[b]) {
        b += 1;
    }
    Some(a..b)
}

/// Quita la puntuación final que no forma parte de una ruta o URL.
fn trim_end(cells: &[char], mut r: Range<usize>) -> Range<usize> {
    while r.end > r.start && matches!(cells[r.end - 1], '.' | ',' | ';' | ':' | '!' | '?' | '\'' | '"') {
        r.end -= 1;
    }
    r
}

/// ¿Parece una ruta? Con `/`, con `~`, o un nombre con extensión (`main.rs`, `.env`).
fn looks_like_path(p: &str) -> bool {
    if p.is_empty() || p == "/" || p == "." || p == ".." {
        return false;
    }
    if p.contains('/') || p.starts_with('~') {
        return p.chars().any(|c| c.is_alphanumeric());
    }
    match p.rsplit_once('.') {
        Some(("", rest)) => rest.len() > 1 && rest.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '-'),
        Some((stem, ext)) => !stem.is_empty() && (1..=8).contains(&ext.len()) && ext.chars().all(|c| c.is_ascii_alphanumeric()) && ext.chars().any(|c| c.is_ascii_alphabetic()),
        None => false,
    }
}

/// Separa el sufijo `:línea[:col]`.
fn split_suffix(s: &str) -> (&str, Option<u32>, Option<u32>) {
    let mut path = s;
    let mut nums = Vec::new();
    while nums.len() < 2 {
        match path.rsplit_once(':') {
            Some((head, tail)) if !head.is_empty() && !tail.is_empty() && tail.len() <= 9 && tail.bytes().all(|b| b.is_ascii_digit()) => {
                nums.push(tail.parse::<u32>().ok());
                path = head;
            }
            _ => break,
        }
    }
    match nums.as_slice() {
        [] => (path, None, None),
        [l] => (path, *l, None),
        [c, l] => (path, *l, *c),
        _ => unreachable!(),
    }
}

/// URL o ruta bajo la columna `col` de una fila (un `char` por celda). No comprueba que exista.
pub fn target_at(cells: &[char], col: usize) -> Option<Span> {
    if let Some(r) = token_range(cells, col, is_url_delim) {
        let text: String = cells[r.clone()].iter().collect();
        if text.starts_with("http://") || text.starts_with("https://") {
            let r = trim_end(cells, r);
            let url: String = cells[r.clone()].iter().collect();
            let url = url.trim_end_matches(']').to_owned();
            if url.len() > "https://".len() && col < r.start + url.chars().count() {
                return Some(Span { c0: r.start, c1: r.start + url.chars().count() - 1, target: Target::Url(url) });
            }
        }
    }
    let r = trim_end(cells, token_range(cells, col, is_path_delim)?);
    if col >= r.end {
        return None;
    }
    let text: String = cells[r.clone()].iter().collect();
    let (path, line, c) = split_suffix(&text);
    if !looks_like_path(path) {
        return None;
    }
    Some(Span { c0: r.start, c1: r.end - 1, target: Target::Path { raw: path.to_owned(), line, col: c } })
}

/// Ruta absoluta de `raw`: `~/…` con `$HOME`, relativa a `cwd`.
pub fn resolve(raw: &str, cwd: Option<&Path>) -> Option<PathBuf> {
    if let Some(rest) = raw.strip_prefix("~/").or((raw == "~").then_some("")) {
        let home = std::env::var_os("HOME")?;
        return Some(PathBuf::from(home).join(rest));
    }
    let p = Path::new(raw);
    if p.is_absolute() { Some(p.to_path_buf()) } else { Some(cwd?.join(p)) }
}

#[derive(Clone, Debug)]
pub struct Line {
    pub no: usize,
    pub text: String,
    pub tokens: Vec<(Range<usize>, Token)>,
}

#[derive(Clone, Debug)]
pub enum Body {
    Text { lines: Vec<Line>, focus: Option<usize> },
    Dir { entries: Vec<(String, bool)>, more: usize },
    /// Binario o imagen: solo metadatos.
    Meta,
}

/// Tipo mostrado en la cabecera. Los nombres de lenguaje no se traducen; el resto sí (en la vista).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Lang(&'static str),
    Dir,
    Image,
    Binary,
}

#[derive(Clone, Debug)]
pub struct Preview {
    pub path: PathBuf,
    pub name: String,
    pub dir: String,
    pub kind: Kind,
    pub size: u64,
    pub age_secs: Option<u64>,
    /// `Some` solo si se leyó el fichero completo.
    pub total_lines: Option<usize>,
    pub body: Body,
}

const IMAGE_EXTS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "bmp", "tiff", "tif", "heic", "ico", "icns"];

fn ext_of(p: &Path) -> String {
    p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase()
}

/// Imagen por extensión (SVG es texto y se muestra como tal).
pub fn is_image(p: &Path) -> bool {
    IMAGE_EXTS.contains(&ext_of(p).as_str())
}

fn kind_and_lang(p: &Path) -> (&'static str, Lang) {
    let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
    match ext_of(p).as_str() {
        "sh" | "bash" | "zsh" | "fish" => ("Shell", Lang::Shell),
        "json" | "jsonc" => ("JSON", Lang::Data),
        "toml" => ("TOML", Lang::Data),
        "yaml" | "yml" => ("YAML", Lang::Data),
        "ini" | "cfg" | "conf" => ("Config", Lang::Data),
        "rs" => ("Rust", Lang::Plain),
        "md" | "markdown" => ("Markdown", Lang::Plain),
        "py" => ("Python", Lang::Plain),
        "js" | "mjs" | "cjs" => ("JavaScript", Lang::Plain),
        "ts" | "tsx" => ("TypeScript", Lang::Plain),
        "go" => ("Go", Lang::Plain),
        "java" => ("Java", Lang::Plain),
        "c" | "h" => ("C", Lang::Plain),
        "cpp" | "cc" | "hpp" => ("C++", Lang::Plain),
        "html" | "htm" => ("HTML", Lang::Plain),
        "css" => ("CSS", Lang::Plain),
        "xml" | "svg" => ("XML", Lang::Plain),
        "sql" => ("SQL", Lang::Plain),
        "log" => ("Log", Lang::Plain),
        "txt" => ("Text", Lang::Plain),
        _ if name.starts_with(".env") || name == ".zshrc" || name == ".bashrc" || name == ".profile" => ("Shell", Lang::Shell),
        _ => ("Text", Lang::Plain),
    }
}

/// Texto legible en las primeras líneas (sin NUL, UTF-8 válido o casi).
fn is_binary(head: &[u8]) -> bool {
    head.contains(&0)
}

/// Lee y prepara la vista previa. Bloquea: llamar desde el pool de fondo. `None` si no existe.
pub fn inspect(path: &Path, line: Option<u32>) -> Option<Preview> {
    let meta = std::fs::metadata(path).ok()?;
    let name = path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned());
    let dir = path.parent().map(|p| p.display().to_string()).unwrap_or_default();
    let age_secs = meta.modified().ok().and_then(|m| m.elapsed().ok()).map(|d| d.as_secs());
    let base = |kind, total_lines, body| Preview { path: path.to_path_buf(), name: name.clone(), dir: dir.clone(), kind, size: meta.len(), age_secs, total_lines, body };

    if meta.is_dir() {
        let mut entries: Vec<(String, bool)> = std::fs::read_dir(path).ok()?.flatten().map(|e| (e.file_name().to_string_lossy().into_owned(), e.file_type().is_ok_and(|t| t.is_dir()))).collect();
        entries.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.to_lowercase().cmp(&b.0.to_lowercase())));
        let more = entries.len().saturating_sub(MAX_ENTRIES);
        entries.truncate(MAX_ENTRIES);
        return Some(base(Kind::Dir, None, Body::Dir { entries, more }));
    }
    if is_image(path) {
        return Some(base(Kind::Image, None, Body::Meta));
    }
    let mut buf = Vec::new();
    std::fs::File::open(path).ok()?.take(READ_CAP as u64).read_to_end(&mut buf).ok()?;
    if is_binary(&buf[..buf.len().min(8192)]) {
        return Some(base(Kind::Binary, None, Body::Meta));
    }
    let complete = (buf.len() as u64) >= meta.len();
    let text = String::from_utf8_lossy(&buf);
    let all: Vec<&str> = text.lines().collect();
    let total_lines = complete.then_some(all.len());
    // Ventana de MAX_LINES alrededor de la línea pedida; si no, desde el principio.
    let focus_line = line.map(|l| (l as usize).max(1)).filter(|&l| l <= all.len());
    let start = focus_line.map_or(0, |l| (l - 1).saturating_sub(MAX_LINES / 2));
    let (kind, lang) = kind_and_lang(path);
    let mut lines = Vec::new();
    let mut bytes = 0;
    for (i, l) in all.iter().enumerate().skip(start).take(MAX_LINES) {
        // Líneas enormes (minificados) se recortan en un límite de carácter.
        let l: String = if l.len() > 2000 { l.chars().take(2000).collect() } else { (*l).to_owned() };
        bytes += l.len() + 1;
        if bytes > MAX_BYTES && !lines.is_empty() {
            break;
        }
        lines.push(Line { no: i + 1, text: l, tokens: Vec::new() });
    }
    // Resaltado del bloque entero y reparto por líneas (rangos relativos a cada línea).
    if lang != Lang::Plain {
        let joined: String = lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join("\n");
        let toks = highlight::highlight(lang, &joined);
        let mut offset = 0;
        for l in &mut lines {
            let end = offset + l.text.len();
            l.tokens = toks.iter().filter(|(r, _)| r.start >= offset && r.end <= end).map(|(r, t)| (r.start - offset..r.end - offset, *t)).collect();
            offset = end + 1;
        }
    }
    let focus = focus_line.and_then(|l| lines.iter().position(|x| x.no == l));
    Some(base(Kind::Lang(kind), total_lines, Body::Text { lines, focus }))
}

/// Tamaño legible: `1.3 KB`.
pub fn human_size(n: u64) -> String {
    const U: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut v = n as f64;
    let mut i = 0;
    while v >= 1024.0 && i < U.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 { format!("{n} B") } else { format!("{v:.1} {}", U[i]) }
}

/// Escapa para `sh -c`: `'…'` con `'\''`.
fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// Comando para abrir `path`: la plantilla `editor.open_command` con `{path}`, `{line}` y `{col}`
/// (la ruta ya va entrecomillada para el shell). Vacía → `None` (se usa la app por defecto).
pub fn open_command(template: &str, path: &Path, line: Option<u32>, col: Option<u32>) -> Option<String> {
    let t = template.trim();
    if t.is_empty() {
        return None;
    }
    Some(t.replace("{path}", &shell_quote(&path.to_string_lossy())).replace("{line}", &line.unwrap_or(1).to_string()).replace("{col}", &col.unwrap_or(1).to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str, needle: &str) -> Option<Span> {
        let cells: Vec<char> = s.chars().collect();
        let col = s.find(needle).map(|b| s[..b].chars().count())?;
        target_at(&cells, col)
    }

    fn path(raw: &str, line: Option<u32>, col: Option<u32>) -> Target {
        Target::Path { raw: raw.into(), line, col }
    }

    #[test]
    fn detects_paths_with_suffix() {
        let s = at("error: src/main.rs:42:7: expected", "main").unwrap();
        assert_eq!(s.target, path("src/main.rs", Some(42), Some(7)));
        assert_eq!((s.c0, s.c1), (7, 22));
        assert_eq!(at("see ./a/b.toml.", "b.toml").unwrap().target, path("./a/b.toml", None, None));
        assert_eq!(at("open (~/notes/todo.md)", "todo").unwrap().target, path("~/notes/todo.md", None, None));
        assert_eq!(at("--file=foo/bar.rs", "bar").unwrap().target, path("foo/bar.rs", None, None));
        assert_eq!(at("Cargo.toml", "Cargo").unwrap().target, path("Cargo.toml", None, None));
        assert_eq!(at("src/lib.rs:10", "lib").unwrap().target, path("src/lib.rs", Some(10), None));
    }

    #[test]
    fn rejects_non_paths() {
        assert!(at("version 1.2.3 released", "1.2").is_none());
        assert!(at("hello world", "hello").is_none());
        assert!(at("a / b", "/").is_none());
        // Fuera de la ruta no hay nada.
        assert!(at("x src/a.rs y", "y").is_none());
    }

    #[test]
    fn detects_urls() {
        let s = at("visit https://example.com/a?b=1, now", "example").unwrap();
        assert_eq!(s.target, Target::Url("https://example.com/a?b=1".into()));
        assert_eq!(s.c0, 6);
    }

    #[test]
    fn resolves_relative_and_home() {
        assert_eq!(resolve("a/b", Some(Path::new("/tmp"))).unwrap(), PathBuf::from("/tmp/a/b"));
        assert_eq!(resolve("/etc/hosts", None).unwrap(), PathBuf::from("/etc/hosts"));
        assert!(resolve("a/b", None).is_none());
    }

    #[test]
    fn open_command_template() {
        let c = open_command("code -g {path}:{line}:{col}", Path::new("/a b/it's.rs"), Some(3), None).unwrap();
        assert_eq!(c, "code -g '/a b/it'\\''s.rs':3:1");
        assert!(open_command("  ", Path::new("/x"), None, None).is_none());
    }

    #[test]
    fn inspects_text_dir_binary_and_missing() {
        let d = std::env::temp_dir().join(format!("bt-preview-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("sub")).unwrap();
        let body: String = (1..=500).map(|i| format!("export X{i}=1\n")).collect();
        std::fs::write(d.join("run.sh"), &body).unwrap();
        std::fs::write(d.join("bin.dat"), [0u8, 1, 2, 3]).unwrap();
        std::fs::write(d.join("pic.png"), [1u8; 10]).unwrap();
        for i in 0..40 {
            std::fs::write(d.join("sub").join(format!("f{i:02}.txt")), "x").unwrap();
        }
        let p = inspect(&d.join("run.sh"), None).unwrap();
        assert_eq!((p.kind, p.total_lines), (Kind::Lang("Shell"), Some(500)));
        let Body::Text { lines, focus } = &p.body else { panic!() };
        assert_eq!((lines.len(), lines[0].no, *focus), (MAX_LINES, 1, None));
        assert!(lines[0].tokens.iter().any(|(_, t)| *t == Token::Keyword || *t == Token::Number));
        // Centrada en la línea 300.
        let p = inspect(&d.join("run.sh"), Some(300)).unwrap();
        let Body::Text { lines, focus } = &p.body else { panic!() };
        assert_eq!(lines[focus.unwrap()].no, 300);
        assert_eq!(lines[0].no, 200);
        // Línea fuera del fichero: desde el principio.
        let Body::Text { focus, .. } = inspect(&d.join("run.sh"), Some(9999)).unwrap().body else { panic!() };
        assert_eq!(focus, None);
        assert!(matches!(inspect(&d.join("bin.dat"), None).unwrap().body, Body::Meta));
        assert_eq!(inspect(&d.join("pic.png"), None).unwrap().kind, Kind::Image);
        let Body::Dir { entries, more } = inspect(&d.join("sub"), None).unwrap().body else { panic!() };
        assert_eq!((entries.len(), more), (30, 10));
        assert!(inspect(&d.join("nope"), None).is_none());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn size_is_human() {
        assert_eq!(human_size(10), "10 B");
        assert_eq!(human_size(1331), "1.3 KB");
        assert_eq!(human_size(5 * 1024 * 1024), "5.0 MB");
    }
}
