# Privacy

Nublet runs entirely on your computer. It has no server, no analytics and no telemetry.

## What it reads, and where that data goes

| Feature | What Nublet reads | Where it goes |
| --- | --- | --- |
| Claude sessions | Session status, project folder name, the tool and command waiting for approval, the first line of Claude's last reply | A private folder in your runtime directory (`$XDG_RUNTIME_DIR/nublet-claude`, readable only by you, wiped at logout). Nothing leaves your computer. |
| Clipboard history | The last 20 texts you copy | Memory only. Never written to disk, gone at logout or when you press Clear. Copies flagged by password managers are skipped. |
| Gmail | Subject and sender of up to 8 unread inbox messages | Fetched directly from Google over IMAP with the access token GNOME Online Accounts already holds. The token stays in memory for the request and is never stored or logged by Nublet. |
| GitHub | Your notifications | Fetched by the `gh` command you already logged in with. Nublet never sees your token. |
| Media | Title, artist, album art and position from your music player | Memory only. Album art from a web address is downloaded directly from that address. |
| Polyph | Room name, agent names and states, and the one-line titles of pending approvals, from Polyph's status service on the session bus. Never code, chat or terminal content | Memory only. |
| AI limits | How much of each AI plan's usage limit is spent, and when it resets. To get it, `nublet-limits.py` reads the sign-ins that Claude Code (`~/.claude`), Gemini CLI (`~/.gemini`) and, if you turn it on, Cursor already keep on your computer, and Codex's session logs (`~/.codex/sessions`), for their rate-limit lines only | Each sign-in is sent only to its own tool's company (Anthropic, Google, Cursor) to ask for your usage, and never stored or logged by Nublet. Copilot is asked through `gh`, so Nublet never sees that token. Your OpenRouter key, if you save one, stays in `~/.config/nublet/openrouter.key`, readable only by you, and goes only to OpenRouter. The results are written to `~/.cache/nublet/limits.json`, readable only by you. |
| Weather, calendar | Read from GNOME's own weather and calendar services | Memory only. |
| Stats | CPU, GPU, memory, disk temperature and network counters from `/proc` and `/sys` | Memory only, read once a second while the Stats tab is open. |
| Mic and camera dots | Whether any app is recording or using a camera | Memory only. Nublet never accesses the microphone or camera itself. |

## What it changes

- When you press **Install** under Claude Code in settings, Nublet adds its hook to `~/.claude/settings.json` after saving a backup next to it. **Remove** takes only Nublet's entries out again.
- When a permission request is open and you press Allow, Always allow or Deny, Nublet writes your answer to the private runtime folder, where Claude Code's hook picks it up. Always allow adds the rule Claude Code itself suggested.
- When you click a Polyph approval, Nublet runs `polyph web`, which opens Polyph in your browser. It never approves or denies anything in Polyph.
- When you press **Turn on** under AI Limits in settings, Nublet writes `nublet-limits.service` and `nublet-limits.timer` to `~/.config/systemd/user` and enables the timer. **Turn off** disables it and deletes both files. The provider switches and **Check every** are saved in `~/.config/nublet/limits.json`.
- Nothing else outside GNOME's own settings for Nublet.
