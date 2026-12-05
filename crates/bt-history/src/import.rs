//! Importación única del historial de zsh, bash y fish (§6.8). Funciones puras sobre el texto.

use std::path::PathBuf;

use crate::store::Entry;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Zsh,
    Bash,
    Fish,
}

impl Source {
    pub fn name(self) -> &'static str {
        match self {
            Self::Zsh => "zsh",
            Self::Bash => "bash",
            Self::Fish => "fish",
        }
    }
}

/// Ficheros de historial que existen en este equipo.
pub fn available(home: &std::path::Path) -> Vec<(Source, PathBuf)> {
    let zsh = std::env::var_os("HISTFILE").map(PathBuf::from).filter(|p| p.exists()).unwrap_or_else(|| home.join(".zsh_history"));
    let data = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".local/share"));
    [(Source::Zsh, zsh), (Source::Bash, home.join(".bash_history")), (Source::Fish, data.join("fish/fish_history"))]
        .into_iter()
        .filter(|(_, p)| p.is_file())
        .collect()
}

fn entry(command: String, started_secs: Option<i64>, fallback_ms: i64, shell: &str) -> Entry {
    Entry {
        command,
        cwd: String::new(),
        exit_code: None,
        started_at: started_secs.map_or(fallback_ms, |s| s * 1000),
        duration_ms: 0,
        pane_id: String::new(),
        shell: shell.into(),
    }
}

/// zsh: formato extendido (`: 1700000000:0;cmd`, con `\` + salto de línea para multilínea) o simple.
/// Sin marca de tiempo se usa un orden creciente a partir de `base_ms`.
pub fn parse_zsh(text: &str, base_ms: i64) -> Vec<Entry> {
    let mut out = Vec::new();
    let mut lines = text.lines().peekable();
    while let Some(line) = lines.next() {
        let (ts, mut cmd) = match line.strip_prefix(": ").and_then(|r| r.split_once(';')) {
            Some((meta, cmd)) => (meta.split(':').next().and_then(|t| t.trim().parse::<i64>().ok()), cmd.to_owned()),
            None => (None, line.to_owned()),
        };
        // Continuación: la línea termina en una barra invertida impar.
        while cmd.ends_with('\\') && !cmd.ends_with("\\\\") {
            cmd.pop();
            match lines.next() {
                Some(next) => {
                    cmd.push('\n');
                    cmd.push_str(next);
                }
                None => break,
            }
        }
        let cmd = cmd.trim_end().to_owned();
        if !cmd.is_empty() {
            let n = out.len() as i64;
            out.push(entry(cmd, ts, base_ms + n, "zsh"));
        }
    }
    out
}

/// bash: una línea por comando; `#1700000000` antes de una línea es su marca de tiempo.
pub fn parse_bash(text: &str, base_ms: i64) -> Vec<Entry> {
    let mut out = Vec::new();
    let mut ts = None;
    for line in text.lines() {
        if let Some(t) = line.strip_prefix('#').and_then(|t| t.parse::<i64>().ok()) {
            ts = Some(t);
            continue;
        }
        let cmd = line.trim_end();
        if !cmd.is_empty() {
            let n = out.len() as i64;
            out.push(entry(cmd.to_owned(), ts.take(), base_ms + n, "bash"));
        }
    }
    out
}

/// fish: `- cmd: texto` seguido de `  when: 1700000000`; `\n` y `\\` escapados.
pub fn parse_fish(text: &str, base_ms: i64) -> Vec<Entry> {
    let mut out: Vec<Entry> = Vec::new();
    for line in text.lines() {
        if let Some(cmd) = line.strip_prefix("- cmd: ") {
            let mut s = String::with_capacity(cmd.len());
            let mut chars = cmd.chars();
            while let Some(c) = chars.next() {
                if c == '\\' {
                    match chars.next() {
                        Some('n') => s.push('\n'),
                        Some('\\') => s.push('\\'),
                        Some(o) => {
                            s.push('\\');
                            s.push(o);
                        }
                        None => s.push('\\'),
                    }
                } else {
                    s.push(c);
                }
            }
            let n = out.len() as i64;
            out.push(entry(s, None, base_ms + n, "fish"));
        } else if let Some(when) = line.trim_start().strip_prefix("when: ")
            && let (Some(last), Ok(t)) = (out.last_mut(), when.trim().parse::<i64>())
        {
            last.started_at = t * 1000;
        }
    }
    out
}

pub fn parse(source: Source, text: &str, base_ms: i64) -> Vec<Entry> {
    match source {
        Source::Zsh => parse_zsh(text, base_ms),
        Source::Bash => parse_bash(text, base_ms),
        Source::Fish => parse_fish(text, base_ms),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zsh_extendido_simple_y_multilinea() {
        let t = ": 1700000000:0;ls -la\n: 1700000005:2;echo a \\\nb\nplain command\n";
        let v = parse_zsh(t, 5);
        assert_eq!(v.len(), 3);
        assert_eq!((v[0].command.as_str(), v[0].started_at), ("ls -la", 1_700_000_000_000));
        assert_eq!(v[1].command, "echo a \nb");
        assert_eq!((v[2].command.as_str(), v[2].started_at), ("plain command", 5 + 2));
    }

    #[test]
    fn bash_con_y_sin_marcas() {
        let v = parse_bash("#1700000000\nls\npwd\n\n", 0);
        assert_eq!(v.len(), 2);
        assert_eq!(v[0].started_at, 1_700_000_000_000);
        assert_eq!(v[1].started_at, 1);
    }

    #[test]
    fn fish() {
        let v = parse_fish("- cmd: echo hi\n  when: 1700000001\n- cmd: a\\nb\n  when: 1700000002\n  paths:\n    - x\n", 0);
        assert_eq!(v.len(), 2);
        assert_eq!((v[0].command.as_str(), v[0].started_at), ("echo hi", 1_700_000_001_000));
        assert_eq!(v[1].command, "a\nb");
    }
}
