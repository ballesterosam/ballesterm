//! Markdown → bloques simples para renderizar en `bt-ui`.

use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    pub text: String,
    pub style: Style,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Block {
    Heading { level: u8, spans: Vec<Span> },
    Paragraph(Vec<Span>),
    /// Elemento de lista: profundidad (0 = raíz), marcador (`None` = viñeta) y contenido.
    ListItem { depth: u8, number: Option<u64>, spans: Vec<Span> },
    Code { lang: Option<String>, text: String },
    Quote(Vec<Span>),
    Rule,
}

pub fn parse(src: &str) -> Vec<Block> {
    let mut out = Vec::new();
    let mut spans: Vec<Span> = Vec::new();
    let mut style = Style::default();
    // Pila de listas: siguiente número (None = viñetas).
    let mut lists: Vec<Option<u64>> = Vec::new();
    let mut item_number: Option<u64> = None;
    let mut in_item = false;
    let mut quote_depth = 0u32;
    let mut code: Option<(Option<String>, String)> = None;

    let flush = |spans: &mut Vec<Span>, out: &mut Vec<Block>, lists: &Vec<Option<u64>>, in_item: bool, number: Option<u64>, quote: bool| {
        if spans.is_empty() {
            return;
        }
        let spans = std::mem::take(spans);
        out.push(if in_item {
            Block::ListItem { depth: lists.len().saturating_sub(1) as u8, number, spans }
        } else if quote {
            Block::Quote(spans)
        } else {
            Block::Paragraph(spans)
        });
    };

    for ev in Parser::new_ext(src, Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS) {
        match ev {
            Event::Start(Tag::Heading { .. }) => spans.clear(),
            Event::End(TagEnd::Heading(level)) => {
                let level = match level {
                    HeadingLevel::H1 => 1,
                    HeadingLevel::H2 => 2,
                    HeadingLevel::H3 => 3,
                    HeadingLevel::H4 => 4,
                    HeadingLevel::H5 => 5,
                    HeadingLevel::H6 => 6,
                };
                out.push(Block::Heading { level, spans: std::mem::take(&mut spans) });
            }
            Event::End(TagEnd::Paragraph) => flush(&mut spans, &mut out, &lists, in_item, item_number, quote_depth > 0),
            Event::Start(Tag::List(start)) => {
                flush(&mut spans, &mut out, &lists, in_item, item_number, quote_depth > 0);
                lists.push(start);
            }
            Event::End(TagEnd::List(_)) => {
                lists.pop();
                in_item = !lists.is_empty();
            }
            Event::Start(Tag::Item) => {
                flush(&mut spans, &mut out, &lists, in_item, item_number, quote_depth > 0);
                in_item = true;
                item_number = lists.last_mut().and_then(|n| n.as_mut().map(|v| { let c = *v; *v += 1; c }));
            }
            Event::End(TagEnd::Item) => flush(&mut spans, &mut out, &lists, in_item, item_number, quote_depth > 0),
            Event::Start(Tag::BlockQuote(_)) => quote_depth += 1,
            Event::End(TagEnd::BlockQuote(_)) => {
                flush(&mut spans, &mut out, &lists, in_item, item_number, true);
                quote_depth -= 1;
            }
            Event::Start(Tag::CodeBlock(kind)) => {
                let lang = match kind {
                    CodeBlockKind::Fenced(l) if !l.is_empty() => Some(l.to_string()),
                    _ => None,
                };
                code = Some((lang, String::new()));
            }
            Event::End(TagEnd::CodeBlock) => {
                if let Some((lang, mut text)) = code.take() {
                    if text.ends_with('\n') {
                        text.pop();
                    }
                    out.push(Block::Code { lang, text });
                }
            }
            Event::Start(Tag::Strong) => style.bold = true,
            Event::End(TagEnd::Strong) => style.bold = false,
            Event::Start(Tag::Emphasis) => style.italic = true,
            Event::End(TagEnd::Emphasis) => style.italic = false,
            Event::Text(t) => match &mut code {
                Some((_, buf)) => buf.push_str(&t),
                None => push(&mut spans, &t, style),
            },
            Event::Code(t) => push(&mut spans, &t, Style { code: true, ..style }),
            Event::SoftBreak => push(&mut spans, " ", style),
            Event::HardBreak => push(&mut spans, "\n", style),
            Event::TaskListMarker(done) => push(&mut spans, if done { "☑ " } else { "☐ " }, style),
            Event::Rule => out.push(Block::Rule),
            _ => {}
        }
    }
    out
}

fn push(spans: &mut Vec<Span>, text: &str, style: Style) {
    match spans.last_mut() {
        Some(last) if last.style == style => last.text.push_str(text),
        _ => spans.push(Span { text: text.to_owned(), style }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(t: &str) -> Span {
        Span { text: t.into(), style: Style::default() }
    }

    #[test]
    fn blocks() {
        let md = "# Desplegar\n\nPasos **clave** y `cmd`.\n\n- uno\n- dos\n  1. a\n\n```sh\nmake deploy\n```\n\n> nota\n\n---\n";
        let b = parse(md);
        assert_eq!(b[0], Block::Heading { level: 1, spans: vec![plain("Desplegar")] });
        assert_eq!(
            b[1],
            Block::Paragraph(vec![
                plain("Pasos "),
                Span { text: "clave".into(), style: Style { bold: true, ..Default::default() } },
                plain(" y "),
                Span { text: "cmd".into(), style: Style { code: true, ..Default::default() } },
                plain("."),
            ])
        );
        assert_eq!(b[2], Block::ListItem { depth: 0, number: None, spans: vec![plain("uno")] });
        assert_eq!(b[3], Block::ListItem { depth: 0, number: None, spans: vec![plain("dos")] });
        assert_eq!(b[4], Block::ListItem { depth: 1, number: Some(1), spans: vec![plain("a")] });
        assert_eq!(b[5], Block::Code { lang: Some("sh".into()), text: "make deploy".into() });
        assert_eq!(b[6], Block::Quote(vec![plain("nota")]));
        assert_eq!(b[7], Block::Rule);
        assert_eq!(b.len(), 8);
    }
}
