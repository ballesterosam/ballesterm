//! ballesterm-bench: lanza los escenarios del binario, guarda el histórico y detecta regresiones (§5.1).
//!
//!   ballesterm-bench run   [--bin PATH] [--label CONFIG] [--runs N] [--scenario NAME|all]
//!   ballesterm-bench check [--label CONFIG]

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const HISTORY: &str = "bench/history.csv";
const HEADER: &str = "timestamp,commit,config,scenario,metric,value";
const THRESHOLD: f64 = 0.05;
const WINDOW: usize = 5;
/// Métricas que bloquean con el umbral del 5 %: las estables entre ejecuciones de la misma build.
/// El resto (RSS con terminal, eco en µs, máximos, hueco de frames, hilos) es informativo: su ruido
/// supera el 5 % sin cambios de código (ADR 0001).
const GATED: [(&str, &str); 17] = [
    ("latency", "key_to_paint_p95_ms"),
    ("latency", "key_to_paint_p99_ms"),
    ("startup", "to_first_prompt_ms"),
    ("throughput", "total_s"),
    ("idle-rss-empty", "phys_footprint_mb"),
    // 0 frames en reposo = 0 % de CPU (§5): cualquier frame es regresión.
    ("idle-rss", "idle_frames"),
    ("idle-rss-empty", "idle_frames"),
    // Los atajos de panel deben funcionar de extremo a extremo y no dejar frames en reposo.
    ("panes", "failures"),
    ("panes", "idle_frames"),
    ("session", "failures"),
    // Barra derecha abierta: debe abrirse, cambiar de sección y no dejar frames en reposo; el
    // auxiliar inactivo cabe en 15 MB y no gasta CPU (`failures` lo comprueba).
    ("agents-panel", "failures"),
    ("agents-panel", "idle_frames"),
    ("ports", "failures"),
    ("ports", "idle_frames"),
    ("helper-idle", "failures"),
    // Wiki: árbol abierto, cambio externo reflejado en < 500 ms (`failures` lo comprueba) y 0 frames en reposo.
    ("wiki", "failures"),
    ("wiki", "idle_frames"),
];

fn gated(scenario: &str, metric: &str) -> bool {
    GATED.iter().any(|&(s, m)| s == scenario && m == metric)
}
const DATA_SIZE: usize = 100 * 1024 * 1024;

struct Opts {
    bin: PathBuf,
    label: String,
    runs: usize,
    scenarios: Vec<String>,
}

fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let get = |f: &str| argv.iter().position(|a| a == f).and_then(|i| argv.get(i + 1)).cloned();
    let label = get("--label").unwrap_or_else(|| "native-system".into());
    let code = match argv.first().map(String::as_str) {
        Some("run") => {
            let all = ["startup", "idle-rss", "idle-rss-empty", "idle-rss-10", "latency", "throughput", "scroll", "new-tab", "panes", "session", "agents-panel", "ports", "helper-idle", "wiki"];
            let scenarios = match get("--scenario").as_deref() {
                None | Some("all") => all.iter().map(|s| s.to_string()).collect(),
                Some(s) => vec![s.to_owned()],
            };
            let opts = Opts {
                bin: get("--bin").map(PathBuf::from).unwrap_or_else(|| "target/release/ballesterm".into()),
                label,
                runs: get("--runs").and_then(|v| v.parse().ok()).unwrap_or(5),
                scenarios,
            };
            run(&opts)
        }
        Some("check") => check(&label),
        _ => {
            eprintln!("uso: ballesterm-bench run|check [--label CONFIG] [--bin PATH] [--runs N] [--scenario NAME]");
            2
        }
    };
    std::process::exit(code);
}

fn now_ns() -> u64 {
    let mut ts = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: ts válido. Mismo reloj que `bt_term::marks::now_ns`.
    unsafe { libc::clock_gettime(libc::CLOCK_UPTIME_RAW, &mut ts) };
    ts.tv_sec as u64 * 1_000_000_000 + ts.tv_nsec as u64
}

fn commit() -> String {
    Command::new("git")
        .args(["rev-parse", "--short", "HEAD"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .unwrap_or_else(|| "none".into())
}

/// Fichero de 100 MB determinista: texto ASCII con secuencias SGR intercaladas.
fn data_file() -> PathBuf {
    let path = PathBuf::from("target/bench-data/100mb.txt");
    if fs::metadata(&path).is_ok_and(|m| m.len() as usize == DATA_SIZE) {
        return path;
    }
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut w = BufWriter::new(fs::File::create(&path).unwrap());
    let mut written = 0;
    let mut i: u64 = 0;
    while written < DATA_SIZE {
        let line = if i.is_multiple_of(4) {
            format!("\x1b[3{}m{:06} \x1b[1mERROR\x1b[0m the quick brown fox jumps over the lazy dog {}\n", i % 8, i % 1_000_000, i)
        } else {
            format!("{:06} lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do eiusmod {}\n", i % 1_000_000, i)
        };
        let take = line.len().min(DATA_SIZE - written);
        w.write_all(&line.as_bytes()[..take]).unwrap();
        written += take;
        i += 1;
    }
    w.flush().unwrap();
    path
}

/// Con la pantalla bloqueada macOS no entrega frames y las mediciones no valen.
fn screen_locked() -> bool {
    Command::new("ioreg")
        .args(["-n", "Root", "-d1"])
        .output()
        .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains("\"CGSSessionScreenIsLocked\"=Yes"))
}

fn run_once(bin: &Path, scenario: &str) -> Result<BTreeMap<String, f64>, String> {
    if screen_locked() {
        return Err("la pantalla está bloqueada: sin frames no se puede medir".into());
    }
    let mut cmd = Command::new(bin);
    match scenario {
        "idle-rss-empty" => cmd.args(["--bench", "idle-rss", "--empty-window"]),
        "idle-rss-10" => cmd.args(["--bench", "idle-rss", "--sessions", "10"]),
        "throughput" => cmd.args(["--bench", "throughput", "--file"]).arg(data_file()),
        s => cmd.args(["--bench", s]),
    };
    cmd.stdout(Stdio::piped()).stderr(Stdio::null());
    cmd.env("BALLESTERM_BENCH_T0", now_ns().to_string());
    let child = cmd.spawn().map_err(|e| format!("no se pudo lanzar {}: {e}", bin.display()))?;
    let pid = child.id();
    let start = Instant::now();
    // Vigilante: mata el proceso si se cuelga.
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(180));
        // SAFETY: señal a un pid nuestro (si ya terminó, falla sin efecto o el pid no se ha reciclado aún).
        unsafe { libc::kill(pid as i32, libc::SIGKILL) };
    });
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let line = stdout.lines().rev().find(|l| l.starts_with('{')).ok_or_else(|| {
        format!("{scenario}: sin resultado tras {:.1}s (status {})", start.elapsed().as_secs_f64(), out.status)
    })?;
    let m = parse_metrics(line).ok_or_else(|| format!("{scenario}: JSON inesperado: {line}"))?;
    if m.values().any(|v| v.is_nan()) || m.get("samples") == Some(&0.0) {
        return Err(format!("{scenario}: medición inválida (¿ventana oculta o pantalla bloqueada?): {line}"));
    }
    Ok(m)
}

/// Parsea `{"scenario":"x","metrics":{"a":1.0,"b":2.0}}` (formato propio, sin anidar).
fn parse_metrics(line: &str) -> Option<BTreeMap<String, f64>> {
    let body = line.split("\"metrics\":{").nth(1)?.trim_end_matches('}');
    body.split(',')
        .filter(|kv| !kv.is_empty())
        .map(|kv| {
            let (k, v) = kv.split_once(':')?;
            Some((k.trim_matches('"').to_owned(), v.parse().unwrap_or(f64::NAN)))
        })
        .collect()
}

fn median(v: &mut [f64]) -> f64 {
    v.sort_by(f64::total_cmp);
    let n = v.len();
    if n == 0 {
        f64::NAN
    } else if n % 2 == 1 {
        v[n / 2]
    } else {
        (v[n / 2 - 1] + v[n / 2]) / 2.0
    }
}

fn run(o: &Opts) -> i32 {
    if !o.bin.exists() {
        eprintln!("no existe {}; compila antes con `cargo build --release -p ballesterm`", o.bin.display());
        return 2;
    }
    let ts = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs();
    let commit = commit();
    let mut rows = Vec::new();
    for s in &o.scenarios {
        let mut acc: BTreeMap<String, Vec<f64>> = BTreeMap::new();
        for i in 0..o.runs {
            match run_once(&o.bin, s) {
                Ok(m) => {
                    for (k, v) in m {
                        acc.entry(k).or_default().push(v);
                    }
                }
                Err(e) => {
                    eprintln!("[{s} #{i}] {e}");
                    return 1;
                }
            }
        }
        for (metric, mut vals) in acc {
            let med = median(&mut vals);
            println!("{:<10} {:<15} {:<24} {:>10.3}", o.label, s, metric, med);
            rows.push(format!("{ts},{commit},{},{s},{metric},{med}", o.label));
        }
    }
    let new = !Path::new(HISTORY).exists();
    fs::create_dir_all("bench").unwrap();
    let mut f = OpenOptions::new().create(true).append(true).open(HISTORY).unwrap();
    if new {
        writeln!(f, "{HEADER}").unwrap();
    }
    for r in rows {
        writeln!(f, "{r}").unwrap();
    }
    0
}

/// Compara la última ejecución de `label` con la mediana de las `WINDOW` anteriores.
fn check(label: &str) -> i32 {
    let Ok(csv) = fs::read_to_string(HISTORY) else {
        eprintln!("no hay {HISTORY}");
        return 2;
    };
    // (scenario, metric) → [(timestamp, value)]
    let mut series: BTreeMap<(String, String), Vec<(u64, f64)>> = BTreeMap::new();
    for line in csv.lines().skip(1) {
        let f: Vec<&str> = line.split(',').collect();
        if f.len() != 6 || f[2] != label {
            continue;
        }
        let (Ok(ts), Ok(v)) = (f[0].parse(), f[5].parse()) else { continue };
        series.entry((f[3].to_owned(), f[4].to_owned())).or_default().push((ts, v));
    }
    let mut failed = false;
    for ((scenario, metric), mut pts) in series {
        pts.sort_by_key(|p| p.0);
        let Some(&(_, last)) = pts.last() else { continue };
        let prev: Vec<f64> = pts[..pts.len() - 1].iter().rev().take(WINDOW).map(|p| p.1).collect();
        if prev.is_empty() {
            continue;
        }
        let med = median(&mut prev.clone());
        // Todas las métricas son "menos es mejor". Tolerancia absoluta mínima para valores ~0.
        let limit = med * (1.0 + THRESHOLD) + 1e-3;
        let pct = if med > 0.0 { (last / med - 1.0) * 100.0 } else { 0.0 };
        let worse = last.is_nan() || last > limit;
        let status = match (gated(&scenario, &metric), worse) {
            (true, true) => {
                failed = true;
                "REGRESIÓN"
            }
            (true, false) => "ok",
            (false, true) => "info ↑",
            (false, false) => "info",
        };
        println!("{status:<10} {scenario:<15} {metric:<24} {last:>10.3} vs mediana {med:>10.3} ({pct:+.1} %)");
    }
    if failed {
        eprintln!("✗ regresión > {:.0} % en `{label}`", THRESHOLD * 100.0);
        1
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_metrics() {
        let m = parse_metrics(r#"{"scenario":"latency","metrics":{"a":1.5000,"b_ms":2.0000}}"#).unwrap();
        assert_eq!(m["a"], 1.5);
        assert_eq!(m["b_ms"], 2.0);
    }

    #[test]
    fn gated_metrics() {
        assert!(gated("latency", "key_to_paint_p99_ms"));
        assert!(!gated("latency", "key_to_echo_p50_ms"));
        assert!(!gated("idle-rss", "phys_footprint_mb"));
    }

    #[test]
    fn median_even_odd() {
        assert_eq!(median(&mut [3.0, 1.0, 2.0]), 2.0);
        assert_eq!(median(&mut [4.0, 1.0, 2.0, 3.0]), 2.5);
    }
}
