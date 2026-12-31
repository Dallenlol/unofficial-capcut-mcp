---
name: car-edits
description: Use when editing car, truck or motorcycle footage, or any product shown to music with no talking (watches, sneakers, bikes), including requests for a "sick", cinematic, smooth or beat-synced edit, reel or montage.
---

# Car edits

**First:** use `capcut-editing` for the steps every edit shares.

The camera on the day did the moving. The edit adds rhythm. It feels smooth because cuts land on the beat while something is already moving, not because of transitions.

## Rhythm

- Every cut lands on a beat, or half way between two. Nothing in between.
- Most shots 0.8 to 1.7 s. Heroes 1.5 to 2.5 s. One burst of three or four shots at 0.3 to 0.5 s.
- Start on a bar from `find_beats`. Put the biggest change (panels, the hero) on a bar or the strongest `hits`.

## Order for 15 seconds

1. **Hero:** the whole car, moving, lights on. First frame, no fade up.
2. **Details:** mirror, grille, wheel. A different part every shot.
3. **Pass:** the car sweeps through frame.
4. **Burst:** interior, engine, badge, rear corner, half a beat each.
5. **Hold:** one longer, quieter detail.
6. **Three panels:** three different parts side by side. One panel changes on each beat or half beat, left, middle, right, for about 6 half beats.
7. **Hero again:** a full-frame hero clip runs underneath. The middle panel goes first, so the hero shows through the gap. Two beats later the side panels slide off and it fills the frame.
8. **End** on the best full view, still moving. End with the music, not with a fade to black.

Short of footage? Drop 4 or 6 before repeating a shot.

## Making cuts feel smooth

- Match direction: a car leaving to the right is followed by movement to the right.
- Match shape: a wheel to a round headlight, a grille line to a hood line.
- Cut in the middle of a movement, never after it stops.
- Hold details at a tilt of 3 to 7 degrees, drifting 1 or 2 degrees over the shot. Vary the angle and side from one detail to the next. No spins, whips or bounces.
- Zoom drift is `linear`, up to 6 % over a one-second shot, the same direction for several shots running.
- One accent in the whole edit: a flash as the hero lands (`exposure` jumps up 28 and falls back over 0.3 s).

## Colour

True blacks, quiet sky and greens. The paint is the only loud colour. Start here and adjust to the clip:

```json
{ "basic": { "exposure": -4, "contrast": 10, "highlights": -30, "shadows": 8, "temperature": -6, "clarity": 8 },
  "hsl": { "green": { "saturation": -55, "brightness": -20 }, "yellow": { "saturation": -35 }, "red": { "saturation": 20 } } }
```

Change `red` to the car's colour. Go lighter on dark clips, so tyres and grilles keep their detail.

## Three panels, then the hero (16:9)

For panel `p` (0 left, 1 middle, 2 right), `l` is where the wanted third starts across the source, 0 to 0.67:

```json
[ { "op": "add_clip", "path": "wheel.mp4", "source_in": 2.0, "source_out": 3.4, "at": 7.4, "track": "panel 1", "alias": "p0" },
  { "op": "crop", "ids": ["p0"], "crop": { "left": 0.28, "right": 0.3867 } },
  { "op": "set", "ids": ["p0"], "props": { "x": -0.6667 } } ]
```

- `right` is `1 - l - 1/3`. `x` is `(p - 1) * 2 / 3`. One track per panel. Panels fill the frame with no gaps.
- For the reveal, the hero clip on the main track stays uncropped, with only the side panels above it. Its subject sits in the middle third. Keyframe their `x` from ±0.667 to ±1.36, `ease_in`, over about one beat.

For 9:16, stack the thirds: crop `top` and `bottom`, and move `y`.

## No text

Car reels carry no titles or captions unless the person asks. Music around -3 dB, short fade on the last quarter second.
