//! Especificaciones TOML de comandos (`specs/*.toml`, embebidas) y las del usuario
//! (`~/.config/ballesterm/completions/specs/*.toml`, que ganan a las embebidas).
//!
//! ```toml
//! desc = "…"                 # descripción del comando
//! arg = "paths"              # qué se completa en posiciones libres
//! [options]                  # opciones en esta posición: "-x" = "descripción"
//! [flags]                    # opciones que toman valor: "--bin" = "cargo-target"
//! [sub.commit]               # subcomandos (anidables con [sub.a.sub.b])
//! ```

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use serde::Deserialize;

use crate::{Candidate, Kind};

/// Qué completar en la posición actual.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Want {
    Nothing,
    Paths,
    Dirs,
    GitRefs,
    NpmScripts,
    CargoTargets,
    MakeTargets,
    JustRecipes,
    Hosts,
}

fn want_of(s: &str) -> Want {
    match s {
        "none" => Want::Nothing,
        "dirs" => Want::Dirs,
        "git-ref" => Want::GitRefs,
        "script" => Want::NpmScripts,
        "cargo-target" => Want::CargoTargets,
        "make-target" => Want::MakeTargets,
        "just-recipe" => Want::JustRecipes,
        "host" => Want::Hosts,
        _ => Want::Paths,
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Spec {
    pub desc: String,
    pub arg: Option<String>,
    pub options: BTreeMap<String, String>,
    pub flags: BTreeMap<String, String>,
    pub sub: BTreeMap<String, Spec>,
}

impl Spec {
    /// Añade a `out` los subcomandos u opciones válidos aquí y devuelve qué más completar.
    /// `positional`: palabras sin `-` ya escritas tras el comando; `last`: la palabra anterior.
    pub fn wants(&self, positional: &[&str], last: Option<&str>, word: &str, out: &mut Vec<Candidate>) -> Want {
        let mut node = self;
        let mut used = 0;
        for p in positional {
            match node.sub.get(*p) {
                Some(n) => {
                    node = n;
                    used += 1;
                }
                None => break,
            }
        }
        let extra = positional.len() - used; // posicionales ya consumidos por `arg`
        if let Some(f) = last.and_then(|l| node.flags.get(l)) {
            return want_of(f);
        }
        if word.starts_with('-') {
            let opts = node.options.iter().map(|(k, d)| (k, d.as_str()));
            let flags = node.flags.keys().map(|k| (k, ""));
            for (k, d) in opts.chain(flags) {
                out.push(Candidate { insert: k.clone(), display: k.clone(), kind: Kind::Option, desc: (!d.is_empty()).then(|| d.to_owned()), score: 3 });
            }
            return Want::Nothing;
        }
        if extra == 0 && !node.sub.is_empty() {
            for (k, n) in &node.sub {
                out.push(Candidate { insert: k.clone(), display: k.clone(), kind: Kind::Subcommand, desc: (!n.desc.is_empty()).then(|| n.desc.clone()), score: 6 });
            }
        }
        match &node.arg {
            Some(a) => want_of(a),
            None if node.sub.is_empty() => Want::Paths,
            None => Want::Nothing,
        }
    }
}

const EMBEDDED: [(&str, &str); 9] = [
    ("git", include_str!("../specs/git.toml")),
    ("npm", include_str!("../specs/npm.toml")),
    ("pnpm", include_str!("../specs/pnpm.toml")),
    ("yarn", include_str!("../specs/yarn.toml")),
    ("cargo", include_str!("../specs/cargo.toml")),
    ("docker", include_str!("../specs/docker.toml")),
    ("kubectl", include_str!("../specs/kubectl.toml")),
    ("brew", include_str!("../specs/brew.toml")),
    ("gh", include_str!("../specs/gh.toml")),
];

/// Carga las embebidas y, encima, las de `user_dir` (si existe). Las que no parseen se ignoran con un aviso.
pub fn load(user_dir: Option<&Path>) -> HashMap<String, Spec> {
    let mut map = HashMap::new();
    for (name, txt) in EMBEDDED {
        match toml::from_str::<Spec>(txt) {
            Ok(s) => {
                map.insert(name.to_owned(), s);
            }
            Err(e) => tracing::warn!("spec {name} embebida inválida: {e}"),
        }
    }
    if let Some(dir) = user_dir {
        if let Ok(rd) = std::fs::read_dir(dir) {
            for e in rd.flatten() {
                let p = e.path();
                if p.extension().and_then(|x| x.to_str()) != Some("toml") {
                    continue;
                }
                let Some(name) = p.file_stem().and_then(|n| n.to_str()).map(str::to_owned) else { continue };
                match std::fs::read_to_string(&p).map_err(|e| e.to_string()).and_then(|t| toml::from_str::<Spec>(&t).map_err(|e| e.to_string())) {
                    Ok(s) => {
                        map.insert(name, s);
                    }
                    Err(e) => tracing::warn!("spec {} inválida: {e}", p.display()),
                }
            }
        }
    }
    map
}
