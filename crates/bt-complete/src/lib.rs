//! Motor de completado (§3.5). Sin GPUI ni E/S de UI: recibe la línea y el cursor y devuelve
//! candidatos. Todo el trabajo cabe en un presupuesto de 30 ms (`Engine::complete` corta los
//! proveedores lentos al agotarse) y se ejecuta fuera del hilo de UI.

mod commands;
mod git;
mod paths;
mod rank;
mod scripts;
mod specs;
mod ssh;
mod token;

use std::ops::Range;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub use token::{tokenize, Context};

/// Presupuesto total de una petición.
pub const BUDGET: Duration = Duration::from_millis(30);
/// Máximo de candidatos devueltos.
pub const MAX_ITEMS: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Command,
    Alias,
    Dir,
    File,
    Subcommand,
    Option,
    GitRef,
    Script,
    Host,
}

impl Kind {
    /// Icono de una letra para el menú.
    pub fn icon(self) -> &'static str {
        match self {
            Kind::Command => "›",
            Kind::Alias => "≈",
            Kind::Dir => "▸",
            Kind::File => "·",
            Kind::Subcommand => "◆",
            Kind::Option => "-",
            Kind::GitRef => "⎇",
            Kind::Script => "▶",
            Kind::Host => "@",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    /// Texto que sustituye al token (ya escapado).
    pub insert: String,
    /// Texto visible en el menú.
    pub display: String,
    pub kind: Kind,
    pub desc: Option<String>,
    pub score: u32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Completion {
    /// Bytes de la línea que se sustituyen (el token bajo el cursor).
    pub replace: Range<usize>,
    pub items: Vec<Candidate>,
}

impl Completion {
    /// Prefijo común de todos los candidatos (para insertarlo antes de abrir el menú).
    pub fn common_prefix(&self) -> String {
        let mut it = self.items.iter().map(|c| c.insert.as_str());
        let Some(first) = it.next() else { return String::new() };
        let mut len = first.len();
        for s in it {
            len = first.bytes().zip(s.bytes()).take(len).take_while(|(a, b)| a == b).count();
        }
        while !first.is_char_boundary(len) {
            len -= 1;
        }
        first[..len].to_owned()
    }
}

/// Entorno de la petición: lo que el shell sabe y el motor no puede adivinar.
#[derive(Clone, Debug, Default)]
pub struct Env {
    pub cwd: PathBuf,
    pub home: Option<PathBuf>,
    /// Directorios de `$PATH`.
    pub path_dirs: Vec<PathBuf>,
    /// Alias y funciones públicas (633;P).
    pub aliases: Vec<String>,
}

impl Env {
    pub fn from_process(cwd: PathBuf, aliases: Vec<String>) -> Self {
        let path_dirs = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
        Self { cwd, home: std::env::var_os("HOME").map(PathBuf::from), path_dirs, aliases }
    }
}

/// Estado compartido entre peticiones (índice de ejecutables con caché por mtime).
pub struct Engine {
    commands: Mutex<commands::Index>,
    specs: std::collections::HashMap<String, specs::Spec>,
}

impl Default for Engine {
    fn default() -> Self {
        Self::new()
    }
}

impl Engine {
    pub fn new() -> Self {
        Self::with_spec_dir(None)
    }

    /// `dir`: especificaciones del usuario (`*.toml`), que sustituyen a las embebidas del mismo comando.
    pub fn with_spec_dir(dir: Option<&std::path::Path>) -> Self {
        Self { commands: Mutex::default(), specs: specs::load(dir) }
    }

    /// Calienta el índice de `$PATH` (llamar en segundo plano al abrir el panel).
    pub fn warm(&self, env: &Env) {
        self.commands.lock().unwrap().refresh(&env.path_dirs, Instant::now() + Duration::from_millis(500));
    }

    pub fn complete(&self, line: &str, cursor: usize, env: &Env) -> Completion {
        self.complete_within(line, cursor, env, Instant::now() + BUDGET)
    }

    pub fn complete_within(&self, line: &str, cursor: usize, env: &Env, deadline: Instant) -> Completion {
        let cursor = cursor.min(line.len());
        let ctx = tokenize(line, cursor);
        let mut items: Vec<Candidate> = Vec::new();
        let word = ctx.current.as_str();
        let path_like = word.contains('/') || word.starts_with('~') || word.starts_with('.');

        if ctx.is_command_position {
            if path_like {
                paths::complete(&ctx, env, paths::Only::Executables, &mut items);
            } else {
                let mut idx = self.commands.lock().unwrap();
                idx.refresh(&env.path_dirs, deadline);
                commands::complete(&idx, env, word, &mut items);
            }
        } else if let Some(cmd) = ctx.command.as_deref() {
            self.arguments(cmd, &ctx, env, deadline, &mut items);
        }
        rank::finish(word, &mut items);
        Completion { replace: ctx.start..cursor, items }
    }
}

/// Estado del primer token de la línea para el resaltado.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Highlight {
    /// Comando, alias, builtin, función o ruta existente.
    Valid,
    /// Aún se está escribiendo (o no se puede saber): sin color.
    Pending,
    /// No existe.
    Invalid,
}

/// Rango (bytes) de la primera palabra de la línea, saltando asignaciones `A=b`.
pub fn first_word(line: &str) -> Option<Range<usize>> {
    let mut pos = 0;
    loop {
        let rest = &line[pos..];
        let start = pos + (rest.len() - rest.trim_start().len());
        let tail = &line[start..];
        let len = tail.find(|c: char| c.is_whitespace() || ";|&()".contains(c)).unwrap_or(tail.len());
        if len == 0 {
            return None;
        }
        let w = &tail[..len];
        let is_assign = w.split_once('=').is_some_and(|(k, _)| !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'));
        if is_assign && start + len < line.len() {
            pos = start + len;
            continue;
        }
        return Some(start..start + len);
    }
}

impl Engine {
    /// ¿Existe `word` como comando? `complete`: el token ya está terminado (hay algo detrás).
    /// Nunca bloquea: si el índice se está construyendo, devuelve `Pending`.
    pub fn classify(&self, word: &str, complete: bool, cwd: &std::path::Path, home: Option<&std::path::Path>, is_alias: &dyn Fn(&str) -> bool) -> Highlight {
        if word.is_empty() || word.contains(['\'', '"', '$', '`', '\\', '*', '?', '{', '}', '<', '>']) || word.starts_with('-') && word.len() > 1 {
            return Highlight::Pending;
        }
        let verdict = |found: bool| if found { Highlight::Valid } else if complete { Highlight::Invalid } else { Highlight::Pending };
        if word.contains('/') || word.starts_with('~') || word.starts_with('.') {
            let p = if let Some(r) = word.strip_prefix("~/") {
                home.map(|h| h.join(r))
            } else if word == "~" {
                home.map(|h| h.to_path_buf())
            } else if word.starts_with('/') {
                Some(std::path::PathBuf::from(word))
            } else {
                Some(cwd.join(word))
            };
            use std::os::unix::fs::PermissionsExt;
            return verdict(p.and_then(|p| std::fs::metadata(p).ok()).is_some_and(|m| m.is_dir() || m.permissions().mode() & 0o111 != 0));
        }
        if is_alias(word) || commands::BUILTIN_NAMES.contains(&word) || commands::KEYWORDS.contains(&word) {
            return Highlight::Valid;
        }
        let Ok(idx) = self.commands.try_lock() else { return Highlight::Pending };
        if idx.is_empty() {
            return Highlight::Pending;
        }
        if idx.contains(word) {
            return Highlight::Valid;
        }
        // Mientras se escribe, un prefijo de comando existente no es un error todavía.
        if !complete && (idx.has_prefix(word) || commands::BUILTIN_NAMES.iter().any(|b| b.starts_with(word))) {
            return Highlight::Pending;
        }
        verdict(false)
    }
}

impl Engine {
    /// Candidatos de un argumento según el comando: especificación, scripts, SSH o rutas.
    fn arguments(&self, cmd: &str, ctx: &Context, env: &Env, deadline: Instant, out: &mut Vec<Candidate>) {
        let word = ctx.current.as_str();
        let positional: Vec<&str> = ctx.args.iter().map(String::as_str).filter(|a| !a.starts_with('-')).collect();
        let last = ctx.args.last().map(String::as_str);
        let mut want = specs::Want::Paths;
        if let Some(spec) = self.specs.get(cmd) {
            want = spec.wants(&positional, last, word, out);
        } else {
            match cmd {
                "cd" | "pushd" | "rmdir" => want = specs::Want::Dirs,
                "make" | "gmake" => want = specs::Want::MakeTargets,
                "just" => want = specs::Want::JustRecipes,
                "ssh" | "scp" | "sftp" | "mosh" => want = specs::Want::Hosts,
                _ => {}
            }
        }
        if Instant::now() >= deadline || (word.starts_with('-') && want != specs::Want::Paths) {
            return;
        }
        match want {
            specs::Want::Nothing => {}
            specs::Want::Paths => paths::complete(ctx, env, paths::Only::Any, out),
            specs::Want::Dirs => paths::complete(ctx, env, paths::Only::Dirs, out),
            specs::Want::GitRefs => git::refs(env, out),
            specs::Want::NpmScripts => scripts::npm(env, out),
            specs::Want::CargoTargets => scripts::cargo(env, last, out),
            specs::Want::MakeTargets => scripts::make(env, out),
            specs::Want::JustRecipes => scripts::just(env, out),
            specs::Want::Hosts => {
                ssh::hosts(env, out);
                if word.contains('/') || word.starts_with('.') || word.starts_with('~') {
                    paths::complete(ctx, env, paths::Only::Any, out);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
