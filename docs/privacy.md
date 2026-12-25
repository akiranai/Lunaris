# Lunaris: your data and what leaves this PC

The [README](../README.md) gives the short version. This page lists every file Lunaris keeps and everything that can go out.

## What leaves this PC

Lunaris keeps your data on this PC. Only these things ever go out:

- **The update check for system packages** (`checkupdates`): downloads the package lists from the mirrors your system already uses, about every six hours and on "Check now".
- **The update check for Flatpak**, only when Flatpak is installed and has an app shop: `flatpak remote-ls` asks the shops you set up (for example Flathub) for their lists, about every six hours and on "Check now". The comparison is made on this PC.
- **The update check for community packages**, only when you press "Check now": `paru` or `yay` sends the names of your community packages to the AUR (aur.archlinux.org) and, for packages built from the latest source, the sites they come from (for example github.com).
- **The Arch Linux news feed** (archlinux.org) and **the CachyOS news feed** (`cachyos.org/rss.xml`): fetched when you open the Apps page or press "Check again", at most every 30 minutes. Nothing about you is sent.
- **Ask Claude** (the Logs page: a message Lunaris does not know, or a second opinion on one it does): only when you press Send, to Anthropic, only through the Claude Code program already installed and signed in on this PC, run without tools, connectors, skills, slash commands, extra folders, memory or project instructions, and without saving a session, from an empty private folder outside your home, and never in the background. What Lunaris hands to Claude Code is exactly the text the preview showed you (scrubbed of your home path, user name, host name and addresses, though Lunaris cannot know every private word, so read it), plus Lunaris's fixed instructions, which the preview also shows. **Claude Code adds text of its own to each request** (about 600–700 tokens, about the same size in both tests); Lunaris cannot see what it is. Claude Code's own six built-in add-ons run as they always do (you accepted them as part of Claude Code; one of them sends usage statistics to Anthropic).

  Before your text goes, Lunaris checks how Claude Code starts. For a Claude Code version that has not passed lately (the first time, after each update, and at least once a week), it first sends a **fixed test question** that is built into Lunaris and holds nothing of yours (a made-up program and message), and checks what Claude Code started with: any add-on beyond the six, or anything else attached, and nothing of yours is sent. Right before your text goes, it reads the version again; a change sends nothing. **For a version that already passed, your text is sent and the answer is checked afterwards; if Claude Code then starts differently, that text has already gone, the answer is thrown away, and the next Send tests again.** Claude's answer is shown as text; Lunaris never runs anything it suggests, and an answer never hides, ignores or silences a message. `claude-probe.json` (owner-only) remembers which Claude Code version passed: the version and the time, nothing else.

**What the check cannot see.** Claude Code's report shows what it started with, not everything it does. Four things it cannot rule out:
  - a server-side "advisor" tool that Claude Code switches on by itself (Lunaris only checks that the answer used no server-side tool according to Claude Code's own counts, one model and one plain message);
  - a local messaging socket Claude Code opens for the few seconds it runs, through which other programs of yours could in principle add messages;
  - the text Claude Code adds to each request of its own accord (above);
  - whether any memory or instruction file was loaded: the report has no field for it, so this rests on the options Lunaris passes and on two debug logs read by hand ("project memory is off or waits for trust", from an empty folder outside your home).

  The six built-in add-ons also run their own code; the usage-statistics one sends a few rows to Anthropic on every call, the test question's included.

## Where your data lives

- Settings: `~/.config/lunaris/`
- Action log (everything Lunaris has done, one line each): `~/.local/state/lunaris/actions.log`
- Everything else Lunaris keeps is in `~/.local/state/lunaris/`, each file private to you (mode 0600), bounded in size, and never sent anywhere. In plain words:
  - `state.json` - install time and a few flags (nothing personal), and how many errors each file system had counted, under a scrambled name that does not say which file system or drive it is.
  - `history-day.jsonl`, `history-week.jsonl`, `history-baseline.json` - a week of readings (numbers and times only).
  - `game-sessions.json` (the last 20 game sessions) and `game-summaries.jsonl` (one line per session for a year) - **game titles** (from window titles, cut to 60 characters), start time, length, temperatures, memory, frame rate.
  - `game-frames-pending.json` - which finished sessions still wait for their frame log to be read (game keys and times).
  - `game-overlay.json` - the overlay and frame-recording choice for each game, by game key. `game-programs.json` - the program name Lunaris saw for each game (the name MangoHud's file is called after).
  - `mangologs/g-<12 hex>/` - MangoHud's raw frame logs while they wait to be read; deleted after reading, and any older than a week are swept.
  - `temp-baseline.json` - the usual idle and load temperatures per part, one figure per day.
  - `battery-log.json` - the battery level over time of each wireless device (also Bluetooth headsets and phones), with the **device's name** (up to 90 days). Never its Bluetooth address or serial number.
  - `changes.json` - the notes behind "What changed?" for 90 days: **app, service (unit) and crashed program names**, the names of installed packages (so that only real installs and removals are noted), free-space steps, stretches with no readings.
  - `news-cache.json` - the last news read from the two feeds behind "Read before you update" (titles, dates, short plain-text excerpts, links; no personal data). Lunaris asks for two internet addresses itself (the Arch Linux news feed on archlinux.org and the CachyOS news feed `cachyos.org/rss.xml`; see "What leaves this PC" above), only when you open the Apps page (where the Updates box and the news card are) or press "Check again", at most every 30 minutes, with a 10 second limit and a 512 KB size limit per feed. Nothing about you is sent.
  - `claude-verdicts.json` - Claude's answers, if you ever asked it (up to 500, oldest dropped first): the message as Lunaris scrubbed it for the question (no home path, user name or host name) and Claude's plain-text answer, with the date. Owner-only; Settings has "Forget all of Claude's answers…" (shown only while some are kept). A file that is damaged, too large, a link or not private to you is not read at all. The file exists only once you have asked Claude. Next to it, `claude-probe.json` (owner-only) holds only the Claude Code version that passed Lunaris's check and when.
  - `letters/` - one small file per monthly letter (`2026-11.json`: hours, top three **game titles**, the hottest day, drive free space, counts and the three biggest changes of that month) and `seen.json` (which letters were opened or put away). `letter-free.json` - the main drive's free space, one reading a day, for a year (`letter-days.json` is the list of earlier versions; it is read once and left as it is). `space-since.json` - only the time since when Lunaris counts free space the way `df` does.
  - `convert-job.json` - a drive conversion in progress: the drive's label and model (no serial number; salted hashes identify the drive and the partition), the holding folder's path and the step reached. Going back to the version before this one in the middle of a job on an NVMe drive makes that version refuse the drive; nothing is lost, and the job goes on after updating again. `convert-past.json` - **past conversions**: when, the drive label and where each holding copy was left (kept so the note of a holding copy is never lost).
- Outside the state folder, Lunaris writes only the per-game MangoHud files you confirmed (`~/.config/MangoHud/<program>.conf`; each holds the full path of its frame-log folder), and the holding folder you choose for a drive conversion.
