//! Decoración de bloques sobre la rejilla (§3.3, §6.6): lógica pura, sin GPUI.
//!
//! El shell sigue pintando su prompt en la rejilla; los bloques se superponen: filete de
//! separación, tinte y borde de los fallidos, borde del seleccionado y, a la derecha de la fila
//! del prompt, la cápsula con rama, estado y duración.

use std::collections::VecDeque;
use std::time::Duration;

use bt_term::{Block, BlockId};

/// Un bloque visible, con filas relativas al viewport (pueden ser negativas o pasar de `rows`).
#[derive(Clone, Debug, PartialEq)]
pub struct BlockDeco {
    pub id: BlockId,
    /// Fila del prompt (cabecera).
    pub header: i32,
    /// Fila siguiente a la última del bloque.
    pub end: i32,
    /// Primera fila de salida.
    pub out_first: i32,
    pub failed: bool,
    pub running: bool,
    pub collapsed: bool,
    pub exit_code: Option<i32>,
    pub duration: Option<Duration>,
    /// Huella del contenido de la cápsula (estado, duración, rama): invalida su texto cacheado.
    pub sig: u64,
}

impl BlockDeco {
    /// Filas de salida plegables (entre la primera de salida y el final).
    pub fn out_rows(&self) -> i32 {
        (self.end - self.out_first).max(0)
    }
}

/// Fila del viewport que corresponde a una línea absoluta.
pub fn row_of(abs: u64, scrolled: u64, display_offset: usize) -> i32 {
    (abs as i64 - scrolled as i64 + display_offset as i64).clamp(i32::MIN as i64 / 2, i32::MAX as i64 / 2) as i32
}

/// Calcula los bloques que tocan el viewport. Los bloques sin comando ejecutado no se decoran.
pub fn layout(blocks: &VecDeque<Block>, scrolled: u64, display_offset: usize, rows: usize, out: &mut Vec<BlockDeco>) {
    out.clear();
    let rows = rows as i32;
    for b in blocks {
        let Some(out_start) = b.output_start else { continue };
        let header = row_of(b.prompt_start, scrolled, display_offset);
        let out_first = row_of(out_start, scrolled, display_offset);
        let end = b.end.map_or(rows, |e| row_of(e, scrolled, display_offset)).max(out_first);
        if end <= 0 || header >= rows {
            continue;
        }
        let sig = {
            use std::hash::{DefaultHasher, Hash, Hasher};
            let mut h = DefaultHasher::new();
            (b.exit_code, b.duration, b.is_running(), b.git_branch.as_deref()).hash(&mut h);
            h.finish()
        };
        out.push(BlockDeco {
            id: b.id,
            header,
            end,
            out_first,
            failed: b.is_failed(),
            running: b.is_running(),
            collapsed: b.collapsed,
            exit_code: b.exit_code,
            duration: b.duration,
            sig,
        });
    }
}

/// Bloque a seleccionar al pulsar ⌘↑ (`dir < 0`) o ⌘↓ (`dir > 0`). Sin selección, ⌘↑ elige el
/// último bloque ejecutado y ⌘↓ ninguno. Devuelve `None` para quitar la selección (⌘↓ en el último).
pub fn step_selection(blocks: &VecDeque<Block>, current: Option<BlockId>, dir: i32) -> Option<BlockId> {
    let ids: Vec<BlockId> = blocks.iter().filter(|b| b.output_start.is_some()).map(|b| b.id).collect();
    if ids.is_empty() {
        return None;
    }
    let pos = current.and_then(|c| ids.iter().position(|&i| i == c));
    match (pos, dir.signum()) {
        (None, d) if d < 0 => ids.last().copied(),
        (None, _) => None,
        (Some(p), d) if d < 0 => Some(ids[p.saturating_sub(1)]),
        (Some(p), _) => ids.get(p + 1).copied(),
    }
}

/// `420 ms`, `2.3 s`, `1 m 5 s`.
pub fn format_duration(d: Duration) -> String {
    let ms = d.as_millis();
    if ms < 1000 {
        format!("{ms} ms")
    } else if ms < 60_000 {
        format!("{:.1} s", ms as f64 / 1000.0)
    } else {
        let s = d.as_secs();
        format!("{} m {} s", s / 60, s % 60)
    }
}

/// Texto del bloque para copiar/compartir en markdown.
pub fn markdown(command: &str, output: &str) -> String {
    let mut s = String::from("```\n$ ");
    s.push_str(command);
    s.push('\n');
    if !output.is_empty() {
        s.push_str(output);
        s.push('\n');
    }
    s.push_str("```");
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use bt_term::blocks::BlockStore;
    use bt_term::MarkKind;
    use std::time::Instant;

    fn store(cmds: &[(u64, u64, u64, i32)]) -> BlockStore {
        // (prompt, output, end, exit)
        let mut s = BlockStore::new(100);
        for &(p, o, e, code) in cmds {
            let now = Instant::now();
            for (k, l) in [
                (MarkKind::PromptStart, p),
                (MarkKind::CommandStart, p),
                (MarkKind::CommandExecuted, o),
                (MarkKind::CommandFinished(Some(code)), e),
            ] {
                s.on_mark(&k, l, now, 0);
            }
        }
        s
    }

    #[test]
    fn filas_relativas_al_viewport() {
        let s = store(&[(0, 1, 5, 0), (5, 6, 9, 2)]);
        let mut out = Vec::new();
        // 3 filas desplazadas, viewport de 10 filas, sin scroll: línea abs 3 = fila 0.
        layout(s.blocks(), 3, 0, 10, &mut out);
        assert_eq!(out.len(), 2);
        assert_eq!((out[0].header, out[0].out_first, out[0].end), (-3, -2, 2));
        assert!(!out[0].failed);
        assert_eq!((out[1].header, out[1].end), (2, 6));
        assert!(out[1].failed);
        // Con scroll arriba 4 filas, el primer bloque baja.
        layout(s.blocks(), 3, 4, 10, &mut out);
        assert_eq!(out[0].header, 1);
        // Fuera del viewport: el primero termina antes de la fila 0 si el viewport avanza.
        layout(s.blocks(), 20, 0, 10, &mut out);
        assert!(out.is_empty());
    }

    #[test]
    fn bloque_sin_ejecutar_no_se_decora_y_el_activo_llega_al_final() {
        let mut s = store(&[(0, 1, 4, 0)]);
        let now = Instant::now();
        s.on_mark(&MarkKind::PromptStart, 4, now, 0);
        let mut out = Vec::new();
        layout(s.blocks(), 0, 0, 10, &mut out);
        assert_eq!(out.len(), 1);
        s.on_mark(&MarkKind::CommandExecuted, 5, now, 0);
        layout(s.blocks(), 0, 0, 10, &mut out);
        assert_eq!(out.len(), 2);
        assert!(out[1].running);
        assert_eq!(out[1].end, 10);
    }

    #[test]
    fn navegacion_entre_bloques() {
        let s = store(&[(0, 1, 2, 0), (2, 3, 4, 0), (4, 5, 6, 0)]);
        let ids: Vec<_> = s.blocks().iter().map(|b| b.id).collect();
        assert_eq!(step_selection(s.blocks(), None, -1), Some(ids[2]));
        assert_eq!(step_selection(s.blocks(), None, 1), None);
        assert_eq!(step_selection(s.blocks(), Some(ids[2]), -1), Some(ids[1]));
        assert_eq!(step_selection(s.blocks(), Some(ids[0]), -1), Some(ids[0]));
        assert_eq!(step_selection(s.blocks(), Some(ids[1]), 1), Some(ids[2]));
        assert_eq!(step_selection(s.blocks(), Some(ids[2]), 1), None);
    }

    #[test]
    fn duraciones() {
        assert_eq!(format_duration(Duration::from_millis(420)), "420 ms");
        assert_eq!(format_duration(Duration::from_millis(2340)), "2.3 s");
        assert_eq!(format_duration(Duration::from_secs(65)), "1 m 5 s");
    }

    #[test]
    fn markdown_del_bloque() {
        assert_eq!(markdown("ls", "a\nb"), "```\n$ ls\na\nb\n```");
        assert_eq!(markdown("true", ""), "```\n$ true\n```");
    }
}
