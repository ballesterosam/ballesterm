// Fichero de muestra para la fixture de vim.
use std::collections::HashMap;

/// Cuenta palabras.
fn count(text: &str) -> HashMap<&str, usize> {
    let mut m = HashMap::new();
    for w in text.split_whitespace() {
        *m.entry(w).or_insert(0) += 1;
    }
    m
}

fn main() {
    let c = count("hola mundo hola");
    println!("{c:?} — ñandú ✓");
}
