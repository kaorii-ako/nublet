# Nublet for COSMIC

A COSMIC panel applet port of Nublet (Pop!_OS 24.04 and other COSMIC desktops). It's the same
black pill and island with the same tabs, priorities, springs and timings, rewritten in Rust on
libcosmic because COSMIC can't load GNOME Shell extensions.

## Install

```sh
./install.sh                      # into ~/.local
PREFIX=/usr sudo -E ./install.sh  # system-wide
```

Then go to **Settings → Desktop → Panel → Configure panel applets** and add **Nublet** to the
**Center** segment. Remove the Time applet if you want the pill to stand in for the clock, as it
does on GNOME.

To get the "attached to the screen edge" look, put the panel at the top, turn **Extend panel to
screen edges** on, and set the gap to 0.

### Claude Code

Open the island, press the gear, and under **Claude Code** press **Install**. You can also run
`cosmic-applet-nublet --install-hook`. This backs up `~/.claude/settings.json` and adds the hook
as `cosmic-applet-nublet hook <Event>`. That's the same binary, so `gjs` isn't needed. Installing
replaces a GNOME Nublet hook if there is one. Permission prompts work as before: **Allow once**,
**Always allow**, **Deny** and **Open terminal**, with a two-minute fallback to the terminal.

## What's the same

- The pill: clock by default; Claude, timer, volume, headphones, new mail/GitHub and now playing
  take over by the same priorities and expiry times. Album art, the four bouncing bars, the volume
  level bar, the `+N` badge, and the orange mic and green camera dots are all there.
- Motion: the same spring model and parameters (port of `spring.js`, including the GNOME tests),
  hover grow, press squish, the bump on a permission request, the icon pop when something
  finishes, the label crossfade, and content that fades and slides in on open.
- The island: 600px wide, 32px radius, between 90 and 400px tall depending on content. It has the
  Dev/Life switch, tab icons and the gear, and it opens on whatever the pill is showing. Esc or a
  click outside closes it.
- Tabs: Claude, Stats, Media (the cassette, redrawn), Timer, Clipboard, Weather, Calendar, Gmail
  and GitHub, styled from `stylesheet.css`.

## What COSMIC does differently

| GNOME version | COSMIC version | Why |
|---|---|---|
| The island overlaps the top bar | The pill sits in the panel and the island opens as a popup right under it | Applets can't draw over the panel |
| Hover grows the pill past the bar | The pill is 6px shorter than the panel and grows to fill it | Applets can't draw outside their panel slot |
| Replaces the volume OSD | Shows the volume in the pill **as well as** COSMIC's OSD | An applet can't intercept cosmic-osd |
| Restyles the whole top bar and its font | The font setting covers the pill and island only | Applets can't style the panel |
| Raises the session's terminal by PID | Raises a terminal whose title contains the project, else the newest terminal | COSMIC's window list has no PIDs |
| Weather from GNOME Weather's city | City set in Nublet's settings, data from Open-Meteo | COSMIC has no weather service |
| Calendar from Online Accounts | `.ics` links or files in settings (Google: "Secret address in iCal format") | COSMIC has no calendar server |
| Gmail via Online Accounts | Online Accounts if `goa-daemon` runs, otherwise address plus an app password kept in the keyring | COSMIC has no Online Accounts panel |
| Clipboard seen in-process | `wl-paste --watch` (install `wl-clipboard`; cosmic-comp needs `COSMIC_DATA_CONTROL_ENABLED=1`) | Applets can't watch the clipboard directly |
| Settings window (`gnome-extensions prefs`) | The gear opens settings inside the island | No separate prefs app |
| Honors "reduce animations" | Always animates | COSMIC has no such setting for applets to read |

Settings live in `~/.config/nublet/cosmic.json`.

## Privacy

Everything stays local except what a tab needs to fetch: album art URLs from your player, Open-Meteo
for the weather city you enter, your calendar feed URLs, Gmail over IMAP, and GitHub through `gh`.
Clipboard history is kept in memory only, and password-manager copies are skipped.

## Develop

```sh
cargo test --release              # springs, priorities, parsers, hook installer, ICS
python3 -I dev/test_hook.py       # the Claude hook end to end (same test as the GNOME version)
cargo build --release
```

| File | Role |
|---|---|
| `app.rs` | states, springs, pill, island, every tab's view and settings |
| `spring.rs`, `activities.rs` | ports of `spring.js` and `activities.js` |
| `draw.rs`, `cassette.rs`, `reveal.rs` | the pill and its ears, audio bars, the cassette, the clipped morph |
| `style.rs` | colors, buttons and cards from `stylesheet.css`, easing curves |
| `claude.rs`, `hook.rs`, `hook_install.rs`, `focus.rs` | sessions, hook, installer, raising windows |
| `system.rs` | volume and mic (PulseAudio/PipeWire), camera, headphone battery (UPower) |
| `media.rs` | MPRIS, art, lyrics |
| `stats.rs`, `weather.rs`, `calendar.rs`, `feed.rs`, `clipboard.rs` | the other tabs |
| `parse.rs` | lyrics, /proc, IMAP, GitHub link and Tilework parsers |
