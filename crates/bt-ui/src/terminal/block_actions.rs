//! Acciones de bloque sobre `TerminalView`: selección, copiar, re-ejecutar, plegar, limpiar y la
//! rama git (§3.3). La lógica pura está en `blocks.rs`.

use bt_term::alacritty_terminal::grid::{Dimensions, Scroll};
use bt_term::alacritty_terminal::term::TermMode;
use bt_term::{Block, BlockId, MarkKind, ShellMark, ShellState};
use gpui::{ClipboardItem, Context, Window};

use super::blocks;
use super::{
    BlockCopyBoth, BlockCopyCommand, BlockCopyOutput, BlockNext, BlockPrev, BlockRerun, BlockShare, BlockToggleFold, ClearPanel,
    TerminalEvent, TerminalView,
};

/// Línea absoluta mayor que cualquier otra: `text_between` la recorta al final de la rejilla.
const TO_END: u64 = u64::MAX / 4;

impl TerminalView {
    /// Un cambio de prompt dispara la lectura de la rama git del cwd, fuera del hilo de UI.
    pub(super) fn on_shell_mark(&mut self, mark: ShellMark, cx: &mut Context<Self>) {
        if !matches!(mark.kind, MarkKind::PromptStart) {
            return;
        }
        let Some((id, dir)) = self.session.with_blocks(|s| s.last().filter(|b| b.output_start.is_none()).map(|b| (b.id, b.cwd.clone()))) else {
            return;
        };
        if dir.as_os_str().is_empty() {
            return;
        }
        cx.spawn(async move |this, cx| {
            let branch = cx.background_executor().spawn(async move { bt_shell::git::head_branch(&dir) }).await;
            let _ = this.update(cx, |v, cx| {
                v.session.with_blocks(|s| {
                    if let Some(b) = s.blocks_mut().iter_mut().find(|b| b.id == id) {
                        b.git_branch = branch.clone();
                    }
                });
                if v.git_branch != branch {
                    v.git_branch = branch;
                    cx.emit(TerminalEvent::TitleChanged);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Bloque seleccionado o, si no hay, el último ya ejecutado.
    fn target_block(&self) -> Option<Block> {
        self.session.with_blocks(|s| {
            match self.selected_block.and_then(|id| s.blocks().iter().find(|b| b.id == id)) {
                Some(b) => Some(b.clone()),
                None => s.blocks().iter().rev().find(|b| b.output_start.is_some()).cloned(),
            }
        })
    }

    fn output_of(&self, b: &Block) -> String {
        let Some(o) = b.output_start else { return String::new() };
        self.session.text_between(o, b.end.unwrap_or(TO_END)).unwrap_or_default()
    }

    pub(super) fn select_block(&mut self, id: Option<BlockId>, cx: &mut Context<Self>) {
        self.selected_block = id;
        if let Some(id) = id {
            self.reveal_block(id);
        }
        cx.notify();
    }

    fn step_block(&mut self, dir: i32, cx: &mut Context<Self>) {
        let next = self.session.with_blocks(|s| blocks::step_selection(s.blocks(), self.selected_block, dir));
        self.select_block(next, cx);
    }

    /// Desplaza el viewport para que la cabecera del bloque quede visible.
    fn reveal_block(&mut self, id: BlockId) {
        let Some(start) = self.session.with_blocks(|s| s.blocks().iter().find(|b| b.id == id).map(|b| b.prompt_start)) else { return };
        let (scrolled, history) = self.session.scroll_info();
        let mut term = self.session.term().lock();
        let rows = term.screen_lines() as i32;
        let cur = term.grid().display_offset();
        let header = blocks::row_of(start, scrolled, cur);
        if header < 0 || header >= rows {
            let want = (scrolled as i64 - start as i64).clamp(0, history as i64) as usize;
            term.scroll_display(Scroll::Delta(want as i32 - cur as i32));
            self.scroll_px = 0.;
        }
    }

    pub(super) fn block_prev(&mut self, _: &BlockPrev, _: &mut Window, cx: &mut Context<Self>) {
        self.step_block(-1, cx);
    }

    pub(super) fn block_next(&mut self, _: &BlockNext, _: &mut Window, cx: &mut Context<Self>) {
        self.step_block(1, cx);
    }

    pub(super) fn block_copy_output(&mut self, _: &BlockCopyOutput, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(b) = self.target_block() {
            cx.write_to_clipboard(ClipboardItem::new_string(self.output_of(&b)));
        }
    }

    pub(super) fn block_copy_command(&mut self, _: &BlockCopyCommand, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(b) = self.target_block() {
            cx.write_to_clipboard(ClipboardItem::new_string(b.command));
        }
    }

    pub(super) fn block_copy_both(&mut self, _: &BlockCopyBoth, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(b) = self.target_block() {
            let text = format!("$ {}\n{}", b.command, self.output_of(&b));
            cx.write_to_clipboard(ClipboardItem::new_string(text.trim_end().to_owned()));
        }
    }

    pub(super) fn block_share(&mut self, _: &BlockShare, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(b) = self.target_block() {
            cx.write_to_clipboard(ClipboardItem::new_string(blocks::markdown(&b.command, &self.output_of(&b))));
        }
    }

    /// Vuelve a escribir el comando en el prompt (solo si el shell espera entrada).
    pub(super) fn block_rerun(&mut self, _: &BlockRerun, _: &mut Window, cx: &mut Context<Self>) {
        let Some(b) = self.target_block() else { return };
        if b.command.is_empty() || !matches!(self.session.with_blocks(|s| s.state()), ShellState::Prompt { .. }) {
            return;
        }
        let bracketed = self.session.term().lock().mode().contains(TermMode::BRACKETED_PASTE);
        let mut bytes = vec![0x15]; // ⌃U: borra lo que hubiera escrito
        if bracketed && b.command.contains('\n') {
            bytes.extend_from_slice(b"\x1b[200~");
            bytes.extend_from_slice(b.command.as_bytes());
            bytes.extend_from_slice(b"\x1b[201~");
        } else {
            bytes.extend_from_slice(b.command.replace('\n', "\r").as_bytes());
        }
        bytes.push(b'\r');
        self.write_input(&bytes, cx);
    }

    pub(super) fn block_toggle_fold(&mut self, _: &BlockToggleFold, _: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.target_block().map(|b| b.id) else { return };
        self.session.with_blocks(|s| {
            if let Some(b) = s.blocks_mut().iter_mut().find(|b| b.id == id) {
                b.collapsed = !b.collapsed;
            }
        });
        cx.notify();
    }

    /// ⌘⇧⌫: borra los bloques y el historial del panel.
    pub(super) fn clear_panel(&mut self, _: &ClearPanel, _: &mut Window, cx: &mut Context<Self>) {
        self.session.clear_history();
        self.selected_block = None;
        self.scroll_px = 0.;
        self.force_full = true;
        cx.notify();
    }

    /// Rama git del cwd actual (para el subtítulo de la pestaña).
    pub fn git_branch(&self) -> Option<&str> {
        self.git_branch.as_deref()
    }
}
