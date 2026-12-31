---
name: capcut-editing
description: Use when making, re-cutting or polishing any video with the CapCut MCP tools (apply_edits, find_beats, analyze_media), or when someone hands over clips and asks for an edit, reel, ad, montage or "something like this video".
---

# Editing in CapCut

An edit works when every cut has a reason: a beat, a word, or a movement that finishes. Decide the reason first, then place the cut.

## 1. Pick the style

Load the skill that fits, then come back here. If none fits, use the closest and say so. If the person hasn't said what they want, look at the footage and offer two or three styles in a line each.

| The video | Skill |
|---|---|
| Cars, bikes, watches, sneakers: music, no talking | `car-edits` |
| An ad or brand film with a voice-over | `commercials` |
| Someone talking to camera, with captions | `talking-videos` |
| A day on the job, a build, an event | `behind-the-scenes` |

If the person has an `editing-style.md`, read it first. It beats every rule here.

## 2. Look before you cut

- `analyze_media` on every clip. A `shot_changes` time inside a clip is a hidden cut: stay on one side of it, unless one voice runs across it.
- `view_media` at the start, middle and end of each part you plan to use. Note what it shows, which way things move, and anything that shouldn't be public (faces, number plates, screens).
- `find_beats` on the music, `transcribe` on any voice.
- Shaky part? Use a steadier second of the same clip. The `stabilize` edit needs CapCut Pro.

## 3. Write the shot list

One row per shot, before any `apply_edits`:

`starts at | clip, source_in to source_out | why this shot here | why the cut lands there | move`

Next-door shots differ in subject or size. Work out each start from its own beat or word, rounded to a whole frame (`round(t * fps) / fps`). Adding up rounded lengths drifts off the beat.

## 4. Movement

- A shot whose camera already moves gets no added zoom.
- A still shot gets one slow move in one direction, or none. In, out, in, out down the timeline looks like a template.
- Hold a shot until its action finishes: the door opens, the car leaves frame. Then cut.
- Tilted or shifted pictures must still fill the frame: scale at least `cos(a) + sin(a) * long side / short side + the bigger of |x| and |y|`.
- Hard cuts by default. Any transition needs a reason you can say out loud.

## 5. Build it, then watch it

1. Send the whole edit in one `apply_edits`, so it is saved whole or not at all.
2. `export_project`, then `view_media` on the exported file just after every cut. Look for black edges, the wrong half of a clip, repeated shots, words over faces.
3. `find_beats` or `transcribe` the export if the cuts follow music or voice, and compare with your list.
4. Measure loudness: `ffmpeg -i out.mov -af ebur128=peak=true -f null -`. Aim for -14 LUFS with the peak under -1 dBFS. Turning a voice up without measuring clips it. To check voice against music, measure a stretch with talking and a stretch with music only (`-ss` and `-t` before `-i`).
5. Fix what you find and export again. Then report the length, what you checked, and anything you couldn't.

No export available? Say the edit hasn't been watched.

## Matching a video they give you

Measure it before copying it: `analyze_media` for shot lengths, `find_beats` for how many cuts land on a beat, `view_media` in the middle of each shot for order, framing, colour and text. Write those down as a short style note, show it, and build from the note with their own footage. Take the rhythm and structure, not the other person's clips, music or logo.

## Learning their taste

When they've changed your edit by hand, call `changes_since_last_save` before your next edit. Keep what they did. Write each preference in one line in `editing-style.md` next to their footage ("shots under 1 s", "captions lower"), and tell them you did.
