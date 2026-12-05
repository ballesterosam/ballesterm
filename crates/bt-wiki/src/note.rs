//! Una nota completa: frontmatter + bloques + bloques ejecutables.

use std::collections::HashMap;
use std::path::Path;

use crate::exec::{CodeInfo, ExecBlock, ParamSpec, collect_params, console_commands, fill_defaults, is_exec_lang, parse_info};
use crate::frontmatter::{self, Frontmatter};
use crate::markdown::{self, Block, Node};
use crate::params::Template;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Note {
    pub frontmatter: Frontmatter,
    /// Bloques del cuerpo; los rangos son desplazamientos en el texto completo de la nota.
    pub nodes: Vec<Node>,
    pub exec: Vec<ExecBlock>,
}

impl Note {
    pub fn parse(src: &str) -> Note {
        let (frontmatter, offset) = frontmatter::split(src);
        let mut nodes = markdown::parse_nodes(&src[offset..]);
        for n in &mut nodes {
            n.range = n.range.start + offset..n.range.end + offset;
        }
        let mut exec = Vec::new();
        for (node, n) in nodes.iter().enumerate() {
            let Block::Code { lang: Some(info), text } = &n.block else { continue };
            let info: CodeInfo = parse_info(info);
            if !is_exec_lang(&info.lang) {
                continue;
            }
            let command = if info.lang == "console" { console_commands(text) } else { text.clone() };
            if command.trim().is_empty() {
                continue;
            }
            exec.push(ExecBlock { index: exec.len(), node, info, template: Template::parse(&command), range: n.range.clone() });
        }
        Note { frontmatter, nodes, exec }
    }

    /// Título: el del frontmatter o, si falta, el nombre del fichero sin extensión.
    pub fn title(&self, path: &Path) -> String {
        self.frontmatter
            .title
            .clone()
            .unwrap_or_else(|| path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default())
    }

    /// Bloque ejecutable que contiene el desplazamiento `offset` (para `⌘⏎` con el cursor dentro).
    pub fn exec_at(&self, offset: usize) -> Option<&ExecBlock> {
        self.exec.iter().find(|b| b.range.contains(&offset))
    }

    /// Texto original del bloque ejecutable (antes de procesar `console`), para la etiqueta.
    pub fn exec_label(&self, b: &ExecBlock) -> String {
        let Block::Code { text, .. } = &self.nodes[b.node].block else { return String::new() };
        let shown = if b.info.lang == "console" { console_commands(text) } else { text.clone() };
        b.label(&shown)
    }

    /// Parámetros de un bloque.
    pub fn params_of(&self, block: &ExecBlock) -> Vec<ParamSpec> {
        collect_params([block], &self.frontmatter)
    }

    /// Parámetros de todos los bloques que "Run all" ejecutaría (los que no llevan `skip`).
    pub fn run_all_params(&self) -> Vec<ParamSpec> {
        collect_params(self.exec.iter().filter(|b| !b.info.skip), &self.frontmatter)
    }

    pub fn fill_defaults(&self, specs: &[ParamSpec], given: &HashMap<String, String>) -> HashMap<String, String> {
        fill_defaults(specs, given)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RUNBOOK: &str = "---\ntitle: Desplegar a staging\nparams:\n  env: { description: \"Entorno\", default: \"staging\", options: [staging, prod] }\n  version: { description: \"Tag de la imagen\" }\n---\n\n# Desplegar\n\nPrimero, comprobar la rama:\n\n```sh\ngit fetch && git status -sb\n```\n\n```sh confirm title=\"Deploy\"\n./deploy.sh --env {{env}} --version {{version|q}}\n```\n\n```text\nno ejecutable\n```\n\n```sh skip\nrm -rf {{peligro}}\n```\n\n```console\n$ echo {{env:dev}}\nsalida\n```\n";

    #[test]
    fn runbook_completo() {
        let n = Note::parse(RUNBOOK);
        assert_eq!(n.title(Path::new("/w/x.md")), "Desplegar a staging");
        assert_eq!(n.exec.len(), 4);
        assert_eq!(n.exec[1].info.title.as_deref(), Some("Deploy"));
        assert!(n.exec[1].info.confirm && n.exec[2].info.skip);
        assert_eq!(n.exec.iter().map(|b| b.index).collect::<Vec<_>>(), [0, 1, 2, 3]);
        assert_eq!(n.exec_label(&n.exec[0]), "git fetch && git status -sb");
        assert_eq!(n.exec_label(&n.exec[1]), "Deploy");
        assert_eq!(n.exec_label(&n.exec[3]), "echo {{env:dev}}");
    }

    #[test]
    fn parametros_y_valores() {
        let n = Note::parse(RUNBOOK);
        // Run all no incluye el bloque `skip` (`peligro`).
        let specs = n.run_all_params();
        assert_eq!(specs.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["env", "version"]);
        assert_eq!(specs[0].default.as_deref(), Some("staging"));
        assert_eq!(specs[0].options, ["staging", "prod"]);
        assert_eq!(specs[1].description.as_deref(), Some("Tag de la imagen"));
        let given: HashMap<String, String> = [("version".to_owned(), "v1 2".to_owned())].into();
        let vals = n.fill_defaults(&specs, &given);
        assert_eq!(n.exec[1].command(&vals, None), "./deploy.sh --env staging --version 'v1 2'");
        // El valor por defecto del frontmatter gana al inline (`{{env:dev}}`).
        assert_eq!(n.exec[3].command(&vals, None), "echo staging");
    }

    #[test]
    fn rangos_absolutos_y_exec_at() {
        let n = Note::parse(RUNBOOK);
        let b = &n.exec[0];
        assert!(RUNBOOK[b.range.clone()].starts_with("```sh\ngit fetch"));
        let inside = RUNBOOK.find("git status").unwrap();
        assert_eq!(n.exec_at(inside).map(|b| b.index), Some(0));
        assert!(n.exec_at(0).is_none());
    }

    #[test]
    fn sin_frontmatter_y_titulo_por_fichero() {
        let n = Note::parse("# Hola\n\n```bash\nls\n```\n");
        assert_eq!(n.title(Path::new("/w/mi nota.md")), "mi nota");
        assert_eq!(n.exec.len(), 1);
        assert!(Note::parse("").nodes.is_empty());
        // Bloques vacíos o `console` sin comandos no son ejecutables.
        let n = Note::parse("```sh\n\n```\n```console\nsolo salida\n```\n");
        assert!(n.exec.is_empty());
    }
}
