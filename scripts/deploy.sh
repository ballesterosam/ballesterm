#!/usr/bin/env bash
# Empaqueta ballesterm.app e instala en /Applications. Uso: scripts/deploy.sh [destino]
set -euo pipefail

cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH"
DEST="${1:-/Applications}"
APP="target/bundle/ballesterm.app"

scripts/bundle.sh

# Cierra la app si está abierta para poder reemplazarla.
if pgrep -x ballesterm >/dev/null; then
  osascript -e 'tell application "ballesterm" to quit' >/dev/null 2>&1 || true
  for _ in 1 2 3 4 5 6 7 8 9 10; do pgrep -x ballesterm >/dev/null || break; sleep 0.5; done
  pkill -x ballesterm 2>/dev/null || true
fi

rm -rf "$DEST/ballesterm.app"
cp -R "$APP" "$DEST/ballesterm.app"
# Refresca la caché de iconos.
touch "$DEST/ballesterm.app"
echo "Instalado: $DEST/ballesterm.app"
