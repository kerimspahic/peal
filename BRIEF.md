# Visual design brief

Peal has two surfaces. **The notch** is ours to draw: a black shape that grows
out of the MacBook's camera housing to show what's live right now. **System
banners** are drawn by macOS: they announce arrivals and keep the history in
Notification Center. The notch is where the design work is. For banners, the
design work is choosing what text goes in which slot.

Working canvas: [Peal on Claude](https://claude.ai/artifact/1CaUx5Y5NwtQZ1wpXww27d)
(private). It holds every state below, an interactive prototype of the open notch,
and the settings panel.

## 1. The notch

### Principles

- **It extends the hardware.** Pure `#000`, no border, no shadow while it's
  closed. When it's idle, it's exactly the notch and nothing more.
- **Live, not history.** It shows what's happening now. Anything that's over
  leaves the notch: a finished session after ten minutes, a paused track after
  five minutes (at once if Spotify quits).
- **Quiet by default.** Green means working, grey means done. Clay means you're needed.
  Only one state uses colour.
- **Native, not themed.** System font, SF Symbols, real AppKit controls in the
  dark appearance, and system colours wherever one exists. It should look like
  something Apple forgot to ship, not like a skin.

### States

| State | Left wing | Right wing |
|---|---|---|
| Idle | nothing (it's just the notch) | nothing |
| Playing | album art, 20 pt | level meter |
| Paused | album art | the meter, still and dimmed; a working count takes it over |
| Claude working | Claude glyph | green dot, `2 working` |
| Needs you | Claude glyph, clay ring | clay dot, `2 waiting` |
| Both | album art | Claude takes the right wing while it needs you, then hands it back to the meter |
| Arrival | drops down for 4 s with the banner's text, then folds back into its wing | |

**Opened** (on hover or click, set in settings): a panel about 580 pt wide with
`Claude Code` and `Music` tabs, a gear and a close chevron.

- **Claude tab:** one row per session, with glyph, `project · session title`, and
  status with elapsed time. The waiting row expands to show the tool and command,
  with **Open in VS Code**. While the notch can answer it, it also shows
  **Allow ↩** (a white pill), **Deny** (a grey pill), and a clay ring that runs
  down to the hold's deadline beside `3 min left`. Waiting rows sort oldest
  first, and the shortcut lands on the oldest one it can answer, marked with a
  grey outline.
- **Music tab:** 112 pt art, track, `artist · album`, a progress bar with times,
  previous / play-pause / next, and **Open Spotify**.
- **Settings** (behind the gear, in the panel's place, with **Done**): three
  source tiles with a switch each (Spotify, Claude Code, other scripts; a tile
  dims while off); "Opens when you" as a segmented control (Hover, Click,
  Shortcut); Claude Code's switches (Allow and Deny here, stay quiet when its
  app is in front, only when it needs me); a sound popup and a preview button
  for each event; "Screens without a notch" (pill or banners only) and Follow
  Focus. The footer names `~/.config/peal/config.json` with **Reveal in
  Finder**. Native `NSSwitch`, `NSSegmentedControl` and `NSPopUpButton` in the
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

Clay is the one custom colour. It is Claude's source accent and means "waiting on
you". Spotify gets no accent: the album art is its colour.

### Motion

- Spring between every state, close to SwiftUI's default spring (response about
  0.4 s, damping about 0.8). Growth starts from the notch's own outline, so it
  reads as the notch opening rather than as a window appearing.
- With **Reduce Motion** on, crossfade at the final size.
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
  colours. It stays 4 s, then rises away. It carries no live state.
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

**Ring:** a struck point and the sound leaving it, gold `#F2C14E` on navy
`#1E2A4A`, as a rounded square. It says "ringing" without drawing the generic bell,
and it still reads as a dot and an arc at 16 px.

- Delivered as one 1024×1024 PNG at `Design/icon.png`. `build.sh` makes the
  `.icns`.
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
