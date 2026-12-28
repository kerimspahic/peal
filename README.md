# Peal

[![CI](https://github.com/kerimspahic/peal/actions/workflows/ci.yml/badge.svg)](https://github.com/kerimspahic/peal/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

A live strip around the MacBook notch for the things you're waiting on: the
track that's playing, and the Claude Code session that needs you. Native macOS,
written in Rust on AppKit.

![An approval request dropped down from the notch, with Deny, Always and Allow](docs/screenshots/arrival-approval.png)

- **Claude Code, at a glance.** Every running session in one place: which are
  working, which have finished, and which are waiting on you. Approve or deny a
  tool call from the notch without switching to the editor. It works the same
  for the terminal, the VS Code extension and the Claude desktop app, because
  all three run the same hooks.
- **Now Playing for Spotify.** Spotify's macOS client no longer shows
  track-change notifications. Peal shows the current track's art in the notch,
  opens into a small player on hover, and drops down when the track changes.
  It's driven by Spotify's own playback events, not by polling.
- **Any command you're waiting on.** `peal run cargo build` shows it in the
  notch while it runs, and says how it ended.
- **A sender for anything else.** `peal notify` gives any script the same
  drop-down.

No dock icon, no menu bar item, no preferences window. Settings sit behind a
gear in the open notch and are saved to one JSON file; **Quit Peal** is at the
bottom of them. Once quit, Peal stays quit until you open it or log in again.

> **Status: early.** Peal works and is in daily use, but releases are ad-hoc
> signed rather than signed with an Apple Developer ID. See
> [ROADMAP.md](ROADMAP.md).

## What it looks like

When something happens, the notch drops down with what it was and plays the
event's sound: two seconds for a finished session, four for anything that may
need you, with a line along its bottom edge counting down. Nothing is posted to
Notification Center. Anything that needs you, or failed, has its title in clay.

A request drops down differently: as its own card, with the whole command and
**Allow**, **Deny** and **Always** on it, or a question's choices, or a plan to
approve. An approval stays 10 seconds and a question 15, both set in
**Settings › Alerts**, and pointing at the card stops its clock. Out of time, or put away with the chevron, it isn't
answered: it waits in the panel and in its session. With several waiting, the
next takes its place.

**Settings › Alerts** is one table with a row per kind of event: approvals,
questions, waiting, finished, a helper finishing, a Spotify track, a slow
command that passed or failed, `peal notify`, and Peal's own news. Each row
sets how it shows (drop down, a Notification Center banner, or quiet), how
long it stays, its sound, and whether it comes through **quiet hours**: a
stretch of the day, say 22:00 to 08:00, when only the ticked events drop down
or sound. The rest still show in the panel and the wings.

Then it folds into the wings either side of the camera. Green means a session is
working, clay means one needs you, a grey check means one just finished. The
right wing is Claude's whenever a session is live; with music playing, the album
art and a level meter share the left one.

![The notch at rest: one session waiting, one working](docs/screenshots/wings-waiting.png)

Hover over the wings and it opens. The Sessions tab lists every session in
three groups: Needs you, oldest at the top, then Working, then Finished. A permission
request shows the whole command, and Allow or Deny answers it from here while
the session's own prompt stays open; whichever you answer first wins. When
Claude Code offers a "don't ask again" rule, **Always** allows the call and
saves that rule to the project, so the same command stops asking. Subagents
can wait at the same time as the main agent: the row shows the oldest request
and counts the rest, and answering one brings up the next. Finished sessions
fold into one-line rows, so a busy day still fits.

Opening a row brings its session back: the window and tab in VS Code, or the
session itself in the Claude desktop app. From the desktop app, Peal sees the
Code sessions that run on this Mac. Cloud and SSH sessions run their hooks on
another machine, and Cowork doesn't read `~/.claude`, so none of those show.

Only a request is drawn as a card; everything else lies flat and lights up
under the pointer. Each row leads with a mark for its state: a clay dot with a
halo needs you, a turning green arc is working, a whole green ring has only
background work left, a bright dot finished since you last looked, a grey one
you've seen, and a hollow grey ring you stopped with Esc. `+128 −41` is what
its edits added and removed since your last prompt; changes made by shell
commands aren't counted.

![The open notch: a request that can't be undone, held behind Touch ID with a helper's request queued behind it, a session with only background work left, one working through its tasks, one stopped and one finished](docs/screenshots/panel.png)

`peal notify` gives any script the same drop-down:

![A script's notification in the notch](docs/screenshots/arrival-notify.png)

The Music tab is a small player: art, track, a progress bar, and play/pause,
next and previous. On screens without a notch, arrivals drop in as a pill under
the menu bar instead, or as banners, or not at all.

Controls that don't explain themselves do on hover, after a moment, and
everything has a VoiceOver label: a session row reads as one sentence, and an
arrival is announced as it comes.

## Install

macOS 13 or later. A notched MacBook gets the full notch; other screens get
the pill. Claude Code and the Spotify desktop app are optional: each half works
without the other.

```sh
curl -fsSL https://raw.githubusercontent.com/kerimspahic/peal/main/install.sh | sh
```

The script downloads the latest release (one app for Apple silicon and Intel),
checks it against its SHA-256, installs it to `~/Applications`, links `peal`
into `~/.local/bin`, adds the Claude Code hooks and starts Peal. On first
launch Peal registers itself as a login item and asks for notification
permission. Start a new Claude Code session to see it in the notch: sessions
already open don't have the hooks.

To update, press **Update** in the settings when Peal says a new version is
out (it checks GitHub once a day), run `peal update`, or run the same line
again. If Settings › About still shows the old version afterwards, run
`peal update` again: it restarts Peal into the version that's installed. To
have Claude Code set it up, give it this README's link and ask it to install
Peal.

Each release is ad-hoc signed, so macOS treats an updated Peal as a new app and
may ask again for the permissions below.

The release isn't signed with an Apple Developer ID. Downloaded with `curl`
it opens normally, but if you download `Peal.zip` from the releases page in a
browser, macOS blocks it; clear the flag with
`xattr -dr com.apple.quarantine ~/Applications/Peal.app`.

### Adding the hooks

The installer runs this for you when Claude Code is installed. If you install
Claude Code later, run it then:

```sh
peal install-hooks
```

This backs up `~/.claude/settings.json`, adds Peal's handler to the twelve hook
events it uses, leaves every other hook alone, and prints what changed. Running
it again changes nothing. One of them, `Interrupt`, needs Claude Code 2.1.335:
with an older `claude` in the terminal it is left out, since that version would
warn about it in every session.

### From source

Needs the Xcode Command Line Tools (`xcode-select --install`) and
[rustup](https://rustup.rs); `rust-toolchain.toml` pins the Rust version and
rustup fetches it on the first build.

```sh
git clone https://github.com/kerimspahic/peal
cd peal && ./build.sh install
peal install-hooks
```

`build.sh` builds both binaries and assembles and ad-hoc signs
`build/Peal.app`. With `install` it also copies the app to `~/Applications`,
links `peal` into `~/.local/bin`, and starts it.

## Usage

Once the hooks are in, there is nothing to run: sessions show up in the notch
as they start. Open the notch by hovering over the wings, or with **⌃⌥P**
from anywhere.

| Key | What it does |
|---|---|
| ⌃⌥P | Open the notch, with the keyboard on the oldest request |
| ⌃⌥N | Start a new session (**+ New**) |
| ⌃⌥W | Wake me when the session you're on is done, or stop waiting |
| Return | Allow the selected request; on a question, go on to the next |
| 1–4 | Pick an option of the question on screen |
| Escape | Close the notch (never denies) |

The three shortcuts can be changed in [Settings](#settings). Until 0.8 the
notch opened with ⌃⌥Space, which is also macOS's shortcut for the next
keyboard layout; set `"open": "ctrl+opt+space"` to keep it.

A click while the notch is still opening isn't lost: it lands on what you
clicked once the panel settles.

### New session

**+ New** beside the tabs (⌃⌥N) starts Claude Code from the notch: pick one of
the projects you last worked in, say what it should do, and choose how much
it may do without asking (Ask first, Accept edits, or Plan only). It runs
`claude -p` headless in that folder and shows up in the Sessions tab like any
other session. Its approvals come to the notch; there is no editor behind
it, so a request nobody answers in time is denied.

**Work on a separate branch** (on by default) runs it in a git worktree on a
new `peal/…` branch from your current commit, so it can't edit files under
your open editor. A project in a folder of a larger repository starts in that
same folder of the worktree. A dispatched session's row says "Started from Peal" and has
its branch as a chip: **Stop** while it works, then **Continue in Terminal**
(`claude --resume` in its folder), **Open in VS Code** and **Show the branch**.
The drawer lists your recent runs under the form.

### Questions, plans and context

When Claude asks questions, each question's options are buttons in the row,
one question at a time: **2 of 3** and its header under the options, **Back**
to change an earlier answer, and **Next** or **Send** once a question has its
pick. A question that takes several answers ticks each option you click.
Questions that want typed answers stay with the editor. A finished plan shows in the row with **Approve**, **Approve, accept
edits** and **Keep planning**. Either way the editor's own prompt still works,
and whichever answers first wins.

Each session's model chip has a ring for how full its context is, measured
against the point where Claude Code compacts it: 33k tokens short of the
`autoCompactWindow` you set with `/autocompact`, or of the window Claude Code
picks for the model (the room it keeps for a reply, plus a buffer), so on a
400k window it compacts at 367k. It turns clay past 80%, or wherever you set
**Rings turn clay at** in **Settings › Claude**.

### Usage left

The dial left of the cup is your plan's usage: the ring is the five-hour
session, the hand the week. Click it for both numbers, when each resets, and
how old the reading is.

While a session is working or waiting, Peal asks Anthropic every five minutes,
and again when you click the dial, the way Claude Code's `/usage` does: it
reads Claude Code's sign-in from the Keychain through `security`, as Claude
Code does, so macOS doesn't ask. Peal never renews or stores that sign-in; if
it has run out, Peal waits for Claude Code to renew it. Set `usage.fetch` to
`false` and Peal only reads the cache Claude Code keeps in `~/.claude.json`,
which Claude Code refreshes for `/usage` and little else. Past an hour the
numbers turn grey, say why, and nothing warns from them.

A fresh reading warns once per window: the session at 90%, the week at 75% and
90%, and the week's pace once half of it is used, when at that rate it would
run out more than 12 hours before it resets. **Settings › Claude** picks the
thresholds (several at once, or none); `config.json` takes any percentage,
and the pace's two numbers.

If Claude Code's sign-in ends (Anthropic refuses it, or it stays expired
through half an hour of a session working, which would normally renew it),
Peal says so once: run `claude auth login`. Until then the numbers stop and a
session started from Peal fails.

### A session's trail and tasks

Click a session's row to open it: the last calls its main agent made, joined
by a line, with the running one lit and any that failed or that you denied
marked, and, when it keeps a task list, what's done, what it's on and what's
next. The row itself shows how far along it is and the task it's on now, such as
"Tasks 2 of 5 · Write the middleware". A row with nothing to show opens its
session instead.

Claude Code gives its task tools to Opus 4.7, Sonnet 4.6, Haiku 4.5 and earlier
models. Newer ones, such as Opus 5.5, keep no list until you turn it on in
`~/.claude/settings.json`:

```json
{ "env": { "CLAUDE_CODE_ENABLE_TODO_TOOLS": "1" } }
```

### Allow all

When two or more sessions wait on the same call, such as `npm test`, a strip
above the rows names them, says whether they share a folder (the same command
does different things in different ones), and offers **Allow all**. It never
covers a question, a plan, or a lane set to Touch ID, and each row it let go
on says "allowed with" the others for a minute.

### Helpers

A session running subagents shows a chip such as "2 helpers". Click it for one
line per helper: its type, the call it's on, and how long ago that started.

### Wake me when done

The moon on a working session's row (or ⌃⌥W) waits for that session alone.
Until it finishes or needs you, every other arrival and sound waits; the
wings still count them, a moon takes the left wing, and a strip above the rows
says how many have waited. A request that needs Touch ID still comes through,
since it would lose work sitting unseen. Click **Stop** in the strip, or press
⌃⌥W again, to end it early. With several sessions working and none picked,
⌃⌥W opens the notch so you can pick one with the arrow keys and press ⌃⌥W
again.

### Watching a command

```sh
peal run cargo build --release
```

Put `peal run` before any command and it runs as it would have: the same
input and output, the same exit code, and Ctrl-C still reaches it. While it runs it
has a row under Working with how long it has been going, and the wings show
the minutes when no session or track needs them. When it ends, however short
it was, Peal says "Passed · 2 min 14 s" or "Failed · exit 1 · 48 s", unless its
terminal is in front or you stopped it with Ctrl-C. A click brings the
terminal back.

It runs one program, so an alias, a pipe or `&&` needs a shell around it:
`peal run sh -c 'make && make test'`. If Peal isn't running, the command runs
all the same.

### Slow commands

```sh
peal install-shell
```

This adds two marked lines to `~/.zshrc` (or `$ZDOTDIR/.zshrc`). In each new terminal, a command that
runs 30 seconds or longer tells Peal how it ended when it finishes. Peal shows
it only when that terminal isn't the front app, as "Passed · 2 min 14 s" or
"Failed · exit 1 · 48 s". Clicking it brings back the window, and in Terminal
and iTerm the tab. Ctrl-C isn't reported. Programs you live in, such as an
editor, `ssh` or `less`, are never reported.

The Commands page in settings sets the threshold (30 s, 1 minute or 5
minutes), whether a pass makes a sound (a failure always does), and the list
of programs to skip. `peal uninstall-shell` takes the lines out again.

### The shelf

Drag files onto the notch and a sliver drops below it to hold them. Anything
Finder can drag works, and so do folders and images dragged from a browser.
Peal keeps where each file is, not a copy; an image that arrives without a
file of its own, or a file from a temporary folder (a screenshot's
thumbnail), is kept under Peal's support folder, and deleted with its item. Up to four
(`shelf.inTransit`) wait there across app and Space switches. Each goes once
it's dragged out and dropped somewhere.

Hover an item for **✕** and **Copy**: Copy puts the file on the clipboard, so
it pastes as the file, as its path in a text field, or as a picture where
pictures go. Right-click it to **Pin to Shelf**. Pinned items stay, in the
panel's **Shelf** tab, until you unpin or remove them.

### Keep awake

The cup beside the settings gear keeps the Mac awake: for 15 minutes to 8
hours, indefinitely, or until a working session (or every session)
finishes. While it's on the cup steams and the time left shows beside it.
With the notch closed, a thin line drains along the right wing's edge; when
nothing else is showing, keep awake takes the wings itself, with the cup on
the left and the minutes left on the right. The notch never grows past its
own height.

A set time keeps the screen on too; "until it finishes" keeps only the Mac
awake, so the screen still locks. **With the lid closed** keeps it running
on the charger, or on battery too. macOS sleeps on a closed lid whatever an
app asks, so this switches `pmset disablesleep`, which needs an
administrator once (see Permissions). Peal turns it back off whenever
nothing is kept awake, and at launch. On battery, it says so at 10%, and at
5% a closed lid sleeps again; both are in **Settings › General**. Keep awake
for a set time or indefinitely, and the lid setting with it, carry over a
restart of Peal, an update's included.

To send your own notification from a script:

```sh
peal notify --source backup --title "Backup finished" --body "nightly-backup.sh"
```

`--title` is required; `--subtitle`, `--body` and `--source` are optional.
`--source` picks the glyph and how arrivals group. An unknown source gets a
default glyph rather than an error.

### The log

Peal writes what it did to `~/Library/Logs/Peal/peal.log`: each hook that
arrived, each alert and where it went, each answer, and anything that failed,
including a hook that couldn't reach Peal. It holds names of events, tools and
apps and the start of a session's ID, never a prompt, a command or an answer.
At 4 MB it starts over and keeps the last one as `peal.1.log`. **Settings ›
About** shows it in Finder.

## How approvals stay safe

Every hook runs async except `PermissionRequest`, which waits up to four minutes
for Allow or Deny.

- **Peal never denies on its own.** If the agent isn't running, can't be
  reached, or you answer in the editor instead, the hook exits quietly and
  Claude Code carries on as if Peal weren't installed.
- **Nothing is allowed unseen unless you choose it.** A command too long to
  show in full can only be denied from the notch. Guard (below) allows a lane
  unasked only if you set that lane to Allow; out of the box, every lane asks.
- **Always says what else it allows.** When the rule Always would save also
  covers another session's waiting request, the row says so before you press
  it, and a row that a rule let go on says "allowed by" that rule.
- **Held requests let go on their own.** A held request is released as soon as
  its tool call runs (you allowed it in the editor), its agent moves on (you
  denied it), or the session stops or ends. Requests an agent makes side by
  side wait side by side, one after the other in the same row.
- **One press, one answer.** A key held down, or the second click of a
  double-click, never lands on the next request. Keys answer only a row you
  can see.

## Guard

Guard sorts each permission request into a lane by reading the command:

| Lane | For example | Out of the box |
|---|---|---|
| Looks | `ls`, `cat`, `grep`, `git status`, Read | Ask |
| Builds | `cargo test`, `npm run build`, an Edit inside the project | Ask |
| Reaches out | `curl`, `git push`, `npm install`, WebFetch | Ask |
| Can't undo | `rm`, `git reset --hard`, `git push --force` | Touch ID |

Per lane, Allow answers at once with no drop-down, Ask is the usual Allow and
Deny, and Touch ID asks for your fingerprint (or password) before an Allow from
the notch. Set them on the Guard page in settings:

![Guard settings: Allow, Ask or Touch ID for each lane](docs/screenshots/settings-guard.png)

Can't undo is never allowed unasked, and its row says what running it would
lose, such as "Deletes build and everything in it". Always isn't offered there,
or in a lane set to Touch ID: saving the rule would skip the check next time.

It's rules, not a model, and every doubt goes to Ask: `$(…)`, `sh -c`, pipes
into a shell, unknown programs, options that name a program to run, paths
outside the project, writes into `.git`, `.claude` or `.mcp.json`, and MCP
tools are never sorted. Claude Code's own allow and deny rules come
first, so only what it would ask you about reaches Guard. A build can run any
code its scripts contain, so think before setting Builds to Allow.

**Say what Allow let through**, on the Guard page and off by default, adds a
quiet line to each row for the current turn, such as "Guard allowed 4 · Looks:
git status, ls src ×2 · Builds: npm test". It clears when the turn ends.

## How it works

```
Peal.app/Contents/MacOS/peal-agent   # launched at login: owns the notch
Peal.app/Contents/MacOS/peal         # run by hooks and scripts: sends one message, exits
```

The **agent** is a small AppKit app with no window chrome of its own. It draws
the notch with Core Animation, listens for Spotify's
`com.spotify.client.PlaybackStateChanged` event, and keeps a table of Claude
Code sessions. When nothing is happening it does nothing at all: no timers, no
polling, no redraws.

The **CLI** is a separate, much smaller binary. Claude Code hooks call it with
the hook's JSON on stdin; it passes that to the agent over a Unix socket
(mode `0600`) and exits. For an approval it waits for your answer and hands it
back to Claude Code.

```
Claude Code hook ─▶ peal hook ─▶ Unix socket ─▶ peal-agent ─▶ the notch
                         ▲                          │
                         └──── allow / deny ────────┘   (approvals only)
```

It works over full-screen apps. On a notched MacBook, full-screen windows leave
the strip beside the notch black, so the notch extends straight into it.

The design is in [BRIEF.md](BRIEF.md), and the architecture and the decisions
behind it are in [DESIGN.md](DESIGN.md).

## Settings

`~/.config/peal/config.json`, also editable from the gear in the open notch,
in six pages: General, Claude, Alerts, Guard, Commands and About. Peal picks
up changes to the file while it runs, so it can live in your dotfiles. Every
key is optional; these are the defaults. Settings offers a few values for
each number; the file takes any, and a value set by hand shows up in Settings
as a choice of its own. At launch, a file that leaves settings out, or has
keys an older version wrote, is written out whole with what you set kept, so
every setting is there to find (keys Peal doesn't know are dropped then).

```json
{
  "notch":   { "openOn": "hover", "noNotch": "pill", "followFocus": false },
  "spotify": { "enabled": true },
  "claude":  {
    "enabled": true,
    "approveFromNotch": true,
    "quietWhenInFront": false
  },
  "scripts": { "enabled": true },
  "usage":   { "fetch": true },
  "rules": {
    "approval":      { "show": "dropDown", "seconds": 4, "secondsToAnswer": 10, "sound": "Funk", "throughQuietHours": true },
    "question":      { "show": "dropDown", "seconds": 4, "secondsToAnswer": 15, "sound": "Submarine", "throughQuietHours": true },
    "waiting":       { "show": "dropDown", "seconds": 4, "sound": "Ping",      "throughQuietHours": false },
    "finished":      { "show": "dropDown", "seconds": 2, "sound": "Glass",     "throughQuietHours": false },
    "helper":        { "show": "dropDown", "seconds": 2, "sound": "Tink",      "throughQuietHours": false },
    "track":         { "show": "dropDown", "seconds": 4, "sound": "None",      "throughQuietHours": false },
    "commandPassed": { "show": "dropDown", "seconds": 4, "sound": "Glass",     "throughQuietHours": false },
    "commandFailed": { "show": "dropDown", "seconds": 4, "sound": "Basso",     "throughQuietHours": false },
    "notify":        { "show": "dropDown", "seconds": 4, "sound": "Tink",      "throughQuietHours": false },
    "peal":          { "show": "dropDown", "seconds": 4, "sound": "Tink",      "throughQuietHours": true }
  },
  "quietHours": { "enabled": false, "from": "22:00", "to": "08:00" },
  "arrivals": { "pillSeconds": null },
  "warnings": {
    "session": [90],
    "week": [75, 90],
    "pace": true,
    "paceFrom": 50,
    "paceHoursEarly": 12,
    "battery": [10],
    "lidSleepsAt": 5,
    "clayAt": 80,
    "signIn": true
  },
  "panel":   { "rows": 4, "finishedRows": 3 },
  "shelf":   { "inTransit": 4, "pinned": 8 },
  "look":    { "theme": "hardware", "accent": "theme" },
  "guard":   {
    "looks": "ask",
    "builds": "ask",
    "reachesOut": "ask",
    "cantUndo": "touchId",
    "trace": false
  },
  "commands": {
    "enabled": true,
    "afterSecs": 30,
    "ignore": ["vim", "nvim", "vi", "nano", "emacs", "ssh", "less", "more", "man",
               "top", "htop", "btop", "watch", "tail", "claude", "tmux", "screen"]
  },
  "shortcuts": { "open": "ctrl+opt+p", "newSession": "ctrl+opt+n", "wake": "ctrl+opt+w" }
}
```

- `openOn`: `hover`, `click` or `shortcut`. The `open` shortcut opens the
  notch whichever it is.
- `noNotch`: `pill`, `banners` or `off`, for screens without a notch.
- `usage`: `fetch` asks Anthropic for the numbers with Claude Code's sign-in.
- `rules`: one per kind of event. `show` is `dropDown`, `banner` (Notification
  Center, even with a notch) or `quiet` (no drop-down, no sound). `seconds` is
  how long a drop-down stays, half a second to a minute, and
  `secondsToAnswer` the same for a request with its buttons. `sound` is any name
  in `/System/Library/Sounds`, or `None`; an unknown name is the event's own.
  A field left out is the event's default. `helper` is a subagent finishing:
  it ripples out from the Claude glyph instead of dropping down, and never
  becomes a banner. `peal` is usage, the battery, a sign-in that ended, and
  updates.
- `quietHours`: local `HH:MM`, past midnight is fine. While on, only events
  with `throughQuietHours` drop down or sound.
- `arrivals`: `pillSeconds` is how long the pill stays on other screens;
  `null` is each event's own length.
- `warnings`: percentages. `session` and `week` warn once at each, per
  window; an empty list turns one off. `pace` warns when the week would run
  out `paceHoursEarly` hours before it resets, once `paceFrom` of it is used.
  `battery` warns at each while kept awake on battery; below `lidSleepsAt` a
  closed lid sleeps again. `clayAt` is where the context and session rings
  turn clay. `signIn` says when Claude Code's sign-in has ended.
- Older keys move into place when the file is read, and leave it: `sounds`
  into each rule's `sound`, `claude.onlyWhenNeeded` into `finished` and
  `helper` set to `quiet`, `claude.subagents: false` into `helper` quiet,
  `commands.soundOnPass: false` into `commandPassed`'s sound `None`,
  `arrivals.seconds` and `finishedSeconds` into each rule's `seconds`, and
  0.8's `usage.sessionWarning` and `weekWarning` into `warnings`.
- `panel`: working rows and one-line finished rows before "+N more".
- `shelf`: how many files wait in transit, and how many can be pinned.
- `guard`: `allow`, `ask` or `touchId` per lane; `cantUndo` takes `ask` or
  `touchId` (an `allow` there is read as `ask`). `trace` adds the line saying
  what Allow let through this turn.
- `commands`: slow commands, once `peal install-shell` has run. `afterSecs` is
  30, 60 or 300; `ignore` lists programs never reported, matched on the first
  word after `sudo`, `time`, `exec`, `nohup` or `VAR=value`.
- `theme`: `hardware`, `system`, `mono`, `terminal` or `glass` (macOS 26 and
  later; `hardware` before). The closed notch is black in every theme.
- `accent`: `theme`, or `system` to give Allow the accent colour from System
  Settings.
- `shortcuts`: modifiers (`ctrl`, `opt`, `cmd`, `shift`, at least one of the
  first three) and a letter, digit, `space`, `return`, `tab` or `f1`–`f12`,
  joined with `+`. Empty turns one off. If another app holds one, Peal says so
  in its log and the notch still opens on hover and click.

A file that doesn't parse is ignored until it does, and Peal keeps the settings
it had.

## Permissions

- **Notifications:** for system banners, used on screens without a notch when
  `noNotch` is `banners`.
- **Automation (Spotify):** for album art and the player buttons. Spotify's
  playback event doesn't include the artwork URL.
- **Administrator, once (optional):** only if you use keep awake with the
  lid closed. One password installs `/etc/sudoers.d/peal-lid`, which lets
  Peal run exactly `pmset -a disablesleep 1` and `pmset -a disablesleep 0`
  and nothing else. It's checked with `visudo` before it's installed.

## Uninstall

```sh
curl -fsSL https://raw.githubusercontent.com/kerimspahic/peal/main/install.sh | sh -s -- --uninstall
```

This takes Peal's hooks out of `~/.claude/settings.json` (backing it up first),
takes its lines out of `~/.zshrc`, quits Peal, removes the lid-closed sudo rule if you installed it (asking for
your password), and deletes the app, the `peal` link, and Peal's config,
cache and state. Remove Peal from System Settings › General › Login Items if it's still
listed there.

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

Issues and pull requests are welcome. CI runs `cargo fmt --check`, clippy, the
tests and the bundle build on every push.

## License

[MIT](LICENSE)
