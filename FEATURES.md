# What the unofficial CapCut MCP can do

Checked on CapCut desktop 10.2.0 beta 3, macOS, without a CapCut account. "Seen in CapCut" means we made it with this server, opened the project in CapCut and looked at it, or filmed and measured it.

## Seen in CapCut

| Area | What |
|---|---|
| Projects | Create, edit, back up, undo; export at 1080p with no watermark |
| Clips | Add video and photos, cut, trim, split, move between tracks, replace, position, scale, rotate, crop, opacity |
| Speed | Constant speed, speed curves |
| Keyframes | Position, scale (or width and height on their own), rotation, opacity, volume, color sliders, mask position; linear, ease, ease in, ease out |
| Color | All 15 basic sliders, HSL, luma/red/green/blue curves, primary and Log wheels\*, LUTs with strength, filters, adjustment layers |
| Compositing | Masks (circle, rectangle, split, filmstrip, heart, stars), chroma key, blend modes, blurred and colored backgrounds, overlays |
| Text | Fonts, size, color, bold, italic, underline, spacing, wrapping, stroke, shadow, background box, colored words, timed captions, text effects |
| Animations | In, out and combo for clips; in, out and loop for text; CapCut's word-by-word caption styles, timed to the voice |
| Library | Transitions, filters, effects, stickers. CapCut downloads the ones you don't have when the project opens |
| Sound | Audio tracks, fades, volume keyframes |
| Other | Stabilize\* |

\* Needs CapCut Pro, like some items in the library. The server refuses these unless the user has Pro. It has read "no Pro" off CapCut's window; we had no Pro account to see that window with, so someone with Pro is asked once.

## Works without CapCut

Speech to text with a time for every word, the tempo and beats of a song, shot changes, silences, stills, and a report of what you changed by hand since the last edit. Undo won't run over changes you made by hand unless you pick a backup, and agents sharing one project take turns.

## Operating the app

All tested on the real app, with another app in front and the user's mouse left alone.

| | In the background | In view (`CAPCUT_HEADLESS=0`) |
|---|---|---|
| Open a project, quit, export to a file | Yes | Yes |
| Picture of the window and names of what is on it | Yes | Yes |
| Click, scroll, move sliders, drag on the timeline, resize in the preview | Yes | Yes |
| Move an item by dragging it in the preview | Not reliably; use its Position settings or `apply_edits` | Yes |
| Split, delete, undo, redo, play by shortcut | Yes, through the toolbar | Yes |
| Type, drag from the media bin, right-click, title bar buttons, other shortcuts | No | Yes |

## No tool of its own

Use `operate_capcut`, which can press any button, or do it by hand: text templates and bubbles, voice effects, freeze frame, reverse, corner radius, video shadow, panning, motion tracking, multi-camera, compound clips, markers.

## Left out on purpose

- **Pro and credit tools:** background removal, AI video, avatars, upscaling, vocal isolation, CapCut's own auto captions (this server makes captions locally instead).
- **Posting, sharing, signing in and buying.** You do those.
- **EditPilot**, CapCut's own AI editor.
