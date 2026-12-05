//! IPC entre el proceso principal y el auxiliar (§6.1, §6.11): JSON por líneas con `"v":1`.
//!
//! Sin GPUI ni dependencias pesadas: lo usan el principal, el auxiliar y `ballesterm-hook`
//! (que debe pesar < 1 MB y salir en < 5 ms).

pub mod paths;
pub mod proto;
pub mod supervisor;

pub use proto::{FromHelper, HookMsg, PaneInfo, ToHelper, PROTOCOL_VERSION};
pub use supervisor::{backoff, Event, Helper, Options};

use std::io::{self, BufRead, Write};

/// Máximo de bytes de una línea (protege de líneas sin fin).
pub const MAX_LINE: usize = 1 << 20;

/// Serializa un mensaje como una línea JSON (con `\n`) y la escribe de una sola vez.
pub fn write_line<T: serde::Serialize>(w: &mut impl Write, msg: &T) -> io::Result<()> {
    let mut buf = serde_json::to_vec(msg).map_err(io::Error::other)?;
    buf.push(b'\n');
    w.write_all(&buf)?;
    w.flush()
}

/// Lee la siguiente línea no vacía en `buf` (sin el salto). `Ok(None)` en EOF. Una línea que
/// supera `MAX_LINE` se descarta entera y devuelve `InvalidData`; la lectura sigue alineada.
pub fn read_line(r: &mut impl BufRead, buf: &mut Vec<u8>) -> io::Result<Option<()>> {
    loop {
        buf.clear();
        let mut too_long = false;
        loop {
            let chunk = r.fill_buf()?;
            if chunk.is_empty() {
                // EOF: una línea parcial sin `\n` se ignora.
                return Ok(None);
            }
            let (take, done) = match chunk.iter().position(|&b| b == b'\n') {
                Some(i) => (i + 1, true),
                None => (chunk.len(), false),
            };
            if !too_long {
                if buf.len() + take > MAX_LINE {
                    too_long = true;
                    buf.clear();
                } else {
                    buf.extend_from_slice(&chunk[..take]);
                }
            }
            r.consume(take);
            if done {
                break;
            }
        }
        if too_long {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "línea demasiado larga"));
        }
        while matches!(buf.last(), Some(b'\n' | b'\r')) {
            buf.pop();
        }
        if !buf.is_empty() {
            return Ok(Some(()));
        }
    }
}

/// Pide a la app en marcha que abra una ventana en `dir` (`ballesterm open`). Error si no hay
/// auxiliar escuchando (la app no está abierta).
pub fn send_open(dir: &std::path::Path) -> io::Result<()> {
    let mut s = std::os::unix::net::UnixStream::connect(paths::hooks_socket_path())?;
    s.set_write_timeout(Some(std::time::Duration::from_millis(500)))?;
    write_line(&mut s, &FromHelper::Open { dir: dir.to_string_lossy().into_owned() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn lines_roundtrip() {
        let mut out = Vec::new();
        write_line(&mut out, &ToHelper::Hello { v: 1 }).unwrap();
        write_line(&mut out, &ToHelper::PortsWatch { on: true }).unwrap();
        let mut r = Cursor::new(out);
        let mut buf = Vec::new();
        assert!(read_line(&mut r, &mut buf).unwrap().is_some());
        assert_eq!(serde_json::from_slice::<ToHelper>(&buf).unwrap(), ToHelper::Hello { v: 1 });
        assert!(read_line(&mut r, &mut buf).unwrap().is_some());
        assert_eq!(serde_json::from_slice::<ToHelper>(&buf).unwrap(), ToHelper::PortsWatch { on: true });
        assert!(read_line(&mut r, &mut buf).unwrap().is_none());
    }

    #[test]
    fn blank_lines_and_partial_tail_are_skipped() {
        let mut r = Cursor::new(b"\n\r\n{\"a\":1}\npartial".to_vec());
        let mut buf = Vec::new();
        assert!(read_line(&mut r, &mut buf).unwrap().is_some());
        assert_eq!(buf, b"{\"a\":1}");
        assert!(read_line(&mut r, &mut buf).unwrap().is_none());
    }

    #[test]
    fn oversized_line_is_dropped_and_stream_stays_aligned() {
        let mut data = vec![b'x'; MAX_LINE + 10];
        data.push(b'\n');
        data.extend_from_slice(b"ok\n");
        let mut r = Cursor::new(data);
        let mut buf = Vec::new();
        assert_eq!(read_line(&mut r, &mut buf).unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert!(read_line(&mut r, &mut buf).unwrap().is_some());
        assert_eq!(buf, b"ok");
    }
}
