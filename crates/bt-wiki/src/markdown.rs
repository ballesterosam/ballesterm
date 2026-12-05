//! Markdown → bloques simples para renderizar en `bt-ui`.

use std::ops::Range;

use pulldown_cmark::{Alignment, CodeBlockKind, Event, HeadingLevel, LinkType, Options, Parser, Tag, TagEnd};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    pub strike: bool,
}

/// Destino de un enlace: ruta o URL de un enlace markdown, o nombre de nota de un `[[wikilink]]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    pub target: String,
    pub wiki: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    pub text: String,
    pub style: Style,
    pub link: Option<Link>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
}

pub type Cell = Vec<Span>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Block {
    Heading { level: u8, spans: Vec<Span> },
    Paragraph(Vec<Span>),
    /// Elemento de lista: profundidad (0 = raíz), marcador (`None` = viñeta), estado de tarea
    /// (`Some(hecha)` si es `- [ ]`/`- [x]`) y contenido.
    ListItem { depth: u8, number: Option<u64>, task: Option<bool>, spans: Vec<Span> },
    /// `lang` es la info string completa (`sh confirm title="x"`); ver [`crate::exec::CodeInfo`].
    Code { lang: Option<String>, text: String },
    Quote(Vec<Span>),
    Table { aligns: Vec<Align>, head: Vec<Cell>, rows: Vec<Vec<Cell>> },
    Rule,
    /// `![alt](src)`: imagen propia (el texto anterior y posterior forman sus propios bloques).
    Image { src: String, alt: String },
}

/// Un bloque con su rango de bytes en el texto analizado (para llevar el cursor del editor al bloque).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Node {
    pub block: Block,
    pub range: Range<usize>,
}

pub fn parse(src: &str) -> Vec<Block> {
    parse_nodes(src).into_iter().map(|n| n.block).collect()
}

pub fn parse_nodes(src: &str) -> Vec<Node> {
    let mut out: Vec<Node> = Vec::new();
    let mut spans: Vec<Span> = Vec::new();
    let mut style = Style::default();
    let mut link: Option<Link> = None;
    // Pila de listas: siguiente número (None = viñetas).
    let mut lists: Vec<Option<u64>> = Vec::new();
    let mut item_number: Option<u64> = None;
    let mut item_task: Option<bool> = None;
    let mut in_item = false;
    let mut quote_depth = 0u32;
    let mut code: Option<(Option<String>, String)> = None;
    let mut table: Option<TableState> = None;
    let mut image: Option<(String, String)> = None;
    let mut start = 0usize;

    // Vuelca los spans acumulados como párrafo, elemento de lista o cita.
    macro_rules! flush {
        ($end:expr, $quote:expr) => {
            if !spans.is_empty() {
                let spans = std::mem::take(&mut spans);
                let block = if in_item {
                    Block::ListItem { depth: lists.len().saturating_sub(1) as u8, number: item_number, task: item_task, spans }
                } else if $quote {
                    Block::Quote(spans)
                } else {
                    Block::Paragraph(spans)
                };
                out.push(Node { block, range: start..$end });
            }
        };
    }

    let opts = Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS | Options::ENABLE_TABLES | Options::ENABLE_WIKILINKS;
    for (ev, range) in Parser::new_ext(src, opts).into_offset_iter() {
        match ev {
            Event::Start(Tag::Heading { .. }) => {
                start = range.start;
                spans.clear();
            }
            Event::End(TagEnd::Heading(level)) => {
                let level = match level {
                    HeadingLevel::H1 => 1,
                    HeadingLevel::H2 => 2,
                    HeadingLevel::H3 => 3,
                    HeadingLevel::H4 => 4,
                    HeadingLevel::H5 => 5,
                    HeadingLevel::H6 => 6,
                };
                out.push(Node { block: Block::Heading { level, spans: std::mem::take(&mut spans) }, range: start..range.end });
            }
            Event::Start(Tag::Paragraph) => start = range.start,
            Event::End(TagEnd::Paragraph) => flush!(range.end, quote_depth > 0),
            Event::Start(Tag::List(first)) => {
                flush!(range.start, quote_depth > 0);
                lists.push(first);
            }
            Event::End(TagEnd::List(_)) => {
                lists.pop();
                in_item = !lists.is_empty();
            }
            Event::Start(Tag::Item) => {
                flush!(range.start, quote_depth > 0);
                start = range.start;
                in_item = true;
                item_task = None;
                item_number = lists.last_mut().and_then(|n| {
                    n.as_mut().map(|v| {
                        let c = *v;
                        *v += 1;
                        c
                    })
                });
            }
            Event::End(TagEnd::Item) => flush!(range.end, quote_depth > 0),
            Event::Start(Tag::BlockQuote(_)) => quote_depth += 1,
            Event::End(TagEnd::BlockQuote(_)) => {
                flush!(range.end, true);
                quote_depth -= 1;
            }
            Event::Start(Tag::CodeBlock(kind)) => {
                start = range.start;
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
                    out.push(Node { block: Block::Code { lang, text }, range: start..range.end });
                }
            }
            Event::Start(Tag::Table(aligns)) => {
                start = range.start;
                table = Some(TableState {
                    aligns: aligns
                        .iter()
                        .map(|a| match a {
                            Alignment::Center => Align::Center,
                            Alignment::Right => Align::Right,
                            _ => Align::Left,
                        })
                        .collect(),
                    ..TableState::default()
                });
            }
            Event::End(TagEnd::Table) => {
                if let Some(t) = table.take() {
                    out.push(Node { block: Block::Table { aligns: t.aligns, head: t.head, rows: t.rows }, range: start..range.end });
                }
            }
            Event::Start(Tag::TableHead | Tag::TableRow) => {
                if let Some(t) = &mut table {
                    t.row.clear();
                }
            }
            Event::End(TagEnd::TableHead) => {
                if let Some(t) = &mut table {
                    t.head = std::mem::take(&mut t.row);
                }
            }
            Event::End(TagEnd::TableRow) => {
                if let Some(t) = &mut table {
                    let row = std::mem::take(&mut t.row);
                    t.rows.push(row);
                }
            }
            Event::Start(Tag::TableCell) => spans.clear(),
            Event::End(TagEnd::TableCell) => {
                if let Some(t) = &mut table {
                    t.row.push(std::mem::take(&mut spans));
                }
            }
            Event::Start(Tag::Image { dest_url, .. }) if code.is_none() && table.is_none() => {
                flush!(range.start, quote_depth > 0);
                image = Some((dest_url.to_string(), String::new()));
            }
            Event::End(TagEnd::Image) => {
                if let Some((src, alt)) = image.take() {
                    out.push(Node { block: Block::Image { src, alt }, range: range.clone() });
                    start = range.end;
                }
            }
            Event::Text(t) | Event::Code(t) if image.is_some() => {
                if let Some((_, alt)) = &mut image {
                    alt.push_str(&t);
                }
            }
            Event::Start(Tag::Strong) => style.bold = true,
            Event::End(TagEnd::Strong) => style.bold = false,
            Event::Start(Tag::Emphasis) => style.italic = true,
            Event::End(TagEnd::Emphasis) => style.italic = false,
            Event::Start(Tag::Strikethrough) => style.strike = true,
            Event::End(TagEnd::Strikethrough) => style.strike = false,
            Event::Start(Tag::Link { link_type, dest_url, .. }) => {
                link = Some(Link { target: dest_url.to_string(), wiki: matches!(link_type, LinkType::WikiLink { .. }) });
            }
            Event::End(TagEnd::Link) => link = None,
            Event::Text(t) => match &mut code {
                Some((_, buf)) => buf.push_str(&t),
                None => push(&mut spans, &t, style, link.as_ref()),
            },
            Event::Code(t) => push(&mut spans, &t, Style { code: true, ..style }, link.as_ref()),
            Event::SoftBreak => push(&mut spans, " ", style, link.as_ref()),
            Event::HardBreak => push(&mut spans, "\n", style, link.as_ref()),
            Event::TaskListMarker(done) => item_task = Some(done),
            Event::Rule => out.push(Node { block: Block::Rule, range }),
            _ => {}
        }
    }
    out
}

#[derive(Default)]
struct TableState {
    aligns: Vec<Align>,
    head: Vec<Cell>,
    rows: Vec<Vec<Cell>>,
    row: Vec<Cell>,
}

fn push(spans: &mut Vec<Span>, text: &str, style: Style, link: Option<&Link>) {
    match spans.last_mut() {
        Some(last) if last.style == style && last.link.as_ref() == link => last.text.push_str(text),
        _ => spans.push(Span { text: text.to_owned(), style, link: link.cloned() }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(t: &str) -> Span {
        Span { text: t.into(), style: Style::default(), link: None }
    }

    fn styled(t: &str, style: Style) -> Span {
        Span { text: t.into(), style, link: None }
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
                styled("clave", Style { bold: true, ..Default::default() }),
                plain(" y "),
                styled("cmd", Style { code: true, ..Default::default() }),
                plain("."),
            ])
        );
        assert_eq!(b[2], Block::ListItem { depth: 0, number: None, task: None, spans: vec![plain("uno")] });
        assert_eq!(b[3], Block::ListItem { depth: 0, number: None, task: None, spans: vec![plain("dos")] });
        assert_eq!(b[4], Block::ListItem { depth: 1, number: Some(1), task: None, spans: vec![plain("a")] });
        assert_eq!(b[5], Block::Code { lang: Some("sh".into()), text: "make deploy".into() });
        assert_eq!(b[6], Block::Quote(vec![plain("nota")]));
        assert_eq!(b[7], Block::Rule);
        assert_eq!(b.len(), 8);
    }

    #[test]
    fn tareas_estructuradas() {
        let b = parse("- [ ] pendiente\n- [x] hecha\n- normal\n");
        assert_eq!(b[0], Block::ListItem { depth: 0, number: None, task: Some(false), spans: vec![plain("pendiente")] });
        assert_eq!(b[1], Block::ListItem { depth: 0, number: None, task: Some(true), spans: vec![plain("hecha")] });
        assert_eq!(b[2], Block::ListItem { depth: 0, number: None, task: None, spans: vec![plain("normal")] });
    }

    #[test]
    fn enlaces_y_wikilinks() {
        let b = parse("Ver [guía](../guia.md#x), [[Otra nota]] y [[a/b|etiqueta]] ~~fuera~~.");
        let Block::Paragraph(s) = &b[0] else { panic!("{b:?}") };
        let link = |t: &str, target: &str, wiki| Span { text: t.into(), style: Style::default(), link: Some(Link { target: target.into(), wiki }) };
        assert_eq!(s[0], plain("Ver "));
        assert_eq!(s[1], link("guía", "../guia.md#x", false));
        assert_eq!(s[2], plain(", "));
        assert_eq!(s[3], link("Otra nota", "Otra nota", true));
        assert_eq!(s[4], plain(" y "));
        assert_eq!(s[5], link("etiqueta", "a/b", true));
        assert_eq!(s[7], styled("fuera", Style { strike: true, ..Default::default() }));
    }

    #[test]
    fn tablas() {
        let b = parse("| a | b |\n|:--|--:|\n| 1 | `2` |\n| 3 | 4 |\n\nfin");
        let Block::Table { aligns, head, rows } = &b[0] else { panic!("{b:?}") };
        assert_eq!(aligns, &[Align::Left, Align::Right]);
        assert_eq!(head, &[vec![plain("a")], vec![plain("b")]]);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0][1], vec![styled("2", Style { code: true, ..Default::default() })]);
        assert_eq!(rows[1], [vec![plain("3")], vec![plain("4")]]);
        assert_eq!(b[1], Block::Paragraph(vec![plain("fin")]));
    }

    #[test]
    fn rangos_de_origen() {
        let md = "# T\n\npárrafo\n\n```sh\nls\n```\n";
        let n = parse_nodes(md);
        assert_eq!(&md[n[0].range.clone()], "# T\n");
        assert_eq!(&md[n[1].range.clone()], "párrafo\n");
        assert_eq!(md[n[2].range.clone()].trim_end(), "```sh\nls\n```");
        let md = "- uno\n- dos\n";
        let n = parse_nodes(md);
        assert_eq!(&md[n[0].range.clone()], "- uno\n");
        assert_eq!(&md[n[1].range.clone()], "- dos\n");
    }

    #[test]
    fn images_are_blocks() {
        let b = parse("Antes ![captura **uno**](img/a%20b.png) después\n\n![](https://x.test/y.png)\n");
        assert_eq!(b[0], Block::Paragraph(vec![plain("Antes ")]));
        assert_eq!(b[1], Block::Image { src: "img/a%20b.png".into(), alt: "captura uno".into() });
        assert_eq!(b[2], Block::Paragraph(vec![plain(" después")]));
        assert_eq!(b[3], Block::Image { src: "https://x.test/y.png".into(), alt: String::new() });
    }
}
