//! Exclusiones del historial (§6.8): comandos que empiezan por espacio y patrones `*glob*`.

#[derive(Clone, Debug, Default)]
pub struct IgnoreRules {
    patterns: Vec<String>,
}

impl IgnoreRules {
    pub fn new(patterns: &[String]) -> Self {
        Self { patterns: patterns.iter().map(|p| p.to_lowercase()).collect() }
    }

    /// `true` si el comando no debe guardarse.
    pub fn is_ignored(&self, command: &str) -> bool {
        if command.trim().is_empty() || command.starts_with(' ') {
            return true;
        }
        let lower = command.to_lowercase();
        self.patterns.iter().any(|p| glob_match(p, &lower))
    }
}

/// Coincidencia con `*` como único comodín (sin distinguir mayúsculas: el llamador pasa minúsculas).
pub fn glob_match(pattern: &str, text: &str) -> bool {
    let (p, t) = (pattern.as_bytes(), text.as_bytes());
    let (mut pi, mut ti) = (0, 0);
    let (mut star, mut mark) = (None, 0);
    while ti < t.len() {
        if pi < p.len() && p[pi] == b'*' {
            star = Some(pi);
            mark = ti;
            pi += 1;
        } else if pi < p.len() && p[pi] == t[ti] {
            pi += 1;
            ti += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == b'*' {
        pi += 1;
    }
    pi == p.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn globs() {
        assert!(glob_match("*password*", "mysql --password=x"));
        assert!(glob_match("*token=*", "export token=abc"));
        assert!(!glob_match("*token=*", "echo token"));
        assert!(glob_match("ls*", "ls -la"));
        assert!(!glob_match("ls", "ls -la"));
        assert!(glob_match("*", ""));
    }

    #[test]
    fn reglas() {
        let r = IgnoreRules::new(&["*password*".into(), "*TOKEN=*".into()]);
        assert!(r.is_ignored(" ls"));
        assert!(r.is_ignored("   "));
        assert!(r.is_ignored("curl -H X-Password: 1"));
        assert!(r.is_ignored("export GITHUB_TOKEN=abc"));
        assert!(!r.is_ignored("git status"));
    }
}
