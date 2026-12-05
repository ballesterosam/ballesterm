//! Edición de notas (§3.7): resaltado markdown línea a línea y ayudas de edición (continuar
//! listas con `⏎`, sangrar con `Tab`). Lógica pura, sin GPUI.

use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Md {
    /// Línea del frontmatter (`---`, `title: …`).
    Meta,
    Heading,
    /// Línea de la valla ```` ``` ```` (apertura y cierre).
    Fence,
    /// Contenido de un bloque de código.
    Code,
    Quote,
    Rule,
    /// `-`, `*`, `+`, `1.` y `[ ]`/`[x]` al principio de un elemento de lista.
    ListMarker,
    InlineCode,
    /// `[texto](destino)` y `[[wikilink]]`.
    Link,
    /// `{{parámetro}}` (dentro de bloques de código).
    Param,
}

/// Rangos (en bytes, ordenados y sin solapes) de cada tipo de texto. Una sola pasada por líneas.
pub fn markdown_runs(text: &str) -> Vec<(Range<usize>, Md)> {
    let mut out = Vec::new();
    let mut pos = 0;
    let mut fence: Option<(char, usize)> = None;
    let mut front = text.starts_with("---\n") || text.starts_with("---\r\n") || text == "---";
    for (n, raw) in text.split('\n').enumerate() {
        let (start, end) = (pos, pos + raw.len());
        pos = end + 1;
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        let trimmed = line.trim_start();
        if front {
            out.push((start..end, Md::Meta));
            // El cierre del frontmatter termina esa zona (la primera línea es la apertura).
            if n > 0 && (line == "---" || line == "...") {
                front = false;
            }
            continue;
        }
        if let Some((ch, len)) = fence {
            let run = trimmed.chars().take_while(|c| *c == ch).count();
            if run >= len && trimmed[run..].trim().is_empty() {
                out.push((start..end, Md::Fence));
                fence = None;
            } else {
                code_line(&mut out, raw, start);
            }
            continue;
        }
        if let Some(ch) = trimmed.chars().next().filter(|c| matches!(c, '`' | '~')) {
            let run = trimmed.chars().take_while(|c| *c == ch).count();
            if run >= 3 {
                fence = Some((ch, run));
                out.push((start..end, Md::Fence));
                continue;
            }
        }
        let hashes = trimmed.chars().take_while(|c| *c == '#').count();
        if (1..=6).contains(&hashes) && trimmed[hashes..].starts_with([' ', '\t']) {
            out.push((start..end, Md::Heading));
        } else if trimmed.starts_with('>') {
            out.push((start..end, Md::Quote));
        } else if is_rule(trimmed) {
            out.push((start..end, Md::Rule));
        } else {
            let indent = line.len() - trimmed.len();
            let marker = list_marker_len(trimmed);
            if marker > 0 {
                out.push((start + indent..start + indent + marker, Md::ListMarker));
            }
            inline(&mut out, raw, start, indent + marker);
        }
    }
    out
}

fn is_rule(t: &str) -> bool {
    let t = t.trim_end();
    t.len() >= 3 && ["-", "*", "_"].iter().any(|c| t.chars().all(|x| c.starts_with(x) || x == ' ') && t.matches(c).count() >= 3)
}

/// Longitud del marcador de lista al principio de `t` (sin sangría), incluido el espacio posterior
/// y la casilla de tarea; 0 si no es un elemento de lista.
pub fn list_marker_len(t: &str) -> usize {
    let b = t.as_bytes();
    let mut i = 0;
    if matches!(b.first(), Some(b'-' | b'*' | b'+')) {
        i = 1;
    } else {
        while b.get(i).is_some_and(u8::is_ascii_digit) {
            i += 1;
        }
        if i == 0 || i > 9 || !matches!(b.get(i), Some(b'.' | b')')) {
            return 0;
        }
        i += 1;
    }
    if !matches!(b.get(i), Some(b' ' | b'\t')) {
        return 0;
    }
    i += 1;
    // Casilla de tarea.
    if t[i..].starts_with("[ ] ") || t[i..].starts_with("[x] ") || t[i..].starts_with("[X] ") {
        i += 4;
    }
    i
}

fn code_line(out: &mut Vec<(Range<usize>, Md)>, raw: &str, start: usize) {
    let mut at = 0;
    while let Some(i) = raw[at..].find("{{") {
        let Some(j) = raw[at + i..].find("}}") else { break };
        if at + i > at {
            out.push((start + at..start + at + i, Md::Code));
        }
        out.push((start + at + i..start + at + i + j + 2, Md::Param));
        at += i + j + 2;
    }
    if at < raw.len() {
        out.push((start + at..start + raw.len(), Md::Code));
    }
}

/// Código en línea y enlaces dentro de una línea de texto (desde `from`, ya pasado el marcador).
fn inline(out: &mut Vec<(Range<usize>, Md)>, raw: &str, start: usize, from: usize) {
    let b = raw.as_bytes();
    let mut i = from;
    while i < b.len() {
        match b[i] {
            b'`' => {
                if let Some(j) = raw[i + 1..].find('`') {
                    out.push((start + i..start + i + j + 2, Md::InlineCode));
                    i += j + 2;
                    continue;
                }
            }
            b'[' => {
                // `[[wikilink]]` o `[texto](destino)`.
                if raw[i..].starts_with("[[") {
                    if let Some(j) = raw[i + 2..].find("]]") {
                        out.push((start + i..start + i + j + 4, Md::Link));
                        i += j + 4;
                        continue;
                    }
                } else if let Some(j) = raw[i + 1..].find("](")
                    && let Some(k) = raw[i + 1 + j + 2..].find(')')
                {
                    let len = 1 + j + 2 + k + 1;
                    out.push((start + i..start + i + len, Md::Link));
                    i += len;
                    continue;
                }
            }
            _ => {}
        }
        i += raw[i..].chars().next().map_or(1, char::len_utf8);
    }
}

/// Un cambio de texto: sustituir `range` por `insert` y dejar el cursor en `cursor`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit {
    pub range: Range<usize>,
    pub insert: String,
    pub cursor: usize,
}

fn line_bounds(text: &str, pos: usize) -> Range<usize> {
    let s = text[..pos].rfind('\n').map_or(0, |i| i + 1);
    let e = text[pos..].find('\n').map_or(text.len(), |i| pos + i);
    s..e
}

/// `⏎` con el cursor en `cursor`: continúa la lista (mismo marcador, siguiente número y tarea sin
/// marcar), o sale de ella si el elemento está vacío. `None` = salto de línea normal con la misma
/// sangría... que también se devuelve para respetar la sangría de la línea anterior.
pub fn enter(text: &str, cursor: usize) -> Edit {
    let line = line_bounds(text, cursor);
    let before = &text[line.start..cursor];
    let full = &text[line.clone()];
    let indent_len = full.len() - full.trim_start_matches([' ', '\t']).len();
    let (indent, rest) = full.split_at(indent_len);
    let marker_len = list_marker_len(rest);
    // Solo se continúa la lista si el cursor está después del marcador.
    if marker_len > 0 && before.len() >= indent_len + marker_len {
        let marker = &rest[..marker_len];
        let content = rest[marker_len..].trim();
        if content.is_empty() {
            // Elemento vacío: se quita el marcador y se sale de la lista.
            return Edit { range: line.clone(), insert: String::new(), cursor: line.start };
        }
        let next = next_marker(marker);
        let insert = format!("\n{indent}{next}");
        let cursor_after = cursor + insert.len();
        return Edit { range: cursor..cursor, insert, cursor: cursor_after };
    }
    let insert = format!("\n{indent}");
    let cursor_after = cursor + insert.len();
    Edit { range: cursor..cursor, insert, cursor: cursor_after }
}

fn next_marker(marker: &str) -> String {
    let (num_end, delim) = {
        let digits = marker.chars().take_while(char::is_ascii_digit).count();
        (digits, marker[digits..].chars().next())
    };
    if num_end > 0 {
        let n: u64 = marker[..num_end].parse().unwrap_or(0);
        let task = if marker.contains('[') { "[ ] " } else { "" };
        return format!("{}{} {task}", n + 1, delim.unwrap_or('.'));
    }
    let bullet = &marker[..1];
    if marker.contains('[') { format!("{bullet} [ ] ") } else { format!("{bullet} ") }
}

/// `Tab`: sangra 2 espacios las líneas de la selección (o la del cursor si es un elemento de
/// lista); fuera de una lista, sin selección multilínea, inserta 2 espacios en el cursor.
pub fn indent(text: &str, sel: Range<usize>) -> Edit {
    let (first, last) = (line_bounds(text, sel.start), line_bounds(text, sel.end));
    let multi = first.start != last.start;
    let in_list = list_marker_len(text[first.clone()].trim_start()) > 0;
    if !multi && !in_list {
        return Edit { range: sel.clone(), insert: "  ".into(), cursor: sel.start + 2 };
    }
    let block = first.start..last.end;
    let body: String = text[block.clone()].split('\n').map(|l| format!("  {l}")).collect::<Vec<_>>().join("\n");
    // El final de la selección se desplaza 2 por cada línea sangrada.
    let cursor = sel.end + body.len() - (block.end - block.start);
    Edit { range: block, insert: body, cursor }
}

/// `⇧Tab`: quita hasta 2 espacios (o un tabulador) de la sangría de las líneas de la selección.
pub fn dedent(text: &str, sel: Range<usize>) -> Option<Edit> {
    let (first, last) = (line_bounds(text, sel.start), line_bounds(text, sel.end));
    let block = first.start..last.end;
    let mut removed = 0;
    let body: Vec<String> = text[block.clone()]
        .split('\n')
        .map(|l| {
            let n = if l.starts_with('\t') { 1 } else { l.chars().take(2).take_while(|c| *c == ' ').count() };
            removed += n;
            l[n..].to_owned()
        })
        .collect();
    if removed == 0 {
        return None;
    }
    let cursor = sel.end.saturating_sub(removed).max(first.start);
    Some(Edit { range: block, insert: body.join("\n"), cursor })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn runs(t: &str) -> Vec<(&str, Md)> {
        markdown_runs(t).into_iter().map(|(r, m)| (&t[r], m)).collect()
    }

    #[test]
    fn resaltado_por_lineas() {
        let t = "---\ntitle: x\n---\n# Título\n\n- [ ] Tarea con `código` y [l](u.md)\n> cita\n\n```sh\necho {{x}} hola\n```\n---\n";
        assert_eq!(
            runs(t),
            [
                ("---", Md::Meta),
                ("title: x", Md::Meta),
                ("---", Md::Meta),
                ("# Título", Md::Heading),
                ("- [ ] ", Md::ListMarker),
                ("`código`", Md::InlineCode),
                ("[l](u.md)", Md::Link),
                ("> cita", Md::Quote),
                ("```sh", Md::Fence),
                ("echo ", Md::Code),
                ("{{x}}", Md::Param),
                (" hola", Md::Code),
                ("```", Md::Fence),
                ("---", Md::Rule),
            ]
        );
    }

    #[test]
    fn rangos_validos_con_basura() {
        for t in ["", "\n", "---", "```", "[[", "[a](", "`", "{{", "# ", "1.", "- [", "é`ñ`[[ü]]", "~~~\nx", "```\n{{a\n```"] {
            let mut prev = 0;
            for (r, _) in markdown_runs(t) {
                assert!(r.start >= prev && r.end <= t.len() && t.is_char_boundary(r.start) && t.is_char_boundary(r.end), "{t:?} {r:?}");
                prev = r.end;
            }
        }
    }

    #[test]
    fn wikilinks_y_codigo_sin_cerrar() {
        assert_eq!(runs("ver [[Otra nota]] y `sin cerrar"), [("[[Otra nota]]", Md::Link)]);
    }

    #[test]
    fn marcadores() {
        assert_eq!(list_marker_len("- a"), 2);
        assert_eq!(list_marker_len("12. a"), 4);
        assert_eq!(list_marker_len("1) a"), 3);
        assert_eq!(list_marker_len("- [x] a"), 6);
        assert_eq!(list_marker_len("-a"), 0);
        assert_eq!(list_marker_len("1234567890. a"), 0);
        assert_eq!(list_marker_len("texto"), 0);
    }

    fn apply(t: &str, e: &Edit) -> (String, usize) {
        let mut s = t.to_owned();
        s.replace_range(e.range.clone(), &e.insert);
        (s, e.cursor)
    }

    #[test]
    fn enter_continua_listas() {
        let t = "- uno";
        let (s, c) = apply(t, &enter(t, t.len()));
        assert_eq!((s.as_str(), c), ("- uno\n- ", 8));
        let t = "  3. tres";
        assert_eq!(apply(t, &enter(t, t.len())).0, "  3. tres\n  4. ");
        let t = "- [x] hecha";
        assert_eq!(apply(t, &enter(t, t.len())).0, "- [x] hecha\n- [ ] ");
        // En mitad del texto, parte la línea.
        let t = "- ab";
        assert_eq!(apply(t, &enter(t, 3)).0, "- a\n- b");
    }

    #[test]
    fn enter_sale_de_la_lista_y_conserva_sangria() {
        let t = "- uno\n- ";
        let (s, c) = apply(t, &enter(t, t.len()));
        assert_eq!((s.as_str(), c), ("- uno\n", 6));
        let t = "    código";
        assert_eq!(apply(t, &enter(t, t.len())).0, "    código\n    ");
        // Con el cursor antes del marcador no se continúa.
        let t = "- a";
        assert_eq!(apply(t, &enter(t, 0)).0, "\n- a");
        assert_eq!(apply("", &enter("", 0)).0, "\n");
    }

    #[test]
    fn sangrar_y_desangrar() {
        let t = "- a\n- b";
        assert_eq!(apply(t, &indent(t, 1..1)).0, "  - a\n- b");
        assert_eq!(apply(t, &indent(t, 0..t.len())).0, "  - a\n  - b");
        assert_eq!(apply("texto", &indent("texto", 5..5)), ("texto  ".into(), 7));
        let t = "    - a\n  - b";
        assert_eq!(apply(t, &dedent(t, 0..t.len()).unwrap()).0, "  - a\n- b");
        assert!(dedent("sin sangría", 0..0).is_none());
    }
}
