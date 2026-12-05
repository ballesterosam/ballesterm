//! Imágenes de las notas y miniaturas del preview (§3.7, §3.8). Se decodifican y reducen en el pool
//! de fondo (nunca en el hilo de UI) y se guardan en una caché global con presupuesto en bytes y
//! expulsión LRU: una nota con muchas imágenes no puede inflar la memoria.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use gpui::{App, Global, RenderImage};
use image::imageops::FilterType;
use image::{Frame, GenericImageView};

/// Presupuesto de píxeles decodificados (RGBA, 4 B/píxel) para toda la app.
pub const BUDGET_BYTES: usize = 32 * 1024 * 1024;
/// Ficheros y resoluciones que ni se intentan (un PNG de 300 MP no cabe en ninguna caché).
const MAX_FILE_BYTES: u64 = 50 * 1024 * 1024;
const MAX_PIXELS: u64 = 80_000_000;
/// Decodificaciones a la vez: cada una tiene un pico de decenas de MB; 20 en paralelo (una nota con
/// 20 capturas) dejaban cientos de MB retenidos por el asignador.
const MAX_CONCURRENT: usize = 2;

#[derive(Clone)]
pub enum Lookup {
    Loading,
    /// Imagen lista y su tamaño en píxeles.
    Ready(Arc<RenderImage>, (u32, u32)),
    Failed,
}

type Waiter = Rc<dyn Fn(&mut App)>;
type Key = (PathBuf, u32);

enum Entry {
    Loading(Vec<Waiter>),
    Ready(Arc<RenderImage>, (u32, u32)),
    Failed,
}

#[derive(Default)]
struct Store {
    map: HashMap<Key, Entry>,
    /// Orden de uso, el más antiguo delante (solo `Ready`).
    lru: VecDeque<Key>,
    bytes: usize,
    /// Trabajos esperando turno y decodificaciones en curso.
    pending: VecDeque<Key>,
    active: usize,
    /// Expulsadas: la ventana debe liberarlas del atlas (`Window::drop_image`).
    to_drop: Vec<Arc<RenderImage>>,
}

impl Global for Store {}

impl Store {
    fn touch(&mut self, k: &Key) {
        if let Some(i) = self.lru.iter().position(|x| x == k) {
            if let Some(key) = self.lru.remove(i) {
                self.lru.push_back(key);
            }
        }
    }

    /// Inserta y expulsa lo más antiguo hasta caber (nunca la imagen recién insertada).
    fn insert(&mut self, k: Key, img: Arc<RenderImage>, dims: (u32, u32)) {
        let size = dims.0 as usize * dims.1 as usize * 4;
        while self.bytes + size > BUDGET_BYTES {
            let Some(old) = self.lru.pop_front() else { break };
            if let Some(Entry::Ready(a, d)) = self.map.remove(&old) {
                self.bytes -= d.0 as usize * d.1 as usize * 4;
                self.to_drop.push(a);
            }
        }
        self.bytes += size;
        self.lru.push_back(k.clone());
        self.map.insert(k, Entry::Ready(img, dims));
    }
}

/// Ruta de una imagen markdown: `file://`, `~/`, absoluta o relativa a `base`, con `%20` decodificado.
/// `None` para URLs remotas (no se descargan).
pub fn resolve_src(src: &str, base: &Path) -> Option<PathBuf> {
    let s = src.trim();
    if s.contains("://") && !s.starts_with("file://") {
        return None;
    }
    let s = s.strip_prefix("file://").unwrap_or(s);
    let s = s.split(['#', '?']).next().unwrap_or(s);
    let decoded = percent_decode(s);
    if let Some(rest) = decoded.strip_prefix("~/") {
        return Some(PathBuf::from(std::env::var_os("HOME")?).join(rest));
    }
    let p = Path::new(&decoded);
    Some(if p.is_absolute() { p.to_path_buf() } else { base.join(p) })
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() + 0 && let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
            out.push(v);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Decodifica y reduce a `max_w` de ancho como mucho. Bloquea: solo desde el pool de fondo.
/// Devuelve píxeles BGRA (el orden que espera GPUI) y el tamaño.
pub fn decode(path: &Path, max_w: u32) -> Result<(image::RgbaImage, (u32, u32)), String> {
    let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
    if meta.len() > MAX_FILE_BYTES {
        return Err("demasiado grande".into());
    }
    let (w, h) = image::image_dimensions(path).map_err(|e| e.to_string())?;
    if u64::from(w) * u64::from(h) > MAX_PIXELS {
        return Err("demasiados píxeles".into());
    }
    let img = image::open(path).map_err(|e| e.to_string())?;
    let img = if img.width() > max_w {
        let nh = ((u64::from(img.height()) * u64::from(max_w)) / u64::from(img.width())).max(1) as u32;
        img.resize_exact(max_w, nh, FilterType::Triangle)
    } else {
        img
    };
    let dims = img.dimensions();
    let mut rgba = img.into_rgba8();
    for px in rgba.chunks_exact_mut(4) {
        px.swap(0, 2);
    }
    Ok((rgba, dims))
}

/// Estado de una imagen. Si no está, la pide al pool de fondo y avisará a `waiter` al terminar.
pub fn lookup(cx: &mut App, path: &Path, max_w: u32, waiter: Waiter) -> Lookup {
    let key = (path.to_path_buf(), max_w);
    if !cx.has_global::<Store>() {
        cx.set_global(Store::default());
    }
    let store = cx.global_mut::<Store>();
    match store.map.get_mut(&key) {
        Some(Entry::Ready(a, d)) => {
            let out = Lookup::Ready(a.clone(), *d);
            store.touch(&key);
            out
        }
        Some(Entry::Loading(w)) => {
            w.push(waiter);
            Lookup::Loading
        }
        Some(Entry::Failed) => Lookup::Failed,
        None => {
            store.map.insert(key.clone(), Entry::Loading(vec![waiter]));
            store.pending.push_back(key);
            pump(cx);
            Lookup::Loading
        }
    }
}

/// Arranca decodificaciones mientras haya hueco.
fn pump(cx: &mut App) {
    loop {
        let store = cx.global_mut::<Store>();
        if store.active >= MAX_CONCURRENT {
            return;
        }
        let Some(key) = store.pending.pop_front() else { return };
        store.active += 1;
        cx.spawn(async move |cx| {
            let (path, max_w) = (key.0.clone(), key.1);
            let result = cx.background_executor().spawn(async move { decode(&path, max_w) }).await;
            let _ = cx.update(|cx| finish(cx, key, result));
        })
        .detach();
    }
}

fn finish(cx: &mut App, key: Key, result: Result<(image::RgbaImage, (u32, u32)), String>) {
    let store = cx.global_mut::<Store>();
    store.active = store.active.saturating_sub(1);
    let waiters = match store.map.remove(&key) {
        Some(Entry::Loading(w)) => w,
        _ => Vec::new(),
    };
    match result {
        Ok((rgba, dims)) => {
            let img = Arc::new(RenderImage::new(vec![Frame::new(rgba)]));
            store.insert(key, img, dims);
        }
        Err(e) => {
            tracing::debug!("imagen {}: {e}", key.0.display());
            store.map.insert(key, Entry::Failed);
        }
    }
    for w in waiters {
        w(cx);
    }
    pump(cx);
}

/// Imágenes expulsadas que la ventana debe soltar del atlas.
pub fn take_dropped(cx: &mut App) -> Vec<Arc<RenderImage>> {
    if cx.has_global::<Store>() { std::mem::take(&mut cx.global_mut::<Store>().to_drop) } else { Vec::new() }
}

/// Bytes de píxeles en caché (para el bench y las pruebas).
pub fn cached_bytes(cx: &App) -> usize {
    if cx.has_global::<Store>() { cx.global::<Store>().bytes } else { 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_sources() {
        let base = Path::new("/wiki/ops");
        assert_eq!(resolve_src("img/a%20b.png", base).unwrap(), PathBuf::from("/wiki/ops/img/a b.png"));
        assert_eq!(resolve_src("/abs/x.png", base).unwrap(), PathBuf::from("/abs/x.png"));
        assert_eq!(resolve_src("file:///abs/x.png#frag", base).unwrap(), PathBuf::from("/abs/x.png"));
        assert!(resolve_src("https://x.test/a.png", base).is_none());
    }

    fn write_png(path: &Path, w: u32, h: u32) {
        let img = image::RgbaImage::from_pixel(w, h, image::Rgba([10, 20, 30, 255]));
        img.save(path).unwrap();
    }

    #[test]
    fn decode_scales_down_and_swaps_to_bgra() {
        let d = std::env::temp_dir().join(format!("bt-img-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let big = d.join("big.png");
        write_png(&big, 400, 200);
        let (buf, dims) = decode(&big, 100).unwrap();
        assert_eq!(dims, (100, 50));
        assert_eq!(&buf.as_raw()[..4], &[30, 20, 10, 255]);
        // Más pequeña que el máximo: no se amplía.
        let (_, dims) = decode(&big, 1000).unwrap();
        assert_eq!(dims, (400, 200));
        assert!(decode(&d.join("no.png"), 100).is_err());
        std::fs::write(d.join("x.png"), b"no es una imagen").unwrap();
        assert!(decode(&d.join("x.png"), 100).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn lru_respects_the_budget_and_queues_drops() {
        let mut s = Store::default();
        let mk = || Arc::new(RenderImage::new(vec![Frame::new(image::RgbaImage::new(1, 1))]));
        // Cada imagen declara 4000×1000 px = 16 MB: la tercera expulsa a la primera.
        for i in 0..3u32 {
            s.insert((PathBuf::from(format!("/{i}")), 1), mk(), (4000, 1000));
        }
        assert_eq!(s.lru.len(), 2);
        assert_eq!(s.to_drop.len(), 1);
        assert!(s.bytes <= BUDGET_BYTES);
        assert!(!s.map.contains_key(&(PathBuf::from("/0"), 1)));
        // Tocar una la hace la más reciente.
        s.touch(&(PathBuf::from("/1"), 1));
        s.insert((PathBuf::from("/3"), 1), mk(), (4000, 1000));
        assert!(s.map.contains_key(&(PathBuf::from("/1"), 1)) && !s.map.contains_key(&(PathBuf::from("/2"), 1)));
    }
}
