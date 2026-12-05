//! Detección de agentes por proceso y por título OSC (señales 2 y 3 de §6.9).

use crate::Agent;

const RUNTIMES: &[&str] = &["node", "bun", "deno", "python", "python3", "npx", "bunx"];

fn from_name(name: &str) -> Option<Agent> {
    match name.to_ascii_lowercase().as_str() {
        "claude" | "claude-code" => Some(Agent::Claude),
        "codex" | "codex-cli" => Some(Agent::Codex),
        "opencode" => Some(Agent::OpenCode),
        "grok" | "grok-cli" => Some(Agent::Grok),
        // El nombre del ejecutable de Antigravity no está documentado: se aceptan los probables.
        "antigravity" | "agy" => Some(Agent::Antigravity),
        _ => None,
    }
}

/// Un agente a partir de una ruta (ejecutable o script): su nombre base o carpetas típicas.
fn from_path(path: &str) -> Option<Agent> {
    let base = path.rsplit('/').next().unwrap_or(path);
    let stem = base.split('.').next().unwrap_or(base);
    if let Some(a) = from_name(stem) {
        return Some(a);
    }
    let p = path.to_ascii_lowercase();
    // Instalación nativa de Claude Code: `~/.local/share/claude/versions/2.0.5` (el nombre del
    // proceso es el número de versión) y el paquete npm.
    if p.contains("/claude/versions/") || p.contains("@anthropic-ai/claude-code") {
        return Some(Agent::Claude);
    }
    if p.contains("@openai/codex") {
        return Some(Agent::Codex);
    }
    if p.contains("/opencode-ai/") || p.contains("/opencode/bin/") {
        return Some(Agent::OpenCode);
    }
    None
}

/// Clasifica un proceso: `comm` (nombre corto), `exe` (ruta del ejecutable) y `argv`.
pub fn classify(comm: &str, exe: &str, argv: &[String]) -> Option<Agent> {
    if let Some(a) = from_name(comm).or_else(|| from_path(exe)) {
        return Some(a);
    }
    // `node /…/claude`, `bun run codex`…: un intérprete con un script cuyo nombre coincide.
    if RUNTIMES.contains(&comm) || RUNTIMES.iter().any(|r| exe.ends_with(&format!("/{r}"))) {
        return argv.iter().skip(1).filter(|a| !a.starts_with('-')).take(3).find_map(|a| from_path(a));
    }
    None
}

/// Glifos de «trabajando» de los spinners de terminal (braille y similares).
fn is_spinner(c: char) -> bool {
    ('\u{2800}'..='\u{28FF}').contains(&c) || matches!(c, '◐' | '◓' | '◑' | '◒' | '◴' | '◷' | '◶' | '◵' | '⠋')
}

/// Indicio de actividad en el título: `Some(true)` = trabajando (empieza por un spinner o dice
/// «working/thinking/running»), `Some(false)` = esperando, `None` = no se sabe (título vacío).
pub fn title_working(title: &str) -> Option<bool> {
    let t = title.trim();
    if t.is_empty() {
        return None;
    }
    if t.chars().next().is_some_and(is_spinner) {
        return Some(true);
    }
    let l = t.to_ascii_lowercase();
    Some(["working", "thinking", "running", "generating"].iter().any(|w| l.contains(w)))
}

/// Título sin el glifo de estado inicial (`⠂ Refactor auth` → `Refactor auth`).
pub fn clean_title(title: &str) -> String {
    let t = title.trim();
    let mut chars = t.chars();
    match chars.next() {
        Some(c) if is_spinner(c) || matches!(c, '✳' | '✶' | '✻' | '✽' | '●' | '○' | '•') => chars.as_str().trim_start().to_string(),
        _ => t.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn known_binaries() {
        assert_eq!(classify("claude", "/usr/local/bin/claude", &[]), Some(Agent::Claude));
        assert_eq!(classify("codex", "", &[]), Some(Agent::Codex));
        assert_eq!(classify("opencode", "", &[]), Some(Agent::OpenCode));
        assert_eq!(classify("grok", "", &[]), Some(Agent::Grok));
        assert_eq!(classify("agy", "", &[]), Some(Agent::Antigravity));
        assert_eq!(classify("zsh", "/bin/zsh", &[]), None);
        assert_eq!(classify("vim", "/usr/bin/vim", &argv(&["vim", "claude.txt"])), None);
    }

    #[test]
    fn native_claude_install_is_named_after_its_version() {
        assert_eq!(classify("2.0.5", "/Users/a/.local/share/claude/versions/2.0.5", &[]), Some(Agent::Claude));
    }

    #[test]
    fn runtimes_running_an_agent_script() {
        assert_eq!(classify("node", "/opt/homebrew/bin/node", &argv(&["node", "/opt/homebrew/lib/node_modules/@anthropic-ai/claude-code/cli.js"])), Some(Agent::Claude));
        assert_eq!(classify("node", "/usr/bin/node", &argv(&["node", "--no-warnings", "/x/bin/codex.js"])), Some(Agent::Codex));
        assert_eq!(classify("bun", "/x/bun", &argv(&["bun", "run", "/x/opencode"])), Some(Agent::OpenCode));
        assert_eq!(classify("node", "/usr/bin/node", &argv(&["node", "server.js"])), None);
        assert_eq!(classify("node", "/usr/bin/node", &argv(&["node"])), None);
    }

    #[test]
    fn title_heuristic() {
        assert_eq!(title_working("⠂ Refactor auth"), Some(true));
        assert_eq!(title_working("Thinking…"), Some(true));
        assert_eq!(title_working("✳ Claude Code"), Some(false));
        assert_eq!(title_working("  "), None);
        assert_eq!(title_working("grok"), Some(false));
    }

    #[test]
    fn titles_are_cleaned() {
        assert_eq!(clean_title("⠂ Refactor auth"), "Refactor auth");
        assert_eq!(clean_title("✳ Claude Code"), "Claude Code");
        assert_eq!(clean_title("plain"), "plain");
        assert_eq!(clean_title(""), "");
    }
}
