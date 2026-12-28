#!/bin/sh
# Installs or updates Peal from the latest GitHub release and adds its Claude
# Code hooks:
#
#   curl -fsSL https://raw.githubusercontent.com/kerimspahic/peal/main/install.sh | sh
#
# Removes it again, hooks included:
#
#   curl -fsSL https://raw.githubusercontent.com/kerimspahic/peal/main/install.sh | sh -s -- --uninstall
#
# PEAL_RELEASE_URL picks another release, e.g.
# https://github.com/kerimspahic/peal/releases/download/v0.1.0
#
# Downloaded with curl, the app carries no quarantine flag, so Gatekeeper lets
# the ad-hoc signed build open. The same zip downloaded in a browser is blocked.

set -eu

# Everything runs from main, so a download cut short runs nothing.
main() {
	app="$HOME/Applications/Peal.app"
	cli="$HOME/.local/bin/peal"

	[ "$(uname -s)" = Darwin ] || die "Peal runs on macOS only."
	major=$(sw_vers -productVersion | cut -d . -f 1)
	[ "$major" -ge 13 ] || die "Peal needs macOS 13 or later."

	case "${1:-}" in
	"") install ;;
	--uninstall) uninstall ;;
	*) die "unknown option $1 (the only one is --uninstall)" ;;
	esac
}

install() {
	base=${PEAL_RELEASE_URL:-https://github.com/kerimspahic/peal/releases/latest/download}
	tmp=$(mktemp -d)
	trap 'rm -rf "$tmp"' EXIT

	say "Downloading Peal…"
	curl -fsSL "$base/Peal.zip" -o "$tmp/Peal.zip" || die "could not download $base/Peal.zip"
	curl -fsSL "$base/Peal.zip.sha256" -o "$tmp/Peal.zip.sha256" || die "could not download the checksum"
	(cd "$tmp" && shasum -a 256 -c Peal.zip.sha256 >/dev/null) || die "the download doesn't match its checksum"
	ditto -x -k "$tmp/Peal.zip" "$tmp"
	codesign --verify --deep --strict "$tmp/Peal.app" || die "the app's signature is broken"

	pkill -x peal-agent 2>/dev/null || true
	mkdir -p "$HOME/Applications" "$HOME/.local/bin"
	rm -rf "$app"
	ditto "$tmp/Peal.app" "$app"
	xattr -dr com.apple.quarantine "$app" 2>/dev/null || true
	ln -sf "$app/Contents/MacOS/peal" "$cli"
	say "Installed $app"

	if [ -d "$HOME/.claude" ] || command -v claude >/dev/null 2>&1; then
		say "Adding the Claude Code hooks…"
		"$app/Contents/MacOS/peal" install-hooks
	else
		say "Claude Code isn't installed, so no hooks were added. Once it is, run:"
		say "  $cli install-hooks"
	fi

	open -g "$app"
	say ""
	say "Peal is running. Hover over the notch, or press ⌃⌥P."
	say "Start a new Claude Code session to see it there; sessions already open won't show."
	case ":$PATH:" in
	*":$HOME/.local/bin:"*) ;;
	*) say "To run \`peal\` yourself, add ~/.local/bin to your PATH." ;;
	esac
}

uninstall() {
	if [ -x "$app/Contents/MacOS/peal" ]; then
		"$app/Contents/MacOS/peal" uninstall-hooks
		"$app/Contents/MacOS/peal" uninstall-shell || true
	fi
	pkill -x peal-agent 2>/dev/null || true
	# Keep awake's lid-closed mode: put sleep back and take its sudo rule out.
	if [ -f /etc/sudoers.d/peal-lid ]; then
		say "Removing Peal's lid-closed rule (sudo asks for your password)."
		sudo /usr/bin/pmset -a disablesleep 0 || true
		sudo rm -f /etc/sudoers.d/peal-lid
	fi
	rm -rf "$app" "$HOME/.config/peal" "$HOME/Library/Caches/Peal" "$HOME/Library/Logs/Peal" "$HOME/Library/Application Support/Peal"
	if [ -L "$cli" ]; then
		rm "$cli"
	fi
	say "Peal is removed. If it's still under System Settings › General › Login Items, remove it there."
}

say() { printf '%s\n' "$*"; }

die() {
	printf 'peal: %s\n' "$*" >&2
	exit 1
}

main "$@"
