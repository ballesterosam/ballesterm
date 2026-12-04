//! §6.14: ninguna cadena visible en `bt-ui` sin pasar por `t!("id")`. Busca literales de texto
//! dentro de `.child(...)` en el código de vistas.

use std::path::Path;

fn rs_files(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            rs_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

#[test]
fn no_visible_string_literals() {
    let mut files = Vec::new();
    rs_files(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut files);
    let mut bad = Vec::new();
    for f in files {
        let src = std::fs::read_to_string(&f).unwrap();
        for (i, line) in src.lines().enumerate() {
            let l = line.trim_start();
            if l.starts_with("//") {
                continue;
            }
            // `.child("Texto")` o `.child(format!("Texto…"))` con letras.
            for pat in [".child(\"", ".child(format!(\""] {
                if let Some(pos) = line.find(pat) {
                    let rest = &line[pos + pat.len()..];
                    let text = rest.split('"').next().unwrap_or("");
                    // Glifos sueltos (•, ×, ⋮⋮) y puntuación no son texto traducible.
                    if text.chars().any(|c| c.is_alphabetic() && c.is_ascii()) {
                        bad.push(format!("{}:{}: {}", f.display(), i + 1, line.trim()));
                    }
                }
            }
        }
    }
    assert!(bad.is_empty(), "literales sin t!(): \n{}", bad.join("\n"));
}
