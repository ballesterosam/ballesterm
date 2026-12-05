//! Criterio de la fase 3: completado con p95 < 30 ms (§9) sobre un `$PATH` real, un directorio con
//! muchos ficheros y un repositorio con cientos de ramas. El índice del `$PATH` está caliente
//! (se calienta al abrir el panel); el resto se lee en cada petición.

use std::fs;
use std::time::{Duration, Instant};

use bt_complete::{Engine, Env};

#[test]
fn p95_por_debajo_de_30_ms() {
    let d = std::env::temp_dir().join(format!("bt-complete-p95-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    let heads = d.join(".git/refs/heads/feature");
    fs::create_dir_all(&heads).unwrap();
    for i in 0..400 {
        fs::write(heads.join(format!("branch-{i}")), "x").unwrap();
    }
    fs::create_dir_all(d.join("src")).unwrap();
    for i in 0..1500 {
        fs::write(d.join("src").join(format!("file_{i}.rs")), "").unwrap();
    }
    fs::write(d.join("package.json"), r#"{"scripts":{"build":"x","dev":"y","test":"z"}}"#).unwrap();

    let env = Env::from_process(d.clone(), (0..300).map(|i| format!("alias{i}")).collect());
    let engine = Engine::new();
    engine.warm(&env);

    let cases: [&str; 9] = ["gi", "car", "git checkout fea", "git ch", "ls src/fi", "cat src/file_14", "npm run b", "cd s", "git commit --a"];
    let mut times = Vec::new();
    for _ in 0..30 {
        for line in cases {
            let t = Instant::now();
            let c = engine.complete(line, line.len(), &env);
            times.push(t.elapsed());
            assert!(!c.items.is_empty() || line == "cd s" || line == "gi", "sin resultados para {line:?}");
        }
    }
    times.sort();
    let p95 = times[times.len() * 95 / 100];
    eprintln!("completado: p50={:?} p95={:?} max={:?} ({} peticiones)", times[times.len() / 2], p95, times.last().unwrap(), times.len());
    assert!(p95 < Duration::from_millis(30), "p95 = {p95:?}");
    let _ = fs::remove_dir_all(&d);
}
