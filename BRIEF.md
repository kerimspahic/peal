# Visual design brief

Peal has two surfaces. **The notch** is ours to draw: a black shape that grows
out of the MacBook's camera housing to show what's live right now. **System
banners** are drawn by macOS: they announce arrivals and keep the history in
Notification Center. The notch is where the design work is. For banners, the
design work is choosing what text goes in which slot.

## 1. The notch

### Principles

- **It extends the hardware.** Pure `#000`, no border, no shadow while it's
  closed. When it's idle, it's exactly the notch and nothing more.
- **Live, not history.** It shows what's happening now. Anything that's over
  leaves the notch: a finished session after ten minutes, a paused track after
  five minutes (at once if Spotify quits).
- **Quiet by default.** Green means working, grey means done. Clay means you're needed.
  Only one state uses colour.
- **Native by default.** System font, SF Symbols, real AppKit controls in the
  dark appearance, and system colours wherever one exists. It should look like
  something Apple forgot to ship, not like a skin. Themes (below) change what's
  inside the notch, never the closed shape, which stays black in all of them.

### States

| State | Left wing | Right wing |
|---|---|---|
| Idle | nothing (it's just the notch) | nothing |
| Playing | album art, 20 pt | level meter |
| Paused | album art | the meter, still and dimmed |
| Claude working | Claude glyph | turning green ring, `2 working` |
| Needs you | Claude glyph, clay ring | pulsing clay dot, `2 waiting` |
| Waiting and working | Claude glyph, clay ring | `● 1 ◌ 2`: both counts, no words |
| Just finished | Claude glyph | grey check, `1 done`, for 2 min or until the panel opens |
| Music and Claude | album art with the meter beside it | Claude's status, whatever it is |
| Arrival | drops down with the banner's text, then folds back into its wing: 2 s for a finished session, 4 s for anything else | |
| Subagent finished | one grey ring grows out from the glyph and fades (0.9 s); a soft sound (`Tink`); no drop-down, no banner | unchanged |

Both wings lay out from their outer edge, 8 pt in, on one centre line, so the
two sides mirror each other. Counts use tabular figures. When the words don't
fit beside the camera (`12 working`), the count stands alone.

**Opened** (on hover or click, set in settings; a click on the bare notch opens it too, with nothing going on): a panel 580 pt wide, and
never wider. Its top row, either side of the camera, holds the waiting and
working counts on the left and a gear and a close chevron on the right; the
`Claude Code` and `Music` tabs have the row below to themselves.

- **Claude tab:** one row per session, led by its status mark (clay dot with a
  halo, turning green arc, whole green ring for background work only, bright
  dot for finished and not seen, grey dot for seen, hollow ring for stopped).
  Waiting rows are cards; the rest lie flat, 8% white under the pointer, and
  open on it. The project in bold, with
  chips for the model (`Opus 5.5`) and for running subagents (`2 subagents`,
  only while any run); the session title on a dimmer second line, since Claude
  Code's title often trails the work, with the status and elapsed time flush
  right on the same line (up to half of it, cut at its end; the title gives way first). When the
  line is too full, the name is cut short, never the panel widened. A small round arrow opens the session's app, and
  so does a click anywhere else on the row. The waiting row expands to show the
  tool and command in a dark well, a shell command behind a `$` with its program in bold. While the notch can
  answer it, it also shows **Allow ↩** (the one filled button), **Deny** (text
  only), and a thin clay ring that runs down to the hold's deadline beside
  `3 min left`. Waiting rows sort oldest first, and the shortcut lands on the
  oldest one it can answer, marked with a grey outline. The tab carries a clay
  count while anything waits; the Music tab shows a small meter while a track
  plays. Several requests in one session (a subagent beside the main agent)
  queue: the row shows the oldest and says `2 requests`. A request's
  approval bar names its Guard lane beside Deny (`Looks`, `Can't undo · Touch
  ID`, `Unsorted`), and a request that can't be undone says what it would
  lose, in clay, above the bar. Waiting and working sessions get full rows (up
  to four); finished ones fold into one-line rows (up to six, while the
  canvas has room), and the rest are counted.
- **Music tab:** 112 pt art, track, `artist · album`, a progress bar with times,
  previous / play-pause / next, and **Open Spotify**.
- **Settings** (behind the gear, in the panel's place, with **Done**, and a
  General / Guard switch in the header; Guard has one row per lane with
  Allow / Ask / Touch ID, Can't undo offering only the last two): three
  source tiles with a switch each (Spotify, Claude Code, other scripts; a tile
  dims while off); "Opens when you" as a segmented control (Hover, Click,
  Shortcut); the look (a theme popup, and whether Allow takes the system
  accent); Claude Code's switches (Allow and Deny here, stay quiet when its
  app is in front, only when it needs me, subagents finishing); a sound popup and a preview button
  for each event; "Screens without a notch" (pill or banners only) and Follow
  Focus. The footer names `~/.config/peal/config.json` with **Reveal in
  Finder**, and **Quit Peal**, the only way to stop it short of `pkill`; it
  comes back at the next login. Native `NSSwitch`, `NSSegmentedControl` and `NSPopUpButton` in the
  dark appearance, so the switches take the system accent colour.

### Colour

| Use | Value |
|---|---|
| Surface | `#000` |
| Rows inside the open panel | `#1C1C1E` (dark system grey 6) |
| Primary text | `#F5F5F7` |
| Secondary text | `#AEAEB2` |
| Working dot | system green `#30D158` |
| Finished dot | `#8E8E93` (system grey) |
| Needs you: dot, ring, text | clay `#E08A66`, text `#F0A07E` |

Drawers, the player and Settings groups are cards like a waiting row: the same
fill, an 11% white hairline and 12 pt corners, with hairlines between rows.
Unpicked choices are 12% white, pickers the panel's grey, and a button under
the pointer takes a tenth of its own text colour.

Clay is the one custom colour. It is Claude's source accent and means "waiting on
you". Spotify gets no accent: the album art is its colour. Art and glyphs get a
0.5 pt hairline at 18% white, so a dark cover keeps its edge on the black.

These are the **Hardware** theme, the default. The others:

| Theme | What changes |
|---|---|
| System | Allow takes the system accent; needs-you is system orange; buttons square off to 7 pt |
| Mono | No colour: status reads from shape alone (filled dot, ring, check); requests are outlined |
| Terminal | Monospaced type, amber for needs-you, phosphor green for working, 4 pt corners |
| Glass | Liquid Glass under the open panel, below the camera line; Hardware before macOS 26 |

"Allow button: System accent" gives any theme's Allow the system accent.

### Motion

- Spring between every state, close to SwiftUI's default spring (response about
  0.4 s, damping about 0.8). Growth starts from the notch's own outline, so it
  reads as the notch opening rather than as a window appearing.
- Every change runs the same three beats: what's showing fades out (140 ms),
  the shape springs to its new size, and the new content comes in once there's
  room (260 ms, after 60 ms growing or 200 ms shrinking). Wing content slides
  8 pt outward from under the camera; rows of a panel that has just opened land
  30 ms apart.
- Corners are continuous curves, like the notch's own, not circular arcs.
- An arrival's countdown is a straight 2 pt line on its bottom edge, corner to
  corner, cut off by the corners rather than bent around them. It runs out from
  the right and stops while the cursor is over the arrival.
- Working turns, waiting pulses, done draws its check once. A count that
  changes rolls like an odometer.
- With **Reduce Motion** on, crossfade at the final size, and status marks
  hold still.
- Nothing moves while idle. The level meter animates only while music is playing
  and stops when the panel is hidden.

### Constraints

- **Geometry comes from the screen.** The notch's width and height vary by model.
  Designs must work for any notch width, not one fixed mock.
- **The wings cover the menu bar.** Keep each wing to about 70 pt, or it starts
  hiding app menus and status items.
- **Full screen is the best case.** Full-screen apps leave the strip beside the
  notch black, so the wings disappear into it. In full screen the top edge also
  reveals the menu bar, so only the notch itself should open the panel.
- **No notch** (external displays, older Macs): a pill drops from the top centre
  of the screen, just under its menu bar, for each arrival. It sits over real
  content there, so it's glass on macOS 26 (a HUD material before that) rather
  than black: 360 × 52 pt, fully rounded, art or glyph in a 34 pt circle, the
  title in bold 13 pt and the line under it in 12 pt, in the system label
  colours. It stays as long as the notch's arrival would, then rises away. It
  carries no live state. Clicking it, or the notch's own arrival, goes to the
  session, as clicking its row does.
  Alternatively, those displays show banners only.
- **Touch targets:** at least 44 pt for playback controls, 32 pt for the pill
  buttons in rows.

## 2. Banners

The OS draws them and bolds the title, which is the only line reliably read at a
glance. Peal keeps banners for arrivals when it draws nothing itself (no notch,
and other screens set to banners only) or when following Focus, and for the
history in Notification Center.

```
┌──────────────────────────────────────────────┐
│ ▣  TITLE                          ┌────────┐ │
│    Subtitle                       │ attach │ │
│    Body text, up to ~2 lines      │  image │ │
└──────────────────────────────────────────────┘
  ▲ app icon, the same for every banner     ▲ per-banner image
```

**Spotify: track first, resume marked quietly.**

| Slot | Content |
|---|---|
| Title | track |
| Subtitle | artist |
| Body | album, or `Resumed · album` |

The album art already says "music", so a constant `Now Playing` in the title would
say it twice. Duration is dropped because nobody acts on it from a banner.

**Claude Code: session first.**

| Slot | Content |
|---|---|
| Title | `project · session title` |
| Subtitle | short event: `Approval needed`, `Question`, `Finished` |
| Body | tool and command, when the hook has one |

Several sessions send the same few messages. Each event already has its own sound,
so the sound says what happened and the bold line says where.

## 3. App icon

**Ring:** the notch, struck: a black notch hangs from the top edge, and under
it a gold `#F2C14E` point with the sound dropping out of it in three ripples
that fade as they spread, on a navy `#1E2A4A` squircle. It says "ringing"
without drawing the generic bell, says where it rings, and still reads as a dot
and an arc at 16 px.

- Drawn by `Design/icon.swift` (`swift Design/icon.swift`) into one 1024×1024
  PNG at `Design/icon.png`. `build.sh` makes the `.icns`.
- Judge it at 38 px (banner) and 16 px, on light and dark, next to Spotify's and
  Claude's own icons.

## 4. Source glyphs

The image beside a banner and the small mark in a notch wing, for sources with no
art of their own.

- **Claude:** a prompt and cursor in clay on charcoal. It reads as Claude Code
  through colour and the terminal, without using Anthropic's trademarked mark.
- **Default** (any unknown `--source`): a plain terminal window. A message from a
  program, nothing more.

Exported as 640 px PNGs so they're as sharp as the album art beside them, and
legible at 20 pt in a wing.

## Still to design

- **A long session list:** where the open panel stops growing and starts
  scrolling.
- **Arrival while the panel is open:** the arrival can't drop down when the panel
  is already open. A new row probably slides in instead.
- **Repo presentation:** a hero image and real screenshots once there's a build.
