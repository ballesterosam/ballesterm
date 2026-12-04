//! Vista de lectura de markdown (versión mínima de la fase 0).

use bt_wiki::markdown::{parse, Block, Span};
use gpui::{
    div, prelude::*, px, rgb, Context, FontStyle, FontWeight, HighlightStyle, Hsla, SharedString, StyledText,
    Window,
};

use crate::theme;

pub struct MarkdownView {
    blocks: Vec<Block>,
}

impl MarkdownView {
    pub fn new(src: &str) -> Self {
        Self { blocks: parse(src) }
    }
}

fn styled(spans: &[Span], code_bg: u32) -> StyledText {
    let mut text = String::new();
    let mut hl = Vec::new();
    for s in spans {
        let start = text.len();
        text.push_str(&s.text);
        let st = s.style;
        if st.bold || st.italic || st.code {
            hl.push((
                start..text.len(),
                HighlightStyle {
                    font_weight: st.bold.then_some(FontWeight::BOLD),
                    font_style: st.italic.then_some(FontStyle::Italic),
                    background_color: st.code.then(|| Hsla::from(rgb(code_bg))),
                    color: st.code.then(|| Hsla::from(rgb(0xfab387))),
                    ..Default::default()
                },
            ));
        }
    }
    StyledText::new(SharedString::from(text)).with_highlights(hl)
}

impl Render for MarkdownView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let th = theme::current(cx);
        div()
            .id("markdown")
            .size_full()
            .overflow_y_scroll()
            .p_4()
            .flex()
            .flex_col()
            .gap_2()
            .text_color(rgb(th.fg))
            .text_size(px(14.))
            .children(self.blocks.iter().map(|b| match b {
                Block::Heading { level, spans } => div()
                    .mt_2()
                    .font_weight(FontWeight::BOLD)
                    .text_size(px(match level { 1 => 22., 2 => 18., _ => 15. }))
                    .child(styled(spans, th.code_bg))
                    .into_any_element(),
                Block::Paragraph(spans) => div().child(styled(spans, th.code_bg)).into_any_element(),
                Block::ListItem { depth, number, spans } => div()
                    .flex()
                    .gap_2()
                    .pl(px(12. + *depth as f32 * 16.))
                    .child(div().text_color(rgb(th.muted)).child(match number {
                        Some(n) => format!("{n}."),
                        None => "•".into(),
                    }))
                    .child(styled(spans, th.code_bg))
                    .into_any_element(),
                Block::Code { text, .. } => div()
                    .p_2()
                    .rounded_md()
                    .bg(rgb(th.code_bg))
                    .font_family("Menlo")
                    .text_size(px(13.))
                    .child(text.clone())
                    .into_any_element(),
                Block::Quote(spans) => div()
                    .pl_3()
                    .border_l_2()
                    .border_color(rgb(th.accent))
                    .text_color(rgb(th.muted))
                    .child(styled(spans, th.code_bg))
                    .into_any_element(),
                Block::Rule => div().h(px(1.)).bg(rgb(th.border)).into_any_element(),
            }))
    }
}
