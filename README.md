# Peal

A live strip around the MacBook notch for the things you're waiting on: the track
that's playing, and the Claude Code session that needs you.

- **Now Playing for Spotify.** Spotify removed track-change notifications from its
  macOS client. Peal shows the current track in the notch, opens into a small
  player on hover, and posts a banner when the track changes. It's driven by
  Spotify's own playback events, not by polling.
- **Claude Code, at a glance.** Every running session in one place: which are
  working, which have finished, and which are waiting on you. Approve or deny a
  tool call from the notch without switching to the editor. It works the same for
  the terminal and the VS Code extension, because both run the same hooks.
- **A sender for anything else.** `peal notify` gives any script the same
  treatment.

No dock icon, no menu bar item, no preferences window. Settings sit behind a gear
in the open notch and are saved to one JSON file.

## Status

**Design phase. Nothing is built yet.** The design lives in [BRIEF.md](BRIEF.md);
the architecture and the decisions behind it are in [DESIGN.md](DESIGN.md).

## How it works

```
Peal.app/Contents/MacOS/peal-agent   # launched at login: owns the notch, posts banners
Peal.app/Contents/MacOS/peal         # run by hooks and scripts: sends one message, exits
```

The **agent** is a small AppKit app with no window chrome of its own. It draws
the notch with Core Animation, listens for Spotify's
`com.spotify.client.PlaybackStateChanged` event, and keeps a table of Claude Code
sessions. When nothing is happening it does nothing at all: no timers, no polling,
no redraws.

The **CLI** is a separate, much smaller binary. Claude Code hooks call it with the
hook's JSON on stdin; it passes that to the agent over a Unix socket and exits. For
an approval it waits for your answer and hands it back to Claude Code.

It works over full-screen apps. On a notched MacBook, full-screen windows leave
the strip beside the notch black, so the notch extends straight into it.

## Install

```sh
git clone https://github.com/kerimspahic/peal
cd peal && ./build.sh install
```

Requires macOS 13 or later, Xcode Command Line Tools and a Rust toolchain
(`rustup`; `rust-toolchain.toml` pins the version). `build.sh` builds both
binaries and assembles and ad-hoc signs `build/Peal.app`. With `install` it also
copies the app to `~/Applications` and links `peal` into `~/.local/bin`.

## Development

```sh
cargo test                      # unit tests; none need a display
cargo clippy --all-targets      # CI runs this with -D warnings
./build.sh                      # bundle into build/, without installing
build/Peal.app/Contents/MacOS/peal-agent   # run the agent in the foreground; it logs to stderr
```

Open it once. It registers itself as a login item, asks for notification
permission, and offers to add its hooks to `~/.claude/settings.json`. It shows
you exactly what it changed.

## Usage

```sh
peal notify --source backup --title "Backup finished" --body "nightly-backup.sh"
```

`--source` selects the glyph and how banners group. An unknown source gets a
default glyph rather than an error.

Claude Code hooks call `peal hook`, which reads the hook's JSON from stdin:

```json
{ "type": "command", "command": "peal hook" }
```

## Settings

`~/.config/peal/config.json`, also editable from the gear in the open notch. Peal
picks up changes to the file while it runs, so the file can live in your dotfiles.

```json
{
  "notch":   { "openOn": "hover", "noNotch": "pill" },
  "spotify": { "enabled": true },
  "claude":  { "enabled": true, "approveFromNotch": true }
}
```

## Permissions

- **Notifications:** for banners and Notification Center history.
- **Automation (Spotify):** for album art and the player buttons. Spotify's event
  doesn't include the artwork URL.

## Prior art

This replaces `terminal-notifier`, an app bundle cloned only to change its icon, a
hand-installed LaunchAgent and an `osascript` poll every second. Notch apps like
NotchNook and Alcove showed the notch can be a surface.

## License

MIT
