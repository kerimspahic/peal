#!/bin/sh
# Builds Peal.app into build/. `./build.sh install` also copies it to
# ~/Applications and links the CLI into ~/.local/bin.
set -eu
cd "$(dirname "$0")"

cargo build --release --locked

app=build/Peal.app
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp Resources/Info.plist "$app/Contents/"
cp target/release/peal-agent target/release/peal "$app/Contents/MacOS/"
cp -R Resources/Glyphs "$app/Contents/Resources/"

if [ -f Design/icon.png ]; then
	iconset=build/AppIcon.iconset
	rm -rf "$iconset"
	mkdir -p "$iconset"
	for size in 16 32 128 256 512; do
		sips -z $size $size Design/icon.png --out "$iconset/icon_${size}x${size}.png" >/dev/null
		double=$((size * 2))
		sips -z $double $double Design/icon.png --out "$iconset/icon_${size}x${size}@2x.png" >/dev/null
	done
	iconutil -c icns "$iconset" -o "$app/Contents/Resources/AppIcon.icns"
fi

# Inner executables are signed before the bundle that seals them.
codesign --force --sign - "$app/Contents/MacOS/peal"
codesign --force --sign - "$app"

[ "${1:-}" = install ] || exit 0

mkdir -p "$HOME/Applications" "$HOME/.local/bin"
rm -rf "$HOME/Applications/Peal.app"
cp -R "$app" "$HOME/Applications/"
ln -sf "$HOME/Applications/Peal.app/Contents/MacOS/peal" "$HOME/.local/bin/peal"
# Replace a running agent so the new build takes over straight away.
pkill -x peal-agent || true
open -gj "$HOME/Applications/Peal.app"
echo "Installed to ~/Applications/Peal.app and started it; CLI linked at ~/.local/bin/peal"
