//! Cuota de uso de los agentes (ventana de horas, semanal…). Funciones puras: el auxiliar les
//! pasa el texto que ha leído y el reloj.
//!
//! - **Claude Code** manda `rate_limits` en el JSON de la status line (`five_hour` y
//!   `seven_day`, con `used_percentage` y `resets_at`). La status line la instala
//!   «Install agent integrations…» y llama a `ballesterm-hook claude-status`.
//! - **Codex** apunta `rate_limits` (`primary`/`secondary`, con `used_percent`,
//!   `window_minutes` y `resets_at` o `resets_in_seconds`) en los eventos `token_count` de sus
//!   ficheros de sesión `~/.codex/sessions/AAAA/MM/DD/rollout-*.jsonl`.
//! - **Antigravity CLI** (`agy`) la da `agy usage --json`: `command.data.groups[].buckets[]`, con
//!   `id`, `window` (`5h`, `weekly`), `remaining_fraction` (0–1) y `reset_time` (ISO-8601, falta si
//!   el bucket está intacto). Cada grupo de modelos (Gemini, terceros) tiene su propia cuota.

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
            Some(QuotaWindow {
                id: id.into(),
                used: pct(w.get("used_percentage"))?,
                resets_at: w.get("resets_at").and_then(Value::as_u64).unwrap_or(0),
                minutes,
                ..Default::default()
            })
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
            Some(QuotaWindow { id: id.into(), used: pct(w.get("used_percent"))?, resets_at, minutes, ..Default::default() })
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

/// Duración de una ventana de `agy usage` en minutos (`5h`, `weekly`, `daily`, `30d`…; 0 si no se entiende).
fn agy_window_minutes(w: &str) -> u32 {
    match w {
        "weekly" => 7 * 24 * 60,
        "daily" => 24 * 60,
        "monthly" => 30 * 24 * 60,
        _ => {
            let (n, unit) = w.split_at(w.find(|c: char| !c.is_ascii_digit()).unwrap_or(w.len()));
            let n: u32 = n.parse().unwrap_or(0);
            match unit {
                "m" | "min" => n,
                "h" => n * 60,
                "d" => n * 24 * 60,
                _ => 0,
            }
        }
    }
}

/// Segundos Unix de una fecha RFC 3339 (`2026-12-16T12:06:41Z`, con fracción o desfase opcionales).
pub fn rfc3339(s: &str) -> Option<u64> {
    let b = s.as_bytes();
    if b.len() < 19 || b[4] != b'-' || b[7] != b'-' || !matches!(b[10], b'T' | b't' | b' ') || b[13] != b':' || b[16] != b':' {
        return None;
    }
    let n = |r: std::ops::Range<usize>| s.get(r)?.parse::<i64>().ok();
    let (y, mo, d, h, mi, se) = (n(0..4)?, n(5..7)?, n(8..10)?, n(11..13)?, n(14..16)?, n(17..19)?);
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || se > 60 {
        return None;
    }
    let mut rest = &s[19..];
    if let Some(r) = rest.strip_prefix('.') {
        rest = r.trim_start_matches(|c: char| c.is_ascii_digit());
    }
    let offset = match rest {
        "Z" | "z" | "" => 0,
        o if o.len() == 6 && matches!(&o[..1], "+" | "-") && &o[3..4] == ":" => {
            let v = o[1..3].parse::<i64>().ok()? * 3600 + o[4..6].parse::<i64>().ok()? * 60;
            if o.starts_with('-') { -v } else { v }
        }
        _ => return None,
    };
    // Días desde 1970-01-01 (algoritmo «days from civil» de H. Hinnant).
    let y = if mo <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if mo > 2 { mo - 3 } else { mo + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    u64::try_from(days * 86400 + h * 3600 + mi * 60 + se - offset).ok()
}

/// Ventanas de `agy usage --json`, una por bucket, con `group` = nombre del grupo de modelos
/// (los grupos en su orden; dentro de cada uno, de la ventana más corta a la más larga).
pub fn agy_usage(json: &str) -> Option<Vec<QuotaWindow>> {
    let v: Value = serde_json::from_str(json).ok()?;
    let groups = v.pointer("/command/data/groups")?.as_array()?;
    let windows: Vec<QuotaWindow> = groups
        .iter()
        .flat_map(|g| {
            let group = g.get("name").and_then(Value::as_str).unwrap_or_default().to_string();
            let mut ws: Vec<QuotaWindow> = g
                .get("buckets")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|b| {
                    let left = b.get("remaining_fraction")?.as_f64().filter(|f| f.is_finite())?;
                    Some(QuotaWindow {
                        id: b.get("id").and_then(Value::as_str).unwrap_or_default().to_string(),
                        used: ((1.0 - left) * 100.0).clamp(0.0, 100.0) as f32,
                        resets_at: b.get("reset_time").and_then(Value::as_str).and_then(rfc3339).unwrap_or(0),
                        minutes: b.get("window").and_then(Value::as_str).map(agy_window_minutes).unwrap_or(0),
                        group: group.clone(),
                    })
                })
                .collect();
            // Como en Claude y Codex: primero la ventana corta.
            ws.sort_by_key(|w| w.minutes);
            ws
        })
        .collect();
    (!windows.is_empty()).then_some(windows)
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
    fn rfc3339_dates() {
        assert_eq!(rfc3339("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(rfc3339("2026-12-16T12:06:41Z"), Some(1797422801));
        assert_eq!(rfc3339("2026-12-16T12:06:41.123456Z"), Some(1797422801));
        assert_eq!(rfc3339("2026-12-16T13:06:41+01:00"), Some(1797422801));
        assert_eq!(rfc3339("2024-02-29T00:00:00Z"), Some(1709164800));
        assert!(rfc3339("").is_none());
        assert!(rfc3339("2026-13-01T00:00:00Z").is_none());
    }

    #[test]
    fn agy_usage_groups_and_buckets() {
        let j = r#"{"status":"SUCCESS","command":{"name":"usage","data":{"groups":[
            {"name":"Gemini Models","buckets":[
                {"id":"gemini-weekly","window":"weekly","remaining_fraction":0.75,"reset_time":"2026-12-16T12:06:41Z"},
                {"id":"gemini-5h","window":"5h","remaining_fraction":0.98,"reset_time":"2026-12-09T23:27:20Z"}]},
            {"name":"Claude and GPT models","buckets":[{"id":"3p-5h","window":"5h","remaining_fraction":1}]}]}}}"#;
        let w = agy_usage(j).unwrap();
        assert_eq!(w.len(), 3);
        assert_eq!((w[0].id.as_str(), w[0].minutes), ("gemini-5h", 300));
        assert_eq!((w[1].id.as_str(), w[1].used, w[1].minutes, w[1].resets_at, w[1].group.as_str()), ("gemini-weekly", 25.0, 10080, 1797422801, "Gemini Models"));
        assert_eq!((w[2].used, w[2].resets_at, w[2].group.as_str()), (0.0, 0, "Claude and GPT models"));
        assert!(agy_usage(r#"{"status":"ERROR"}"#).is_none());
        assert!(agy_usage("no json").is_none());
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
