# noflex-segments measurements

What the detector's choices rest on. Rules for working on the crate are in [`AGENTS.md`](AGENTS.md); rerun the matching example before changing a hash or a threshold.

## Audio: `evaluate`

```sh
cargo run --release -p noflex-segments --example evaluate -- [--credits] labels.tsv
```

Decodes the head (or, with `--credits`, the tail) of each listed episode, detects each one's segment from all the others through `detect`, and scores the edges. Labels are `path<TAB>start<TAB>end` in seconds into the file (`-12.5` counts back from the end, `end` is the end), or `path<TAB>-` for none.

Person of Interest season 1, 2026-11-14: intros 0 missed, 0 false, start exact, end 0.27–0.83 s early. Chromaprint frames are 124 ms, and a decode starting a few samples differently moves an edge a frame or two. Credits: 1 missed (the pilot's music is its own), start 0.6–1.8 s late.

## Video: `video_credits`

```sh
cargo run --release -p noflex-segments --example video_credits -- [-v] labels.tsv
```

Runs `video` as the server does and scores each edge. Labels give one run of credits per line (`path<TAB>start<TAB>end`, several lines for credits a scene splits), or `path<TAB>-` for none.

### Telling text from a dark scene

A crawl or an end card is thin, sharp strokes on black: almost every lit pixel of a glyph sits on a sharp step, where light in a scene falls on soft-edged surfaces. Edges per lit pixel separates them. On 480×270 greyscale keyframes, as a share of the picture inside any letterbox:

| Frames                                                  | Lit        | Edges per lit pixel                                    |
| ------------------------------------------------------- | ---------- | ------------------------------------------------------ |
| End cards (Person of Interest)                          | 0.01–0.05  | 1.1–1.3                                                |
| Crawl (Spider-Man: Far From Home, HDR10)                | 0.005–0.17 | 0.4–0.6                                                |
| Vanity logos on black                                   | 0.01–0.10  | 0.3–0.7                                                |
| Scenes lit under 0.2, last 12 minutes of seven episodes | 0.03–0.2   | most under 0.23; nine lone frames of screens 0.26–0.87 |

Hence the thresholds: text is lit at most 0.2 (`MAX_TEXT_LIT`) with at least 0.25 edges per lit pixel (`MIN_TEXT_EDGES`), and black is lit at most 0.003 (`BLACK`). The lone dark screens that pass are what the run rules are for: credits run to within 20 s of the end (`END_SLACK_MS`), and each run before the last is at least 15 s (`MIN_CREDITS_MS`) with no more than 5 minutes of scene after it (`MAX_SCENE_MS`).

### Placing edges

Keyframes alone put an edge anywhere in a GOP: Person of Interest's are up to 20 s apart, and one episode's first keyframe in its run was a dark screen 10 s before its credits. So each run's start is placed on 4 fps frames from the picture keyframe before it to its second keyframe, at the last turn into credits; its end, from its last keyframe to the picture after it, at the last turn out, so a logo animating in at the end of a crawl doesn't end it.

A file costs under 4 s: the window's keyframes and 6–40 s of dense frames. Decoding every frame of a 4K AV1 window instead costs 68 CPU-seconds per minute of video.

### Results, 2026-11-21

Labels are the frame the picture goes black, from per-frame luma. Seven Person of Interest season 1 episodes, one of them (e04) cut off 5 minutes before its end, and Spider-Man: Far From Home in 4K AV1 HDR10, whose crawl is split from its closing cards by a post-credits scene. Edges in seconds from the label:

| File                                | Found                | Start                  | End                              |
| ----------------------------------- | -------------------- | ---------------------- | -------------------------------- |
| e01 (the pilot, which audio misses) | 43:31.5 to the end   | −0.10                  | exact                            |
| e02 (fades out over 1.6 s)          | 43:23.1 to the end   | −0.57, inside the fade | exact                            |
| e03, e11, e12, e23                  | to the end           | −0.08 to +0.10         | exact                            |
| e04 (cut off)                       | nothing              |                        |                                  |
| Spider-Man, crawl                   | 1:59:22.4–2:07:16.8  | +0.09                  | exact, at the post-credits scene |
| Spider-Man, closing cards           | 2:08:55.4 to the end | −0.01                  | exact                            |

Spider-Man's designed credits over artwork (about 1:55:30–1:57:30, before the mid-credits scene) aren't text on black and aren't found. Credits over a show's last scene are audio's to find.

## Choosing an audio fingerprint

Measured at `bf5878c`, where `evaluate` runs every hash through the same consensus; check it out to rerun the comparison, as `audiofp` and its landmark hashes are gone since.

Person of Interest season 1, 2026-11-14: AV1 with 5.1 Opus, untitled chapters. Every episode but the pilot opens on the same title sequence, 0:00–0:51.1 counting 2 s of black and silence before it, with its narration re-timed by up to 1.7 s between episodes; every episode ends on ~24 s of credits on black and three logos. Labels come from subtitles and frame luminance. Seven episodes (e01–e04, e11, e12, e23), each compared with the other six.

Intro edge error in seconds (the pilot has none, and no hash claimed one):

| Hash                              | Start                                                     | End                       | Fingerprint, 12 min |
| --------------------------------- | --------------------------------------------------------- | ------------------------- | ------------------- |
| Chromaprint (`rusty-chromaprint`) | 0.00                                                      | −0.09 to −0.71            | 23 KB               |
| Panako (`audiofp`)                | +2.06 to +4.02                                            | −0.19 to −0.60, and −4.22 | ~600 KB             |
| Wang (`audiofp`)                  | +2.06 to +3.92                                            | −0.30 to −4.64            | ~650 KB             |
| Haitsma–Kalker (`audiofp`)        | found only 0:06–0:25 of the sequence between two episodes |                           | 225 KB              |

Credits start error, five episodes (every hash misses the pilot, whose music is its own):

| Hash        | Start          |
| ----------- | -------------- |
| Chromaprint | +0.62 to +1.75 |
| Panako      | +2.71 to +3.94 |
| Wang        | +2.71 to +3.94 |

Why:

- **Haitsma–Kalker loses on mixes.** Its bits are signs of band-energy differences, so narration over an identical music bed flips them: 3–11 bit errors a second through the intro, with no bit-exact frames for most of it. Chromaprint's chroma follows the music: 1.6–4.8.
- **Landmarks miss quiet edges.** Panako and Wang hash spectral peaks, and a sequence's first seconds, a fade into credits, or a soft passage have few, so they start late and sometimes stop early. Where peaks are dense they place an edge within 20 ms, which is why Panako's best intro ends are the tightest.
- **Chromaprint's 0.00 starts are the leading silence matching itself.** A match starting within a few seconds of the file's start, with only silence before it, starts the intro at 0 whatever the hash.
- **Landmarks are nearly free of chance matches.** Unrelated audio shares ~0 landmarks a second, against Chromaprint's ~13 bit errors in 32, so landmarks would separate a weak match more cleanly. No weak match has needed it.
- **Only Panako survives a speed change** (a 25 fps PAL release beside a 23.976 one plays 4% fast), and only with a matcher that searches the time ratio, which none here did.

Chromaprint wins: the best start on every edge measured, ends within 0.71 s, and a twenty-fifth of the storage.
