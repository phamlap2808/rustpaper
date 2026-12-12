#!/bin/zsh
# Build rustpaper.app (double-click opens the library window) and install it
# into /Applications. Usage: scripts/bundle.sh
set -euo pipefail
cd "$(dirname "$0")/.."

cargo build --release

APP=target/rustpaper.app
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp target/release/rustpaper "$APP/Contents/MacOS/rustpaper-bin"

# Finder can't pass arguments, so the bundle executable is a tiny launcher.
cat > "$APP/Contents/MacOS/rustpaper" <<'EOF'
#!/bin/sh
exec "$(dirname "$0")/rustpaper-bin" --ui
EOF
chmod +x "$APP/Contents/MacOS/rustpaper"

# Icon from the bundled sample gradient.
ICONSET=target/rustpaper.iconset
rm -rf "$ICONSET"; mkdir -p "$ICONSET"
SRC=$(ls "$HOME/Library/Application Support/rustpaper/wallpapers/sample.png" 2>/dev/null || true)
if [[ -n "$SRC" ]]; then
  for s in 16 32 128 256 512; do
    sips -z $s $s "$SRC" --out "$ICONSET/icon_${s}x${s}.png" >/dev/null
    sips -z $((s*2)) $((s*2)) "$SRC" --out "$ICONSET/icon_${s}x${s}@2x.png" >/dev/null
  done
  iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/rustpaper.icns"
fi

cat > "$APP/Contents/Info.plist" <<'EOF'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>rustpaper</string>
  <key>CFBundleDisplayName</key><string>rustpaper</string>
  <key>CFBundleIdentifier</key><string>local.rustpaper</string>
  <key>CFBundleExecutable</key><string>rustpaper</string>
  <key>CFBundleIconFile</key><string>rustpaper</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>0.4.0</string>
  <key>CFBundleVersion</key><string>4</string>
  <key>LSMinimumSystemVersion</key><string>14.0</string>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
EOF

codesign --force --deep --sign - "$APP"
rm -rf /Applications/rustpaper.app
cp -R "$APP" /Applications/
echo "installed /Applications/rustpaper.app"
