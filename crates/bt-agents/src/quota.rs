//! Cuota de uso de los agentes (ventana de horas, semanal…). Funciones puras: el auxiliar les
//! pasa el texto que ha leído y el reloj.
//!
//! - **Claude Code** manda `rate_limits` en el JSON de la status line (`five_hour` y
//!   `seven_day`, con `used_percentage` y `resets_at`). La status line la instala
//!   «Install agent integrations…» y llama a `ballesterm-hook claude-status`.
//! - **Codex** apunta `rate_limits` (`primary`/`secondary`, con `used_percent`,
//!   `window_minutes` y `resets_at` o `resets_in_seconds`) en los eventos `token_count` de sus
//!   ficheros de sesión `~/.codex/sessions/AAAA/MM/DD/rollout-*.jsonl`.

use bt_ipc::proto::QuotaWindow;
use serde_json::Value;
use std::path::{Path, PathBuf};

/// Argumento de `ballesterm-hook` con el que lo llama la status line de Claude Code.
pub const CLAUDE_STATUS: &str = "claude-status";

fn pct(v: Option<&Value>) -> Option<f32> {
    let p = v?.as_f64()?;
    p.is_finite().then(|| p.clamp(0.0, 100.0) as f32)
}

/// Ventanas de la status line de Claude Code. `None` si no trae `rate_limits` (solo aparece
/// con suscripción y tras la primera respuesta de la sesión).
pub fn claude_status(stdin: &str) -> Option<Vec<QuotaWindow>> {
    let v: Value = serde_json::from_str(stdin).ok()?;
    let rl = v.get("rate_limits")?.as_object()?;
    let windows: Vec<QuotaWindow> = [("five_hour", 300), ("seven_day", 7 * 24 * 60)]
        .into_iter()
        .filter_map(|(id, minutes)| {
            let w = rl.get(id)?;
            Some(QuotaWindow { id: id.into(), used: pct(w.get("used_percentage"))?, resets_at: w.get("resets_at").and_then(Value::as_u64).unwrap_or(0), minutes })
        })
        .collect();
    (!windows.is_empty()).then_some(windows)
}

/// `rate_limits` de una línea de un fichero de sesión de Codex. `now` resuelve
/// `resets_in_seconds` (versiones antiguas) a un instante.
pub fn codex_line(line: &str, now: u64) -> Option<Vec<QuotaWindow>> {
    if !line.contains("\"rate_limits\"") {
        return None;
    }
    let v: Value = serde_json::from_str(line).ok()?;
    let p = v.get("payload").unwrap_or(&v);
    let rl = p.get("rate_limits").or_else(|| p.pointer("/info/rate_limits"))?.as_object()?;
    let windows: Vec<QuotaWindow> = ["primary", "secondary"]
        .into_iter()
        .filter_map(|id| {
            let w = rl.get(id)?;
            let resets_at = w.get("resets_at").and_then(Value::as_u64).or_else(|| w.get("resets_in_seconds").and_then(Value::as_u64).map(|s| now + s)).unwrap_or(0);
            let minutes = w.get("window_minutes").and_then(Value::as_u64).unwrap_or(0).min(u32::MAX as u64) as u32;
            Some(QuotaWindow { id: id.into(), used: pct(w.get("used_percent"))?, resets_at, minutes })
        })
        .collect();
    (!windows.is_empty()).then_some(windows)
}

/// Última cuota apuntada en el texto (se recorre desde el final).
pub fn codex_latest(text: &str, now: u64) -> Option<Vec<QuotaWindow>> {
    text.lines().rev().find_map(|l| codex_line(l, now))
}

/// Fichero de sesión de Codex más reciente (mira los últimos días que existan).
pub fn codex_newest_rollout(home: &Path) -> Option<PathBuf> {
    fn newest_dir(d: &Path) -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
        v.sort();
        v.reverse();
        v
    }
    let root = home.join(".codex/sessions");
    for y in newest_dir(&root).into_iter().take(2) {
        for m in newest_dir(&y).into_iter().take(2) {
            for d in newest_dir(&m).into_iter().take(3) {
                let newest = std::fs::read_dir(&d)
                    .into_iter()
                    .flatten()
                    .flatten()
                    .filter(|e| e.file_name().to_string_lossy().ends_with(".jsonl"))
                    .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
                    .max();
                if let Some((_, p)) = newest {
                    return Some(p);
                }
            }
        }
    }
    None
}

/// Lee solo el final del fichero (los `token_count` se escriben al final de cada turno).
pub fn read_tail(path: &Path, max: u64) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let start = len.saturating_sub(max);
    f.seek(SeekFrom::Start(start)).ok()?;
    let mut buf = Vec::with_capacity((len - start) as usize);
    f.read_to_end(&mut buf).ok()?;
    let mut s = String::from_utf8_lossy(&buf).into_owned();
    // La primera línea puede estar cortada.
    if start > 0 {
        s = s.split_once('\n').map(|(_, r)| r.to_string()).unwrap_or_default();
    }
    Some(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_statusline_windows() {
        let j = r#"{"session_id":"s","rate_limits":{"five_hour":{"used_percentage":42.5,"resets_at":1765300000},"seven_day":{"used_percentage":130,"resets_at":1765800000}}}"#;
        let w = claude_status(j).unwrap();
        assert_eq!(w.len(), 2);
        assert_eq!((w[0].id.as_str(), w[0].used, w[0].resets_at, w[0].minutes), ("five_hour", 42.5, 1765300000, 300));
        assert_eq!((w[1].id.as_str(), w[1].used, w[1].minutes), ("seven_day", 100.0, 10080));
    }

    #[test]
    fn claude_windows_can_be_missing() {
        assert!(claude_status(r#"{"session_id":"s"}"#).is_none());
        assert!(claude_status(r#"{"rate_limits":{}}"#).is_none());
        assert!(claude_status("garbage").is_none());
        let w = claude_status(r#"{"rate_limits":{"seven_day":{"used_percentage":3}}}"#).unwrap();
        assert_eq!((w.len(), w[0].id.as_str(), w[0].resets_at), (1, "seven_day", 0));
    }

    #[test]
    fn codex_rollout_lines() {
        let new = r#"{"timestamp":"x","type":"event_msg","payload":{"type":"token_count","info":null,"rate_limits":{"primary":{"used_percent":12.0,"window_minutes":300,"resets_at":1765300000},"secondary":{"used_percent":40.0,"window_minutes":10080,"resets_at":1765800000}}}}"#;
        let w = codex_line(new, 0).unwrap();
        assert_eq!((w[0].id.as_str(), w[0].used, w[0].minutes, w[0].resets_at), ("primary", 12.0, 300, 1765300000));
        assert_eq!((w[1].used, w[1].minutes), (40.0, 10080));
        let old = r#"{"type":"event_msg","payload":{"type":"token_count","info":{"rate_limits":{"primary":{"used_percent":5,"window_minutes":300,"resets_in_seconds":60}}}}}"#;
        assert_eq!(codex_line(old, 1000).unwrap()[0].resets_at, 1060);
        assert!(codex_line(r#"{"type":"event_msg"}"#, 0).is_none());
    }

    #[test]
    fn codex_takes_the_last_line_with_limits() {
        let a = r#"{"payload":{"rate_limits":{"primary":{"used_percent":1}}}}"#;
        let b = r#"{"payload":{"rate_limits":{"primary":{"used_percent":2}}}}"#;
        let text = format!("{a}\n{b}\n{{\"type\":\"other\"}}\n");
        assert_eq!(codex_latest(&text, 0).unwrap()[0].used, 2.0);
    }
}
