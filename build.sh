#!/bin/sh
# Builds Peal.app into build/.
#   ./build.sh install   also copies it to ~/Applications and links the CLI
#                        into ~/.local/bin
#   ./build.sh release   builds for Apple silicon and Intel in one app, then
#                        zips it as build/Peal.zip with its SHA-256 beside it
set -eu
cd "$(dirname "$0")"

if [ "${1:-}" = release ]; then
	bin=target/universal
	mkdir -p "$bin"
	for target in aarch64-apple-darwin x86_64-apple-darwin; do
		rustup target add "$target" >/dev/null
		cargo build --release --locked --target "$target"
	done
	for exe in peal-agent peal; do
		lipo -create -output "$bin/$exe" \
			"target/aarch64-apple-darwin/release/$exe" \
			"target/x86_64-apple-darwin/release/$exe"
	done
else
	bin=target/release
	cargo build --release --locked
fi

version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)
app=build/Peal.app
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp Resources/Info.plist "$app/Contents/"
plutil -replace CFBundleShortVersionString -string "$version" "$app/Contents/Info.plist"
cp "$bin/peal-agent" "$bin/peal" "$app/Contents/MacOS/"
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
# Releases are signed with Peal's own certificate (PEAL_SIGN_IDENTITY, set
# by the release workflow), so macOS keeps its permissions across updates;
# local builds stay ad-hoc.
identity=${PEAL_SIGN_IDENTITY:--}
codesign --force --sign "$identity" "$app/Contents/MacOS/peal"
codesign --force --sign "$identity" "$app"

case "${1:-}" in
release)
	rm -f build/Peal.zip build/Peal.zip.sha256
	ditto -c -k --keepParent "$app" build/Peal.zip
	(cd build && shasum -a 256 Peal.zip >Peal.zip.sha256)
	echo "Built build/Peal.zip ($version)"
	;;
install)
	mkdir -p "$HOME/Applications" "$HOME/.local/bin"
	rm -rf "$HOME/Applications/Peal.app"
	cp -R "$app" "$HOME/Applications/"
	ln -sf "$HOME/Applications/Peal.app/Contents/MacOS/peal" "$HOME/.local/bin/peal"
	# Replace a running agent so the new build takes over straight away.
	pkill -x peal-agent || true
	open -g "$HOME/Applications/Peal.app"
	echo "Installed to ~/Applications/Peal.app and started it; CLI linked at ~/.local/bin/peal"
	;;
esac
