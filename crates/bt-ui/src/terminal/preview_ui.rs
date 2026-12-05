//! Previsualización de rutas y apertura con ⌘+clic en el terminal (§3.8). La detección solo corre al
//! mover el ratón; la lectura del fichero, en el pool de fondo tras 350 ms. En reposo no hay trabajo.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use bt_i18n::t;
use gpui::{div, point, prelude::*, px, rgb, AnyElement, Bounds, Context, Pixels, SharedString, StyledText, Task};
use gpui::{Font, FontFeatures, FontStyle, FontWeight, HighlightStyle};

use super::{LinkHover, TerminalView};
use crate::preview::{self, Body, Kind, Preview, Span, Target};

/// Espera antes de mostrar el popover (§3.8).
const DELAY: Duration = Duration::from_millis(350);
const POPOVER_W: f32 = 560.;
const POPOVER_MAX_H: f32 = 380.;
const LINE_H: f32 = 17.;
/// Alto reservado a la miniatura de una imagen.
const THUMB_H: f32 = 160.;

#[derive(Default)]
pub(crate) struct PreviewState {
    /// Fila visible y span bajo el ratón.
    hover: Option<(usize, Span)>,
    /// Posición del ratón al empezar a esperar: ancla del popover.
    anchor: gpui::Point<Pixels>,
    /// Última celda examinada: sin cambio de celda no se vuelve a leer la fila.
    cell: Option<(usize, usize)>,
    data: Option<Arc<Preview>>,
    task: Option<Task<()>>,
}

impl TerminalView {
    /// Texto de la fila visible `row` (un `char` por celda; los espaciadores de anchura doble, en blanco).
    fn row_chars(&self, row: usize) -> Vec<char> {
        use bt_term::alacritty_terminal::grid::Dimensions;
        use bt_term::alacritty_terminal::index::Column;
        use bt_term::alacritty_terminal::term::cell::Flags;
        let display_offset = self.info.map_or(0, |i| i.display_offset);
        let term = self.session.term().lock();
        let line = super::grid::viewport_point(display_offset, row, 0).line;
        let grid_row = &term.grid()[line];
        (0..term.columns())
            .map(|c| {
                let cell = &grid_row[Column(c)];
                if cell.flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) { ' ' } else { cell.c }
            })
            .collect()
    }

    /// URL o ruta existente bajo la celda, para subrayarla con ⌘ y abrirla con ⌘+clic.
    pub(super) fn text_link_at(&self, row: usize, col: usize) -> Option<LinkHover> {
        let span = preview::target_at(&self.row_chars(row), col)?;
        match span.target {
            Target::Url(uri) => Some(LinkHover { row, c0: span.c0, c1: span.c1, uri, path: None }),
            Target::Path { raw, line, col: c } => {
                let path = preview::resolve(&raw, self.cwd_for_preview().as_deref())?;
                // Un `stat` por cambio de celda con ⌘ pulsado: barato y solo con el usuario moviendo el ratón.
                std::fs::metadata(&path).ok()?;
                Some(LinkHover { row, c0: span.c0, c1: span.c1, uri: String::new(), path: Some((path, line, c)) })
            }
        }
    }

    pub(super) fn clear_preview(&mut self, cx: &mut Context<Self>) {
        let shown = self.pv.data.is_some();
        if self.pv.hover.is_some() || shown || self.pv.cell.is_some() {
            self.pv = PreviewState::default();
            if shown {
                cx.notify();
            }
        }
    }

    /// Ratón sobre la rejilla: detecta una ruta y programa la lectura.
    pub(super) fn update_preview(&mut self, pos: gpui::Point<Pixels>, cmd: bool, cx: &mut Context<Self>) {
        // Con una app que usa el ratón (vim, htop) las rutas no son del terminal.
        if super::mouse::reporting(self.mouse_mode()) || self.selecting {
            return self.clear_preview(cx);
        }
        // El ratón sobre el propio popover lo mantiene abierto.
        if self.popover_bounds().is_some_and(|b| b.contains(&pos)) {
            return;
        }
        let Some((row, col, _)) = self.cell_at(pos) else { return self.clear_preview(cx) };
        if self.pv.cell == Some((row, col)) {
            return;
        }
        let span = preview::target_at(&self.row_chars(row), col);
        if span.as_ref().map(|s| (row, s)) == self.pv.hover.as_ref().map(|(r, s)| (*r, s)) {
            self.pv.cell = Some((row, col));
            return;
        }
        self.clear_preview(cx);
        self.pv.cell = Some((row, col));
        let Some(span) = span else { return };
        let Target::Path { raw, line, .. } = span.target.clone() else { return };
        let Some(path) = preview::resolve(&raw, self.cwd_for_preview().as_deref()) else { return };
        self.pv.hover = Some((row, span.clone()));
        self.pv.anchor = pos;
        let delay = if cmd { Duration::ZERO } else { DELAY };
        self.pv.task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let data = cx.background_executor().spawn(async move { preview::inspect(&path, line) }).await;
            let _ = this.update(cx, |v, cx| {
                // El ratón puede haberse ido mientras se leía.
                if v.pv.hover.as_ref().is_some_and(|(r, s)| *r == row && *s == span) {
                    v.pv.data = data.map(Arc::new);
                    cx.notify();
                }
            });
        }));
    }

    /// Abre con `editor.open_command`; vacío o con error, con la app por defecto de macOS.
    pub(super) fn open_path(&mut self, path: &Path, line: Option<u32>, col: Option<u32>, cx: &mut Context<Self>) {
        let template = self.settings.open_command.clone();
        if let Some(cmd) = preview::open_command(&template, path, line, col) {
            let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into());
            let cwd = self.cwd_for_preview();
            // Shell de login para que `code`, `subl`… estén en el PATH aunque la app salga del Dock.
            let spawned = std::thread::Builder::new().name("open-path".into()).spawn(move || {
                let mut c = std::process::Command::new(shell);
                c.args(["-l", "-c", &cmd]).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
                if let Some(d) = cwd {
                    c.current_dir(d);
                }
                let _ = c.status();
            });
            if spawned.is_ok() {
                return;
            }
        }
        cx.open_url(&format!("file://{}", path.to_string_lossy().replace(' ', "%20")));
    }

    fn popover_height(p: &Preview) -> f32 {
        let body = match &p.body {
            Body::Text { lines, .. } => (lines.len() as f32 * LINE_H).min(POPOVER_MAX_H - 64.) + 8.,
            Body::Dir { entries, more } => (entries.len() + usize::from(*more > 0)) as f32 * LINE_H + 8.,
            Body::Meta if p.kind == Kind::Image => THUMB_H + 12.,
            Body::Meta => 0.,
        };
        (64. + body).min(POPOVER_MAX_H)
    }

    /// Rectángulo del popover en coordenadas de ventana; `None` si no hay ninguno.
    pub(super) fn popover_bounds(&self) -> Option<Bounds<Pixels>> {
        let p = self.pv.data.as_ref()?;
        let l = self.layout?;
        let w = px(POPOVER_W).min(l.bounds.size.width - px(16.));
        let h = px(Self::popover_height(p));
        let a = self.pv.anchor;
        // Debajo de la fila; si no cabe, encima.
        let below = a.y + l.metrics.line_height;
        let y = if below + h > l.bounds.origin.y + l.bounds.size.height { (a.y - h - px(2.)).max(l.bounds.origin.y) } else { below };
        let x = a.x.min(l.bounds.origin.x + l.bounds.size.width - w - px(8.)).max(l.bounds.origin.x + px(8.));
        Some(Bounds::new(point(x, y), gpui::size(w, h)))
    }

    pub(super) fn preview_popover(&self, window: &mut gpui::Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.pv.data.clone()?;
        let b = self.popover_bounds()?;
        let l = self.layout?;
        let th = &self.theme;
        let (fg, muted, border) = (th.fg, th.muted, th.border);
        let kind: SharedString = match p.kind {
            Kind::Lang(n) => n.into(),
            Kind::Dir => t!("preview-dir").into(),
            Kind::Image => t!("preview-image").into(),
            Kind::Binary => t!("preview-binary").into(),
        };
        let mut meta = vec![kind.to_string()];
        if let Some(n) = p.total_lines {
            meta.push(t!("preview-lines", n = n.to_string()));
        }
        if !matches!(p.body, Body::Dir { .. }) {
            meta.push(preview::human_size(p.size));
        }
        if let Some(s) = p.age_secs {
            meta.push(bt_i18n::relative_time(s));
        }
        let mono = Font { family: self.settings.font_family.clone(), features: FontFeatures::disable_ligatures(), fallbacks: None, weight: FontWeight::NORMAL, style: FontStyle::Normal };
        let mut body = div().flex().flex_col().overflow_hidden().px_2().py_1().font(mono).text_size(px(12.)).line_height(px(LINE_H));
        match &p.body {
            Body::Text { lines, focus } => {
                // Con `:línea` se desplaza para dejar la línea resaltada hacia el centro.
                let skip = focus.map_or(0, |f| f.saturating_sub(((POPOVER_MAX_H - 64.) / LINE_H / 2.) as usize));
                for (i, line) in lines.iter().enumerate().skip(skip) {
                    let hl: Vec<(std::ops::Range<usize>, HighlightStyle)> = line.tokens.iter().map(|(r, t)| (r.clone(), crate::note::token_style(th, *t))).collect();
                    let text: SharedString = if line.text.is_empty() { " ".into() } else { line.text.clone().into() };
                    body = body.child(
                        div()
                            .flex()
                            .gap_2()
                            .h(px(LINE_H))
                            .flex_none()
                            .when(*focus == Some(i), |d| d.bg(rgb(th.surface_hover)))
                            .child(div().w(px(38.)).flex_none().text_right().text_color(rgb(if *focus == Some(i) { th.accent } else { muted })).child(line.no.to_string()))
                            .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_color(rgb(fg)).child(StyledText::new(text).with_highlights(hl))),
                    );
                }
            }
            Body::Dir { entries, more } => {
                for (name, is_dir) in entries {
                    body = body.child(div().h(px(LINE_H)).flex_none().truncate().text_color(rgb(if *is_dir { th.accent } else { fg })).child(if *is_dir { format!("{name}/") } else { name.clone() }));
                }
                if *more > 0 {
                    body = body.child(div().h(px(LINE_H)).text_color(rgb(muted)).child(t!("preview-more", n = more.to_string())));
                }
            }
            Body::Meta if p.kind == Kind::Image => {
                for dropped in crate::images::take_dropped(cx) {
                    let _ = window.drop_image(dropped);
                }
                let weak = cx.entity().downgrade();
                let waiter: std::rc::Rc<dyn Fn(&mut gpui::App)> = std::rc::Rc::new(move |cx| {
                    let _ = weak.update(cx, |_, cx| cx.notify());
                });
                let inner = match crate::images::lookup(cx, &p.path, 480, waiter) {
                    crate::images::Lookup::Ready(img, (w, h)) => {
                        let max_w = b.size.width - px(24.);
                        let scale = (f32::from(max_w) / w.max(1) as f32).min(THUMB_H / h.max(1) as f32).min(1.0);
                        gpui::img(gpui::ImageSource::Render(img)).w(px(w as f32 * scale)).h(px(h as f32 * scale)).into_any_element()
                    }
                    crate::images::Lookup::Loading => div().text_size(px(11.)).text_color(rgb(muted)).child(t!("note-image-loading")).into_any_element(),
                    crate::images::Lookup::Failed => div().into_any_element(),
                };
                body = body.h(px(THUMB_H + 12.)).items_start().child(inner);
            }
            Body::Meta => {}
        }
        Some(
            div()
                .absolute()
                .left(b.origin.x - l.bounds.origin.x)
                .top(b.origin.y - l.bounds.origin.y)
                .w(b.size.width)
                .h(b.size.height)
                .flex()
                .flex_col()
                .overflow_hidden()
                .rounded_md()
                .border_1()
                .border_color(rgb(border))
                .bg(rgb(th.surface))
                .shadow_lg()
                .text_color(rgb(fg))
                .child(
                    div()
                        .flex_none()
                        .px_2()
                        .pt_1()
                        .pb_1()
                        .border_b_1()
                        .border_color(rgb(border))
                        .child(div().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).truncate().child(p.name.clone()))
                        .child(div().text_size(px(11.)).text_color(rgb(muted)).truncate().child(meta.join(" · ")))
                        .child(div().text_size(px(11.)).text_color(rgb(muted)).truncate().child(p.dir.clone())),
                )
                .child(body)
                .into_any_element(),
        )
    }
}
