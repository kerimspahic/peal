# Design notes

The working record: what's settled and why, how it's built, and what's still open.
The visual brief is [BRIEF.md](BRIEF.md).

## What changed

The first design posted system banners and nothing else. On that design macOS
drew everything, so the only things left to design were the icon and the text.
Peal now draws its own surface around the notch for whatever is live, and keeps
system banners for arrivals and history. That reverses several earlier decisions:

| Was | Now | Why |
|---|---|---|
| Swift, no dependencies | Rust, Apple bindings plus `serde` | A fast, small hook client and testable state code; AppKit is reached through `objc2` |
| No daemon protocol | Unix socket, CLI to agent | Only the agent can draw the notch, and approvals need a reply |
| Playback buttons cut | Buttons in the open notch | Banners were the wrong place for them; an open player is the right one |
| No UI at all | The notch, plus settings inside it | Still no window, no menu bar item, no dock icon |

## Settled

**Rust, with AppKit and Core Animation, not SwiftUI.** SwiftUI can only be called
from Swift. The UI is small (five notch states, two panels), so drawing it by hand
costs less than a second toolchain and a Swift bridge would. `objc2` covers
AppKit, Foundation, QuartzCore, UserNotifications and ServiceManagement.

**Two binaries in one bundle.** `peal-agent` links AppKit. `peal`, the CLI, uses
only the standard library and `serde_json`, so a hook spends a few milliseconds in
it, not the time it takes to load AppKit. The CLI never posts anything itself, so
bundle identity no longer matters for it.

**Event-driven throughout.** Spotify posts `com.spotify.client.PlaybackStateChanged`
on every change, and hooks push every Claude Code event. Peal never polls.

**Album art costs one AppleScript call per track, off the main thread.** The
Spotify event carries `Has Artwork` but no URL. Peal asks for `artwork url of
current track` by running `osascript` on a worker thread, with a 30 s timeout.
It downloads the image with `NSData` on the same thread and caches it by track
ID in `~/Library/Caches/Peal/art`. The first try used `NSAppleScript` in-process.
That has to run on the main thread, and it froze the main thread for as long as
the first-run Automation prompt stayed open. A hung Spotify would do the same to
the notch. One short process per track change costs less than that risk. The
lookup is skipped when Spotify isn't running, because `tell` would launch it.

**Spotify events are delivered immediately.** The observer is registered with
`NSNotificationSuspensionBehaviorDeliverImmediately`: Peal is an accessory app,
never the active one, so a suspended observer would hear nothing. Only a real
change gets a banner: another track starting, or the same track resuming after a
pause. Seeks, volume changes, pauses, repeats and ads stay silent. Track banners
make no sound.

**One bundle.** The small banner icon is fixed per bundle, but album art and the
Claude glyph tell the two apart far better than two small icons would. A second
bundle would mean a second permission prompt. Each source gets its own
`threadIdentifier` (`spotify`, `claude-<session>`) so Notification Center stacks
them separately.

**The notch replaces banners where there is one.** A banner plus the notch is the
same news twice, and a Notification Center copy would be a third. While a screen
has a notch, every event (Claude Code, Spotify, `peal notify`) becomes an
*arrival*: the notch drops down with the banner's title and text (2 s for a
finished session, 4 s for anything else, held while the cursor is over it; a
request has its own card and length, below), plays
the event's sound itself, then folds back into its wing. Nothing is posted to
Notification Center; the user asked for the notch alone. With the panel already
open, the new row appears there and only the sound plays. With no notch (lid
closed, or external displays only) events are ordinary banners. Claude Code's own
terminal notifications are turned off with `"preferredNotifChannel":
"notifications_disabled"` in `~/.claude/settings.json`.

Checked along the way: a `.passive` notification files into Notification Center
with no banner and no sound. If history is ever wanted, that is the switch.

**Screens without a notch get a pill, for arrivals only.** Every screen
whose `safeAreaInsets.top` is 0 gets its own pill panel: 360 × 52 pt, centred
just under that screen's menu bar (the top of `visibleFrame`). An arrival drops
in from under the menu bar on a spring, stays as long as the notch's arrival, then rises and fades away,
and the panel is ordered out. With Reduce Motion it only fades. A click on it
does what a click on the banner would: it brings the session's window (and, in
the extension, its tab) or Spotify forward, and every pill rises away. An
arrival with nowhere to go (`peal notify`) ignores the mouse. A click on the
notch's own arrival does the same. The notch and every pill show the same arrival at once, and the sound
plays once, from the caller, not per surface. The pill shows no live state: a
permanent wing over another screen's content would cost more than it tells.
"Banners only" turns the pills off. While the notch is showing an arrival, no
banner is added for other screens; with no notch and banners only, events are
ordinary banners. `NSGlassEffectView` is in the `objc2-app-kit` 0.3.2
bindings, but the class only exists from macOS 26, so it is looked up by name
at run time. Before that the pill is an `NSVisualEffectView` with the HUD
material. Its text uses the system label colours, since glass follows light
and dark mode.

**Hover opens on movement over the wings, not on entry.** The window grows and
shrinks with the shape, so a cursor resting near the top of the screen gets
"mouse entered" events it never moved for. The panel opens only when the mouse
moves over, or clicks, the strip at the very top: the wings either side of the
camera, one notch-height tall. Never the space below it, where an arrival or a
closing panel was a moment ago. While a shape shrinks, the still-larger window
ignores the mouse, so a click there reaches the app underneath. Leaving closes
the panel after 350 ms, long enough to cross from a wing into the opening panel.

**Session titles come from the transcript.** Hooks only get `session_title` when
the user set one, so Peal reads `transcript_path`. It uses the last
`custom-title` entry, then the last `ai-title` (the generated name in the session
list), then the first real prompt, then the first 8 characters of the session ID.
The read happens on the connection's thread, never the main one, a line at a
time, and only after the event's state change has gone to the main thread: a
transcript can run to 80 MB, and an event waiting on it would otherwise be
overtaken by the next one. The title, and the banner that shows it, follow.
Only Claude Code's own markup is stripped from a prompt; its tag names all
have a hyphen (`<command-name>`), so `a < b`, `Vec<u8>` and `<div>` stay.

**Hook payloads, from the hooks reference.** `Notification` carries
`notification_type`. `permission_prompt` arrives about 6 s after the
`PermissionRequest` for the same prompt, so Peal drops it as a repeat.
`elicitation_*` and `agent_needs_input` mean waiting. `idle_prompt` comes a
minute after a turn ends, or after an interrupt, which skips `Stop`: it means
finished, and gets an arrival only if `Stop` didn't already give one. `Stop`
carries `last_assistant_message`, and its first line becomes the banner body.
Hooks inherit the parent environment, so `__CFBundleIdentifier` names the app
the session runs in (checked: `com.microsoft.VSCode` from the extension). A click
reopens that app, and VS Code also gets the session's folder so the right window
comes forward. Command hooks default to a 600 s timeout; `async: true` hooks
never block the session.

**The Claude desktop app.** Verified 2026-12-25 with app 20.3155 (Claude Code
2.1.358). Its local Code sessions run the hooks in `~/.claude/settings.json`,
with `CLAUDE_CODE_ENTRYPOINT=claude-desktop` and the app's bundle ID as
`__CFBundleIdentifier`. A held approval races the app's prompt as it does the
editor's: Allow, Deny and an answered question from the notch each closed it.
A draft that was never sent runs no hook. `claude://code/continue?session=`
opens a session, but takes the app's own `local_…` ID, which `desktop.rs` looks
up in the record the app keeps per session
(`~/Library/Application Support/Claude/claude-code-sessions`).
`claude://resume?session=` takes Claude Code's ID, but imports a terminal
session instead of opening the one that's there.

**A held approval races the editor's prompt, and the first answer wins.**
Verified 2026-11-29 in the terminal (Claude Code 2.1.291), in two runs:

- A `PermissionRequest` hook that slept 20 s did not delay the prompt. It was on
  screen within about 2 s while the hook was still running.
- A hook that answered `{"behavior":"allow"}` after 8 s closed the open prompt
  and ran the command, shown as "Allowed by PermissionRequest hook".

So Peal can hold the hook while you decide in the notch, and answering in the
editor still works the whole time. The timeout only bounds how long a hook
process lingers after you answered elsewhere.

**Approvals: the agent holds the connection, the store holds the truth.**
`peal hook` for a `PermissionRequest` keeps its socket open and waits up to
250 s for one line back, `{"v":1,"decision":"allow"}` or `"deny"`, which it
prints as `hookSpecificOutput.decision.behavior`. Anything else (a closed
connection, a timeout, an unreadable line, no agent) prints nothing and exits
0, so Claude Code's own prompt stays in charge; nothing denies by default. In
the agent, the connection's thread waits on a channel; the main thread keeps the
sender per session, and the store keeps the deadline (240 s). After every
change `refresh` drops each sender the store no longer holds, which releases
that hook with no decision. That one rule covers answered in the editor,
timed out, ended and stale. The connection's thread also checks each second
that the CLI is still there; if it hung up, the request is let go.

"Answered in the editor" has to be read from events that aren't about the
request: Claude Code sends nothing when a prompt is answered. Subagents and
parallel tool calls share the session's ID, so not every event will do. A
session waiting on a call (`agent_id`, `tool_name` and `tool_input`; the
request carries no `tool_use_id`; matched on the field that says what it does,
such as `command` or `file_path`, since others like `description` can differ)
stays waiting, and held, until one of:
that call's `PostToolUse` (allowed), a `PreToolUse` from the same agent for a
different call (denied, and it moved on), its agent's `SubagentStop`, or
`UserPromptSubmit`, `Stop`, `SessionEnd` or another notification. A
`PostToolUse` for another call, any event from another agent, a late async
`PreToolUse` for the same call and the `permission_prompt` reminder change
nothing.

Calls made side by side look like moving on, and aren't. Recorded from Claude
Code 2.1.352, two parallel reads send `PreToolUse` A, `PermissionRequest` A
29 ms later, `PreToolUse` B at 87 ms, `PermissionRequest` B at 110 ms. So a
new call within two seconds of a request's own start is its sibling: both
wait, and the row shows the older. `PreToolUse` and `PostToolUse` do carry a
`tool_use_id`, which tells two calls with the same input apart once a request
is matched to its own `PreToolUse`. A background helper outlives its session's
turn, so `Stop`, and the prompt after it, leave its requests held.

A call still open, one whose end hasn't been reported, keeps its session for
an hour rather than ten minutes: a long build sends nothing while it runs. Switching off
"Approve from the notch" lets go of every held request.

The detail Allow approves is shown whole: every line of the command, the full
path for an edit (`~/…`), and the input of any other tool. It wraps in the
panel, up to six lines when the canvas has room. If it still doesn't fit,
the last line ends in an ellipsis and the notch offers only Deny: Allow would
approve what you can't read, so that one is allowed in the editor. Every
request has a number, and Allow and Deny (clicked or Return) carry the one
that was on screen; an answer meant for a request that has since been
replaced is dropped. `AskUserQuestion` and `ExitPlanMode` are never
held: allowing them needs `updatedInput` with answers only the editor collects.
The hook is synchronous with `"timeout": 300`; every other event stays async.
Existing installs need `peal install-hooks` once more to pick that up.

**Keyboard: Return allows, Escape closes, only a click denies.** The mock-up
shows Deny on Escape. That makes the reflexive "get this out of my way" key
refuse a tool call, so it only closes the notch. ⌃⌥P (a Carbon hot key,
which needs no permission) opens the Claude tab on the oldest request the
notch can answer; ↑ and ↓ move between rows. The keyboard is on a session,
not a row number: rows reorder and leave as requests are answered elsewhere,
and if the selected one goes, nothing is selected rather than whatever slid
into its place. Buttons resolve their row to a session the same way. The
panel can become key only
while the shortcut has it open. If it could at any time, every click on the
player would take the keyboard from the app you're typing in. Closing orders
the panel out and straight back in, which hands key focus back to the app in
front, and re-pins it to Peal's space. Return closes the panel too, unless
another request is still waiting.

**Three things that each hide the notch without an error.** All three were
found while building phase 3:

- **Hidden launch.** `open -j` launches the app hidden, and a hidden app's windows
  never show, whatever their level. Nothing launches Peal with `-j`, and the
  agent calls `unhideWithoutActivation` at startup anyway.
- **`hidesOnDeactivate`.** `NSPanel` defaults it to YES, and an accessory app is
  never active, so it is set to NO.
- **Full-screen Spaces.** The panel needs `CanJoinAllApplications` (macOS 13+) as
  well as `CanJoinAllSpaces` and `FullScreenAuxiliary` to appear over another
  app's full-screen window. It is also built on the first run-loop turn, not
  before the app finishes launching.

Verified over full-screen VS Code on a 16-inch MacBook Pro (notch 185×32 pt).

**Claude has the right wing whenever a session is live.** It used to have it
only while a session waited; with music playing, working sessions were hidden
behind the meter. Now the meter moves beside the art in the left wing, and the
right wing counts waiting, working and just finished, in that order. "Done"
lasts 2 minutes, or until the panel is opened (`Store::saw_panel`), so it reads
as news, not as a state. The wings lay out from their outer edges, 8 pt in:
the icon used to be centred in its wing while the label started beside the
camera, so nothing lined up. At 10 pt, `2 working` no longer fits.

**Themes change the inside, never the shape.** This reverses "native, not
themed" for what's inside the notch only. A black closed notch reads as the
hardware; a tinted one reads as a sticker. `theme.rs` holds each palette as
plain values, and Hardware, the default, is the old look. Glass cuts the black
shape back to the camera's row with a mask, so the glass under the panel sees
the desktop rather than the black. The glass overhangs the window on every side, with a
black band over it across the camera's row, so its own rim and rounded corners
never show: the shape is the only edge. The black below the camera line
crossfades with the glass, so an opening panel is never empty and a closing
one never snaps to black.

**Wing contents use layers, not views.** The label is a `CATextLayer` with the
system font at 11 pt semibold. At 12 pt, "2 waiting" needs a wing of about
85 pt, past the ~70 pt budget, so the wing is 74 pt. Everything in the notch is
a sublayer of one flipped root layer. That keeps the shape path and its
contents in one coordinate space, and it keeps the meter in the render server.

**One banner per moment.** A question fires `PreToolUse` and then a
`Notification`. The first banner for a session wins, and anything else for it
within 3 s is dropped.

**Ad-hoc signing.** Personal and reinstallable, no paid Apple account. Developer ID
signing and notarization become necessary only if Peal ships as a binary.

**Settings are one JSON file.** `~/.config/peal/config.json`. Foundation and
`serde` both read JSON, so there's no TOML parser to add. The panel behind the
gear and the file are two views of the same data: `config.rs` holds the struct,
the edits the panel can make, and `route`, which decides for each event whether
it drops down, becomes a banner, or stays quiet, and with which sound. Every key
has a default. A file that doesn't parse leaves the running settings alone, so
a typo never resets them. Peal writes the whole file and renames it into place;
keys it doesn't know are dropped on that write. A symlinked file is written
through to its target, and a file that doesn't parse is copied to
`config.json.invalid` before the gear's save replaces it. Two dispatch sources
watch it: one on the folder, for editors that save by renaming a new file in,
and one on the file, for writes in place. Both are re-armed after every
change: a renamed-in file is a new inode, and a deleted folder can come back
as a new one. While the folder is missing, the nearest folder above it is
watched instead. A source is kept only if what it opened is still what's at
the path once it's live, so a deletion racing the re-arm isn't missed. Peal's own save comes back through the watch and changes
nothing. The panel applies its own edit before telling the owner, so the echo
doesn't rebuild a switch while it's animating.

**The settings panel takes the keyboard.** Like the shortcut, it lets the panel
become key, so popups and segmented controls behave as in any window, and it
doesn't close when the cursor leaves (a popup's menu takes it outside). Done,
Escape, the shortcut or a click in another app closes it.

**Defaults keep today's behaviour.** The mock-up shows "Stay quiet when it's in
front" and "Follow Focus" on. Both change what you get today, so both default
to off; turn them on from the gear.

**Follow Focus can't read Focus.** `INFocusStatusCenter` needs the
Communication Notifications entitlement
(`com.apple.developer.usernotifications.communication`). Checked on 2026-11-29,
macOS 27.2: a small probe, ad-hoc signed with that entitlement, is killed at
launch (exit 137), because ad-hoc signing can't carry an entitlement that needs
a provisioning profile. Without it the call aborts in TCC. So Follow Focus is
the fallback the roadmap planned: arrivals stop dropping down from the notch and
are posted as banners, which macOS holds back in a Focus on its own. The wings
still show what's live. With Developer ID signing and a profile this could read
Focus directly.

**"Stay quiet when it's in front" means the front app.** If the app a Claude
Code session runs in (`__CFBundleIdentifier`) is the frontmost app, its arrival
is skipped. Matching the window would need Screen Recording.

**The shelf holds paths, not copies.** A file dragged in stays where it was, so
a 2 GB video costs nothing and pinning never goes stale. Only what arrives
without a file of its own, such as image data or a file promise, is saved,
each in a folder of its own under `Shelf/` so it keeps its name. That copy is
deleted with its item. Dragging out offers Copy only: offered Move, Finder
would take the file from where it was. The sliver is the one thing allowed
below the notch, and it only shows while something is in transit. With "Opens
when you: Shortcut" the bare notch ignores the mouse, and a window that ignores
the mouse takes no drops; a global monitor for drags in other apps lets it
listen while one is under way. The monitor only flips a flag on the drag's
first move and on mouse-up, so it costs nothing at rest.

**Wake me lets Touch ID through.** Holding back everything but one session is
the point, but a Can't undo request sitting unseen loses work. So a request in a
lane set to Touch ID still drops down. Held arrivals are counted, not queued:
once wake me ends, the wings and rows already show what happened.

**Slow commands come from zsh, not from watching processes.** `preexec` and
`precmd` know the command, its exit code and its terminal, with no
permission prompt; watching processes would need more of all three. The
threshold has a 30 s floor in the shell script, so a fast command never starts
a process. The agent applies the real threshold and the skip list, so changing
either in settings needs no new shell. A command is shown only when its
terminal app isn't in front, the same rule as "Stay quiet when it's in front".

**⌃⌥P, not ⌃⌥Space.** ⌃⌥Space is macOS's "next input source" shortcut,
switched on as soon as a second keyboard layout is, and a Carbon hot key
quietly takes it from the system. ⌃⌥P sits beside ⌃⌥N and ⌃⌥W and is taken by
nothing in macOS. All three live in `config.json` and are re-registered when
it changes, so anyone with a clash picks their own.

**Several questions, one at a time.** A request of up to four questions shows
one in the row with its options, the way the editor's form steps through
them, so the row stays the height of one question and the panel its width.
Picks are kept by request across rebuilds; the answers go back only after the
last, all together, since Claude Code takes one reply per request.

**The context ring counts as Claude Code does.** Its threshold is the window
less room for a reply (at most 20k) and a 13k buffer, and it counts the
latest reply's output tokens along with its input. Checked against nine
automatic compactions on a 400k window: all came at 366.5k–373.3k, where the
ring now reads 99.5–101%. Compactions after an hour away come early, from a
summary written while idle; no ring can predict those.

**One notch, every feature in its place (0.9).** The panel had grown a tab
per feature. Now places are tabs (Sessions, Shelf, Music) and everything that
is a mode or a form opens in one drawer under them, so the tab row never
grows. Clay means one thing, something needs you or failed, so Peal's own
warnings and failed commands are clay too and nothing else is.

**Hints are drawn, not tooltips.** Peal never becomes the active app, and
AppKit shows tooltips only in the active app. A control's explanation is its
accessibility help, so VoiceOver reads the same words, and Peal draws it as a
bubble after 600 ms of hover, inside the panel.

**Numbers live in `config.json`, choices in Settings.** Every threshold and
length that someone might want different (arrival lengths, warning
percentages, the lid floor, where rings turn clay, row and shelf limits) is a
key with today's value as its default. Settings offers a few values for the
common ones as segmented pickers, plus any other value the file holds, so an
edit by hand is shown rather than overwritten. Values are clamped where a bad
one would hurt: an arrival lasts half a second to a minute, and the lid floor
stays between 1% and 50%.

**A request drops down as its card (0.13.1).** Four seconds of title and text
was gone before you could act on it, and answering meant opening the panel. The
card is the panel's own row, so what you approve looks the same in both places
and the same checks hold: a command too long to show can't be allowed, Touch ID
still asks. It has its own length (`secondsToAnswer`), since reading a command
takes longer than reading news, and folding never answers. Clicks in its first
half second are dropped: one already under way, or the second of a double-click
as the next request takes its place, would answer something unread. Other news
while a card is down only sounds. Pills stay text.

**A log, without content (0.13.1).** The agent's stderr goes nowhere once it
runs as an app, so nothing could say afterwards whether a hook had arrived. The
CLI writes to the same file, for the hooks that never reach the agent. Prompts,
commands and answers stay out, since they can hold secrets, and a panic logs
only its place for the same reason.

**One rule per event, not per source (0.10).** A source's switch was all or
nothing, and one length covered nearly every arrival. Now each kind of event
has a row: how it shows, how long, its sound, and whether it comes through
quiet hours. The source switches on General stay, since turning Claude off
also clears its sessions. "Quiet" never hides state: a session still changes
in the panel and the wings, only the drop-down and the sound go. Quiet hours
are Peal's own rather than Focus, which needs an entitlement ad-hoc signing
can't have.

**The file says everything (0.10).** At launch a file that leaves settings out
or has an older version's keys is written out whole, so what can be set is
there to read. Old keys move to their new place only where the file doesn't
already say it there, and then leave. Keys Peal doesn't know are dropped, as
any save from Settings already did.

**Keep awake outlives Peal (0.10).** Updates restart the agent, and a
two-hour keep awake ending mid-way is the failure that matters. A set time or
"indefinitely", with its lid setting, is saved on each change and taken back
at launch if its time hasn't run out. "Until sessions finish" isn't: the
sessions themselves start over empty.

**Only what needs you is a card (0.11).** Every row used to be a filled box
with the same Claude glyph, so a request looked like its neighbours. Now the
rest lie flat on the panel with a hover fill, and the glyph's place goes to a
mark for the state. Clay still means "needs you" alone; the marks also differ
in shape, for Mono and for anyone who can't tell the colours apart.

**A stop is its own ending (0.11).** Claude Code skips `Stop` on Esc, so a
session showed as working until the idle prompt a minute later. `Interrupt`
(2.1.335) ends it at once. The call it cuts short reports afterwards, from an
async hook, so a tool's end never revives a stopped session; only a new prompt
or call does. An idle prompt without an `Interrupt` still reads as finished:
it also follows a turn that failed.

**The CLI counts lines, the agent adds them up (0.11).** A tool's output can
run to megabytes, so the CLI still drops it, but counts an edit's patch while
skipping past it and sends two numbers. It sees edits only: a file changed by
a shell command would need git, and Peal doesn't read your repositories for it.

**Tasks are read from Claude Code's files (0.11).** `TodoWrite` sends its whole
list with every call, so the hook is enough. The newer `TaskCreate` and
`TaskUpdate` only say what they changed, and the new task's number is in the
output the CLI drops. Claude Code keeps the list in `~/.claude/tasks/<session>`,
one file per task, so the agent reads it there after each of those calls and at
each prompt. That also gets it right when Peal starts mid-session or a session
is resumed. A list shared between sessions with `CLAUDE_CODE_TASK_LIST_ID` is
under another name, and isn't shown. If the files ever change shape, the list
goes missing and nothing else does.

**`peal run` is a connection, not a pair of events.** It starts the command
first, so Peal can't delay it, then sends that it started and keeps the socket
open; the end goes down the same line. A `peal run` that is killed closes the
connection, so a row can't be left behind and nothing polls. If Peal restarted
meanwhile, the end goes on a new connection. The command inherits the terminal
and its process group, so ⌃C and ⌃Z reach it directly; `peal run` ignores ⌃C
with a handler, because a signal set to be ignored stays ignored in the
command. The zsh hook reports the same command a moment later, and is told
apart by its terminal.

**Buttons are made with a frame, not sized to fit.** On macOS 26,
`buttonWithTitle:target:action:` lays the button out through SwiftUI, about
1 ms a button, and the open panel has dozens. It is also the likely end of
the 10-second wake-up the Guard page used to leave behind, which 0.8 no
longer shows.

## Architecture

```
 Claude Code hook ─┐
 any script ───────┤  stdin JSON / flags
                   ▼
           ┌──────────────┐   newline-delimited JSON    ┌──────────────────────────────┐
           │  peal (CLI)  │ ──────────────────────────▶ │  peal-agent                  │
           │  std + serde │ ◀────────────────────────── │                              │
           └──────────────┘   reply (approvals only)    │  socket thread(s)            │
                                                        │        │ main queue          │
 Spotify ── PlaybackStateChanged (distributed) ───────▶ │        ▼                     │
                                                        │  Store (pure Rust)           │
                                                        │   sessions, track, pending   │
                                                        │        │ NotchModel          │
                                                        │        ▼                     │
                                                        │  NotchController (AppKit/CA) │
                                                        │  Banners (UserNotifications) │
                                                        └──────────────────────────────┘
```

### Crates

A Cargo workspace, split so the CLI links nothing from AppKit:

- `crates/proto`: the message types shared by both sides, as `serde` structs with
  a version field. No other dependencies.
- `crates/cli`: the `peal` binary. Parses `notify`, `run`, `hook`, `install-hooks` and
  `uninstall-hooks`,
  talks to the socket, and starts the agent if it isn't running.
- `crates/agent`: the `peal-agent` binary. Everything else.

### Inside the agent

- **Main thread:** the AppKit run loop. Every UI change happens here.
- **Socket:** `std::os::unix::net::UnixListener` at
  `~/Library/Application Support/Peal/peal.sock`, mode `0600`, inside a `0700`
  directory, which is what keeps other users out. A second agent sees the
  socket answering and exits. One short-lived thread per connection reads a single line,
  up to 16 MB, and hands it to the main queue. An approval keeps its connection open, and its
  thread waits on a channel for the decision.
- **Store:** plain Rust with no AppKit types. It holds the Claude sessions (keyed
  by `session_id`, with project, title, state, pending approval and last event
  time), the current track, and the queue of pending arrivals. Each event goes
  through a reducer that returns a new `NotchModel`: what the left wing, right
  wing, arrival and open panel show. All the behaviour lives here, and it's tested
  without a display.
- **NotchController:** renders a `NotchModel`. It keeps one panel per screen: the
  notch on the built-in display, and on other displays a pill or nothing,
  depending on the config. The panel is borderless and non-activating, joins all
  Spaces, is allowed over full-screen apps, and sits above the menu bar. The shape
  is a `CAShapeLayer` path, and state changes animate it with `CASpringAnimation`.
  For now the window is fixed at its widest and ignores the mouse, so every
  click passes through. Phase 4's hover needs clicks outside the shape to reach
  whatever is underneath, so it will size the window to each state. Wing text
  is a `CATextLayer` in the system font. The open panel's controls (phase 4) will
  be real `NSButton`, `NSSwitch` and `NSSegmentedControl` in the dark appearance.
- **Geometry:** the notch height comes from `NSScreen.safeAreaInsets.top`, and its
  width is the screen width minus `auxiliaryTopLeftArea` and
  `auxiliaryTopRightArea`. The panel recomputes on
  `NSApplicationDidChangeScreenParametersNotification`.
- **Input:** tracking areas handle hover. A Carbon `RegisterEventHotKey`
  (⌃⌥P by default, set in `config.json`) handles the global shortcuts and needs no permission. While the
  shortcut has it open, the panel can become key without activating Peal, so
  arrow keys and Return work while your app stays in front.
- **Spotify:** an `NSDistributedNotificationCenter` observer on the main thread.
  The art lookup and download run on a worker thread. The progress bar is one
  `CABasicAnimation` per track, from the current position to the end over the
  remaining time. That makes no per-second updates.
- **Banners:** `UNUserNotificationCenter`, with the attachment image written to
  `~/Library/Caches/Peal/` first, because attachments must be file URLs.
- **Login item:** `SMAppService.mainApp.register()`.
- **Config:** read at launch. Dispatch sources on the file and its folder
  watch for changes, and the agent re-reads it when they land.

### Claude Code hooks

`peal hook` handles every event and reads `hook_event_name` from stdin:

| Event | What Peal does |
|---|---|
| `SessionStart` | Nothing until there is something to show: a session that has only started isn't working |
| `UserPromptSubmit` | Marks it working; clears a stale "waiting" |
| `PreToolUse` | Marks it working, with the tool name |
| `PermissionRequest` | Marks it waiting and holds the hook (synchronous, 300 s timeout) until Allow, Deny, an event that means it was answered elsewhere (see above), or 240 s. Claude Code's own prompt shows in parallel, and the first answer wins |
| `PostToolUse` | Marks it working; for the call it waited on, that means it was answered elsewhere. The CLI drops `tool_response` before sending, but for the lines an edit changed |
| `PostToolUseFailure` | The same, and marks the call failed on the trail. Ignored when an interrupt caused it |
| `Notification` | Question or elicitation: marks it waiting. Idle prompt: finished |
| `Stop` | Marks it finished; it clears itself after 10 minutes |
| `Interrupt` | Marks it stopped, with no arrival. Added only when the terminal's Claude Code knows it (2.1.335) |
| `SessionEnd` | Removes the session; async events that land after it are ignored for 10 minutes |

`peal install-hooks` merges these into `~/.claude/settings.json`. Before any
change it copies the file to `settings.json.peal-backup-<unix time>` (with a
`-1`, `-2`… if that name is taken), one per run, and it prints which events it added, updated or left alone. A second
Peal handler for one event is removed. The file is rewritten by `serde_json`,
which keeps key order and two-space indents (as Claude Code writes it) but
not number spelling: `1e3` comes back as `1000.0`. `peal uninstall-hooks` takes
Peal's handler out of every event, with the same backup, and drops any group or
event that leaves empty, so installing then uninstalling returns the file to
what it was.

If the agent isn't running, the CLI starts it (`open -g` on the bundle) and
retries for up to a second. Not after **Quit Peal**, which leaves a `quit` file
beside the socket: the next hook would undo it within seconds. The agent
removes the file whenever it starts. If that fails, it exits 0 with no output, so Claude
Code falls back to its own behaviour. The CLI never blocks a session for longer
than the approval timeout.

### Build

`build.sh` runs `cargo build --release`, then assembles `build/Peal.app` by hand:
`Resources/Info.plist` (`LSUIElement`, `NSAppleEventsUsageDescription`), both
binaries in `Contents/MacOS`, and `AppIcon.icns` generated from `Design/icon.png`
with `iconutil` once that file exists. It ad-hoc signs the CLI first and the
bundle second. `./build.sh install` also copies the app to `~/Applications` and
symlinks `peal` into `~/.local/bin`. CI runs fmt, clippy, the tests and the
bundle build on every push.

`./build.sh release` builds for `aarch64-apple-darwin` and `x86_64-apple-darwin`,
joins each binary with `lipo`, and zips the app as `build/Peal.zip` with its
SHA-256 beside it; the version in `Info.plist` comes from `Cargo.toml`. Pushing a
`v*` tag runs that in `.github/workflows/release.yml` and attaches both files to
a GitHub release. `install.sh` fetches `releases/latest/download/Peal.zip`,
checks the hash and the signature, installs as `./build.sh install` does, and
runs `peal install-hooks`. There is no Developer ID: a file `curl` downloads has
no quarantine flag, so Gatekeeper never checks the ad-hoc signature. A browser
download does get the flag and is blocked.

Measured on the first build (a skeleton that only receives messages): the CLI is
about 380 KB and links no frameworks; a notify round trip takes about 4 ms; the
idle agent has an 8.5 MB footprint, 0.0% CPU and no idle wake-ups.

Measured again at 0.7, on an M-series MacBook Pro: the idle agent's footprint
is 18 MB, and 20 MB with two sessions working and four files on the shelf. CPU
reads 0.0% with no idle wake-ups in both cases. A `peal hook` round trip
takes about 3 ms including the process launch, and costs the agent about
0.1 ms of CPU. The CLI is 550 KB.

### Performance budget

| | Target | How it's checked |
|---|---|---|
| Idle CPU | 0%, no idle wake-ups | Activity Monitor, Energy tab |
| Memory | under 30 MB resident | Activity Monitor |
| Hook round trip | under 10 ms (not counting approvals) | `time peal hook < sample.json` |
| Animation | no main-thread work per frame | Core Animation in Instruments |

## Open

**Approvals in the VS Code extension.** The race above was verified in the
terminal. The extension runs the same engine, so it should behave the same.
Phase 5 is built on that; confirm it in the first real approval.

**Keyboard focus after the shortcut.** Ordering the key panel out and back in
should return the keyboard to the app in front. Unverified until a real run;
if it doesn't, clicking into the app fixes it, and Peal needs another way.

**Hide while sharing the screen** is dropped. There is no API that says "the screen is being
shared", and recent macOS doesn't reliably respect `sharingType = .none`.

**Level meter.** Reading Spotify's actual audio needs a Core Audio tap and a
permission. Until then the bars are decorative and move only while music plays.

**Covered menu bar items.** The wings cover roughly 70 pt beside the notch, which
can hide the end of a long app menu or the first status items.

## Risks

**Ad-hoc signatures change on every rebuild.** TCC keys on bundle ID and signature,
so rebuilding can re-prompt for Notification and Automation permission. This is
development friction only.

**Spotify's event is undocumented.** It has been stable for years and is widely
relied on, but it isn't an API. The fallback is polling.

**The desktop app's session link and records are undocumented.** If either
changes, Open in Claude brings the app forward without picking the session.

**The notch sits in a private SkyLight space.** Swiping between Spaces slides
even all-Spaces windows out and back, so the notch blinked while the camera stayed
put. `space.rs` moves the panel into a space of its own at the top level
(`CGSSpaceCreate` and friends, looked up with `dlsym`), which Space switches
don't touch. If a macOS release drops those symbols, the notch goes back to
blinking rather than Peal failing to launch.

**The notch is private real estate.** Nothing stops another notch app, or a future
macOS feature, from drawing in the same place. Peal should step aside cleanly:
it draws nothing when idle.

## Deliberately not doing

A preferences window, a menu bar item, a dock icon, Peal's own notification
history (Notification Center has it), the Spotify Web API, playlist or queue
browsing, players other than Spotify, and controlling Claude Code beyond
approvals.
