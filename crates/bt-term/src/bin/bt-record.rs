//! Graba una sesión PTY (bytes con marcas de tiempo) para los snapshots de rejilla (§10.2).
//!
//!   bt-record SALIDA.rec [--cols 80] [--rows 24] [--duration MS] [--input MS:TEXTO]... -- PROGRAMA [ARGS...]
//!
//! TEXTO admite `\r`, `\n`, `\e` y `\xHH`. Al acabar `--duration` se cierra el programa (SIGHUP).
//! Formato: `BTREC1 <cols> <rows>\n` y después registros `[u32 ms][u32 len][bytes]` (little endian).

use std::io::Write;
use std::os::fd::AsRawFd;
use std::time::{Duration, Instant};

use bt_term::pty::{self, SpawnOptions};
use bt_term::TermSize;

fn unescape(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' && i + 1 < b.len() {
            match b[i + 1] {
                b'r' => out.push(b'\r'),
                b'n' => out.push(b'\n'),
                b'e' => out.push(0x1b),
                b'\\' => out.push(b'\\'),
                b'x' if i + 3 < b.len() => {
                    out.push(u8::from_str_radix(&s[i + 2..i + 4], 16).expect("\\xHH"));
                    i += 4;
                    continue;
                }
                c => out.extend_from_slice(&[b'\\', c]),
            }
            i += 2;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    out
}

fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let split = argv.iter().position(|a| a == "--").expect("falta `-- PROGRAMA`");
    let (opts, cmd) = (&argv[..split], &argv[split + 1..]);
    let out_path = opts.first().expect("falta SALIDA.rec").clone();
    let get = |f: &str| opts.iter().position(|a| a == f).and_then(|i| opts.get(i + 1)).cloned();
    let cols: u16 = get("--cols").map_or(80, |v| v.parse().unwrap());
    let rows: u16 = get("--rows").map_or(24, |v| v.parse().unwrap());
    let duration = Duration::from_millis(get("--duration").map_or(2000, |v| v.parse().unwrap()));
    let mut inputs: Vec<(Duration, Vec<u8>)> = opts
        .windows(2)
        .filter(|w| w[0] == "--input")
        .map(|w| {
            let (ms, text) = w[1].split_once(':').expect("--input MS:TEXTO");
            (Duration::from_millis(ms.parse().unwrap()), unescape(text))
        })
        .collect();
    inputs.sort_by_key(|(t, _)| *t);

    let size = TermSize { cols, rows, cell_width: 8, cell_height: 16 };
    let spawn = SpawnOptions { program: Some(cmd[0].clone()), args: cmd[1..].to_vec(), ..Default::default() };
    let p = pty::spawn(&spawn, size).expect("spawn");
    let fd = p.master.as_raw_fd();
    let mut out = std::fs::File::create(&out_path).expect("salida");
    writeln!(out, "BTREC1 {cols} {rows}").unwrap();
    let start = Instant::now();
    let mut buf = [0u8; 65536];
    let mut next_input = 0;
    loop {
        let now = start.elapsed();
        if now >= duration {
            break;
        }
        while next_input < inputs.len() && inputs[next_input].0 <= now {
            let data = &inputs[next_input].1;
            // SAFETY: fd válido; escritura pequeña.
            unsafe { libc::write(fd, data.as_ptr().cast(), data.len()) };
            next_input += 1;
        }
        let mut pfd = libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
        // SAFETY: pollfd válido.
        let r = unsafe { libc::poll(&mut pfd, 1, 10) };
        if r <= 0 {
            continue;
        }
        // SAFETY: búfer válido.
        let n = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
        if n <= 0 {
            break;
        }
        let ms = start.elapsed().as_millis() as u32;
        out.write_all(&ms.to_le_bytes()).unwrap();
        out.write_all(&(n as u32).to_le_bytes()).unwrap();
        out.write_all(&buf[..n as usize]).unwrap();
    }
    // SAFETY: señal al grupo del programa.
    unsafe {
        libc::kill(-p.pid, libc::SIGHUP);
        libc::waitpid(p.pid, std::ptr::null_mut(), 0);
    }
    eprintln!("grabado {out_path} ({} bytes)", out.metadata().map(|m| m.len()).unwrap_or(0));
}
