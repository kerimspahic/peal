# Roadmap

Peal is built in phases. Each phase ends with something usable every day, so it
gets tested by real use before the next phase builds on it. The order follows
two rules. Cheap experiments that could change the design come first. Then each
phase replaces something you rely on today before adding anything new.

Architecture and open questions: [DESIGN.md](DESIGN.md). What it should look
like: [BRIEF.md](BRIEF.md).

| Phase | What you get | Status |
|---|---|---|
| 0. Skeleton | Workspace, socket, CLI, bundle build, CI | done |
| 1. Claude Code banners | Hooks give real banners; the old notifier can go | done, in daily use |
| 2. Spotify banners | Track-change banners with album art | built; art waits on the Automation prompt |
| 3. The notch, closed | Wings show what's live, over full-screen apps too | built; in daily use |
| 4. The notch, open | Sessions and the player in a panel; arrivals drop down | built; in daily use |
| 5. Approvals | Allow and Deny from the notch, keyboard included | built; needs `peal install-hooks` again, then a day of real approvals |
| 6. Settings | Panel behind the gear, `config.json`, sounds, Focus | done; Focus uses the fallback |
| 7. Screens without a notch | The pill on external displays | built; needs an external display to check |
| 8. Ready to share | Icon, glyphs, accessibility, performance pass, public repo | done: performance and install in 0.8, glyphs and VoiceOver in 0.9 |

Past the phases, each release adds to what's built:

- **0.2:** Guard sorts approvals into risk lanes, with Touch ID for what can't
  be undone; subagents wait beside the main agent; compact finished rows.
- **0.3:** Allow always saves Claude Code's suggested rule; Peal checks for a
  new release daily and updates itself from the settings (`peal update`); no
  subagent sound for Claude Code's own housekeeping agents.
- **0.3.1:** a session that leaves a background command, monitor or
  workflow running stays working, with a count of them, until a later turn
  ends with none left, instead of finishing and leaving the panel.
- **0.4:** Dispatch, a New session tab (⌃⌥N) that starts a headless Claude
  Code session from the notch; keep awake from a cup in the toolbar, for a
  set time, indefinitely, until a session finishes, and with the lid closed;
  long requests scroll instead of being cut, so they can be allowed; Claude
  Code's own watches no longer count as background work.
- **0.4.1:** keep awake never grows the notch: with nothing else showing it
  takes the wings, the steaming cup on the left and the minutes left on the
  right, with the countdown along the right wing's edge.
- **0.5:** questions and plans answered from the notch; a context ring in
  each session's model chip, against where Claude Code compacts; Always
  says what else its rule allows; Dispatch gets its own branch, Stop,
  Continue in Terminal, Open in VS Code and a history; releases can be
  signed with one certificate so macOS keeps Peal's permissions.
- **0.6:** usage left, a dial in the toolbar for the five-hour session and
  the week with warnings near the limits, fetched every five minutes while a
  session runs with Claude Code's own sign-in; an opened row shows the
  session's last five calls and its plan; Allow all for sessions waiting on
  the same call; a click while the notch opens is kept.
- **0.7:** the shelf, a sliver under the notch holding up to four files on
  their way somewhere, with a Shelf tab for pinned ones; wake me when done
  (⌃⌥W), which holds everything else back until one session finishes or
  needs you; slow commands from zsh (`peal install-shell`) when their
  terminal isn't in front; one line per helper from the helpers chip; an
  optional line per row saying what Guard allowed this turn.
- **0.8:** stable, nothing new to learn. Several questions answered from the
  notch, one at a time; ⌃⌥P opens the notch (⌃⌥Space switches keyboard
  layouts), and every shortcut is set in `config.json`; the context ring
  counts to where Claude Code really compacts, 33k short of the window; the
  open panel redraws in a sixth of the time and a title read takes
  microseconds; Update says when it worked and why it didn't; the shelf no
  longer drops files it merely can't see for a moment.

- **0.9:** one notch, every feature in its place. Tabs are Sessions, Shelf
  and Music, with **+ New** and one drawer under them for usage, keep awake,
  wake me and a new session; sessions in Needs you, Working and Finished,
  with Allow all on the first; rows of three lines at most and a request
  that answers on one line when it can; one arrival template, clay only when
  something needs you or failed; new Peal and default glyphs; Settings in
  six pages, Alerts new among them, where arrival lengths, other screens and
  every warning threshold are set, with more in `config.json` (rows, the
  shelf, the pace); hover explanations and VoiceOver labels throughout.

- **0.10:** every alert its own rule. Settings › Alerts is one table, a row
  per kind of event (approval, question, waiting, finished, a helper, a
  Spotify track, a command passed or failed, `peal notify`, Peal's own), each
  with how it shows (drop down, banner, quiet), how long, its sound, and
  whether it comes through quiet hours; quiet hours themselves; usage and
  ring thresholds on the Claude page, battery and lid on General; a warning
  when Claude Code's sign-in has ended; keep awake carries over a restart, an
  update included; `config.json` written out whole at launch, older keys
  moved into place.
- **0.10.1:** the Update button restarts Peal into the new version. Before,
  it put the new files in place and left the old Peal running, because
  `pkill` skips the process that started it, and the button's update is
  started by Peal itself.
- **0.11:** the new look, after Claude Code's own in VS Code. Only what needs
  you is a card; the other rows lie flat, light up under the pointer and lead
  with a mark for their state. Drawers, Shelf, player and Settings share one
  card and one set of controls. Claude Code's task list on the working row,
  with the task it's on; a session you stop with Esc says so at once; failed
  and denied calls marked in an opened row; lines added and removed per turn;
  finished rows bright until you've seen them. Fixed: on a one-line request,
  most of Deny and Allow took no clicks, since 0.9.

- **0.12:** `peal run <command>`, which shows a command in the notch while it
  runs and says how it ended. The rest is a review of the whole app. Requests
  an agent makes side by side no longer replace each other, and a background
  helper's request outlasts its session's turn; a long tool call no longer
  drops its session after 10 minutes. Return, a double-click or a click while
  the notch opens can't answer a request you didn't see. Allow all needs the
  whole input to match. Guard asks about more ways a harmless-looking command
  can run another, and about writes into `.claude` and `.mcp.json`. Starting a
  session no longer freezes the notch, and keeps to the project's folder in a
  worktree. Quit stays quit, and switches lid-closed sleep back on.
- **0.13:** the Claude desktop app. Its Code sessions on this Mac open from
  the notch into the session itself (**Open in Claude**), and their requests
  and questions are answered from the notch like any other. Cloud, SSH and
  Cowork sessions stay out: their hooks don't run on this Mac or don't read
  `~/.claude`, and there is no supported way to list them.
- **0.13.1:** a request drops down as its card, with
  Allow, Deny and Always, a question's choices or a plan's answers, on a longer
  clock of its own. And a log, in `~/Library/Logs/Peal`.

Next: **0.14**.

## 0. Skeleton (done)

- A Cargo workspace with three crates: `proto`, `cli` and `agent`.
- `peal notify` and `peal hook` send one JSON line over a `0600` socket. The
  agent receives it on the main queue and logs it.
- `build.sh` assembles and ad-hoc signs `Peal.app`, and `install` copies it into
  place.
- CI runs fmt, clippy, the tests and the bundle build on macOS.

## 1. Claude Code banners

Replaces the current notifier script for Claude Code.

- ~~**Spike first: does a held `PermissionRequest` hide the prompt?**~~ No. The
  prompt shows in parallel, and a hook's late "allow" closes it. Phase 5 stands,
  and it's better than designed. Details in DESIGN.md.
- ~~**Spike: hook payloads.**~~ Settled from the hooks reference and the old
  notifier script, without a day of logging. See "Session titles" and "Hook
  payloads" in DESIGN.md.
- Agent: ask for notification permission on first launch, then post banners with
  `UNUserNotificationCenter`.
- Banner layout from the brief: `project · session` as the title, the event as
  the subtitle, the tool and command as the body. Thread per session.
- One system sound per event kind.
- The Claude and default glyph PNGs as banner attachments. Placeholders are fine
  until phase 8.
- Clicking a banner brings the session's VS Code window, or its terminal, to the
  front.
- Register as a login item with `SMAppService`.
- `peal install-hooks` merges the hooks into `~/.claude/settings.json`, keeps a
  backup and prints the diff.

**Done when** the old notifier hook is removed and nothing is missed for a week.
The old hooks were removed on 2026-11-29; the week of use runs from there.

## 2. Spotify banners

Replaces the `osascript` poll.

- Observe `com.spotify.client.PlaybackStateChanged`.
- Get the album art through `osascript` on a worker thread (which brings the
  Automation prompt), download it there, and cache it by track ID.
- Banner layout from the brief: track, artist, then album or `Resumed · album`.
  No banner for a pause.
- Unit-test the change detection: new track, resume, and the same track's
  repeated events.

**Done when** the old poll and the cloned app bundle are deleted.
The old poll's LaunchAgent was unloaded on 2026-11-29; its plist is renamed
`local.spotify-notify.plist.disabled-by-peal`, and the script and cloned app are
still on disk.

## 3. The notch, closed

The first drawing Peal does itself. Banners keep working underneath.

- **Store:** a pure-Rust session table and the current track, fed by every hook
  event and Spotify event and reduced to a `NotchModel`. Tests cover every state
  transition in the brief.
- **Panel:** borderless and non-activating, on all Spaces, above the menu bar,
  allowed over full-screen apps.
- **Geometry** read from the screen, recomputed when displays change.
- **Shape and wings:** idle, playing, Claude working, needs you, and both at once.
  The level meter is decorative and moves only while music plays.
- **Motion:** springs between states, and a crossfade when Reduce Motion is on.
- Built-in display only. External displays draw nothing until phase 7.

**Done when** the wings show the right state through a day of work, including in
a full-screen browser, and the idle check still reads 0% CPU with no wake-ups.

## 4. The notch, open

- Hover or click opens the panel. The tabs are Claude Code and Music, plus the
  close chevron.
- **Claude tab:** rows per session with status and elapsed time, and Open in VS
  Code.
- **Music tab:** art, track and artist, a progress bar (one Core Animation
  animation per track), previous / play-pause / next, and Open Spotify.
- **Arrivals:** a new event drops down for 4 s, then folds into its wing. When
  the panel is already open, the new event slides in as a row instead.
- ~~**Spike:** can a notification reach Notification Center without a banner?~~
  Yes (`.passive`), but not used: while a screen has a notch, the arrival is the
  only alert. See DESIGN.md.

**Done when** the player replaces reaching for Spotify for skip and pause, and
banners no longer duplicate the notch on the built-in display.

## 5. Approvals

The phase 1 spike showed that the notch and the editor's prompt race, and the
first answer wins.

- ~~`PermissionRequest` keeps its connection open. Allow or Deny in the notch
  writes the decision back, and the CLI prints it for Claude Code.~~
- ~~The hook runs synchronously (not `async`) with a timeout of a few minutes.
  Its prompt is already on screen in the editor the whole time.~~ 300 s in
  `settings.json`; the agent holds it for 240 s.
- ~~Answered in the editor first: the next event for that session clears
  waiting, and the held hook is released with no decision.~~
- ~~A global shortcut opens the notch; arrow keys pick a session and Return
  allows.~~ ⌃⌥P since 0.8 (⌃⌥Space before). Escape closes; only a click
  denies.
- Not yet checked in a real session: the VS Code extension's race, and whether
  the keyboard goes back to your app when the shortcut's panel closes.

**Done when** a day of approvals goes through the notch without a stuck or lost
prompt.

## 6. Settings

- ~~The `config.json` schema, read at launch and watched for edits.~~
- ~~The panel behind the gear, writing the same file.~~
- ~~Sources on or off, open on hover or click, approve from the notch, a sound
  per event.~~ Open on a shortcut only, too.
- ~~Skip the banner when that app is in front (front app only, no Screen
  Recording).~~
- ~~Only interrupt when Claude needs you.~~
- ~~Follow Focus: try `INFocusStatusCenter`. If it needs an entitlement, banners
  follow Focus on their own and the notch skips arrivals.~~ It needs one, so
  the fallback is built. See DESIGN.md.
- ~~Not yet checked in a real session: the switches, popups and segmented
  controls in a panel of an app that is never active, and the file watch across
  editors' saves.~~ Checked in 0.8: choices survive a restart, and the file
  watch follows both a save in place and a save by rename.

**Done when** every switch on the settings board works and survives a restart.

## 7. Screens without a notch

- ~~A pill that drops from the top centre of other displays.~~ Arrivals only;
  live state stays in the notch.
- ~~Glass on macOS 26, falling back to `NSVisualEffectView`.~~
- ~~The config choice between the pill and banners only.~~
- Not yet checked on a real external display: placement under its menu bar,
  the glass over real content, and full-screen Spaces there.

**Done when** an external display gets the same alerts as the built-in one.

## 8. Ready to share

- ~~The Ring icon as `Design/icon.png`~~, and the final Claude and default glyphs.
- Accessibility: VoiceOver labels on every control, and an announcement for each
  arrival. With 0.9, which rebuilds the panel they belong to.
- ~~Best-effort hiding while the screen is shared.~~ Dropped: no API says the
  screen is shared, and `sharingType` isn't respected.
- ~~**Performance pass:** no main-thread work per frame, memory under
  30 MB, hook round trip under 10 ms.~~ Done in 0.8: about 18 MB at idle with
  no wake-ups, a hook in about 2–3 ms (mostly starting the process), an open
  panel's redraw per tool call 1 ms instead of 6.
- README hero image and real screenshots, with 0.9's layout.
- ~~Make the repo public.~~ Done on 2026-11-30.
- ~~Releases and a one-line install.~~ A `v*` tag builds a universal, ad-hoc
  signed `Peal.zip` into a GitHub release; `install.sh` installs it and the
  hooks, and `--uninstall` takes both away. Developer ID signing and
  notarization are what a Homebrew cask would need; not planned.

**Done when** someone else can run the install line and have it working
without asking you anything. Checked for 0.8 in an empty home folder, with and
without Claude Code, and the Intel build under Rosetta; a second Mac is still
the real test.
