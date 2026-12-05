//! Árbol binario de paneles de una pestaña (§4.4). Lógica pura, sin GPUI: se prueba aparte.
//!
//! Cada hoja es un `PaneId`; cada división tiene un eje, una proporción (0..1 del primer hijo) y un
//! id estable para arrastrar el separador.

pub type PaneId = u64;

/// `Horizontal` = paneles lado a lado (división a la derecha); `Vertical` = apilados.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    Horizontal,
    Vertical,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    Left,
    Right,
    Up,
    Down,
}

impl Dir {
    fn axis(self) -> Axis {
        match self {
            Dir::Left | Dir::Right => Axis::Horizontal,
            Dir::Up | Dir::Down => Axis::Vertical,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    Leaf(PaneId),
    Split { id: u64, axis: Axis, ratio: f32, a: Box<Node>, b: Box<Node> },
}

/// Rectángulo en el cuadrado unidad.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

pub const MIN_RATIO: f32 = 0.1;
pub const RESIZE_STEP: f32 = 0.05;
const EPS: f32 = 1e-4;

#[derive(Clone, Debug, PartialEq)]
pub struct PaneTree {
    pub root: Node,
    next_split: u64,
}

impl Node {
    fn contains(&self, id: PaneId) -> bool {
        match self {
            Node::Leaf(l) => *l == id,
            Node::Split { a, b, .. } => a.contains(id) || b.contains(id),
        }
    }

    fn first_leaf(&self) -> PaneId {
        match self {
            Node::Leaf(l) => *l,
            Node::Split { a, .. } => a.first_leaf(),
        }
    }

    fn leaves(&self, out: &mut Vec<PaneId>) {
        match self {
            Node::Leaf(l) => out.push(*l),
            Node::Split { a, b, .. } => {
                a.leaves(out);
                b.leaves(out);
            }
        }
    }

    fn layout(&self, r: Rect, out: &mut Vec<(PaneId, Rect)>) {
        match self {
            Node::Leaf(l) => out.push((*l, r)),
            Node::Split { axis, ratio, a, b, .. } => {
                let (ra, rb) = match axis {
                    Axis::Horizontal => (Rect { w: r.w * ratio, ..r }, Rect { x: r.x + r.w * ratio, w: r.w * (1.0 - ratio), ..r }),
                    Axis::Vertical => (Rect { h: r.h * ratio, ..r }, Rect { y: r.y + r.h * ratio, h: r.h * (1.0 - ratio), ..r }),
                };
                a.layout(ra, out);
                b.layout(rb, out);
            }
        }
    }

    fn split_leaf(&mut self, target: PaneId, axis: Axis, new: PaneId, split_id: u64) -> bool {
        match self {
            Node::Leaf(l) if *l == target => {
                *self = Node::Split { id: split_id, axis, ratio: 0.5, a: Box::new(Node::Leaf(target)), b: Box::new(Node::Leaf(new)) };
                true
            }
            Node::Leaf(_) => false,
            Node::Split { a, b, .. } => a.split_leaf(target, axis, new, split_id) || b.split_leaf(target, axis, new, split_id),
        }
    }

    /// Quita la hoja `id`; devuelve el panel que debe recibir el foco. El padre se sustituye por el hermano.
    fn remove(&mut self, id: PaneId) -> Option<PaneId> {
        let Node::Split { a, b, .. } = self else { return None };
        let sibling = if matches!(**a, Node::Leaf(l) if l == id) {
            Some(std::mem::replace(&mut **b, Node::Leaf(0)))
        } else if matches!(**b, Node::Leaf(l) if l == id) {
            Some(std::mem::replace(&mut **a, Node::Leaf(0)))
        } else {
            None
        };
        if let Some(s) = sibling {
            let focus = s.first_leaf();
            *self = s;
            return Some(focus);
        }
        a.remove(id).or_else(|| b.remove(id))
    }

    /// Mueve el separador más cercano del eje de `dir` que contiene `id`.
    fn resize(&mut self, id: PaneId, dir: Dir, delta: f32) -> bool {
        let Node::Split { axis, ratio, a, b, .. } = self else { return false };
        if !(a.contains(id) || b.contains(id)) {
            return false;
        }
        // El más profundo gana: primero se intenta en los hijos.
        if a.resize(id, dir, delta) || b.resize(id, dir, delta) {
            return true;
        }
        if *axis != dir.axis() {
            return false;
        }
        let sign = if matches!(dir, Dir::Left | Dir::Up) { -1.0 } else { 1.0 };
        *ratio = (*ratio + sign * delta).clamp(MIN_RATIO, 1.0 - MIN_RATIO);
        true
    }

    fn with_split(&mut self, split: u64, f: &mut impl FnMut(&mut f32)) -> bool {
        let Node::Split { id, ratio, a, b, .. } = self else { return false };
        if *id == split {
            f(ratio);
            return true;
        }
        a.with_split(split, f) || b.with_split(split, f)
    }
}

impl PaneTree {
    pub fn new(first: PaneId) -> Self {
        Self { root: Node::Leaf(first), next_split: 0 }
    }

    /// Reconstruye un árbol ya montado (restauración de sesión). `next_split` > ids usados.
    pub fn from_parts(root: Node, next_split: u64) -> Self {
        Self { root, next_split }
    }

    pub fn leaves(&self) -> Vec<PaneId> {
        let mut v = Vec::new();
        self.root.leaves(&mut v);
        v
    }

    pub fn len(&self) -> usize {
        self.leaves().len()
    }

    pub fn is_empty(&self) -> bool {
        false
    }

    pub fn contains(&self, id: PaneId) -> bool {
        self.root.contains(id)
    }

    /// Divide `target` en dos; `new` queda a la derecha / debajo.
    pub fn split(&mut self, target: PaneId, axis: Axis, new: PaneId) -> bool {
        let id = self.next_split;
        let ok = self.root.split_leaf(target, axis, new, id);
        if ok {
            self.next_split += 1;
        }
        ok
    }

    /// Pone `new` como primer panel (junto a la barra izquierda, o arriba del todo) ocupando `ratio`.
    pub fn prepend(&mut self, axis: Axis, new: PaneId, ratio: f32) {
        let old = std::mem::replace(&mut self.root, Node::Leaf(0));
        self.root = Node::Split { id: self.next_split, axis, ratio, a: Box::new(Node::Leaf(new)), b: Box::new(old) };
        self.next_split += 1;
    }

    /// Cierra `id`. Devuelve el panel que recibe el foco, o `None` si era el único (o no existe).
    pub fn close(&mut self, id: PaneId) -> Option<PaneId> {
        self.root.remove(id)
    }

    pub fn layout(&self) -> Vec<(PaneId, Rect)> {
        let mut v = Vec::new();
        self.root.layout(Rect { x: 0.0, y: 0.0, w: 1.0, h: 1.0 }, &mut v);
        v
    }

    /// Panel vecino en la dirección dada (el más cercano que solapa en el eje perpendicular).
    pub fn neighbor(&self, from: PaneId, dir: Dir) -> Option<PaneId> {
        let l = self.layout();
        let r = l.iter().find(|(i, _)| *i == from)?.1;
        let overlap = |a0: f32, a1: f32, b0: f32, b1: f32| (a1.min(b1) - a0.max(b0)).max(0.0);
        l.iter()
            .filter(|(i, _)| *i != from)
            .filter_map(|(i, c)| {
                let (dist, ov) = match dir {
                    Dir::Right => (c.x - (r.x + r.w), overlap(r.y, r.y + r.h, c.y, c.y + c.h)),
                    Dir::Left => (r.x - (c.x + c.w), overlap(r.y, r.y + r.h, c.y, c.y + c.h)),
                    Dir::Down => (c.y - (r.y + r.h), overlap(r.x, r.x + r.w, c.x, c.x + c.w)),
                    Dir::Up => (r.y - (c.y + c.h), overlap(r.x, r.x + r.w, c.x, c.x + c.w)),
                };
                (dist >= -EPS && ov > EPS).then_some((*i, dist, ov))
            })
            .min_by(|x, y| x.1.partial_cmp(&y.1).unwrap().then(y.2.partial_cmp(&x.2).unwrap()))
            .map(|(i, _, _)| i)
    }

    pub fn resize(&mut self, id: PaneId, dir: Dir, delta: f32) -> bool {
        self.root.resize(id, dir, delta)
    }

    pub fn set_ratio(&mut self, split: u64, ratio: f32) {
        self.root.with_split(split, &mut |r| *r = ratio.clamp(MIN_RATIO, 1.0 - MIN_RATIO));
    }

    pub fn equalize(&mut self, split: u64) {
        self.root.with_split(split, &mut |r| *r = 0.5);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ┌───┬───┐   1 | 2
    /// │ 1 │ 2 │   3 debajo de 2
    /// │   ├───┤
    /// │   │ 3 │
    /// └───┴───┘
    fn sample() -> PaneTree {
        let mut t = PaneTree::new(1);
        assert!(t.split(1, Axis::Horizontal, 2));
        assert!(t.split(2, Axis::Vertical, 3));
        t
    }

    #[test]
    fn split_and_leaves() {
        let t = sample();
        assert_eq!(t.leaves(), vec![1, 2, 3]);
        assert_eq!(t.len(), 3);
        let mut t = t;
        assert!(!t.split(99, Axis::Horizontal, 4), "hoja inexistente");
    }

    #[test]
    fn close_collapses_to_sibling() {
        let mut t = sample();
        assert_eq!(t.close(3), Some(2));
        assert_eq!(t.leaves(), vec![1, 2]);
        assert_eq!(t.close(1), Some(2));
        assert_eq!(t.root, Node::Leaf(2));
        assert_eq!(t.close(2), None, "el último panel no se cierra aquí");
    }

    #[test]
    fn close_focus_goes_to_first_leaf_of_sibling_subtree() {
        let mut t = sample();
        assert_eq!(t.close(1), Some(2));
        assert_eq!(t.leaves(), vec![2, 3]);
    }

    #[test]
    fn neighbors_follow_geometry() {
        let t = sample();
        assert_eq!(t.neighbor(1, Dir::Right), Some(2), "la mitad izquierda ve primero el de arriba");
        assert_eq!(t.neighbor(2, Dir::Down), Some(3));
        assert_eq!(t.neighbor(3, Dir::Up), Some(2));
        assert_eq!(t.neighbor(3, Dir::Left), Some(1));
        assert_eq!(t.neighbor(1, Dir::Left), None);
        assert_eq!(t.neighbor(2, Dir::Up), None);
        assert_eq!(t.neighbor(3, Dir::Right), None);
    }

    #[test]
    fn layout_covers_unit_square() {
        let t = sample();
        let area: f32 = t.layout().iter().map(|(_, r)| r.w * r.h).sum();
        assert!((area - 1.0).abs() < 1e-5);
    }

    #[test]
    fn resize_moves_nearest_divider_of_axis() {
        let mut t = sample();
        assert!(t.resize(3, Dir::Up, RESIZE_STEP), "3 está en una división vertical");
        let r = t.layout().into_iter().find(|(i, _)| *i == 2).unwrap().1;
        assert!((r.h - 0.45).abs() < 1e-5);
        assert!(t.resize(3, Dir::Right, RESIZE_STEP), "sube hasta la división horizontal");
        let r1 = t.layout().into_iter().find(|(i, _)| *i == 1).unwrap().1;
        assert!((r1.w - 0.55).abs() < 1e-5);
        assert!(!PaneTree::new(1).resize(1, Dir::Left, RESIZE_STEP));
    }

    #[test]
    fn ratio_is_clamped() {
        let mut t = sample();
        for _ in 0..50 {
            t.resize(1, Dir::Left, RESIZE_STEP);
        }
        let r = t.layout().into_iter().find(|(i, _)| *i == 1).unwrap().1;
        assert!((r.w - MIN_RATIO).abs() < 1e-5);
    }

    #[test]
    fn set_ratio_and_equalize() {
        let mut t = PaneTree::new(1);
        t.split(1, Axis::Horizontal, 2);
        t.set_ratio(0, 0.8);
        assert!((t.layout()[0].1.w - 0.8).abs() < 1e-5);
        t.set_ratio(0, 5.0);
        assert!((t.layout()[0].1.w - (1.0 - MIN_RATIO)).abs() < 1e-5);
        t.equalize(0);
        assert!((t.layout()[0].1.w - 0.5).abs() < 1e-5);
    }
}
