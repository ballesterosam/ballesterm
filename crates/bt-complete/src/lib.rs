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
