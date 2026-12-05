//! Resaltado ligero de los bloques de código de las notas (§3.7).
//!
//! Tokenizador propio y mínimo para shell y formatos de datos (JSON, TOML, YAML): sin
//! `tree-sitter` ni `syntect` (cientos de KB de binario y memoria por unas notas). Devuelve rangos
//! ordenados y sin solapes, en bytes y siempre en límites de carácter.

use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Token {
    Comment,
    String,
    Variable,
    Keyword,
    Flag,
    Number,
    /// `{{parámetro}}` de un bloque ejecutable.
    Param,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    Shell,
    Data,
    Plain,
}

pub fn lang_of(lang: &str) -> Lang {
    match lang.trim().to_lowercase().as_str() {
        "sh" | "bash" | "zsh" | "fish" | "shell" | "console" => Lang::Shell,
        "json" | "jsonc" | "toml" | "yaml" | "yml" | "ini" => Lang::Data,
        _ => Lang::Plain,
    }
}

const SHELL_KEYWORDS: &[&str] = &[
    "if", "then", "else", "elif", "fi", "for", "while", "until", "do", "done", "case", "esac", "in", "function", "select", "return", "export", "local", "set", "unset",
];

pub fn highlight(lang: Lang, text: &str) -> Vec<(Range<usize>, Token)> {
    if lang == Lang::Plain {
        return Vec::new();
    }
    let b = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    // `true` si el carácter anterior separa palabras (inicio de línea, espacio, `;`, `(`…).
    let boundary = |i: usize| i == 0 || matches!(b[i - 1], b' ' | b'\t' | b'\n' | b';' | b'(' | b'|' | b'&' | b'=' | b',' | b':' | b'[' | b'{');
    while i < b.len() {
        let c = b[i];
        // Parámetros {{x}} (solo si cierran en la misma línea).
        if c == b'{' && b.get(i + 1) == Some(&b'{') && let Some(end) = text[i..].find("}}") && !text[i..i + end].contains('\n') {
            out.push((i..i + end + 2, Token::Param));
            i += end + 2;
            continue;
        }
        match c {
            b'#' if boundary(i) => {
                let end = text[i..].find('\n').map_or(text.len(), |n| i + n);
                out.push((i..end, Token::Comment));
                i = end;
            }
            b'"' | b'\'' => {
                let mut j = i + 1;
                while j < b.len() && b[j] != c {
                    // Barra invertida: en shell solo escapa dentro de comillas dobles.
                    if b[j] == b'\\' && (c == b'"' || lang == Lang::Data) {
                        j += 1;
                    }
                    j += 1;
                }
                let end = (j + 1).min(b.len());
                // Evita cortar en mitad de un carácter multibyte tras un `\`.
                let end = (end..=b.len()).find(|&e| text.is_char_boundary(e)).unwrap_or(b.len());
                out.push((i..end, Token::String));
                i = end;
            }
            b'$' if lang == Lang::Shell && i + 1 < b.len() => {
                let mut j = i + 1;
                if b[j] == b'{' {
                    j = text[j..].find('}').map_or(b.len(), |n| j + n + 1);
                } else if b[j].is_ascii_alphabetic() || b[j] == b'_' {
                    while j < b.len() && (b[j].is_ascii_alphanumeric() || b[j] == b'_') {
                        j += 1;
                    }
                } else if matches!(b[j], b'?' | b'!' | b'@' | b'*' | b'#' | b'$' | b'0'..=b'9') {
                    j += 1;
                } else {
                    i += 1;
                    continue;
                }
                out.push((i..j, Token::Variable));
                i = j;
            }
            b'-' if lang == Lang::Shell && boundary(i) && b.get(i + 1).is_some_and(|n| n.is_ascii_alphabetic() || *n == b'-') => {
                let mut j = i + 1;
                while j < b.len() && !b[j].is_ascii_whitespace() && !matches!(b[j], b'=' | b';' | b'|' | b'&' | b'"' | b'\'') {
                    j += 1;
                }
                out.push((i..j, Token::Flag));
                i = j;
            }
            b'0'..=b'9' | b'-' if lang == Lang::Data && boundary(i) && (c != b'-' || b.get(i + 1).is_some_and(u8::is_ascii_digit)) => {
                let mut j = i + 1;
                while j < b.len() && (b[j].is_ascii_alphanumeric() || matches!(b[j], b'.' | b'_' | b'+' | b'-')) {
                    j += 1;
                }
                // `2024-01-01` o `1.5e3` son números/fechas; `3abc` es una palabra.
                let word = &text[i..j];
                if word.trim_start_matches('-').chars().all(|ch| ch.is_ascii_digit() || matches!(ch, '.' | '_' | 'e' | 'E' | '+' | '-' | ':')) {
                    out.push((i..j, Token::Number));
                }
                i = j;
            }
            b'a'..=b'z' | b'A'..=b'Z' | b'_' if boundary(i) => {
                let mut j = i + 1;
                while j < b.len() && (b[j].is_ascii_alphanumeric() || b[j] == b'_') {
                    j += 1;
                }
                let word = &text[i..j];
                let kw = match lang {
                    Lang::Shell => SHELL_KEYWORDS.contains(&word) && b.get(j).is_none_or(|n| !n.is_ascii_alphanumeric() && *n != b'-'),
                    _ => matches!(word, "true" | "false" | "null"),
                };
                if kw {
                    out.push((i..j, Token::Keyword));
                }
                i = j;
            }
            _ => i += text[i..].chars().next().map_or(1, char::len_utf8),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn toks(lang: Lang, text: &str) -> Vec<(&str, Token)> {
        highlight(lang, text).into_iter().map(|(r, t)| (&text[r], t)).collect()
    }

    #[test]
    fn lenguajes() {
        assert_eq!(lang_of("SH"), Lang::Shell);
        assert_eq!(lang_of("console"), Lang::Shell);
        assert_eq!(lang_of("toml"), Lang::Data);
        assert_eq!(lang_of("rust"), Lang::Plain);
        assert!(highlight(Lang::Plain, "fn main() {}").is_empty());
    }

    #[test]
    fn shell() {
        let t = toks(Lang::Shell, "if [ -f \"$HOME/x\" ]; then echo ${A:-b} $? # fin\nfi");
        assert_eq!(
            t,
            [
                ("if", Token::Keyword),
                ("-f", Token::Flag),
                ("\"$HOME/x\"", Token::String),
                ("then", Token::Keyword),
                ("${A:-b}", Token::Variable),
                ("$?", Token::Variable),
                ("# fin", Token::Comment),
                ("fi", Token::Keyword),
            ]
        );
    }

    #[test]
    fn shell_flags_params_y_comillas_simples() {
        let t = toks(Lang::Shell, "./deploy.sh --env {{env}} --version {{version|q}} 'a $b' foo-bar");
        assert_eq!(
            t,
            [("--env", Token::Flag), ("{{env}}", Token::Param), ("--version", Token::Flag), ("{{version|q}}", Token::Param), ("'a $b'", Token::String)]
        );
        // Una almohadilla en mitad de palabra no es un comentario; `in` dentro de `index` no es palabra clave.
        assert!(toks(Lang::Shell, "echo a#b index").is_empty());
    }

    #[test]
    fn datos() {
        let t = toks(Lang::Data, "name = \"x\" # c\nn = 42\nok = true\nd = 2024-01-01\nv = 3abc");
        assert_eq!(
            t,
            [
                ("\"x\"", Token::String),
                ("# c", Token::Comment),
                ("42", Token::Number),
                ("true", Token::Keyword),
                ("2024-01-01", Token::Number),
            ]
        );
        assert_eq!(toks(Lang::Data, "{\"a\": [1, -2.5, null]}"), [("\"a\"", Token::String), ("1", Token::Number), ("-2.5", Token::Number), ("null", Token::Keyword)]);
    }

    #[test]
    fn robusto_con_basura_y_unicode() {
        for s in ["\"sin cerrar", "'", "$", "${", "{{", "{{a", "-", "é\"ñ\\", "\"a\\é\"", "# ñ", "$é"] {
            for l in [Lang::Shell, Lang::Data] {
                let r = highlight(l, s);
                let mut prev = 0;
                for (rg, _) in r {
                    assert!(rg.start >= prev && rg.end <= s.len() && s.is_char_boundary(rg.start) && s.is_char_boundary(rg.end), "{s:?} {rg:?}");
                    prev = rg.end;
                }
            }
        }
    }
}
