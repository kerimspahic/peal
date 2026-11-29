# Peal

A live strip around the MacBook notch for the things you're waiting on: the track
that's playing, and the Claude Code session that needs you.

- **Now Playing for Spotify.** Spotify removed track-change notifications from its
  macOS client. Peal shows the current track's art in the notch, opens into a
  small player on hover, and drops the notch down when the track changes. It's
  driven by Spotify's own playback events, not by polling.
- **Claude Code, at a glance.** Every running session in one place: which are
  working, which have finished, and which are waiting on you. Approve or deny a
  tool call from the notch without switching to the editor. It works the same for
  the terminal and the VS Code extension, because both run the same hooks.
- **A sender for anything else.** `peal notify` gives any script the same
  treatment.

No dock icon, no menu bar item, no preferences window. Settings sit behind a gear
in the open notch and are saved to one JSON file.

## What it looks like

When something happens, the notch drops down for four seconds with what it was
and plays the event's sound. Nothing is posted to Notification Center.

![An approval request dropping down from the notch](docs/screenshots/arrival-approval.png)

Then it folds into the wings either side of the camera. Green means a session is
working, clay means one needs you; with music playing, the left wing shows the
album art and the right one a level meter.

![The notch at rest, with one session waiting](docs/screenshots/wings-waiting.png)

Hover over the wings and it opens. The Claude Code tab lists every session:
waiting first, oldest at the top, then working, then finished. A permission
request shows the whole command, and Allow or Deny answers it from here while
the editor's own prompt stays open; whichever you answer first wins. Return
allows, Escape only closes, and nothing denies by default. A command too long
to show in full can only be denied here, never allowed unseen.

![The open notch: an approval with Allow and Deny, a working session and a finished one](docs/screenshots/panel.png)

`peal notify` gives any script the same drop-down:

![A script's notification in the notch](docs/screenshots/arrival-notify.png)

The Music tab is a small player: art, track, a progress bar, and play/pause,
next and previous. On screens without a notch, arrivals drop in as a pill under
the menu bar instead.

## Status

**Early development.** Phases 1–7 of [ROADMAP.md](ROADMAP.md) are built: the
notch, Spotify, Claude Code sessions and approvals, settings, and the pill on
screens without a notch. Phase 8, getting it ready to share, is next.
The design is in [BRIEF.md](BRIEF.md), and the architecture and the decisions
behind it are in [DESIGN.md](DESIGN.md).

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

```
Claude Code hook ─▶ peal hook ─▶ Unix socket ─▶ peal-agent ─▶ the notch
                         ▲                          │
                         └──── allow / deny ────────┘   (approvals only)
```

Every hook runs async except `PermissionRequest`, which waits up to four
minutes for Allow or Deny. If the agent isn't running, can't be reached, or you
answer in the editor instead, the hook exits quietly and Claude Code carries on
as if Peal weren't installed: Peal never denies anything on its own, and never
blocks a session. A held request is let go as soon as its own tool call runs
(you allowed it in the editor), its agent moves on to another call (you denied
it), or the session stops or ends.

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

`install` starts Peal, which registers itself as a login item and asks for
notification permission. Then add the Claude Code hooks:

```sh
peal install-hooks
```

This backs up `~/.claude/settings.json`, adds Peal's handler to each event it
uses, leaves every other hook alone, and prints what changed. Running it again
changes nothing.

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
Every key is optional; these are the defaults.

```json
{
  "notch":   { "openOn": "hover", "noNotch": "pill", "followFocus": false },
  "spotify": { "enabled": true },
  "claude":  {
    "enabled": true,
    "approveFromNotch": true,
    "quietWhenInFront": false,
    "onlyWhenNeeded": false
  },
  "scripts": { "enabled": true },
  "sounds":  { "approval": "Funk", "question": "Submarine", "waiting": "Ping", "finished": "Glass" }
}
```

`openOn` is `hover`, `click` or `shortcut`; ⌃⌥Space opens the notch whichever
it is. A sound is any name in `/System/Library/Sounds`, or `None`. A file that
doesn't parse is ignored until it does, and Peal keeps the settings it had.

## Permissions

- **Notifications:** for banners and Notification Center history.
- **Automation (Spotify):** for album art and the player buttons. Spotify's event
  doesn't include the artwork URL.

## Development

```sh
cargo test                      # unit tests; none need a display
cargo clippy --all-targets      # CI runs this with -D warnings
./build.sh install              # rebuild, reinstall and restart the agent
pkill -x peal-agent; open -g --stderr /tmp/peal.log ~/Applications/Peal.app  # restart with a log
```

Launch the agent through `open`, never by running the binary directly.
`UNUserNotificationCenter` only works in an app started by LaunchServices; run
directly, the agent aborts at launch.

## License

MIT
