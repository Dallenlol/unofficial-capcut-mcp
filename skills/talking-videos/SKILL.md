---
name: talking-videos
description: Use when editing someone talking to camera, an interview, podcast clip, testimonial or explainer into a reel, short or TikTok, including requests for captions, jump cuts, tighter pacing or removing pauses and ums.
---

# Talking videos

**First:** use `capcut-editing` for the steps every edit shares.

People stay for the next sentence. Take out everything between sentences, show what is being talked about, and never cut the speaker off.

## Pick the words first

1. `transcribe` the clip and write out what it says.
2. Open on the oddest or strongest line, said within the first four to six words. Drop greetings, dates and "so today we're".
3. Keep one idea. Cut repeats, false starts and side stories. Never join two half sentences into something the person didn't say.
4. End on the payoff or a short punchline. A sign-off loses people.

## Cut on speech

- Start each piece 0.05 to 0.1 s before its first word and end it 0.1 to 0.25 s after the last. Word times from `transcribe` can be a little early at the end of a word, so leave the tail.
- Leave 0.15 to 0.3 s between sentences. Keep a longer pause only when it is the joke or the feeling.
- Hide each jump: cut to a picture of the thing, or change size between the two pieces, 1.0 then 1.12 to 1.2, held still. Two cuts at the same size look like a mistake.
- No slow push on every piece. Keep one for the most serious line.

## Cutaways

When they name a thing, show it. Put the cutaway on a second track over the voice, from the word that names it, 1 to 2.5 s, and let its action finish. Go back to the face for feelings and the punchline. The first and last thing on screen is a person or the result, not a filler shot. Only use a cutaway that shows the thing being said.

## Captions

- Two to five words at a time, `add_captions` with the word times, gone when the phrase is.
- One size, one place: about two thirds of the way down in 9:16, never over the mouth.
- White, bold, with a dark box or shadow on bright pictures. One coloured word per line at most.
- Fix names and numbers by hand. Read every line against the voice.

## Sound

Voice first. Music about 20 dB under it (start at `volume_db` -20 with the voice at 0), instrumental, up only in the gaps at the start or end. Put a 0.02 to 0.05 s fade on each side of a cut that clicks.
