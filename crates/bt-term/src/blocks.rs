//! Modelo de bloques (§6.6): metadatos por comando a partir de las marcas OSC 133/633/7.
//!
//! Solo se guardan líneas absolutas y metadatos, nunca copias de la salida. Una línea absoluta
//! (`AbsLine`) es `Grid::total_scrolled() + línea de la rejilla`: estable aunque el contenido
//! suba al historial; se convierte a fila visible al pintar.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use crate::prescan::MarkKind;

pub type AbsLine = u64;
pub type BlockId = u64;

/// Tope de bloques por panel (§6.6).
pub const MAX_BLOCKS: usize = 10_000;

#[derive(Clone, Debug)]
pub struct Block {
    pub id: BlockId,
    /// 133;A
    pub prompt_start: AbsLine,
    /// 133;B
    pub input_start: Option<AbsLine>,
    /// 133;C
    pub output_start: Option<AbsLine>,
    /// 133;D
    pub end: Option<AbsLine>,
    /// Texto del comando (633;E).
    pub command: String,
    pub cwd: PathBuf,
    /// Se rellena fuera del reactor (lectura de `.git/HEAD` en segundo plano).
    pub git_branch: Option<String>,
    pub started_at: Option<Instant>,
    pub duration: Option<Duration>,
    pub exit_code: Option<i32>,
    pub collapsed: bool,
}

impl Block {
    fn new(id: BlockId, prompt_start: AbsLine, cwd: PathBuf) -> Self {
        Self {
            id,
            prompt_start,
            input_start: None,
            output_start: None,
            end: None,
            command: String::new(),
            cwd,
            git_branch: None,
            started_at: None,
            duration: None,
            exit_code: None,
            collapsed: false,
        }
    }

    pub fn is_running(&self) -> bool {
        self.output_start.is_some() && self.end.is_none()
    }

    pub fn is_failed(&self) -> bool {
        self.exit_code.is_some_and(|c| c != 0)
    }
}

/// Dónde está el shell ahora mismo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShellState {
    /// Sin marcas todavía (sin integración o aún no hay prompt).
    Unknown,
    /// Esperando entrada: entre 133;A y 133;C (con 133;B el editor puede mostrarse).
    Prompt { input_ready: bool },
    /// Un comando se está ejecutando (entre 133;C y 133;D).
    Running,
}

pub struct BlockStore {
    blocks: VecDeque<Block>,
    next_id: BlockId,
    cwd: PathBuf,
    aliases: Vec<String>,
    max: usize,
    /// Se incrementa en cada cambio (la UI lo usa para invalidar cachés).
    revision: u64,
}

impl BlockStore {
    pub fn new(max: usize) -> Self {
        Self {
            blocks: VecDeque::new(),
            next_id: 1,
            cwd: PathBuf::new(),
            aliases: Vec::new(),
            max: max.clamp(1, MAX_BLOCKS),
            revision: 0,
        }
    }

    pub fn blocks(&self) -> &VecDeque<Block> {
        &self.blocks
    }
    pub fn blocks_mut(&mut self) -> &mut VecDeque<Block> {
        self.revision += 1;
        &mut self.blocks
    }
    pub fn last(&self) -> Option<&Block> {
        self.blocks.back()
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
    /// Directorio de trabajo vigente (OSC 7).
    pub fn cwd(&self) -> &std::path::Path {
        &self.cwd
    }
    /// Alias, funciones y builtins del shell (633;P;Aliases).
    pub fn aliases(&self) -> &[String] {
        &self.aliases
    }
    /// Tras un reajuste de líneas (cambio de ancho) las posiciones guardadas ya no valen: se
    /// descartan los bloques, salvo el abierto (prompt o comando en curso), que mantiene el estado.
    pub fn invalidate(&mut self) {
        let keep = self.blocks.pop_back().filter(|b| b.end.is_none());
        self.blocks.clear();
        self.blocks.extend(keep);
        self.revision += 1;
    }

    pub fn clear(&mut self) {
        self.blocks.clear();
        self.revision += 1;
    }

    pub fn state(&self) -> ShellState {
        match self.blocks.back() {
            None => ShellState::Unknown,
            Some(b) if b.is_running() => ShellState::Running,
            Some(b) if b.output_start.is_none() => ShellState::Prompt { input_ready: b.input_start.is_some() },
            // Último bloque terminado y aún sin prompt nuevo.
            Some(_) => ShellState::Unknown,
        }
    }

    /// Aplica una marca. `line` es la posición absoluta del cursor, `oldest` la línea absoluta más
    /// antigua que todavía existe (inicio del historial).
    pub fn on_mark(&mut self, kind: &MarkKind, line: AbsLine, now: Instant, oldest: AbsLine) {
        self.revision += 1;
        match kind {
            MarkKind::PromptStart => {
                // Un prompt que nunca llegó a ejecutarse (Intro vacío, Ctrl-C) se sustituye.
                if self.blocks.back().is_some_and(|b| b.output_start.is_none() && b.end.is_none()) {
                    self.blocks.pop_back();
                }
                let id = self.next_id;
                self.next_id += 1;
                self.blocks.push_back(Block::new(id, line, self.cwd.clone()));
            }
            MarkKind::CommandStart => {
                if let Some(b) = self.blocks.back_mut().filter(|b| b.output_start.is_none()) {
                    b.input_start = Some(line);
                }
            }
            MarkKind::CommandExecuted => {
                if let Some(b) = self.blocks.back_mut().filter(|b| b.output_start.is_none()) {
                    b.output_start = Some(line);
                    b.started_at = Some(now);
                }
            }
            MarkKind::CommandFinished(code) => {
                if let Some(b) = self.blocks.back_mut().filter(|b| b.is_running()) {
                    b.end = Some(line);
                    b.exit_code = *code;
                    b.duration = b.started_at.map(|t| now.saturating_duration_since(t));
                }
            }
            MarkKind::Cwd(p) => {
                self.cwd = PathBuf::from(p);
                if let Some(b) = self.blocks.back_mut().filter(|b| b.output_start.is_none()) {
                    b.cwd = self.cwd.clone();
                }
            }
            MarkKind::Vscode(b'E', text) => {
                if let Some(b) = self.blocks.back_mut().filter(|b| b.end.is_none()) {
                    b.command = unescape_command(text);
                }
            }
            MarkKind::Vscode(b'P', text) => {
                if let Some(v) = text.strip_prefix("Aliases=") {
                    self.aliases = decode_names(v);
                }
            }
            MarkKind::Vscode(..) => {}
        }
        self.prune(oldest);
    }

    fn prune(&mut self, oldest: AbsLine) {
        while self.blocks.len() > self.max {
            self.blocks.pop_front();
        }
        // Un bloque terminado cuyo final ya salió del historial no se puede mostrar.
        while self.blocks.front().is_some_and(|b| b.end.is_some_and(|e| e < oldest)) {
            self.blocks.pop_front();
        }
    }
}

/// Deshace el escapado de 633;E: `\\` → `\`, `\xNN` → byte.
pub fn unescape_command(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' && i + 1 < b.len() {
            if b[i + 1] == b'\\' {
                out.push(b'\\');
                i += 2;
                continue;
            }
            if b[i + 1] == b'x' {
                let hex = |c: u8| (c as char).to_digit(16);
                if let (Some(h), Some(l)) = (b.get(i + 2).and_then(|&c| hex(c)), b.get(i + 3).and_then(|&c| hex(c))) {
                    out.push((h * 16 + l) as u8);
                    i += 4;
                    continue;
                }
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Nombres separados por comas, ordenados y sin duplicados.
pub fn decode_names(list: &str) -> Vec<String> {
    let mut names: Vec<String> = list.split(',').filter(|n| !n.is_empty()).map(str::to_owned).collect();
    names.sort_unstable();
    names.dedup();
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed(s: &mut BlockStore, marks: &[(MarkKind, u64)]) {
        for (k, l) in marks {
            s.on_mark(k, *l, Instant::now(), 0);
        }
    }

    #[test]
    fn ciclo_completo() {
        let mut s = BlockStore::new(100);
        feed(
            &mut s,
            &[
                (MarkKind::Cwd("/tmp".into()), 0),
                (MarkKind::PromptStart, 0),
                (MarkKind::CommandStart, 0),
                (MarkKind::Vscode(b'E', "ls -la".into()), 0),
                (MarkKind::CommandExecuted, 1),
                (MarkKind::CommandFinished(Some(2)), 5),
            ],
        );
        let b = s.last().unwrap();
        assert_eq!((b.prompt_start, b.input_start, b.output_start, b.end), (0, Some(0), Some(1), Some(5)));
        assert_eq!(b.command, "ls -la");
        assert_eq!(b.cwd, PathBuf::from("/tmp"));
        assert!(b.is_failed() && !b.is_running());
        assert!(b.duration.is_some());
    }

    #[test]
    fn estados() {
        let mut s = BlockStore::new(100);
        assert_eq!(s.state(), ShellState::Unknown);
        feed(&mut s, &[(MarkKind::PromptStart, 0)]);
        assert_eq!(s.state(), ShellState::Prompt { input_ready: false });
        feed(&mut s, &[(MarkKind::CommandStart, 0)]);
        assert_eq!(s.state(), ShellState::Prompt { input_ready: true });
        feed(&mut s, &[(MarkKind::CommandExecuted, 1)]);
        assert_eq!(s.state(), ShellState::Running);
        feed(&mut s, &[(MarkKind::CommandFinished(Some(0)), 2)]);
        assert_eq!(s.state(), ShellState::Unknown);
    }

    #[test]
    fn prompt_abandonado_se_sustituye() {
        let mut s = BlockStore::new(100);
        feed(&mut s, &[(MarkKind::PromptStart, 0), (MarkKind::CommandStart, 0), (MarkKind::PromptStart, 1)]);
        assert_eq!(s.blocks().len(), 1);
        assert_eq!(s.last().unwrap().prompt_start, 1);
    }

    #[test]
    fn tope_y_descarte_por_historial() {
        let mut s = BlockStore::new(3);
        for i in 0..6u64 {
            feed(
                &mut s,
                &[
                    (MarkKind::PromptStart, i * 2),
                    (MarkKind::CommandStart, i * 2),
                    (MarkKind::CommandExecuted, i * 2 + 1),
                    (MarkKind::CommandFinished(Some(0)), i * 2 + 1),
                ],
            );
        }
        assert_eq!(s.blocks().len(), 3);
        // El historial empieza en la línea 11: solo sobrevive el último bloque (end = 11).
        s.on_mark(&MarkKind::Vscode(b'Z', String::new()), 12, Instant::now(), 11);
        assert_eq!(s.blocks().len(), 1);
    }

    #[test]
    fn invalidar_conserva_el_bloque_abierto() {
        let mut s = BlockStore::new(10);
        feed(&mut s, &[(MarkKind::PromptStart, 0), (MarkKind::CommandExecuted, 1), (MarkKind::CommandFinished(Some(0)), 2), (MarkKind::PromptStart, 3)]);
        assert_eq!(s.blocks().len(), 2);
        s.invalidate();
        assert_eq!(s.blocks().len(), 1);
        assert_eq!(s.state(), ShellState::Prompt { input_ready: false });
    }

    #[test]
    fn escapes_de_comando() {
        assert_eq!(unescape_command(r"echo a\x3bb \\ c\x0ad"), "echo a;b \\ c\nd");
        assert_eq!(unescape_command(r"abc\x"), r"abc\x");
    }

    #[test]
    fn nombres_separados_por_comas() {
        assert_eq!(decode_names("ls,git,,ls"), vec!["git".to_string(), "ls".to_string()]);
    }

    #[test]
    fn aliases_se_guardan() {
        let mut s = BlockStore::new(10);
        s.on_mark(&MarkKind::Vscode(b'P', "Aliases=ls,git".into()), 0, Instant::now(), 0);
        assert_eq!(s.aliases(), ["git", "ls"]);
    }
}
