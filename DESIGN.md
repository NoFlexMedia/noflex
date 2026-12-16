# Design

NoFlex has one design language across the web client, the app (phones, tablets, foldables, desktops), the TV app, the Cast receiver and the site. This file is the bar for new UI: the big ideas first, then the moments that carry them. Where clients differ, the web client is the reference.

## Principles

### One product, everywhere

- **Every client is the same product.** Destinations, terms, structure, and the moments below carry across clients. A viewer moving from the TV to their phone should find the same app, adapted to the room and the input, not a different idea of it.
- **Match the feel, not the pixels.** A client gets as close as is practical. Where a platform has an easy, native way to the same effect, take it rather than rebuilding the web's by hand.
- **Diverge only for what's native or what doesn't translate.** Keep a platform's own UX where its people expect it: Android's predictive back and picture-in-picture window, the Material ripple, iOS's swipe back and system PiP, and Google's own Cast button. Drop or reshape what would be strange or impractical there: hover means nothing on a phone, a pointer means nothing on a TV (focus does the job), and a TV's old engines can't hold rich motion. Native touches sit on top of our tokens and components; they never swap them for a stock Material or Cupertino look.

### Artwork leads, chrome stays quiet

- **Dark only, one accent.** Posters, backdrops and video carry the colour; the interface around them is near-black and quiet. The accent (lime) marks the primary action and what's selected, and little else.
- **Tint from the artwork, nothing invented.** A page takes its ambient tint from its title's artwork (`--ambient`), so colour always comes from the content.
- **Clean.** Every element earns its place: few borders, no decorative bars, no ornament for its own sake. Hierarchy comes from type, spacing and the artwork.
- **An episode is its season's poster.** Listed among other titles (search, a grid, a rail, a collection), an episode shows its season's poster, or its show's where the season has none, never a frame from the episode. Its 16:9 still belongs to Continue watching, and to where the episode sits among its own season (the season's episodes, its own page, the player), since there the still is what tells one from the next. The server lends the poster (`Work.images`), so every client draws the same card.
- **Away from its show, an episode or a season leads with the show.** Among other titles, the card's title is the show's and its line is its own ("S2 · E3 · Low Water", "Season 2"), as Recently added lists a show's new season, and a lone new episode, beside new titles.

### Not generic

NoFlex must never look like a template or something generated. Avoid:

- Gradient text, purple-to-blue gradients, glassmorphism stacked on glassmorphism, glowing orbs and blobs, decorative noise or hatching.
- Sparkles, "magic" and "AI" flourishes; emoji standing in for icons.
- Cards inside cards, grids of identical feature tiles, everything centred, everything rounded to the same pill.
- Filler copy. Words are plain, specific and short, in sentence case, with real punctuation (’ · – …). Say what happened and what to do next; never cheerlead.

### Everything answers

- **Controls respond the moment they're touched.** A press sinks, a hover lifts, an indicator springs into place, a poster carries into the page it opens, a skip shows how far it went. A viewer should never wonder whether an input landed.
- **Rich micro-interactions, all of them purposeful.** Each one shows where something came from, where it went, or that an input landed. None of them makes the viewer wait.

### Motion is quick and purposeful

- **Ease out by default; spring for physical response** (a press, a toast arriving, the seek bubble). Durations, easings, the rollout's step and the rise are shared tokens, never local values.
- **Honour reduced motion everywhere.** What rolls in is simply there; what grows simply appears.
- **The TV moves less.** Old TV engines can't hold the frame rate, so rich motion there is gated (`richMotion()`) and nothing animates for decoration. Loading still shows it's alive, cheaply: skeletons breathe in alpha (`SkeletonPulse`) rather than shimmer, since a moving gradient is another full layer for a fill-bound GPU, and the spinner turns (`Spinner`); both hold still without `richMotion()`.

### Loading rarely looks like loading

- Paint from cache first, and preload on intent (a hover, a focus).
- Delay progress indicators so instant work shows none.
- Hold the content's shape with skeletons drawn in the real layout's geometry (posters as posters, rails as rails), never a bare slab or one shape for every page.
- Let artwork resolve in from a placeholder rather than pop.
- A spinner is for something underway rather than arriving: a busy button, a channel starting, buffering, the next page of a list.

### Every state is designed

- Empty and failed states say what happened and offer the next step.
- Failures the viewer caused surface as toasts; status the server knows is pushed live, never left stale.
- A confirmation that destroys or forgets something starts on the safe choice.

## Tokens

`web/src/app.css` is canonical. Every other client ports it rather than inventing values, and a value changes in `web/` first.

| Client | Tokens |
| --- | --- |
| Web | `web/src/app.css` |
| App | `flutter/lib/theme.dart`, motion in `NfMotion` |
| TV | `sveltetv/src/theme.ts`, including the motion tokens |
| Cast receiver | `cast/receiver/v1/receiver.css`, in `vh` |
| Site | `site/src/app.css`, with the same shared classes |

- **Type is Inter**, scaled up for ten feet on the TV.
- **Icons are Phosphor.** Simple Icons fills in brand marks Phosphor lacks, only to name a viewer's own devices and browsers. Brand marks are solid and single-colour: Phosphor's `fill` weight for its own logos beside them, an outline for anything generic. A wordmark (Samsung, LG) is unreadable at icon size, so show a plain icon and the name. Builds for Apple platforms draw no Apple mark, Safari's included, as App Review rejects them.
- **Studio and network logos keep their own colours** on a tile that contrasts with them, picked by the tone the server measures from each image (`DiscoverImage.tone`): light marks on the dark surface, dark and colourful ones on `--logo-light`, mixed or unmeasured ones on `--logo-mid`. Every tile shares its size, padding and radius, and hover, press and focus work on each fill. Streaming services' app icons bring their own background, so they aren't measured.
- **Motion tokens:** `--ease-out` for nearly everything, `--ease-spring` for moments of physical response, the `--t-*` durations, and the rollout's `--stagger-step` (28 ms), `--stagger-cap` (14) and `--rise`.

## Chips and badges

A chip is a short label in a capsule: where a request or report is, a fact about a title, a filter. A badge is a count. Every client draws both through one component, and nothing else draws them:

| Client | Chip | Count badge | Status chip |
| --- | --- | --- | --- |
| Web | `components/ui/Chip.svelte` | `components/ui/Badge.svelte` | `components/ui/StatusChip.svelte` |
| App | `NfChip` in `widgets/nf_chip.dart` | `NfBadge`, beside it | `NfStatusChip`, beside it |
| TV | `components/Chip.svelte` | `components/Badge.svelte` | `components/StatusChip.svelte` |

### Kinds

- **Status chips** say where a request or a problem report is. The words, tone and icon come from one table, `lib/ts/status.ts`, which the app ports (`utils/status_chip.dart`), and `lib/status-cases.json` holds them both to it. A compact chip shows the short label ("Pending"), a regular one the full label ("Pending approval"); a download reads "Downloading 40%", or "40%" beside its icon where it's compact so a narrow card never cuts the number, and fills a thin meter along the chip's foot.
- **Tag chips** state a fact: a genre or tag, "In library", "From your Watchlist", a capability. Filled, or outlined for a quieter fact beside a filled one.
- **Filter chips** are controls. A selectable one is outlined at rest and takes the accent's soft fill while it applies; a removable one ends in an ✕ and removes itself when pressed, so its accessible name is "Remove …".
- **Technical marks** (4K, HDR10, Dolby Atmos, a codec) are square-cornered (`--r-xs`) and outlined, the one chip that isn't a capsule: a row of them reads as specs, not buttons.
- **Count badges** count what waits on the viewer, in the accent with accent ink: the bell's unread, open reports, filters in use. A total beside a label (a tab's libraries or channels) is **quiet**: `--surface-3` with `--text-2` ink. Both are tabular figures, at least as wide as they are tall, so one digit is a circle; 99 and up read "99+", and the host names what's counted for assistive tech ("3 unread"). A number that's a fact about a picture (a burst's frames) is a solid tag chip with its icon, not a badge.
- **Why it matched** isn't a chip: a search result found only by meaning says *Meaning match* in the accent, as text on the card's caption (its own line on the web and TV, ahead of the year in the app), so it reads as a reason, not a label on the poster.

### Tones

From the existing colour tokens; nothing else colours a chip.

| Tone | Fill | Ink | For |
| --- | --- | --- | --- |
| neutral | `--surface-2` | `--text-2` | facts, cancelled |
| progress | `--accent-soft` | `--accent` | under way: approved, searching, queued, downloading |
| success | `--success-soft` | `--success` | available, resolved |
| warning | `--warning-soft` | `--warning` | waiting on someone: pending, unreleased, an open report |
| danger | `--danger-soft` | `--danger` | failed, rejected |

Over artwork a chip is **solid**: the scrim (`--bg` at 78%, blurred where the client can) with `--text` ink, and only the icon keeps the tone. On the TV a chip inside a focused, white row turns **on light**: `--light-ink` at 10% with `--light-ink` ink.

### Sizes

Two sizes in every client. **Compact** is for cards, rows and lists; **regular** is for title pages, sheets and filter bars. Height is the line height plus the block inset on each side, never a fixed height or width. The inset runs from the chip's edge to its content with the border inside it, so an outlined chip is the size of a filled one.

| Client | Size | Type | Line | Inset (block × inline) | Height | Icon | Gap |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Web | compact | 0.72rem / 600 | 16 | 4 × 9 | 24 | 12 | 5 |
| Web | regular | 0.8rem / 600 | 18 | 6 × 11 | 30 | 14 | 6 |
| App | compact | 11.5 / 600 | 16 | 4 × 9 | 24 | 12 | 5 |
| App | regular | 13 / 600 | 18 | 7 × 11 | 32 | 14 | 6 |
| TV | compact | 20 / 600 | 24 | 4 × 14 | 32 | 20 | 8 |
| TV | regular | 24 / 600 | 28 | 5 × 16 | 38 | 24 | 10 |

Count badges are 18 tall on the web and in the app (type 0.66rem/10.5, weight 750, line 14, inset 2 × 5) and 30 on the TV (20/700, line 24, inset 3 × 8). TV sizes are in its design space (`SCREEN` in `sveltetv/src/theme.ts`, fitted to the panel), where they sit beside `type.caption`.

### Construction

- **Padding is symmetric by construction**: one inline padding token on both sides, the width from the content. Nothing reserves room: an icon, a trailing ✕ and the gap before each are there only when they are, and the meter is drawn over the foot without taking space. No `width`, `min-width` or fixed slot on a chip (a badge's minimum is its height).
- **One line, never wrapping.** A label too long for its row ends in an ellipsis; the full label stays the accessible name (and the web's tooltip), so nothing is lost to a screen reader.
- **Icons** lead the label, at the size's icon size and gap, in the tone's ink (on a solid chip too).
- **States.** Only filter chips (and a chip that is a link) respond. Hover strengthens the outline and the ink; a press sinks to `--press-small` on the spring; keyboard focus draws the `--focus` ring outside the chip, as an outline that takes no space. On the TV, focus fills the chip white with `--light-ink` ink, unscaled, so a row of chips never shifts.

## Voice input

Where the platform recognises speech, every free-text field the viewer might rather say than type takes dictation: search, Sonic Sage's description, the mix builder's search, names and the words in a smart playlist's rules. Where it can't (Firefox has no speech recognition; Linux and, for now, Windows in the app), nothing about it shows. Passwords and numbers never take it.

- **A microphone at the field's end**, an icon button inside the field's edge, quiet until hovered. A press listens for one phrase; pressing again (it's a stop now) ends it and keeps the words, as does a pause; where a cancel shows beside it, it puts back what the field said before.
- **Listening is the accent**: the button fills with it, and a ring behind it swells with the voice's level and breathes while it's quiet. Under reduced motion the ring holds still.
- **Words land as they're heard**, after whatever was typed, so the viewer sees it working; a finished phrase acts where acting is the point (Sonic Sage plays it; a search just searches).
- Failures say what to fix ("Microphone access is off for this site.") as a toast; silence and a stop aren't failures.

| Client | Built by |
| --- | --- |
| Web | `components/ui/VoiceButton.svelte` over `lib/speech.svelte.ts`, in a `.with-voice` field; `tests/voice.test.mjs` fails on dictation anywhere else, or a field in Music or search without it |
| App | `VoiceInputButton` in `widgets/voice_input.dart`, through `NfField(voice: true)`; `test/voice_input_test.dart` holds Music's and Search's fields to it |
| TV | `components/keyboard/VoiceButton.svelte` over `lib/speech.svelte.ts`: a round, focusable microphone beside the field (and in every `KeyboardSheet`). Back drops a phrase wherever focus is, and the remote's search or microphone key dictates into the field being typed in. Android only: webOS and Samsung offer a web app no recogniser to start; `keyboard/voice.test.ts` fails on dictation anywhere else, or a free-text field without it |

## Sharing with people

Playlists and albums are shared with people on the server, and the person is picked the same way everywhere.

- **The server lists its accounts only to administrators and to someone an administrator allows** (Administration → Users → Role & library access, "Can see other people's names when sharing"; administrators always can). Such a viewer finds anyone by name: a search field (taking dictation) over a list of matching people as they type, each with their picture, name and username where it differs, most likely first; a tap adds them, and Enter adds the one person a search found.
- **Anyone else names a person by their exact username**, which they have to know, with a button to add them. A name nobody goes by says so; nothing else about the server's accounts shows.
- What they may do (Can listen or Can edit, Can view or Can add) sits beside the field, and who has it already is never offered.

| Client | Built by |
| --- | --- |
| Web | `components/PeoplePicker.svelte`, in the playlist's and the album's share sheets; `tests/sharing.test.mjs` fails on the directory read anywhere else |
| App | `PeoplePicker` in `widgets/people_picker.dart`; `test/people_picker_test.dart` fails on the directory read anywhere else |
| TV | A playlist's Share sheet: "Someone else…" opens everyone as a list, with "Search by name…" at its top, for a viewer allowed it, else asks for the exact username. The TV doesn't share albums |

## Moments

The signature interactions every client has. Each names the pieces that build it, so a change lands in all of them.

### Opening

Starting the app is one continuous shot of the mark. The launcher's splash, the page's first paint and the first frame all draw it at the same size and place, so nothing blinks between them. A start that takes a beat sets the wordmark beside it, and one that keeps waiting says which server it's reaching. When the first screen is ready, the mark flies to where that screen draws its own (the navigation's corner, or above who's watching) while the screen comes up behind it, and the profiles rise into place after it lands. A quick start flies straight from the centre; nobody waits on the opening.

| Client | Built by |
| --- | --- |
| TV | `components/Opening.svelte` and `lib/opening.svelte.ts`; the page's splash in `public/styles.css`; the Android host's launch window (`res/drawable/splash.xml`, `MainActivity.splash()`) |

### Theater dim

Playback starts and ends in the dark, like a cinema's lights. Going in, the page dims to black before the picture fades up into it; leaving, the picture fades to black before the page comes back. Moving to the next episode keeps the lights down. Moving between the full player and the mini player keeps the quick fade the picture flies through, without a dim.

| Client | Built by |
| --- | --- |
| Web | `theater` in `Player.svelte`; stop only through the player's `close()` |
| App | `FullWindowRoute(theater:)`, `lightsUp` |
| TV | `theater` in `theme.ts`, `player.veiled` |

### Poster morph

A poster flies between its card and the title page it opens, both ways: Home → title and back, and from every grid, rail and search result. It carries the image the card already shows, so nothing reloads mid-flight, and lands on the other side's poster. With nowhere to land it fades in place. Both ends hide their own poster while it flies, so what moves is the poster itself and never a copy over it. Nothing heavy draws under a flight, so it never stutters into a jump.

| Client | Built by |
| --- | --- |
| Web | view transitions; `lib/transition.ts` hands out names, `data-morph` marks what may morph |
| App | `PosterHero`, tagged per card |
| TV | `lib/posterFlight.svelte.ts`, set up in `App.svelte` |

### Rollout

When a screen of posters first appears (a rail, a grid, a season's episodes, a title's chapters), its items roll out: each fades up a short rise, one stagger step after the one before, capped so a long list doesn't keep the viewer waiting. Items a lazy list builds later by scrolling just appear. New content (another season) rolls out again. A card a poster is flying back to is already settled, so the poster lands on something solid.

| Client | Built by |
| --- | --- |
| Web | `.stagger` on the container, `style:--i` on each item |
| App | `Rollout` and `RolloutItem` |
| TV | `createRollout` in `lib/rollout.ts` |

### Press, hover and focus

- A press sinks on a spring and springs back on release; a scroll taking over the gesture lifts it again.
- **A card sinks and lifts its face, never what's hit.** The element taking the press stays put and an inner face moves (`.hit` and `.frame` in a work card, `.face` in a choice), so a release near the edge still lands and a hover at the bottom edge doesn't flicker.
- On the web a hover lifts a card and reveals its menu (also a right click); on touch a long press opens that menu as a bottom sheet; on a TV focus lifts it, casting a soft shadow, and holding OK opens it.
- An episode in a season's list opens the same menu from a ⋮ beside its title, shown at every width and on touch, since a row gives no hint that it can be held.
- On the TV, **white means focused and nothing else**; the primary action rests in the accent.
- Tabs and segmented controls move one indicator that springs to the new choice.

### The player

- **Controls fade in and out quickly** and get out of the way: they hide on their own while playing, and touching a control keeps them up.
- **The transport is round, icon-only buttons**, bare until hovered or focused: play, the skips and the time on the left, the picture's options (chapters, audio, subtitles, settings) on the right, play the largest. On the TV the focused button turns white and names itself beneath; the others stay unlabelled.
- **The picture's options open as a small menu over their button**, not a sheet, so switching subtitles, audio or quality is quick and the picture stays in view. Quality, speed and skip step are pages of Settings, opened in place: Right opens one, Left comes back.
- **Touch drives the player from the middle.** A tap shows or hides the controls rather than pausing; a second tap on one half skips, and each further tap adds another step.
- **The seek bubble** shows how far a run of skips has gone (below).
- **Every client says when a title would end**: "Ends at 9:33 PM" beside the player's time, counted from the playhead (or the scrub head) at the playing speed, and beside the runtime on a film's or episode's page, counted from where the viewer left off. It follows the device's 12- or 24-hour clock, and keeps moving while paused. The wording is `endsAt` in `$format`.
- **A held seek key starts fine and speeds up**: a press moves by the viewer's step, a hold moves on a steady tick whose step grows the longer it's held (`HELD_SEEK_STAGES` in `$player`), so a few seconds land a few minutes away and only a long hold crosses a film, whatever the remote's repeat rate.
- **A phone held upright gets a page, not a picture**: the picture at the top, its details and tabs (episodes, chapters, cast, more like this) scrolling beneath. Turned sideways, it's the full-screen player.
- **Leaving keeps it playing small.** The mini player is a floating card that stays wherever it's let go, holds its nearest corner, and snaps flush to an edge it's dropped near, and closes when thrown off one. A first tap reveals the controls: play or pause at the top left, close at the top right, and expand in the centre. With controls up, a tap on the rest of the card still expands it.
- **What isn't reached for mid-film sits in Settings** (quality, speed, the blurred background, playback info), keeping the transport to what's used while watching.
- **Skip intro and Up next float outside the controls**, so they show while the controls are hidden and one press takes them.
- **Subtitles sit in the picture**, not in the letterbox, and lift clear of the controls while they show.
- **Subtitle timing is a page of the subtitles menu**: its last row, shown while a track is on, reads `In sync` or the shift (`0.4 s later`, `1.5 s earlier`). The page has Earlier and Later, which step by 0.1 s and repeat while held, the shift between them, and Reset. Later means the words come later. A keyboard nudges it with G (earlier) and H (later), naming the new shift briefly over the picture. The shift belongs to the viewer and that track of that file, so it follows them to every device and every rewatch; the wording and step are `subtitleTiming` and `SUBTITLE_STEP_MS` in `$player`.
- **Dialogue boost is a switch at the foot of the audio menu**, and the same switch in the viewer's playback settings: one preference, on every device, until they turn it off. It lifts speech above music and effects and evens out loud scenes. Where the device can't shape sound itself, the server does, and switching restarts the stream where it was, as changing the audio track does.
- **The bars are never dead black**: the area the picture leaves is filled with its blurred artwork.

### Seek bubble

A skip by the viewer's step (N) grows the playhead dot into a pill showing the run's signed total, so a viewer always sees how far they've gone. With N = 5, back, back, back, forward, forward, forward, forward, back reads −5, −10, −15, −10, −5, 0, +5, 0.

- Each skip adds ±N, counted as pressed even where the seek stops at either end. Zero reads `0`; a minute or more reads `+1:30`.
- It springs out of the dot, follows the playhead within the rail, and widens with its label. 1.2 s after the last skip the label fades, the pill shrinks back into the dot, and the run ends.
- Only the viewer's own skips count: the skip buttons, arrow keys and D-pad, and double taps. Scrubbing, chapters, Skip intro, picture-in-picture buttons and seeks sent from another device never do.
- A skip brings the controls up, and they stay while the bubble shows.

| Client | Built by |
| --- | --- |
| Web | `skip()` in `Player.svelte`, the run and phases from `createSeekBubble` in `$player` |
| App | `PlayerController.skipByStep`, `seek_run.dart`, `_Playhead` |
| TV | `Timeline.svelte`, the run and phases from `createSeekBubble` in `$player` |
| Cast receiver | its own copy of the run in `receiver.js` |

### Browsing a long list

A library's grid and a category's Browse All are where a viewer looks for one title among thousands, so they keep the viewer's order and reach anywhere in it at once.

- **Each place remembers its order.** Picking a sort saves it to the account, and that library or category opens in it on every device: the preference `browse.sort.library.<id>` or `browse.sort.category.<CATEGORY>`, whose value is the `SortOrder` name. A link that names an order (a rail's See all) opens in it without saving it.
- **An order with sections is one continuous list.** For an order `workSections` divides (titles by letter, years and release dates by decade), the grid holds every title's place from the start, a section's count each, and loads a section's titles from its `after` cursor as it nears the screen, placeholders standing in until they arrive. The scrollbar spans the whole library, and scrolling up from a jump shows what comes before.
- **The jump rail runs down the grid's right edge**, listing the list's sections in its order (`#`, `A` … `Z`, `…`; `2020s` … `No year`) and leaving out the ones it has nothing in. The section at the top of the grid is lit as it scrolls. A click or tap jumps to its first title; pressing and dragging scrubs, with a bubble beside the pointer naming the section under it and the grid following. More labels than fit fold into dots between the ones kept. On a phone the rail is a thumb's width, ticks a haptic per section while scrubbing, and shows its bubble left of the thumb. On the web, typing a letter while the grid has focus jumps to it.
- **On the TV the rail is a column at the grid's right edge.** Right from the last column enters it at the section in view, Up and Down step between sections with the grid following, and OK or Left goes back into the grid at that section's first title. The order is a button above the grid that opens a sheet of orders.
- Orders without sections (recently added, shuffle) are a plain list with no rail.

| Client | Built by |
| --- | --- |
| Web | `SectionedGrid.svelte` and `JumpRail.svelte`, loading through `SectionedListing` in `$lib/workSections.svelte.ts` |
| App | `work_sections.dart` and `jump_rail.dart` in `features/browse/`, chosen by `WorkBrowser` |
| TV | `BrowseGrid.svelte` with `$lib/sections.ts`, `JumpRail.svelte`, and the order in `pages/WorkBrowser.svelte` |

### Music

Music is a listening room, not a shelf of films: square art, the queue always one step away, and playback that never stops for navigation.

- **Music is one destination** with its own tabs: Home (mixes, radios, recently played and added), Artists, Albums, Tracks, Browse, Playlists. Album art is square everywhere; an artist is a circle. Albums filter by release type (albums, EPs and singles, live, compilations); in the app Artists, Albums and Tracks can also show only favorites or what hasn't been played yet. A Downloaded filter beside the tabs shows only what's on the device, and with the server away that's all Music shows, searchable as ever. A station asked for then is made on the device from the downloads (the seed's artists first, then its decade, then the rest, shuffled), titled "· Downloads" so it never passes for the server's; the downloaded view offers a Downloads radio of everything.
- **Browse** lists the genres, moods, styles, decades and record labels the library's albums carry, each with how many albums, most common first (decades newest first); what has nothing is left out. A value opens its albums, with its radio as the primary action ("Ambient radio", "1990s radio", "Warp Records radio"). An album page's label opens that label's albums.
- **Home's Radio** offers library radio, deep cuts (the less-heard tracks of the artists the listener loves), random albums (whole albums back to back), time travel, and stations by genre, mood, style and decade, then Sonic Adventure (a journey between two tracks) and Sonic Sage (a description played).
- **Your listening** is the listener's own: a period (week, month, year, all time), time listened and listens, a bar of time listened per day (per week over a year, per month past one, so the chart never holds hundreds of slivers), then their top artists, albums, tracks and genres, each a press from playing again (a genre starts its radio). It opens from Music's Home and from Account → History; on the TV the period is a row of buttons and the tops are rails and rows.
- **The mix builder** blends picked artists, albums and tracks (chips with their art, round for an artist, each removable) into a station of them and what sounds like them. Seeds come from its own search or Add to mix in the shared menu, and stay while the builder is closed. Preview lists the station's first tracks, and Play plays exactly that; it's then kept like any station (Pick up where you left off, or downloaded for hours). Keep it to holds the blend to one mood, genre, style or decade the library's tracks carry (the kind, then its value); it's part of what a preview is of. Opened from Music's Home beside Sonic Adventure. An album page ends with More like this, an artist page with Similar artists.
- **An album page** leads with its art and the art-tinted ambient, then title, the album artist (a link), year, type when it isn't an album (EP, Single, Live, Compilation), and the format as a badge (`FLAC 24/96`, `Lossless`, `MP3 320`). Play and Shuffle are the primary actions. Tracks list by disc, under a "Disc 2" heading only when there's more than one: number, title, featured artists in the secondary tone, and duration; the playing track shows a live equalizer glyph in place of its number. Its description sits under the head, three lines and "More" for the rest (on the TV, a focusable block that opens the whole text); the label and catalogue number follow the tracks. Other versions (its other editions: an original, its deluxe, a remaster) is a rail of their cards before More like this.
- **Quoted text is credited where it shows.** A biography or description quoted from elsewhere (`Work.overviewSource`, such as Wikipedia's under CC BY-SA) ends with one quiet line under it, in `--text-3` at caption size: "From Wikipedia · CC BY-SA 4.0", the source's name linking its page and the license its terms. Lyrics found online end the same way: "Lyrics from LRCLIB" (`Lyrics.credit`). On the TV, where nothing is followed, the line is text in the full-text view and under the lyrics. Each client draws it with one component (web `SourceCredit`, the app's `SourceCredit`, the TV's `SourceCredit`).
- **An artist page** has a circular portrait over the ambient, Play and Radio, the biography (clamped as an album's description is), then Top tracks (five, expandable), albums grouped by type (Albums, EPs and singles, Live, Compilations), Appears on, and Similar artists. A release's editions (albums sharing a MusicBrainz release group, or the artist and the title less an edition suffix like "(Deluxe Edition)") show once: the earliest stands for them (the shorter title on a tie), its line ending "3 versions", and its page lists the rest; the release count counts them once.
- **Every track, album and artist has the same menu** (right click, long press, or OK held on the TV): Play next, Add to queue, Start radio, Add to mix, Add to playlist, Go to album, Go to artist, Download, and Rate. A track's adds Don't play this (Play this again once it's hidden). On the web and in the app an administrator's menu ends with Edit details…, the manage sheet every title has, where an album also edits its release (type, artist, label, catalogue number) and a track its artists, each a row with its credit (main or featured); what's saved is locked against rescans as other edits are.
- **Don't play this** hides a track from everything picked for the listener: radios, mixes, shuffles, the guest DJ, Sonic Adventure and Sage, and autoplay never choose it, and a straight play-through of its album or playlist (next and previous too) passes over it, unless the listener started on it or picks it in the queue. It still lists where it is, dimmed: its row's title and lines drop to `--text-3`, its art to half opacity, and an eye-slash glyph sits before its length (named "Hidden from autoplay" for assistive tech and the web's tooltip); a queue row of it is dimmed the same. It plays as any track when picked. Now playing offers the toggle among its tools (on the TV, in More), and Settings → Playback → Music lists hidden tracks, latest first, each with Play this again. The dimmed row is the shared track row's (web `TrackList`, the app's track tile, the TV's track row), never a screen's own.
- **Playing music never takes the screen away.** The mini player is a bar docked above the navigation (the phone bar, or the bottom of the sidebar's column), never the floating video card: art, title and artist, play or pause, next, and a slim strip of the track's waveform along one edge that fills as it plays (the top on web, the foot in the app, where a drag scrubs). A tap opens Now playing; a swipe up does too. On the TV, where nothing floats over a page to be pressed, it sits beside the clock to be looked at, and the navigation's first entry (the cover with the live bars) opens Now playing.
- **Now playing** is the art large over its blurred, tinted copy. Beneath it are title, artist (a link) and album; the waveform seek bar with elapsed and remaining time; and shuffle, previous, play, next and repeat, play the largest. In the app, five stars under the artist rate the track in place. Below sit Lyrics, Queue, Similar (tracks that sound like this one; one picked plays them all from there), Devices (Connect and Cast, each taking the whole queue), Sleep, Autoplay and Guest DJ (Radio for a station), and the output line. On the TV, where the row holds only icons, More gathers the track's menu, Similar tracks, Save queue as playlist and Play on another device, which hands the queue over and stops the TV. Wide windows put the queue or lyrics in a pane beside the art rather than over it.
- **The seek bar is the track's waveform** (`WaveformBar` on every client): its peaks a faint outline around the denser RMS body, mirrored about the middle; played in the accent, read ahead in a soft white, the rest fainter still. Until the server has read the file (or where it can't) it's a plain bar that works the same, and the waveform grows out of it left to right when it arrives; with reduced motion it's simply there. A hover shows the time under the pointer; a drag scrubs with the time in a white bubble (and a light tick under the finger on phones), and letting go seeks. It's asked for only where it's drawn, the playing track, and kept with a download so it draws offline too.
- **The output line says what's really playing**, in the secondary tone: `FLAC 24/96 · bit-perfect`, `Opus 160 · from FLAC`, `Sweet fade` while one plays, and the leveling gain when it's on (`−4.2 dB`). It names the device when the music is elsewhere.
- **The queue** shows what played above a quiet divider and what's next below it. Tracks the listener added sit under a "Playing next" heading, then the rest under "From <source>"; what the guest DJ or autoplay added carries a quiet chip saying so. Rows drag to reorder and swipe (or use the menu) to remove, and Clear is an action of the section: the source's Clear reaches its end, past what's loaded, and keeps Playing next. Save as playlist keeps the whole queue, in order, as a new playlist named after its source.
- **The sleep timer** pauses after 15, 30, 45 or 60 minutes, or at the end of the playing track, fading out over the last ten seconds; time paused doesn't count. While it runs, its button on Now playing reads what's left ("12:04", "End of track") in the accent; on the TV it's beside "Now playing" too ("Sleep 12:04"). Books keep their own, longer timer.
- **Playlists can be shared** with people on the server, each to listen or to edit. The owner's Share (on the playlist's page and in its menu) lists who has it, each with Can listen or Can edit and a remove, and adds a person from the people they've shared with before, which on the TV is a list of tiles, or as [Sharing with people](#sharing-with-people) says. Editors add, remove and reorder; only the owner renames, deletes, edits a smart playlist's rules or shares. Playlists shows a "Shared with you" section after the listener's own, each card saying whose ("Ana's"), and a shared playlist opens, plays and turns up in search like one's own, its page saying whose it is and offering Save a copy. A shared smart playlist holds what its rules find in its owner's view of the library, less what the listener can't see. An edit made against a playlist someone else has changed since is refused: the client reads it again and, for a single add, remove or move, makes it again on what's there now; an edited whole list (the web's Edit list) is reloaded with a toast saying it changed, and the editor stays open.
- **Playlists are edited where they're shown.** On the web a playlist page's Edit list puts entries in order (drag, or Alt with an arrow) and takes them out, and nothing is saved until Save; on the TV a row's menu offers the queue's Move (Up and Down carry the row, OK puts it down and saves the order, Back puts it back) and Remove. Every track, album and artist menu has Add to playlist, with a new playlist a choice in it. In the app the smart editor previews what matches, and a tap plays it from there. A smart playlist's rules are a list of conditions (a field, how it matches, its values) any of which or all of which must hold, an order and a limit; the TV edits that list with the remote and keeps any nested groups the web made untouched.
- **Playlist files** come and go as M3U: Playlists' Import (a file picker in the app) makes a new playlist of an `.m3u`/`.m3u8` another player wrote, then lists what matched nothing, or, where everything matched, just opens it; a playlist's Export (on its page on the web, in its menu in the app) saves it as an M3U8 with paths relative to its library's folder. The TV has neither.
- **Lyrics** are offered wherever the track has them, its files' own or found online: Now playing asks for the playing track's (`trackLyrics`, which looks online the first time) rather than going by `hasLyrics` alone, and shows Lyrics once some arrive. They scroll themselves when timed: the current line in full white, the others dimmed, the page easing to keep it a third of the way down. A tap on a line seeks there. Untimed lyrics are a plain page.
- **Changing tracks is a crossfade of the art and text**, never a slide, so a sweet fade reads as one continuous moment. A gapless album change just swaps.
- **Playing music shows itself wherever it's from.** The playing track's row, the queue's current row, and the card of the album or artist it's from carry the live equalizer bars; Now playing's colour wash follows each new cover, which settles in from slightly large as the last fades under it.
- **The transport answers alike everywhere** (the bar and Now playing): a press sinks on the spring, play and pause turn into each other, a skip nudges its arrows the way it went, and buffering turns into a spinner. Now playing's art settles back a little while paused and springs forward on play, and where the bar is docked its art flies up into Now playing's and back. A heart beside Now playing's tools fills in the accent and pops, with a ring bursting from it; emptying it doesn't.
- **The queue moves as it changes**: a row picked up to move lifts off the list, reordered rows slide to their new places and removed ones fade.
- **Music loads in its own shapes**: square cards in rails and grids, track rows with their number, cover, two lines and length, and an album's or artist's head, shimmering. On web these are `SquareSkeleton` and `TrackSkeleton`; in the app `music_motion.dart`'s pieces and `HeartButton`, with `test/music_motion_test.dart` holding music to skeletons and reduced motion.
- **Listening quality** is a choice of Data saver, Low, Normal, Transparent or Overkill. Show the selected encode's codec and target in kb/s per channel below the choices, not in their names. Original stands apart: it asks for the file as stored, and is what bit-perfect playback uses.
- **Audio settings** (Settings → Playback → Music) hold quality on Wi-Fi and on mobile data, downloads' quality, sweet fades and their longest overlap, loudness leveling (off, by track, by album, or automatic: album when an album plays in order), the equalizer with its preamp and presets, and, where the platform allows, exclusive and bit-perfect output and sample-rate matching. The equalizer is ten sliders on a curve with a preamp beside them; dragging a slider bends the curve live, and a preset or reset morphs the curve into its shape while each handle springs to its gain. Behind the curve the spectrum of what's playing moves, only while it plays and is on screen, and only where the player can measure it cheaply (web, and the TV on webOS, Tizen and a browser, as a few soft bars and only with full motion; not the app or Android TV, whose players offer no levels without the microphone permission): nothing moves there that isn't measured.

### Arrivals and departures

- Toasts rise in on the spring and drift out.
- Sheets ease in on the shared curve; a pick acts and closes at once.
- Pages fade in as the route changes, rising a little unless a poster is in flight.

## Per client

- **Web** is the reference. Hover and keyboard are first-class: music answers Space, Shift with the arrows (tracks and volume), Shift+S and Shift+R from any page, never while typing in a field, and `?` lists every shortcut; layouts work at phone width, where submenus open in place as a page of the same menu.
- **App** answers music's keys as the web does (Space, Shift with the arrows, Shift+S and Shift+R from any page; K, the arrows, N, P and Esc on Now playing), never while typing. The system's media session carries a heart beside the transport where the platform draws a session's own controls (Android). It follows the web's design and motion with native route transitions, the Material ripple alongside our press, the system's back gestures and picture-in-picture, and layouts that adapt by width: more room shows more cards, not bigger ones; folds never split content; tabletop posture puts the picture above the controls.
- **TV** is ten-foot: larger type, focus in place of hover, D-pad paths that never wander, and restraint for the renderer (see *The TV moves less*). Search gives its results the room: smaller posters beside the keyboard while typing, and the whole width under the field once the viewer moves into them. With titles outside the library as well, each kind is its own labelled rail, both on screen, so Down steps from one to the other and never scrolls the page. A focused card's title that doesn't fit scrolls after a moment rather than staying cut off. What a remote is bad at (typing an address, approving a sign-in) is handed to a phone or a browser by QR code. Home and a category's shelves are a hero over rails, as a streaming app's are: the hero describes the focused card (its logo or name, a line of facts, the start of its story, who's in it) over the art-tinted backdrop, and the rails slide up under it, so the focused rail always sits in the same place and posters there need no caption. The time sits in the top right corner of every page under the navigation.
- **Cast receiver** is our own player, not Google's: the NoFlex look over the video, artwork while loading, a spinner only after a delay.
- **Site** may move more than the app (scroll-driven 3D, demos that loop once in view), but every motion honours reduced motion and every page reads without JavaScript.
