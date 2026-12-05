//! Prescáner OSC (§6.5, §6.6): detecta las secuencias de integración con el shell (OSC 133, 7 y 633)
//! sin copiar ni alterar el flujo, que sigue intacto hacia el parser de `Term`.
//!
//! Busca `ESC` con `memchr` (SIMD). Si un lote no tiene ninguno y no hay una secuencia abierta, sale
//! sin tocar ningún byte más. Las secuencias pueden llegar partidas entre lotes: el estado se
//! mantiene entre llamadas.

use memchr::{memchr, memchr3};

const ESC: u8 = 0x1b;
const BEL: u8 = 0x07;
const CAN: u8 = 0x18;
const SUB: u8 = 0x1a;
/// Tamaño máximo de la carga de una OSC que interesa (rutas largas en OSC 7, comandos en 633;E).
const MAX_PAYLOAD: usize = 8 * 1024;
/// Límite para `633;P` (lista de alias y funciones, que puede ser larga).
const MAX_PAYLOAD_LIST: usize = 256 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MarkKind {
    /// OSC 133;A: empieza el prompt.
    PromptStart,
    /// OSC 133;B: termina el prompt, empieza la entrada del usuario.
    CommandStart,
    /// OSC 133;C: el comando empieza a ejecutarse.
    CommandExecuted,
    /// OSC 133;D con código opcional: el comando terminó.
    CommandFinished(Option<i32>),
    /// OSC 7: directorio de trabajo (ruta ya decodificada).
    Cwd(String),
    /// OSC 633 (extensiones de VS Code): subtipo y resto de la carga sin interpretar.
    Vscode(u8, String),
}

/// Una marca y su posición en el flujo: el número de bytes del PTY consumidos justo después del
/// terminador de la secuencia, contado desde el inicio de la sesión.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellMark {
    pub kind: MarkKind,
    pub offset: u64,
    /// Línea absoluta del cursor al procesar la marca. La rellena el reactor; el prescáner deja 0.
    pub line: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Ground,
    /// Se vio `ESC` fuera de una OSC.
    Esc,
    /// Dentro de una OSC; `keep` indica si la carga interesa y se acumula.
    Osc { keep: bool },
    /// Dentro de una OSC, se vio `ESC` (posible ST = `ESC \`).
    OscEsc { keep: bool },
}

pub struct Prescanner {
    state: State,
    payload: Vec<u8>,
    /// Bytes del flujo ya consumidos.
    consumed: u64,
    marks: Vec<ShellMark>,
}

impl Default for Prescanner {
    fn default() -> Self {
        Self::new()
    }
}

impl Prescanner {
    pub fn new() -> Self {
        Self { state: State::Ground, payload: Vec::new(), consumed: 0, marks: Vec::new() }
    }

    /// Escanea un lote. Las marcas encontradas quedan en `marks()` hasta la siguiente llamada.
    pub fn scan(&mut self, bytes: &[u8]) -> &[ShellMark] {
        self.marks.clear();
        let base = self.consumed;
        self.consumed += bytes.len() as u64;
        // Camino rápido: nada abierto y ningún ESC en el lote.
        if self.state == State::Ground && memchr(ESC, bytes).is_none() {
            return &self.marks;
        }
        let mut i = 0;
        while i < bytes.len() {
            match self.state {
                State::Ground => match memchr(ESC, &bytes[i..]) {
                    Some(p) => {
                        i += p + 1;
                        self.state = State::Esc;
                    }
                    None => break,
                },
                State::Esc => {
                    let b = bytes[i];
                    i += 1;
                    self.state = match b {
                        b']' => {
                            self.payload.clear();
                            State::Osc { keep: true }
                        }
                        ESC => State::Esc,
                        _ => State::Ground,
                    };
                }
                State::Osc { keep } => {
                    let rest = &bytes[i..];
                    match memchr3(BEL, ESC, CAN, rest).or_else(|| memchr(SUB, rest)) {
                        Some(p) => {
                            // memchr3 no cubre SUB: si hay un SUB antes del primer terminador, gana el SUB.
                            let p = memchr(SUB, &rest[..p]).unwrap_or(p);
                            let keep = self.accumulate(keep, &rest[..p]);
                            let b = rest[p];
                            i += p + 1;
                            self.state = match b {
                                BEL => {
                                    if keep {
                                        self.dispatch(base + i as u64);
                                    }
                                    State::Ground
                                }
                                ESC => State::OscEsc { keep },
                                // CAN/SUB cancelan la secuencia.
                                _ => State::Ground,
                            };
                        }
                        None => {
                            let keep = self.accumulate(keep, rest);
                            self.state = State::Osc { keep };
                            i = bytes.len();
                        }
                    }
                }
                State::OscEsc { keep } => {
                    let b = bytes[i];
                    if b == b'\\' {
                        i += 1;
                        if keep {
                            self.dispatch(base + i as u64);
                        }
                        self.state = State::Ground;
                    } else {
                        // Un ESC sin `\` aborta la OSC y empieza otra secuencia: se reprocesa el byte.
                        self.state = State::Esc;
                    }
                }
            }
        }
        &self.marks
    }

    pub fn marks(&self) -> &[ShellMark] {
        &self.marks
    }

    /// Acumula la carga mientras pueda interesar. Decide pronto si no es 133/7/633 para no copiar.
    fn accumulate(&mut self, keep: bool, chunk: &[u8]) -> bool {
        if !keep {
            return false;
        }
        let limit = if self.payload.starts_with(b"633;P") { MAX_PAYLOAD_LIST } else { MAX_PAYLOAD };
        if self.payload.len() + chunk.len() > limit {
            self.payload.clear();
            return false;
        }
        self.payload.extend_from_slice(chunk);
        let p = &self.payload[..];
        let prefix_ok = |pre: &[u8]| {
            let n = p.len().min(pre.len());
            p[..n] == pre[..n]
        };
        let interesting = prefix_ok(b"133;") || prefix_ok(b"7;") || prefix_ok(b"633;");
        if !interesting {
            self.payload.clear();
        }
        interesting
    }

    fn dispatch(&mut self, offset: u64) {
        let p = std::mem::take(&mut self.payload);
        if let Some(kind) = parse(&p) {
            self.marks.push(ShellMark { kind, offset, line: 0 });
        }
        self.payload = p;
        self.payload.clear();
    }
}

fn parse(p: &[u8]) -> Option<MarkKind> {
    if let Some(rest) = p.strip_prefix(b"133;") {
        let (sub, args) = split_first(rest);
        return match sub {
            b"A" => Some(MarkKind::PromptStart),
            b"B" => Some(MarkKind::CommandStart),
            b"C" => Some(MarkKind::CommandExecuted),
            b"D" => {
                let code = args.and_then(|a| {
                    let (first, _) = split_first(a);
                    std::str::from_utf8(first).ok()?.parse().ok()
                });
                Some(MarkKind::CommandFinished(code))
            }
            _ => None,
        };
    }
    if let Some(rest) = p.strip_prefix(b"7;") {
        return parse_file_url(rest).map(MarkKind::Cwd);
    }
    if let Some(rest) = p.strip_prefix(b"633;") {
        let (&sub, tail) = rest.split_first()?;
        let tail = tail.strip_prefix(b";").unwrap_or(tail);
        return Some(MarkKind::Vscode(sub, String::from_utf8_lossy(tail).into_owned()));
    }
    None
}

fn split_first(s: &[u8]) -> (&[u8], Option<&[u8]>) {
    match memchr(b';', s) {
        Some(i) => (&s[..i], Some(&s[i + 1..])),
        None => (s, None),
    }
}

/// `file://host/ruta%20con%20espacios` → `/ruta con espacios`. También acepta una ruta absoluta.
fn parse_file_url(s: &[u8]) -> Option<String> {
    let path = if let Some(rest) = s.strip_prefix(b"file://") {
        &rest[memchr(b'/', rest)?..]
    } else if s.first() == Some(&b'/') {
        s
    } else {
        return None;
    };
    let mut out = Vec::with_capacity(path.len());
    let mut i = 0;
    while i < path.len() {
        if path[i] == b'%' && i + 2 < path.len() {
            let hex = |b: u8| (b as char).to_digit(16);
            if let (Some(h), Some(l)) = (hex(path[i + 1]), hex(path[i + 2])) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(path[i]);
        i += 1;
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(s: &mut Prescanner, b: &[u8]) -> Vec<MarkKind> {
        s.scan(b).iter().map(|m| m.kind.clone()).collect()
    }

    #[test]
    fn no_escape_fast_path() {
        let mut s = Prescanner::new();
        assert!(s.scan(b"hello world\r\n").is_empty());
        assert_eq!(s.consumed, 13);
    }

    #[test]
    fn osc133_bel_and_st() {
        let mut s = Prescanner::new();
        let b = b"\x1b]133;A\x07prompt$ \x1b]133;B\x1b\\ls\r\n\x1b]133;C\x07out\x1b]133;D;2\x07";
        assert_eq!(
            kinds(&mut s, b),
            vec![MarkKind::PromptStart, MarkKind::CommandStart, MarkKind::CommandExecuted, MarkKind::CommandFinished(Some(2))]
        );
    }

    #[test]
    fn offsets_are_after_terminator() {
        let mut s = Prescanner::new();
        let marks = s.scan(b"ab\x1b]133;A\x07cd").to_vec();
        assert_eq!(marks[0].offset, 10);
        let marks = s.scan(b"\x1b]133;B\x07").to_vec();
        assert_eq!(marks[0].offset, 12 + 8);
    }

    #[test]
    fn split_at_every_byte() {
        let seq = b"x\x1b]133;D;127\x1b\\y\x1b]7;file://host/Users/a%20b\x07z";
        let mut whole = Prescanner::new();
        let expected = whole.scan(seq).to_vec();
        assert_eq!(expected.len(), 2);
        assert_eq!(expected[1].kind, MarkKind::Cwd("/Users/a b".into()));
        for cut in 0..seq.len() {
            let mut s = Prescanner::new();
            let mut got = s.scan(&seq[..cut]).to_vec();
            got.extend_from_slice(s.scan(&seq[cut..]));
            assert_eq!(got, expected, "corte en {cut}");
        }
        // Byte a byte.
        let mut s = Prescanner::new();
        let mut got = Vec::new();
        for b in seq {
            got.extend_from_slice(s.scan(std::slice::from_ref(b)));
        }
        assert_eq!(got, expected);
    }

    #[test]
    fn other_sequences_are_ignored() {
        let mut s = Prescanner::new();
        let b = b"\x1b[31mred\x1b[0m\x1b]0;title\x07\x1b]8;;http://x\x1b\\link\x1b]8;;\x1b\\\x1bP1$r\x1b\\";
        assert!(s.scan(b).is_empty());
        assert!(s.payload.is_empty());
        assert_eq!(kinds(&mut s, b"\x1b]133;A\x07"), vec![MarkKind::PromptStart]);
    }

    #[test]
    fn cancel_and_abort() {
        let mut s = Prescanner::new();
        // CAN y SUB cancelan; un ESC que no es ST aborta y empieza otra secuencia.
        assert!(s.scan(b"\x1b]133;A\x18\x1b]133;B\x1a").is_empty());
        assert_eq!(kinds(&mut s, b"\x1b]133;A\x1b]133;C\x07"), vec![MarkKind::CommandExecuted]);
        // ESC ESC ] sigue siendo una OSC.
        assert_eq!(kinds(&mut s, b"\x1b\x1b]133;B\x07"), vec![MarkKind::CommandStart]);
    }

    #[test]
    fn osc133_d_without_code_and_unknown() {
        let mut s = Prescanner::new();
        assert_eq!(kinds(&mut s, b"\x1b]133;D\x07\x1b]133;Z\x07"), vec![MarkKind::CommandFinished(None)]);
        assert_eq!(kinds(&mut s, b"\x1b]133;D;0;aid=1\x07"), vec![MarkKind::CommandFinished(Some(0))]);
    }

    #[test]
    fn osc633() {
        let mut s = Prescanner::new();
        assert_eq!(
            kinds(&mut s, b"\x1b]633;E;git status\x07\x1b]633;P;Cwd=/tmp\x07"),
            vec![MarkKind::Vscode(b'E', "git status".into()), MarkKind::Vscode(b'P', "Cwd=/tmp".into())]
        );
    }

    #[test]
    fn oversized_payload_is_dropped() {
        let mut s = Prescanner::new();
        let mut b = b"\x1b]7;file://h/".to_vec();
        b.extend(std::iter::repeat_n(b'a', MAX_PAYLOAD + 10));
        b.push(BEL);
        assert!(s.scan(&b).is_empty());
        assert_eq!(kinds(&mut s, b"\x1b]133;A\x07"), vec![MarkKind::PromptStart]);
    }

    #[test]
    fn bad_url() {
        let mut s = Prescanner::new();
        assert!(s.scan(b"\x1b]7;relative/path\x07").is_empty());
        assert_eq!(kinds(&mut s, b"\x1b]7;/abs%2\x07"), vec![MarkKind::Cwd("/abs%2".into())]);
    }
}
