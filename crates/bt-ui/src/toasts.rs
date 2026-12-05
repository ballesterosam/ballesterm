//! Pila de avisos (§3.9): lógica pura, sin GPUI. Cada aviso vive 3 s; un mismo texto repetido
//! reinicia el existente en lugar de apilarse; como mucho `MAX` a la vez (el más antiguo se va).

use std::time::{Duration, Instant};

pub const MAX: usize = 4;
pub const LIFETIME: Duration = Duration::from_secs(3);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Toast {
    pub id: u64,
    pub message: String,
    pub expires: Instant,
}

#[derive(Default)]
pub struct Stack {
    items: Vec<Toast>,
    next: u64,
}

impl Stack {
    /// Añade un aviso y devuelve su id (el de siempre si el texto ya estaba).
    pub fn push(&mut self, message: &str, now: Instant) -> u64 {
        if let Some(t) = self.items.iter_mut().find(|t| t.message == message) {
            t.expires = now + LIFETIME;
            return t.id;
        }
        if self.items.len() == MAX {
            self.items.remove(0);
        }
        self.next += 1;
        self.items.push(Toast { id: self.next, message: message.to_owned(), expires: now + LIFETIME });
        self.next
    }

    /// Quita los caducados; `true` si cambió algo.
    pub fn expire(&mut self, now: Instant) -> bool {
        let before = self.items.len();
        self.items.retain(|t| t.expires > now);
        self.items.len() != before
    }

    pub fn dismiss(&mut self, id: u64) -> bool {
        let before = self.items.len();
        self.items.retain(|t| t.id != id);
        self.items.len() != before
    }

    pub fn items(&self) -> &[Toast] {
        &self.items
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stacks_dedupes_and_caps() {
        let t0 = Instant::now();
        let mut s = Stack::default();
        let a = s.push("a", t0);
        assert_eq!(s.push("a", t0 + Duration::from_secs(1)), a, "mismo texto: mismo aviso");
        assert_eq!(s.items().len(), 1);
        for m in ["b", "c", "d", "e"] {
            s.push(m, t0);
        }
        assert_eq!(s.items().len(), MAX);
        assert_eq!(s.items()[0].message, "b", "el más antiguo se fue");
    }

    #[test]
    fn expiry_and_dismiss() {
        let t0 = Instant::now();
        let mut s = Stack::default();
        let a = s.push("a", t0);
        s.push("b", t0 + Duration::from_secs(2));
        assert!(!s.expire(t0 + Duration::from_secs(2)));
        assert!(s.expire(t0 + LIFETIME), "a caduca a los 3 s");
        assert_eq!(s.items().len(), 1);
        assert!(!s.dismiss(a));
        let b = s.items()[0].id;
        assert!(s.dismiss(b) && s.is_empty());
    }

    #[test]
    fn repeating_a_message_extends_its_life() {
        let t0 = Instant::now();
        let mut s = Stack::default();
        s.push("a", t0);
        s.push("a", t0 + Duration::from_secs(2));
        assert!(!s.expire(t0 + Duration::from_secs(4)));
        assert!(s.expire(t0 + Duration::from_secs(5)));
    }
}
