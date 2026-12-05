//! Bloques ejecutables de una nota (§3.7): info string, extracción de comandos y parámetros.

use std::collections::HashMap;
use std::ops::Range;

use crate::frontmatter::{Frontmatter, ParamMeta};
use crate::params::{Template, shell_quote};

/// Opciones de la info string: `sh confirm skip title="Deploy" cwd="infra"`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CodeInfo {
    pub lang: String,
    pub confirm: bool,
    pub skip: bool,
    pub title: Option<String>,
    pub cwd: Option<String>,
}

pub fn parse_info(info: &str) -> CodeInfo {
    let mut out = CodeInfo::default();
    let mut tokens = tokenize(info).into_iter();
    out.lang = tokens.next().map(|(k, _)| k).unwrap_or_default().to_lowercase();
    for (k, v) in tokens {
        match (k.as_str(), v) {
            ("confirm", None) => out.confirm = true,
            ("skip", None) => out.skip = true,
            ("title", Some(v)) => out.title = Some(v),
            ("cwd", Some(v)) if !v.is_empty() => out.cwd = Some(v),
            _ => {}
        }
    }
    out
}

/// `clave` o `clave=valor` / `clave="valor con espacios"`, separados por espacios.
fn tokenize(s: &str) -> Vec<(String, Option<String>)> {
    let mut out = Vec::new();
    let mut chars = s.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
            continue;
        }
        let mut key = String::new();
        while let Some(&c) = chars.peek() {
            if c.is_whitespace() || c == '=' {
                break;
            }
            key.push(c);
            chars.next();
        }
        if chars.peek() == Some(&'=') {
            chars.next();
            let mut val = String::new();
            if let Some(&q) = chars.peek().filter(|c| **c == '"' || **c == '\'') {
                chars.next();
                for c in chars.by_ref() {
                    if c == q {
                        break;
                    }
                    val.push(c);
                }
            } else {
                while let Some(&c) = chars.peek() {
                    if c.is_whitespace() {
                        break;
                    }
                    val.push(c);
                    chars.next();
                }
            }
            out.push((key, Some(val)));
        } else {
            out.push((key, None));
        }
    }
    out
}

pub fn is_exec_lang(lang: &str) -> bool {
    matches!(lang, "sh" | "bash" | "zsh" | "fish" | "shell" | "console")
}

/// Comandos de un bloque `console`: líneas que empiezan por `$ ` (y sus continuaciones `> `); el
/// resto es salida y se ignora.
pub fn console_commands(text: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    let mut continuing = false;
    for line in text.lines() {
        if let Some(cmd) = line.strip_prefix("$ ") {
            out.push(cmd);
            continuing = cmd.ends_with('\\');
        } else if continuing && let Some(cmd) = line.strip_prefix("> ") {
            out.push(cmd);
            continuing = cmd.ends_with('\\');
        } else {
            continuing = false;
        }
    }
    out.join("\n")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExecBlock {
    /// Posición entre los bloques ejecutables de la nota (0, 1, 2…).
    pub index: usize,
    /// Índice del nodo en `Note::nodes`.
    pub node: usize,
    pub info: CodeInfo,
    pub template: Template,
    /// Rango del bloque en el texto completo de la nota.
    pub range: Range<usize>,
}

impl ExecBlock {
    /// Etiqueta visible: `title="…"` o la primera línea del comando.
    pub fn label(&self, raw: &str) -> String {
        match &self.info.title {
            Some(t) => t.clone(),
            None => raw.lines().next().unwrap_or("").trim().to_owned(),
        }
    }

    /// Comando listo para enviar a la terminal. Con `cwd="…"` antepone `cd <dir> && ` (relativo a
    /// `project_root` si la nota es de proyecto).
    pub fn command(&self, values: &HashMap<String, String>, project_root: Option<&std::path::Path>) -> String {
        let body = self.template.render(values);
        let Some(cwd) = &self.info.cwd else { return body };
        let dir = if let Some(rest) = cwd.strip_prefix("~/") {
            format!("~/{}", shell_quote(rest))
        } else if cwd.starts_with('/') || cwd == "~" {
            if cwd == "~" { "~".to_owned() } else { shell_quote(cwd) }
        } else if let Some(root) = project_root {
            shell_quote(&root.join(cwd).to_string_lossy())
        } else {
            shell_quote(cwd)
        };
        format!("cd {dir} && {body}")
    }
}

/// Descripción de un parámetro para el formulario.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ParamSpec {
    pub name: String,
    pub description: Option<String>,
    pub default: Option<String>,
    pub options: Vec<String>,
}

/// Parámetros de un conjunto de bloques, en orden de aparición y sin repetir. El valor por
/// defecto del frontmatter gana al de `{{x:valor}}`.
pub fn collect_params<'a>(blocks: impl IntoIterator<Item = &'a ExecBlock>, fm: &Frontmatter) -> Vec<ParamSpec> {
    let mut out: Vec<ParamSpec> = Vec::new();
    for b in blocks {
        for seg in &b.template.0 {
            let crate::params::Seg::Param { name, default, .. } = seg else { continue };
            match out.iter_mut().find(|p| &p.name == name) {
                Some(p) => {
                    if p.default.is_none() {
                        p.default = default.clone();
                    }
                }
                None => {
                    let meta = fm.params.get(name).cloned().unwrap_or_else(ParamMeta::default);
                    out.push(ParamSpec {
                        name: name.clone(),
                        description: meta.description,
                        default: meta.default.or_else(|| default.clone()),
                        options: meta.options,
                    });
                }
            }
        }
    }
    out
}

/// Valores finales: los dados, y para los que faltan, el valor por defecto de la especificación.
pub fn fill_defaults(specs: &[ParamSpec], given: &HashMap<String, String>) -> HashMap<String, String> {
    let mut out = given.clone();
    for p in specs {
        if !out.contains_key(&p.name)
            && let Some(d) = &p.default {
                out.insert(p.name.clone(), d.clone());
            }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn info_string() {
        let i = parse_info(r#"SH confirm title="Deploy a prod" cwd=infra/aws skip"#);
        assert_eq!(
            i,
            CodeInfo { lang: "sh".into(), confirm: true, skip: true, title: Some("Deploy a prod".into()), cwd: Some("infra/aws".into()) }
        );
        assert_eq!(parse_info("").lang, "");
        assert_eq!(parse_info("rust ignore").lang, "rust");
        let i = parse_info("bash title='con espacios' desconocido=1 confirm=2");
        assert_eq!((i.title.as_deref(), i.confirm), (Some("con espacios"), false));
    }

    #[test]
    fn lenguajes_ejecutables() {
        for l in ["sh", "bash", "zsh", "fish", "shell", "console"] {
            assert!(is_exec_lang(l));
        }
        assert!(!is_exec_lang("text") && !is_exec_lang("python") && !is_exec_lang(""));
    }

    #[test]
    fn console_solo_comandos() {
        let t = "$ git fetch\nremote: Enumerating objects\n$ echo a \\\n> b\nsalida\n$ ls";
        assert_eq!(console_commands(t), "git fetch\necho a \\\nb\nls");
        assert_eq!(console_commands("solo salida"), "");
    }

    #[test]
    fn cwd_en_el_comando() {
        let mk = |cwd: &str| ExecBlock {
            index: 0,
            node: 0,
            info: CodeInfo { lang: "sh".into(), cwd: Some(cwd.into()), ..Default::default() },
            template: Template::parse("make {{t}}"),
            range: 0..0,
        };
        let v: HashMap<String, String> = [("t".to_owned(), "all".to_owned())].into();
        let root = std::path::Path::new("/p/app");
        assert_eq!(mk("infra").command(&v, Some(root)), "cd '/p/app/infra' && make all");
        assert_eq!(mk("infra").command(&v, None), "cd 'infra' && make all");
        assert_eq!(mk("/abs/o'k").command(&v, Some(root)), "cd '/abs/o'\\''k' && make all");
        assert_eq!(mk("~/src").command(&v, None), "cd ~/'src' && make all");
    }
}
