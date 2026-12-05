use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use super::*;

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("bt-complete-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

fn exe(dir: &Path, name: &str) {
    let p = dir.join(name);
    fs::write(&p, "#!/bin/sh\n").unwrap();
    fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
}

fn env(cwd: &Path, bin: &Path) -> Env {
    Env { cwd: cwd.to_path_buf(), home: Some(cwd.to_path_buf()), path_dirs: vec![bin.to_path_buf()], aliases: vec!["gst".into(), "ll".into()] }
}

fn names(c: &Completion) -> Vec<&str> {
    c.items.iter().map(|i| i.display.as_str()).collect()
}

#[test]
fn tokenizador_posiciones_y_comillas() {
    let c = tokenize("git commit -m 'hola mun", 23);
    assert_eq!(c.command.as_deref(), Some("git"));
    assert_eq!(c.args, ["commit", "-m"]);
    assert_eq!(c.current, "hola mun");
    assert_eq!(c.quote, Some('\''));
    assert!(!c.is_command_position);

    let c = tokenize("ls | gr", 7);
    assert!(c.is_command_position);
    assert_eq!(c.current, "gr");
    assert_eq!(c.start, 5);

    let c = tokenize("cd a && FOO=1 car", 17);
    assert!(c.is_command_position, "tras `&&` y una asignación sigue siendo posición de comando");

    let c = tokenize("echo $(gi", 9);
    assert!(c.is_command_position);

    let c = tokenize("cat my\\ fi", 10);
    assert_eq!(c.current, "my fi");
    assert_eq!(c.start, 4);

    let c = tokenize("git ", 4);
    assert_eq!(c.current, "");
    assert_eq!(c.start, 4);
    assert_eq!(c.command.as_deref(), Some("git"));
}

#[test]
fn comandos_del_path_alias_y_builtins() {
    let d = tmp("cmds");
    let bin = d.join("bin");
    fs::create_dir_all(&bin).unwrap();
    exe(&bin, "cargo");
    exe(&bin, "carthage");
    fs::write(bin.join("no-exec"), "x").unwrap();
    let e = Engine::new();
    let env = env(&d, &bin);
    let c = e.complete("car", 3, &env);
    assert_eq!(names(&c)[..2], ["cargo", "carthage"]);
    assert_eq!(c.replace, 0..3);
    assert!(!names(&e.complete("no-", 3, &env)).contains(&"no-exec"));
    let c = e.complete("gs", 2, &env);
    assert!(names(&c).contains(&"gst"), "alias: {:?}", names(&c));
    assert!(names(&e.complete("ech", 3, &env)).contains(&"echo"));
    assert!(e.complete("", 0, &env).items.is_empty());
}

#[test]
fn indice_del_path_se_refresca() {
    let d = tmp("refresh");
    let bin = d.join("bin");
    fs::create_dir_all(&bin).unwrap();
    exe(&bin, "alpha");
    let e = Engine::new();
    let env = env(&d, &bin);
    assert_eq!(names(&e.complete("alp", 3, &env)), ["alpha"]);
    std::thread::sleep(std::time::Duration::from_millis(30));
    exe(&bin, "alpine");
    // El mtime del directorio cambia: el índice se reescanea solo.
    assert!(names(&e.complete("alp", 3, &env)).contains(&"alpine"));
}

#[test]
fn rutas_escapes_y_ocultos() {
    let d = tmp("paths");
    fs::create_dir_all(d.join("src/deep")).unwrap();
    fs::write(d.join("src/main.rs"), "").unwrap();
    fs::write(d.join("src/my file.txt"), "").unwrap();
    fs::write(d.join("src/.hidden"), "").unwrap();
    let e = Engine::new();
    let env = env(&d, &d);
    let c = e.complete("cat src/", 8, &env);
    assert!(names(&c).contains(&"main.rs") && names(&c).contains(&"deep/"));
    assert!(!names(&c).contains(&".hidden"));
    let f = c.items.iter().find(|i| i.display == "my file.txt").unwrap();
    assert_eq!(f.insert, "src/my\\ file.txt");
    assert!(names(&e.complete("cat src/.", 9, &env)).contains(&".hidden"));
    // Difuso sobre el último componente.
    assert_eq!(names(&e.complete("cat src/mrs", 11, &env))[0], "main.rs");
    // `cd` solo directorios.
    assert_eq!(names(&e.complete("cd src/", 7, &env)), ["deep/"]);
    // Entre comillas no se escapa y se cierra la comilla.
    let c = e.complete("cat 'src/my", 11, &env);
    assert_eq!(c.items[0].insert, "src/my file.txt'");
    // `~/`
    assert!(names(&e.complete("ls ~/s", 6, &env)).contains(&"src/"));
}

#[test]
fn especificaciones_subcomandos_opciones_y_flags() {
    let d = tmp("specs");
    let e = Engine::new();
    let env = env(&d, &d);
    let c = e.complete("git ch", 6, &env);
    assert!(names(&c).contains(&"checkout") && names(&c).contains(&"cherry-pick"));
    assert_eq!(c.items.iter().find(|i| i.display == "checkout").unwrap().kind, Kind::Subcommand);
    let c = e.complete("git commit --am", 15, &env);
    assert_eq!(names(&c), ["--amend"]);
    let c = e.complete("npm ru", 6, &env);
    assert_eq!(names(&c), ["run"]);
    // Subcomandos anidados.
    assert!(names(&e.complete("docker compose u", 16, &env)).contains(&"up"));
    assert!(names(&e.complete("git stash p", 11, &env)).contains(&"pop"));
    // `git stash` no ofrece ramas tras su subcomando `pop`.
    assert!(e.complete("git stash pop ", 14, &env).items.is_empty());
}

#[test]
fn git_ramas_etiquetas_y_packed_refs() {
    let d = tmp("git");
    let g = d.join(".git");
    fs::create_dir_all(g.join("refs/heads/feature")).unwrap();
    fs::create_dir_all(g.join("refs/tags")).unwrap();
    fs::create_dir_all(g.join("refs/remotes/origin")).unwrap();
    fs::write(g.join("refs/heads/main"), "x").unwrap();
    fs::write(g.join("refs/heads/feature/login"), "x").unwrap();
    fs::write(g.join("refs/tags/v1"), "x").unwrap();
    fs::write(g.join("refs/remotes/origin/HEAD"), "x").unwrap();
    fs::write(g.join("packed-refs"), "# pack-refs\nabc refs/heads/packed\n^def\nabc refs/remotes/origin/dev\n").unwrap();
    let sub = d.join("a/b");
    fs::create_dir_all(&sub).unwrap();
    let e = Engine::new();
    let env = env(&sub, &d);
    let c = e.complete("git checkout ", 13, &env);
    let n = names(&c);
    for want in ["main", "feature/login", "v1", "packed", "origin/dev"] {
        assert!(n.contains(&want), "falta {want}: {n:?}");
    }
    assert!(!n.contains(&"origin/HEAD"));
    assert_eq!(names(&e.complete("git switch fl", 13, &env))[0], "feature/login");
    // Las ramas locales van antes que las etiquetas.
    let pos = |x| n.iter().position(|y| *y == x).unwrap();
    assert!(pos("main") < pos("v1"));
}

#[test]
fn scripts_npm_make_just_y_cargo() {
    let d = tmp("scripts");
    fs::write(d.join("package.json"), r#"{"name":"x","scripts":{"build":"vite build","dev":"vite","test:unit":"vitest"}}"#).unwrap();
    fs::write(d.join("Makefile"), "CC=gcc\n.PHONY: all\nall: build\nbuild:\n\techo\nclean:\n\trm\n%.o: %.c\n").unwrap();
    fs::write(d.join("justfile"), "set shell := [\"bash\"]\n# Run tests\ntest:\n  cargo test\nbench label=\"x\":\n  true\n").unwrap();
    fs::create_dir_all(d.join("examples")).unwrap();
    fs::write(d.join("examples/bench.rs"), "").unwrap();
    fs::write(d.join("Cargo.toml"), "[package]\nname = \"demo\"\n").unwrap();
    let e = Engine::new();
    let env = env(&d, &d);
    let c = e.complete("npm run ", 8, &env);
    assert_eq!(names(&c).iter().copied().collect::<std::collections::BTreeSet<_>>(), ["build", "dev", "test:unit"].into());
    assert_eq!(c.items.iter().find(|i| i.display == "build").unwrap().desc.as_deref(), Some("vite build"));
    assert_eq!(names(&e.complete("pnpm run te", 11, &env)), ["test:unit"]);
    let m = e.complete("make ", 5, &env);
    assert!(names(&m).contains(&"build") && names(&m).contains(&"clean") && names(&m).contains(&"all"));
    assert!(!names(&m).iter().any(|n| n.contains('%') || n.contains("PHONY")), "{:?}", names(&m));
    let j = e.complete("just ", 5, &env);
    assert_eq!(names(&j).iter().copied().collect::<std::collections::BTreeSet<_>>(), ["bench", "test"].into());
    assert_eq!(j.items.iter().find(|i| i.display == "test").unwrap().desc.as_deref(), Some("Run tests"));
    assert_eq!(names(&e.complete("cargo run --example ", 20, &env)), ["bench"]);
    assert_eq!(names(&e.complete("cargo run --bin ", 16, &env)), ["demo"]);
}

#[test]
fn ssh_hosts() {
    let d = tmp("ssh");
    fs::create_dir_all(d.join(".ssh")).unwrap();
    fs::write(d.join(".ssh/config"), "Host prod staging\n  HostName x\nHost *\n  User y\nHost !bad\n").unwrap();
    fs::write(d.join(".ssh/known_hosts"), "github.com,140.82.1.1 ssh-ed25519 AAAA\n|1|hash|x ssh-rsa BBBB\n[box.local]:2222 ssh-rsa CCCC\n").unwrap();
    let e = Engine::new();
    let env = env(&d, &d);
    let n = names(&e.complete("ssh ", 4, &env)).into_iter().map(String::from).collect::<Vec<_>>();
    for want in ["prod", "staging", "github.com", "box.local"] {
        assert!(n.iter().any(|x| x == want), "falta {want}: {n:?}");
    }
    assert!(!n.iter().any(|x| x.contains('*') || x.contains('|') || x == "bad"));
    assert_eq!(names(&e.complete("ssh pr", 6, &env)), ["prod"]);
}

#[test]
fn especificaciones_del_usuario_ganan() {
    let d = tmp("userspec");
    let sd = d.join("specs");
    fs::create_dir_all(&sd).unwrap();
    fs::write(sd.join("mytool.toml"), "desc='x'\n[sub.deploy]\ndesc='Deploy it'\n[sub.rollback]\n").unwrap();
    fs::write(sd.join("git.toml"), "desc='mine'\n[sub.only]\ndesc='the only one'\n").unwrap();
    fs::write(sd.join("broken.toml"), "esto no es toml [[[").unwrap();
    let e = Engine::with_spec_dir(Some(&sd));
    let env = env(&d, &d);
    assert_eq!(names(&e.complete("mytool d", 8, &env)), ["deploy"]);
    assert_eq!(names(&e.complete("git ", 4, &env)), ["only"]);
}

#[test]
fn prefijo_comun() {
    let c = |ins: &[&str]| Completion {
        replace: 0..0,
        items: ins.iter().map(|s| Candidate { insert: (*s).into(), display: (*s).into(), kind: Kind::File, desc: None, score: 0 }).collect(),
    };
    assert_eq!(c(&["src/main.rs", "src/mod.rs"]).common_prefix(), "src/m");
    assert_eq!(c(&["a"]).common_prefix(), "a");
    assert_eq!(c(&[]).common_prefix(), "");
    assert_eq!(c(&["ñu", "ña"]).common_prefix(), "ñ");
}

#[test]
fn presupuesto_agotado_no_cuelga() {
    let d = tmp("deadline");
    let e = Engine::new();
    let env = env(&d, &d);
    let t = std::time::Instant::now();
    let _ = e.complete_within("git checkout ", 13, &env, t);
    assert!(t.elapsed() < std::time::Duration::from_millis(200));
}

#[test]
fn primera_palabra() {
    assert_eq!(first_word("git status"), Some(0..3));
    assert_eq!(first_word("  FOO=1 BAR=2 cargo run"), Some(14..19));
    assert_eq!(first_word("FOO=1"), Some(0..5), "solo una asignación: se queda como palabra");
    assert_eq!(first_word("ls;pwd"), Some(0..2));
    assert_eq!(first_word("   "), None);
}

#[test]
fn clasifica_el_primer_token() {
    let d = tmp("classify");
    let bin = d.join("bin");
    fs::create_dir_all(&bin).unwrap();
    exe(&bin, "cargo");
    fs::write(d.join("script.sh"), "x").unwrap();
    exe(&d, "run.sh");
    let e = Engine::new();
    let env = env(&d, &bin);
    let alias = |w: &str| w == "gst";
    let cl = |w: &str, complete: bool| e.classify(w, complete, &d, Some(&d), &alias);
    // Sin índice aún: no se puede afirmar nada.
    assert_eq!(cl("cargo", true), Highlight::Pending);
    e.warm(&env);
    assert_eq!(cl("cargo", true), Highlight::Valid);
    assert_eq!(cl("gst", true), Highlight::Valid, "alias");
    assert_eq!(cl("cd", true), Highlight::Valid, "builtin");
    assert_eq!(cl("if", true), Highlight::Valid, "palabra reservada");
    assert_eq!(cl("nopee", true), Highlight::Invalid);
    assert_eq!(cl("car", false), Highlight::Pending, "prefijo mientras se escribe");
    assert_eq!(cl("zzz", false), Highlight::Pending, "sin terminar no se marca error");
    assert_eq!(cl("./run.sh", true), Highlight::Valid);
    assert_eq!(cl("./script.sh", true), Highlight::Invalid, "sin permiso de ejecución");
    assert_eq!(cl("./nada", true), Highlight::Invalid);
    assert_eq!(cl("\"quoted\"", true), Highlight::Pending);
    assert_eq!(cl("$VAR", true), Highlight::Pending);
}
