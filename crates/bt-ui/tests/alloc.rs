//! §5.1: el snapshot de un frame en régimen estable no asigna memoria. Asignador contador propio
//! (por hilo, para no contar los de otros tests).

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use bt_term::alacritty_terminal::event::VoidListener;
use bt_term::alacritty_terminal::grid::Dimensions;
use bt_term::alacritty_terminal::term::{Config, Term};
use bt_term::alacritty_terminal::vte::ansi::Processor;
use bt_term::Palette;
use bt_ui::terminal::grid::GridSnapshot;

thread_local! {
    static COUNT: Cell<usize> = const { Cell::new(0) };
}

struct Counting;

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let _ = COUNT.try_with(|c| c.set(c.get() + 1));
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        let _ = COUNT.try_with(|c| c.set(c.get() + 1));
        unsafe { System.realloc(p, l, n) }
    }
}

#[global_allocator]
static A: Counting = Counting;

fn allocs<R>(f: impl FnOnce() -> R) -> (R, usize) {
    let before = COUNT.with(Cell::get);
    let r = f();
    (r, COUNT.with(Cell::get) - before)
}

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

#[test]
fn steady_state_snapshot_does_not_allocate() {
    let mut term = Term::new(Config::default(), &Size(120, 40), VoidListener);
    let mut parser: Processor = Processor::new();
    let palette = Palette::default();
    let mut snap = GridSnapshot::default();
    for i in 0..60 {
        parser.advance(&mut term, format!("\x1b[3{}mline {i} \x1b[1mbold\x1b[0m text text text\r\n", i % 8).as_bytes());
    }
    // Primer frame: dimensiona los búferes.
    snap.update(&mut term, &palette, true, false);
    // Eco de una tecla: fila parcial dañada.
    parser.advance(&mut term, b"x");
    let (info, n) = allocs(|| snap.update(&mut term, &palette, false, false));
    assert_eq!(info.copied_rows, 1);
    assert_eq!(n, 0, "el frame con una fila dañada asignó {n} veces");
    // Frame sin cambios y frame completo (scroll): tampoco.
    let (_, n) = allocs(|| snap.update(&mut term, &palette, false, false));
    assert_eq!(n, 0);
    let (_, n) = allocs(|| snap.update(&mut term, &palette, true, false));
    assert_eq!(n, 0);
}
