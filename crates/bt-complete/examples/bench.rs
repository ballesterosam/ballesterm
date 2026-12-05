//! `cargo run --release -p bt-complete --example bench`: p50/p95/máx del completado sobre el `$PATH`
//! y el directorio actuales.

use std::time::Instant;

use bt_complete::{Engine, Env};

fn main() {
    let cwd = std::env::current_dir().unwrap();
    let env = Env::from_process(cwd, Vec::new());
    let engine = Engine::new();
    let t = Instant::now();
    engine.warm(&env);
    println!("índice de $PATH: {:?}", t.elapsed());
    let cases = ["gi", "car", "git checkout ma", "git ch", "ls cr", "cat crates/b", "cargo run --bin ", "cd c"];
    let mut times = Vec::new();
    for _ in 0..50 {
        for line in cases {
            let t = Instant::now();
            let _ = engine.complete(line, line.len(), &env);
            times.push(t.elapsed());
        }
    }
    times.sort();
    println!("p50={:?} p95={:?} max={:?}", times[times.len() / 2], times[times.len() * 95 / 100], times.last().unwrap());
}
