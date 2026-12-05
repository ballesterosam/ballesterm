# ballesterm — tareas locales

default:
    @just --list

# Arranca la app (release)
run:
    cargo build --release -p ballesterm-helper -p ballesterm-hook
    cargo run --release -p ballesterm

test:
    cargo test --workspace

# Construye target/bundle/ballesterm.app con firma ad hoc
bundle:
    scripts/bundle.sh

# Mide la configuración por defecto (native + asignador del sistema) y falla si hay regresión > 5 %
bench label="native-system" runs="5":
    cargo build --release -p ballesterm -p ballesterm-helper -p ballesterm-hook
    cargo run --release -q -p ballesterm-bench -- run --label {{label}} --runs {{runs}}
    cargo run --release -q -p ballesterm-bench -- check --label {{label}}

# Mide las 4 combinaciones de target-cpu × asignador (cada una en su propio target dir)
bench-matrix runs="5":
    #!/usr/bin/env bash
    set -euo pipefail
    cargo build --release -q -p ballesterm-bench
    for cpu in native apple-m1; do
      for alloc in system mimalloc; do
        dir="target/variants/$cpu-$alloc"
        feat=""; [ "$alloc" = mimalloc ] && feat="--features mimalloc"
        RUSTFLAGS="-C target-cpu=$cpu" CARGO_TARGET_DIR="$dir" cargo build --release -q -p ballesterm $feat
        ./target/release/ballesterm-bench run --label "$cpu-$alloc" --bin "$dir/release/ballesterm" --runs {{runs}}
      done
    done
