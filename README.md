# Unofficial CapCut MCP

**The unofficial CapCut MCP server.** It lets Claude, or any AI agent that speaks [MCP](https://modelcontextprotocol.io), edit **real CapCut desktop projects** on your Mac: cuts, captions, keyframes, color grading, effects and beat-synced edits. You get a normal CapCut timeline you can still change by hand, not a flattened video. Free and open source.

![Unofficial CapCut MCP demo: Claude edits a car video in CapCut desktop. 14 clips are dragged onto the timeline, trimmed, keyframed and color graded, then the finished beat-synced edit plays](demo/capcut-mcp-demo.webp)

**The editing part is sped up**, 11 times, with waits cut out. The finished edit plays at normal speed. [How this was filmed](#how-the-demo-was-filmed).

[Install](#install-the-capcut-mcp-server) · [Editing skills](#editing-skills-for-claude) · [Tools](#capcut-mcp-tools) · [FAQ](#faq) · [Everything it can do](FEATURES.md)

## What it does

Give it some clips and say:

> Make a 15 second reel, cut on the beat of this song, captions with one red word per line.

Open the project in CapCut and nudge whatever you like. Ask for another change, and it reads what you did and keeps it.

- **Cut and arrange:** add, trim, split, move and replace clips, change speed, add overlays and masks
- **Edit to the beat:** finds the tempo, beats and bars of a song, so cuts land on them
- **Captions:** local speech to text with a time for every word, and CapCut's word-by-word caption styles
- **Keyframes:** position, scale, rotation, opacity, volume, color and masks, with easing
- **Color grading:** every basic slider, HSL, curves, color wheels, LUTs and filters
- **Effects:** CapCut's own transitions, filters, effects, stickers, fonts and animations
- **Match a video you like:** breaks down its cuts, pace and framing, for your agent to rebuild with your footage

## Why use it

- **Exact.** It writes CapCut's own project format, so cuts land on the frame and color sliders show the numbers you asked for.
- **Safe.** Every save is backed up first, a batch of edits is saved whole or not at all, and it won't write to a project that is open in CapCut. The very first backup is always kept.
- **Private.** The server runs on your Mac and uploads nothing. Speech to text is local too. The AI app you connect sees what the tools return, such as stills and transcripts.
- **Out of your way.** CapCut works behind your other windows, with a pointer of its own. Your mouse and keyboard stay yours.
- **One small Rust program.** No Python, no Node.
- **Knows your plan.** It checks whether your CapCut has Pro. Without Pro, it uses only what you can export.

## You need

- A Mac with [CapCut desktop](https://www.capcut.com/tools/desktop-video-editor). Built and tested on 10.2.0 beta 3, Apple silicon. Not tested on Windows, Intel Macs or older versions.
- `ffmpeg`, and to build it, [Rust](https://rustup.rs) 1.89 or newer and `cmake`: `brew install ffmpeg cmake`
- CapCut opened at least once. It downloads some parts on first use: before using color, move any slider in a clip's Adjust panel; before masks, click each mask shape once under Video > Mask; click a text effect or font once before asking for it. The server tells you when one is missing.

## Install the CapCut MCP server

```bash
git clone https://github.com/Dallenlol/unofficial-capcut-mcp
cd unofficial-capcut-mcp
cargo build --release
```

### Claude Code

```bash
claude mcp add -s user capcut -- "$PWD/target/release/capcut-mcp"
```

### Claude Desktop, Cursor and other MCP apps

Add this to the app's MCP settings.

```json
{ "mcpServers": { "capcut": { "command": "/full/path/to/unofficial-capcut-mcp/target/release/capcut-mcp" } } }
```

### Optional extras

**Captions from speech (optional).** Download a 1.6 GB [Whisper](https://github.com/ggml-org/whisper.cpp) model once:

```bash
mkdir -p ~/Library/Application\ Support/capcut-mcp/models
curl -L -o ~/Library/Application\ Support/capcut-mcp/models/ggml-large-v3-turbo.bin \
  https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo.bin
```

**Opening, clicking and exporting (optional).** macOS asks you to turn on the app that runs the server (Claude, Cursor, or your terminal if you use Claude Code there) under System Settings > Privacy & Security > **Accessibility**, and **Screen Recording** for pictures. That lets the app control your whole Mac, not only CapCut. Editing works without either.

## Editing skills for Claude

The server gives an agent hands. The skills give it taste: where a cut goes, how long a shot holds, when not to add a zoom. They are plain text files, so read them and change them.

| Skill | For |
|---|---|
| [`capcut-editing`](skills/capcut-editing/SKILL.md) | Every edit: look at the footage, plan the shots, cut on a beat or a word, watch the result. Also how to match a video you like and learn your taste |
| [`car-edits`](skills/car-edits/SKILL.md) | Cars and products to music: cuts on the beat, tilted details, three panels into a hero shot |
| [`commercials`](skills/commercials/SKILL.md) | Ads with a voice-over: the picture answers the word |
| [`talking-videos`](skills/talking-videos/SKILL.md) | Someone talking to camera: tight cuts, cutaways, captions |
| [`behind-the-scenes`](skills/behind-the-scenes/SKILL.md) | A day on the job: real sound, one problem, a montage, the result |

**Claude Code:**

```bash
claude plugin marketplace add Dallenlol/unofficial-capcut-mcp
```

```bash
claude plugin install capcut-editing@capcut-mcp
```

**Anything else that reads skills:** copy the folders in [`skills/`](skills) into its skills folder. No skills folder? Paste the file into the chat.

Then ask for what you want: "make a car edit from these clips and this song".

## Work in the background, or watch it edit

Edits are written straight into the project, so CapCut doesn't have to be running at all. For the steps that need the app itself, such as exporting, choose how it behaves with `CAPCUT_HEADLESS`:

| | `1` (default) | `0` |
|---|---|---|
| CapCut | Stays behind your windows. It can come forward for a blink, mostly when a project opens or exports, and hands the front straight back | In front, so you can watch |
| Your mouse | Never touched | Never touched |
| Clicking, scrolling, sliders, dragging on the timeline, resizing in the preview, exporting | Yes | Yes |
| Moving an item by dragging it in the preview | Not reliably, `apply_edits` covers it | Yes |
| Typing, dragging from the media bin, right-click menus, title bar buttons | No, `apply_edits` covers text and media | Yes |

```bash
claude mcp remove -s user capcut
claude mcp add -s user capcut -e CAPCUT_HEADLESS=0 -- "$PWD/target/release/capcut-mcp"
```

In a JSON config, add `"env": { "CAPCUT_HEADLESS": "0" }` next to `"command"`. CapCut has no windowless mode of its own, so in the background its window is still open, just behind yours. If you work in a full-screen app or on another desktop, editing, opening and exporting still work, but clicks and pictures of CapCut's window aren't reliable, because macOS stops redrawing it. Don't minimise it while an agent is clicking.

## CapCut MCP tools

| Tool | What it does |
|---|---|
| `analyze_media`, `view_media`, `transcribe` | Look at footage: length, shot changes, silences, stills, words with times |
| `find_beats` | The tempo, beats, bars and strongest hits of a song, so cuts land on them |
| `capcut_plan` | Whether you have CapCut Pro |
| `list_projects`, `create_project`, `read_timeline` | Find, make and read projects |
| `apply_edits` | Every timeline edit, in one batch |
| `list_effects` | Search CapCut's transitions, filters, effects, stickers, fonts and animations |
| `changes_since_last_save` | What you changed by hand |
| `undo`, `list_backups` | Go back |
| `open_project`, `close_capcut`, `export_project` | Run CapCut |
| `look_at_capcut`, `operate_capcut` | See CapCut's window (and nothing else on your screen), click, drag and type, for anything else |

A batch looks like this:

```json
[
  { "op": "add_clip", "path": "/clips/car.mp4", "source_in": 0.4, "source_out": 2.6, "alias": "car" },
  { "op": "color", "ids": ["car"], "color": { "basic": { "contrast": 8, "clarity": 12 } } },
  { "op": "keyframes", "id": "car", "property": "scale", "points": [{ "at": 0, "value": 1 }, { "at": 2.2, "value": 1.15, "ease": "ease_out" }] },
  { "op": "add_text", "text": "THAT YOU LOVE", "at": 0.5, "duration": 1.2, "style": { "size": 10, "highlights": [{ "text": "LOVE", "color": "#FF3B30" }] } }
]
```

## Good to know

- CapCut must be closed while a project is created, and a project must be closed in CapCut while it is edited. CapCut would overwrite the change otherwise.
- Some looks and tools need CapCut Pro. The server sees in CapCut's window that you don't have it, or your agent asks you once. Without Pro it refuses those items, instead of letting the export fail at the end.
- CapCut can change its format in any update. [FORMAT.md](FORMAT.md) has what we learned and how, so it can be checked again. Backups are in `~/Library/Application Support/capcut-mcp`.
- Set `CAPCUT_USER_DATA` if CapCut's "User Data" folder is somewhere else, and `CAPCUT_MCP_STATE` to move the backups and speech model.
- To check a change to the code: `cargo test && cargo clippy --all-targets`

## FAQ

### Is this an official CapCut MCP?

No. This is an unofficial, independent project. It is not made, endorsed or supported by CapCut or ByteDance.

### Can Claude edit videos in CapCut?

Yes, with an MCP server like this one. Claude looks at your clips, plans the cuts and writes them into a real CapCut project that you open and finish yourself.

### Does it use a CapCut API?

No. It edits the project files CapCut desktop keeps on your Mac, and can click inside the app for the rest. You don't need an API key.

### Do I need CapCut Pro?

No. It was built and tested without Pro, and exports at 1080p had no watermark. Items that need Pro are refused unless you have it.

### Does it work with Cursor, Codex or other AI agents?

It is a standard MCP server that runs on your Mac, so it should work with any app that can start one. We have tested it with Claude.

### Does it work on Windows, or with CapCut on a phone or in the browser?

No. It needs CapCut desktop on a Mac.

### Is it free?

Yes, under the MIT license. Your AI app may have costs of its own.

## How the demo was filmed

It is the real CapCut app. One Claude worked all three cursors, taking turns, and the colored cursors, name tags and text labels were added afterwards from the logged positions of its clicks and drags. It was filmed with CapCut in front, because dragging clips in from the media bin needs that.

The finished edit is a second project, built from the same shots in the style the [`car-edits`](skills/car-edits/SKILL.md) skill describes. Its cuts, tilts, panels, color and music were written in one `apply_edits` call, and every one is a normal CapCut clip or keyframe you can drag. The shaky shots were steadied before editing, outside CapCut.

## Credits

Not affiliated with, endorsed by or supported by CapCut or ByteDance. CapCut is their trademark. This project contains no CapCut code or media. It includes an empty project file and record layouts in CapCut's format, learned from projects CapCut saved. Effects come from your own copy of CapCut.

Studying [p0nyo/capcut-mcp](https://github.com/p0nyo/capcut-mcp) and [JmsLdrn's CapCut MCP](https://github.com/JmsLdrn/capcut-mcp) (both MIT) helped us start. All code here is our own. [whisper.cpp](https://github.com/ggml-org/whisper.cpp) does the speech to text.

[MIT](LICENSE)
