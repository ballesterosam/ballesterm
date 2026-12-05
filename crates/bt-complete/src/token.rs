//! Tokenizador: comillas, escapes y separadores de comandos (`| && || ; ( ) $(`).

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Context {
    /// Inicio (bytes) del token bajo el cursor.
    pub start: usize,
    /// Texto del token bajo el cursor, sin comillas ni escapes.
    pub current: String,
    /// Comilla abierta en el token actual.
    pub quote: Option<char>,
    /// El token es la primera palabra de un comando simple.
    pub is_command_position: bool,
    /// Primera palabra del comando simple actual (sin variables de entorno `A=b`).
    pub command: Option<String>,
    /// Palabras entre el comando y el cursor.
    pub args: Vec<String>,
}

/// Analiza `line[..cursor]`.
pub fn tokenize(line: &str, cursor: usize) -> Context {
    let text = &line[..cursor.min(line.len())];
    let mut words: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut in_word = false;
    let mut start = 0;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut command_start = 0usize; // índice en `words` del primer token del comando simple
    let mut chars = text.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        if escaped {
            cur.push(c);
            escaped = false;
            continue;
        }
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some('"'), '\\') => escaped = true,
            (Some(_), c) => cur.push(c),
            (None, '\\') => {
                if !in_word {
                    in_word = true;
                    start = i;
                }
                escaped = true;
            }
            (None, '\'' | '"') => {
                if !in_word {
                    in_word = true;
                    start = i;
                }
                quote = Some(c);
            }
            (None, c) if c.is_whitespace() => {
                if in_word {
                    words.push(std::mem::take(&mut cur));
                    in_word = false;
                }
            }
            (None, '|' | ';' | '&' | '(' | ')' | '`') => {
                if in_word {
                    words.push(std::mem::take(&mut cur));
                    in_word = false;
                }
                // `&&`, `||` y `$(`: un solo separador.
                if matches!(c, '|' | '&') && matches!(chars.peek(), Some((_, n)) if *n == c) {
                    chars.next();
                }
                if c == '&' && words.last().is_none() {
                    // `&` suelto al principio: nada
                }
                command_start = words.len();
            }
            (None, c) => {
                if !in_word {
                    in_word = true;
                    start = i;
                }
                cur.push(c);
            }
        }
    }
    let (current, start) = if in_word { (cur, start) } else { (String::new(), text.len()) };
    // Salta asignaciones de entorno (`FOO=1 cmd`).
    let mut first = command_start;
    while first < words.len() && is_assignment(&words[first]) {
        first += 1;
    }
    let is_command_position = first >= words.len();
    let command = (!is_command_position).then(|| words[first].clone());
    let args = if is_command_position { Vec::new() } else { words[first + 1..].to_vec() };
    Context { start, current, quote, is_command_position, command, args }
}

fn is_assignment(w: &str) -> bool {
    match w.split_once('=') {
        Some((k, _)) => !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') && !k.starts_with(|c: char| c.is_ascii_digit()),
        None => false,
    }
}
