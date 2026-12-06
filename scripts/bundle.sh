#!/usr/bin/env bash
# Construye ballesterm.app con firma ad hoc (§6.15). Uso: scripts/bundle.sh [destino]
set -euo pipefail

cd "$(dirname "$0")/.."
OUT="${1:-target/bundle}"
APP="$OUT/ballesterm.app"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"

cargo build --release -p ballesterm -p ballesterm-helper -p ballesterm-hook

rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp target/release/ballesterm "$APP/Contents/MacOS/ballesterm"
cp assets/icon/ballesterm.icns "$APP/Contents/Resources/ballesterm.icns"
# Sin información de depuración en el bundle (§5.1); el binario de target/ la conserva para perfilar.
strip -S "$APP/Contents/MacOS/ballesterm"
# Auxiliar (§6.1) y hook de los agentes (§6.9): viven junto al ejecutable principal.
for bin in ballesterm-helper ballesterm-hook; do
  cp "target/release/$bin" "$APP/Contents/MacOS/$bin"
  strip -S "$APP/Contents/MacOS/$bin"
done

cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleIdentifier</key><string>com.ballesterm.app</string>
  <key>CFBundleName</key><string>ballesterm</string>
  <key>CFBundleDisplayName</key><string>ballesterm</string>
  <key>CFBundleIconFile</key><string>ballesterm</string>
  <key>CFBundleExecutable</key><string>ballesterm</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>${VERSION}</string>
  <key>CFBundleVersion</key><string>${VERSION}</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>LSMinimumSystemVersion</key><string>14.0</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSSupportsAutomaticGraphicsSwitching</key><true/>
  <key>NSHumanReadableCopyright</key><string>Uso personal</string>
</dict>
</plist>
PLIST

codesign --force --deep -s - "$APP"
codesign --verify --strict "$APP"
echo "OK: $APP ($(du -sh "$APP" | cut -f1))"
