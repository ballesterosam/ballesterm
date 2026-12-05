//! Snapshots de rejilla (§10.2): sesiones PTY grabadas con `bt-record`, reproducidas contra `Term`
//! (con el prescáner delante, como en el reactor). Se compara el texto y los atributos finales.
//!
//! Para regrabar: ver `crates/bt-term/tests/fixtures/README.md`. Para aceptar cambios: `cargo insta review`.

use std::fmt::Write as _;
use std::path::Path;

use bt_term::alacritty_terminal::event::VoidListener;
use bt_term::alacritty_terminal::grid::Dimensions;
use bt_term::alacritty_terminal::index::{Column, Line};
use bt_term::alacritty_terminal::term::cell::{Cell, Flags};
use bt_term::alacritty_terminal::term::{Config, Term};
use bt_term::alacritty_terminal::vte::ansi::{Color, NamedColor, Processor};
use bt_term::prescan::Prescanner;

struct Size(usize, usize);
impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.1
    }
    fn screen_lines(&self) -> usize {
        self.1
    }
    fn columns(&self) -> usize {
        self.0
    }
}

/// Lee un `.rec` y devuelve (cols, rows, lotes).
fn load(path: &Path) -> (usize, usize, Vec<Vec<u8>>) {
    let data = std::fs::read(path).unwrap();
    let nl = data.iter().position(|&b| b == b'\n').unwrap();
    let header = std::str::from_utf8(&data[..nl]).unwrap();
    let mut it = header.split(' ');
    assert_eq!(it.next(), Some("BTREC1"));
    let cols = it.next().unwrap().parse().unwrap();
    let rows = it.next().unwrap().parse().unwrap();
    let mut chunks = Vec::new();
    let mut i = nl + 1;
    while i < data.len() {
        let len = u32::from_le_bytes(data[i + 4..i + 8].try_into().unwrap()) as usize;
        chunks.push(data[i + 8..i + 8 + len].to_vec());
        i += 8 + len;
    }
    (cols, rows, chunks)
}

fn color(c: Color) -> String {
    match c {
        Color::Named(NamedColor::Foreground) | Color::Named(NamedColor::Background) => String::new(),
        Color::Named(n) => format!("{n:?}"),
        Color::Indexed(i) => format!("idx{i}"),
        Color::Spec(rgb) => format!("#{:02x}{:02x}{:02x}", rgb.r, rgb.g, rgb.b),
    }
}

fn style(cell: &Cell) -> String {
    let mut s = String::new();
    let fg = color(cell.fg);
    let bg = color(cell.bg);
    if !fg.is_empty() {
        let _ = write!(s, "fg={fg} ");
    }
    if !bg.is_empty() {
        let _ = write!(s, "bg={bg} ");
    }
    let flags = cell.flags - (Flags::WRAPLINE | Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER);
    if !flags.is_empty() {
        let _ = write!(s, "{flags:?} ");
    }
    if let Some(u) = cell.underline_color() {
        let _ = write!(s, "ul={} ", color(u));
    }
    if cell.hyperlink().is_some() {
        s.push_str("link ");
    }
    s.trim_end().to_owned()
}

fn replay(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(format!("{name}.rec"));
    let (cols, rows, chunks) = load(&path);
    let mut term = Term::new(Config::default(), &Size(cols, rows), VoidListener);
    let mut parser: Processor = Processor::new();
    let mut pre = Prescanner::new();
    for c in &chunks {
        pre.scan(c);
        parser.advance(&mut term, c);
    }
    let mut out = String::new();
    let _ = writeln!(out, "mode: {:?}", *term.mode());
    let cur = term.grid().cursor.point;
    let _ = writeln!(out, "cursor: {},{}", cur.line.0, cur.column.0);
    out.push_str("--- text\n");
    for l in 0..rows {
        let row = &term.grid()[Line(l as i32)];
        let mut text = String::new();
        for c in 0..cols {
            let cell = &row[Column(c)];
            if cell.flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
                continue;
            }
            text.push(cell.c);
            if let Some(zw) = cell.zerowidth() {
                text.extend(zw);
            }
        }
        let _ = writeln!(out, "{:2}|{}", l, text.trim_end());
    }
    out.push_str("--- styles\n");
    for l in 0..rows {
        let row = &term.grid()[Line(l as i32)];
        let mut c = 0;
        while c < cols {
            let st = style(&row[Column(c)]);
            let start = c;
            while c < cols && style(&row[Column(c)]) == st {
                c += 1;
            }
            if !st.is_empty() {
                let _ = writeln!(out, "{l:2} {start}-{}: {st}", c - 1);
            }
        }
    }
    out
}

macro_rules! snapshot {
    ($name:ident) => {
        #[test]
        fn $name() {
            insta::assert_snapshot!(replay(&stringify!($name).replace('_', "-")));
        }
    };
}

snapshot!(ls_color);
snapshot!(vim);
snapshot!(htop);
snapshot!(unicode);
snapshot!(tmux);

/// Con `kitty_keyboard` activo, `CSI > flags u` / `CSI < u` empujan y sacan modos de la pila; sin
/// él, la secuencia se ignora (la app solo ve xterm).
#[test]
fn kitty_keyboard_mode_stack() {
    let run = |kitty: bool| {
        let cfg = Config { kitty_keyboard: kitty, ..Config::default() };
        let mut term = Term::new(cfg, &Size(80, 24), VoidListener);
        let mut parser: Processor = Processor::new();
        parser.advance(&mut term, b"\x1b[>11u");
        let pushed = *term.mode();
        parser.advance(&mut term, b"\x1b[<u");
        (pushed, *term.mode())
    };
    let (on, after) = run(true);
    assert!(on.contains(bt_term::alacritty_terminal::term::TermMode::DISAMBIGUATE_ESC_CODES));
    assert!(on.contains(bt_term::alacritty_terminal::term::TermMode::REPORT_EVENT_TYPES));
    assert!(on.contains(bt_term::alacritty_terminal::term::TermMode::REPORT_ALTERNATE_KEYS) == false);
    assert!(!after.intersects(bt_term::alacritty_terminal::term::TermMode::KITTY_KEYBOARD_PROTOCOL));
    let (off, _) = run(false);
    assert!(!off.intersects(bt_term::alacritty_terminal::term::TermMode::KITTY_KEYBOARD_PROTOCOL));
}
