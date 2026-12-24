#!/bin/bash
# Empaqueta el terminal como target/conceptShell.app (firma ad-hoc). Uso: scripts/bundle.sh [--install]
set -euo pipefail
cd "$(dirname "$0")/.."

BIN=terminal
APP=target/conceptShell.app
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)

~/.cargo/bin/cargo build --release

rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "target/release/$BIN" "$APP/Contents/MacOS/$BIN"

# Icono: PNG de 1024 dibujado con python3 (solo stdlib), luego sips + iconutil.
ICONS=$(mktemp -d)
python3 - "$ICONS/icon.png" <<'PY'
import sys, zlib, struct
N = 1024
def px(x, y):
    # fondo oscuro con esquinas redondeadas; ">" y "_" verdes
    r = 180
    cx, cy = min(max(x, r), N - r), min(max(y, r), N - r)
    if (x - cx) ** 2 + (y - cy) ** 2 > r * r: return (0, 0, 0, 0)
    d = abs(y - 512)
    if 260 <= x <= 520 and d <= 260 and abs(d - (520 - x)) <= 38: return (90, 220, 120, 255)
    if 560 <= x <= 780 and 700 <= y <= 750: return (90, 220, 120, 255)
    return (24, 24, 30, 255)
raw = b"".join(b"\0" + b"".join(bytes(px(x, y)) for x in range(N)) for y in range(N))
def chunk(t, d): c = struct.pack(">I", len(d)) + t + d; return c + struct.pack(">I", zlib.crc32(t + d))
open(sys.argv[1], "wb").write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", N, N, 8, 6, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(raw, 6)) + chunk(b"IEND", b""))
PY
SET="$ICONS/AppIcon.iconset"; mkdir "$SET"
for s in 16 32 128 256 512; do
  sips -z $s $s "$ICONS/icon.png" --out "$SET/icon_${s}x${s}.png" >/dev/null
  sips -z $((s*2)) $((s*2)) "$ICONS/icon.png" --out "$SET/icon_${s}x${s}@2x.png" >/dev/null
done
iconutil -c icns "$SET" -o "$APP/Contents/Resources/AppIcon.icns"
rm -rf "$ICONS"

cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleName</key><string>conceptShell</string>
  <key>CFBundleDisplayName</key><string>conceptShell</string>
  <key>CFBundleIdentifier</key><string>dev.local.conceptshell</string>
  <key>CFBundleExecutable</key><string>$BIN</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleIconFile</key><string>AppIcon</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleVersion</key><string>$VERSION</string>
  <key>LSMinimumSystemVersion</key><string>12.0</string>
  <key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST

codesign -s - --force --deep "$APP"
echo "Listo: $APP (v$VERSION)"

if [ "${1:-}" = "--install" ]; then
  mkdir -p ~/Applications
  rm -rf ~/Applications/conceptShell.app
  cp -R "$APP" ~/Applications/
  echo "Instalado en ~/Applications/conceptShell.app"
fi
