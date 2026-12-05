#!/usr/bin/env bash
# Comprueba los presupuestos de `ballesterm-hook` (§6.1): < 1 MB (sin símbolos) y salir en < 5 ms.
# Uso: scripts/check-hook.sh   (compila en release si hace falta)
set -euo pipefail

cd "$(dirname "$0")/.."
cargo build --release -q -p ballesterm-hook
EXE=target/release/ballesterm-hook
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

strip -S -o "$TMP/hook" "$EXE"
SIZE=$(stat -f %z "$TMP/hook")
echo "tamaño sin símbolos: $SIZE bytes"
[ "$SIZE" -lt 1048576 ] || { echo "FALLO: el hook supera 1 MB" >&2; exit 1; }

python3 - "$EXE" "$TMP" <<'PY'
import os, socket, subprocess, sys, threading, time
exe, tmp = sys.argv[1], sys.argv[2]
path = os.path.join(tmp, "h.sock")
srv = socket.socket(socket.AF_UNIX)
srv.bind(path)
srv.listen(64)
def serve():
    while True:
        c, _ = srv.accept()
        c.recv(65536)
        c.close()
threading.Thread(target=serve, daemon=True).start()
env = dict(os.environ, BALLESTERM_PANE_ID="p", BALLESTERM_HOOK_SOCK=path)

def run(cmd, env=None, n=200):
    ts = []
    for _ in range(n):
        t = time.perf_counter()
        subprocess.run(cmd, env=env, stdin=subprocess.DEVNULL)
        ts.append((time.perf_counter() - t) * 1000)
    ts.sort()
    return ts[n // 2], ts[int(n * 0.95)]

base50, _ = run(["/usr/bin/true"])
p50, p95 = run([exe, "generic", "--state", "working"], env)
print(f"hook: p50 {p50:.2f} ms, p95 {p95:.2f} ms (lanzar /usr/bin/true: p50 {base50:.2f} ms)")
# El presupuesto es de salida total (< 5 ms); se juzga la mediana, el p95 depende del sistema.
if p50 >= 5.0:
    sys.exit("FALLO: la mediana del hook supera 5 ms")
PY
echo "OK"
