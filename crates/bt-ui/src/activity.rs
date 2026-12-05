//! Muestras de consumo para el popover de Actividad (§3.9). Lógica pura: sin GPUI ni E/S.

use std::collections::VecDeque;
use std::time::Instant;

/// 5 min a 1 muestra por segundo.
pub const CAPACITY: usize = 300;

/// Serie de RAM y CPU de un proceso.
#[derive(Default)]
pub struct Series {
    pub mem: VecDeque<u64>,
    pub cpu: VecDeque<f32>,
    last: Option<(u64, Instant)>,
}

impl Series {
    /// Añade una muestra: memoria en bytes y CPU acumulada en ns. El % de CPU sale de la
    /// diferencia con la muestra anterior (la primera no tiene, y cuenta como 0).
    pub fn push(&mut self, mem: u64, cpu_ns: u64, now: Instant) {
        let pct = match self.last {
            Some((prev, t)) => {
                let wall = now.saturating_duration_since(t).as_nanos() as f64;
                if wall > 0.0 { (cpu_ns.saturating_sub(prev) as f64 / wall * 100.0) as f32 } else { 0.0 }
            }
            None => 0.0,
        };
        self.last = Some((cpu_ns, now));
        if self.mem.len() == CAPACITY {
            self.mem.pop_front();
            self.cpu.pop_front();
        }
        self.mem.push_back(mem);
        self.cpu.push_back(pct);
    }

    pub fn last_mem(&self) -> Option<u64> {
        self.mem.back().copied()
    }

    pub fn last_cpu(&self) -> Option<f32> {
        self.cpu.back().copied()
    }
}

/// Barras de bloque para `values` en `width` caracteres: cada columna es el máximo de su tramo.
/// La escala va de 0 al máximo de la serie (o de `floor`, para que el ruido no parezca un pico).
pub fn sparkline(values: impl ExactSizeIterator<Item = f64>, width: usize, floor: f64) -> String {
    const BARS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    let v: Vec<f64> = values.collect();
    if v.is_empty() || width == 0 {
        return String::new();
    }
    let cols = width.min(v.len());
    let max = v.iter().copied().fold(floor, f64::max).max(f64::MIN_POSITIVE);
    (0..cols)
        .map(|c| {
            let (a, b) = (c * v.len() / cols, ((c + 1) * v.len() / cols).max(c * v.len() / cols + 1));
            let m = v[a..b.min(v.len())].iter().copied().fold(0.0, f64::max);
            BARS[(((m / max) * 7.0).round() as usize).min(7)]
        })
        .collect()
}

/// «12,3 MB» / «1,2 GB».
pub fn human_bytes(b: u64) -> String {
    const MB: f64 = 1024.0 * 1024.0;
    let m = b as f64 / MB;
    if m >= 1024.0 { format!("{:.1} GB", m / 1024.0) } else { format!("{m:.1} MB") }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn cpu_percentage_comes_from_deltas() {
        let t0 = Instant::now();
        let mut s = Series::default();
        s.push(100, 0, t0);
        assert_eq!(s.last_cpu(), Some(0.0));
        s.push(100, 250_000_000, t0 + Duration::from_secs(1));
        assert!((s.last_cpu().unwrap() - 25.0).abs() < 0.01);
        s.push(100, 250_000_000, t0 + Duration::from_secs(2));
        assert_eq!(s.last_cpu(), Some(0.0));
    }

    #[test]
    fn the_series_keeps_five_minutes() {
        let t0 = Instant::now();
        let mut s = Series::default();
        for i in 0..(CAPACITY as u64 + 20) {
            s.push(i, i, t0 + Duration::from_secs(i));
        }
        assert_eq!((s.mem.len(), s.cpu.len()), (CAPACITY, CAPACITY));
        assert_eq!(s.mem.front(), Some(&20));
    }

    #[test]
    fn sparkline_scales_and_downsamples() {
        let flat = sparkline([0.0; 10].into_iter(), 10, 1.0);
        assert_eq!(flat, "▁".repeat(10));
        let ramp = sparkline([0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0].into_iter(), 8, 0.0);
        assert_eq!(ramp, "▁▂▃▄▅▆▇█");
        let down = sparkline((0..300).map(f64::from), 30, 0.0);
        assert_eq!(down.chars().count(), 30);
        assert_eq!(down.chars().last(), Some('█'));
        assert_eq!(sparkline(std::iter::empty(), 10, 0.0), "");
    }

    #[test]
    fn bytes_are_readable() {
        assert_eq!(human_bytes(10 * 1024 * 1024), "10.0 MB");
        assert_eq!(human_bytes(3 * 1024 * 1024 * 1024), "3.0 GB");
    }
}
