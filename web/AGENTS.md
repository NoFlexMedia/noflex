# Web Client

`web/` is the SvelteKit client (Svelte 5 runes, static adapter with an `index.html` fallback). It talks to the server only through GraphQL via [Houdini](https://houdinigraphql.com). The server embeds `build/` at compile time and serves it same-origin.

## Commands

Run inside `nix develop` from `web/`:

```bash
npm install
npm run dev     # Vite dev server; proxies the API to http://127.0.0.1:28793
npm run check   # svelte-kit sync, svelte-check and the node tests in tests/ — CI gate
npm run build   # writes build/, which the next noflex-server build embeds
```

## Layout

- `src/routes/` — one route per page; `+page.ts` loaders start the query so hover-preloaded links paint from the cache.
- `src/components/` — shell, cards, rails, `Player.svelte`, and one folder per feature (`admin/`, `account/`, `books/`, `detail/`, `filters/`, `onboarding/`, `reader/`).
- `src/components/ui/` — bits-ui primitives in the app's styles. Use these before writing a new control.
- `src/lib/` — session, playback and UI state, plus helpers: `ui.svelte.ts` (`toast`, `attempt`, `confirmAction`, `poll`), `graphql.ts`, `format.ts`.
- `src/lib/graphql/*.gql` — documents shared by loaders and `lib/`. Component-only documents sit inline in `graphql(...)`.
- `$codecs`, `$devices`, `$quality`, `$segments` — `lib/ts/`, shared with `sveltetv/`; see [`lib/AGENTS.md`](../lib/AGENTS.md).
- `src/client.ts` — the Houdini client. `src/lib/live.ts` carries subscriptions over `graphql-ws`.
- `src/app.css` — the canonical design tokens and shared classes (see [`DESIGN.md`](../DESIGN.md#tokens)).

## Code

- **Import through aliases**: `$components/...` or `$lib/...` for anything outside the current feature folder, never `../../`.
- Components use plain-JS `<script>`; `src/lib/` is TypeScript.
- Style with the tokens in `app.css`; never hard-code colors or radii.
- **`app.css`'s bare classes (`.list`, `.row`, `.section`, `.divider`, …) style whatever carries them, scoped or not**: name a component's own parts otherwise, or they inherit a settings page's layout. `tests/globalClasses.test.mjs` fails on a component defining a `.list` of its own.
- **Chips and badges come only from `components/ui/Chip.svelte`, `Badge.svelte` and `StatusChip.svelte`** ([`DESIGN.md`](../DESIGN.md#chips-and-badges)); `tests/chips.test.mjs` fails on a chip styled anywhere else. A `class` passed to them only places them (position, margin, alignment, `max-width`); a capsule that isn't a chip goes in that test's `CAPSULES` with why.
- **Dictation comes only from `components/ui/VoiceButton.svelte`** ([`DESIGN.md`](../DESIGN.md#voice-input)), placed in a `.with-voice` field; `tests/voice.test.mjs` fails on speech recognition anywhere else and on a Music or search text field without one. The server sends no `Permissions-Policy`, so the microphone is the page's own to ask for.
- **Never set `transform` beside `translate`, `rotate` or `scale` in one rule**: Lightning CSS, the build's minifier, keeps only `transform`, so it looks right in `npm run dev` and breaks in production. Use the individual properties throughout; `tests/transforms.test.mjs` fails on a mix.
- **The CSP is strict** (`style-src 'self'`, no `data:`): never write a static `style="…"`; use `style:prop={…}`, which Svelte applies through the CSSOM.
- Layouts work at phone width; check the mobile nav and sheets when you change a page. A submenu opens in place as a page of its menu there, as the player's Settings → Quality does. A side submenu's `SubContent` needs its own `DropdownMenu.Portal`, or the parent's `overflow` clips it.
- **Title actions live in `$lib/workActions.svelte.ts`**, shared by the title page and every card's menu; never add one to just one of them. Cards share one `WorkMenu` (`openWorkMenu`), since Home draws dozens.
- **Motion uses the shared tokens** ([`DESIGN.md`](../DESIGN.md)): lists roll in with `.stagger` and `style:--i` (modulo the page size in paged grids), placeholders are `PosterSkeleton` or `RailSkeleton`, and Svelte JS transitions take `expoOut` and `motionMs`, since the reduced-motion CSS rule doesn't reach them.
- **Never set a `view-transition-name` for the poster morph yourself**: mark elements with `data-morph` (and `data-work` on cards) and let `lib/transition.ts` name one per side, since two of a name skip the whole transition.
- **Icons are Phosphor**, deep-imported from `phosphor-svelte/lib/<Name>` (keeps dev builds fast) and rendered directly; the root `IconContext` makes them 20px and `aria-hidden`. Brand marks Phosphor lacks go through `DeviceIcon` (Simple Icons). Hand-drawn SVG is for non-icon graphics only.

## GraphQL and the cache

- Documents validate against the committed SDL snapshot `backend/crates/noflex-graphql/tests/snapshots/schema.graphql`; regenerate it first after a schema change.
- Home lists 24 `WorkFull`s, so every field there costs 24 times. Fields only the title page draws go on `WorkPage`, which its query and the mutations that rematch a title share.
- Wrap user-triggered mutations in `attempt(...)` so failures surface as toasts.
- **Removals are declarative**: select `id @Session_delete` (or `...Preferences_remove` for a type keyed on something else) and tag the query's field with `@list` (`edges { node }` for a connection). Refetch only where a row leaving mid-action has side effects.
- A list a mutation returns never updates a query (Houdini stores it under the mutation's key), and `cache.get(...).delete()` repaints no list without `@list`.
- **Never poll what the server pushes.** Live admin status and the transcoding queue go through `LiveQuery`, scans through `ScanWatch`, logs and plugin events through `Tail`; each polls only while the socket is down.
- API responses carry paths relative to the server that sent them: pass every URL you render through `mediaUrl` (`$lib/tokens.ts`) so it works while a linked server is active.

## Sessions and devices

- Tokens live in `sessionStorage`, never `localStorage`, and go only to same-origin routes. Linked servers' keys stay in memory and go only to their server.
- **Tabs never share tokens**: two tabs spending one refresh token read as replay and the server revokes both. A new tab gets its own session from an open tab over `BroadcastChannel` (`lib/tabs.ts`). So there's no profile switcher either.
- **The device id is per user** (`deviceId`, keyed by who's signed in): the server refuses a device id that belongs to someone else.

## Navigation

- **`$lib/navigation.svelte.ts` is the navigation's one source**: every destination's stable id, the default order, and the viewer's arrangement (`navigationPreferences`, the same record the app reads). The sidebar, the phone bar (Home, the first `PHONE_SLOTS`, Browse, You), Browse's More (`browseMore`: what the bar has no room for, hidden ones included, so hiding never puts a destination out of reach) and `SidebarEditor` draw `destinations()`/`shown()`; add a destination there, never to one of them. The app's `navigation.dart` ports it: change both together.

## Setup and admin

- First run is `/welcome`, the setup guide. The TV links to it by QR code, so keep the path; `?step=` names a step.
- **The guide's steps and their order live in `$lib/setup.svelte.ts` (`STEPS`)**, one component each in `components/setup/steps/`. The order is the lesson: what the server can do, where details come from, then media, then people. A step's controls are Administration's own components (or call the same mutations), so a setting has one home and the guide never drifts from it.
- A step drives the footer only through the `setNav` it's given (a `StepNav.claim()`), kept once at mount with `untrack`: a step animating out keeps running, what it sets then is dropped, and a prop read later would be the next step's. `action` resolving to `true` keeps the guide on the step.
- How far an administrator has come is the `admin.setupGuide` preference (`app.setup`), so it follows them between browsers; Administration offers the rest (`remaining`).
- **Administration's sections are `GROUPS` in `components/admin/AdminNav.svelte`**: a grouped list beside the page, a sheet on narrow screens. Add a section there; its `?tab=` value is a link others keep, so never rename one.
- Server paths are picked by browsing (`FolderBrowser`, `FolderPicker`), never only typed: the browser can't see the server's disk.

## Discovery and requests

- **`$lib/requests.svelte.ts` is the one home for titles outside the library**: whether Discover shows (`discovery`, from `discoveryStatus`), what a request's status reads as (`statusLabel`), the single `RequestDialog` the layout mounts (`openRequest`), and the session's watchlist (`toggleWatchlist`, `onWatchlist`). Cards, pages and menus call these; never a dialog, status map or watchlist of their own.
- A `DiscoverItem` has no id, so the cache never updates its `request`: draw `requestFor(item)`, which prefers what `mediaRequestUpdates` pushed. The layout follows that subscription for the whole session; lists that mirror requests read themselves again on `requestPushes()`.
- **Ids are opaque** (`namespace`, `value`, and the server's `label` and `url`): never branch on a namespace, rank one provider over another, or name or link one yourself. Pass every id a title or person has to discovery (`idInputs`), and treat two titles as one when they share any id of the same kind (`distinctTitles`).
- A discovered title opens `/discover/{movie|series}/{namespace}/{value}` (`titleHref`, its first id), or its library page once it has a `work`; a person outside the library opens `/people/{namespace}:{value}` (`personHref`), where a library person's segment is their tag's UUID. Encode values whole: they may hold a slash (`movie/603`).
- **A connection's acquisition options are drawn only by `AcquisitionOptions`** (rules in `$lib/acquisitionOptions.ts`), for routes, requests and approvals alike; never a field of a particular service.
- Discovery artwork is served from `/discover/images/…` (the dev server proxies it); `?size=full` asks for a backdrop's full size.
- **A Discover filter lives in the URL** (`$lib/discoverFilter.svelte.ts`: `parseFilter`, `filterHref`), so `/discover/all` is shareable; a tweak replaces its history entry. Name a provider's ids through `choiceOf`, never by storing names in the URL.
- **A `DiscoverChoice` is keyed by `value`, not `id`**: the same value names different things across facets (genre 35, service 35), and Houdini would merge them. `asChoices` maps it to the client's `id`.

## Problem reports

- **`$lib/reports.svelte.ts` is the one home for reporting a problem**: titles' menus and the title page call `openReport`; the player mounts its own `ReportDialog`, as it does subtitle search, since a dialog opened over it must live in it. Never a dialog of a page's own.
- Administration → Reports and Account → Reports share `components/reports/`, and follow `problemReportUpdates`; the tab's badge is `openProblemReportCount`'s query and subscription.

## Photos

- **`/photos` is the viewer's own library** (`photoLibrary`), not one of `libraries`, which leaves it out; Photos shows in the navigation when `app.photos` says they have one or may create one, wherever the viewer puts it (`$lib/navigation.svelte.ts`).
- **The timeline is laid out whole and drawn near the screen** (`components/photos/Timeline.svelte`): `photoTimeline` gives every month's count up front, so the page is its full height at once; a month's photos (`photoMonth`) are read when it comes within a screen or two, rows are justified (`lib/photos/layout.ts`), and only rows near the window are in the DOM. As months above the screen settle from estimated to real heights, the month at the top of the screen is held in place.
- ThumbHashes paint onto a canvas (`lib/photos/thumbhash.ts`): the CSP has no `data:` images.
- **Uploads** (`lib/photos/upload.svelte.ts`) hash in a worker (WebCrypto whole up to 256 MB, a streaming SHA-256 past that), skip what `photoChecksumsPresent` says the library has where each is going (`locked` for the Locked Folder), and go up three at a time as one `PUT` each to the signed URL, carrying on from `HEAD`'s `Upload-Offset` after a drop. Over quota stops the queue until it's retried. `RESTORE` sends the file to bring back an original the storage saver discarded, which the tray counts apart; the check asks with `restore: true`, so such a photo counts as missing and is sent. A file bound for the Locked Folder that's out in the library is begun anyway, which moves it in. The web sends no `takenAt`: a file's modified time isn't when it was taken, and the server would trust it over a camera with no zone.
- **An upload's album is fixed when it's queued** (`uploads.add(files, { albumId })`): the queue adds what lands to that album itself, wherever the viewer is by then, and the tray shows a failed addition apart from a failed upload. Pages only `listen` for what landed to redraw; never decide in a page where a queued file goes.
- `photoLibraryEvents` announces settled thumbnails/previews (`ASSET_DERIVED`) and settled edits (`EDIT_SETTLED`); `Timeline.followLive` reloads the affected loaded month on push and polls only while the WebSocket is down.
- The viewer is a shallow-routed history entry (`page.state.photo`), so Back closes it.
- **A full-screen view that isn't a bits-ui `Dialog` takes `use:modal`** (`$lib/modal.ts`): the viewer, a memory, a public link's photo. It takes focus, keeps Tab inside, and hands focus back on closing (`returnTo`: the tile of the photo shown last, by `data-photo`).
- A person's, a place's and a search's photos come a page at a time (`offset`, or `first` up to search's 200), and say how many of how many are shown: never cut a list off silently. **A list of photos is drawn as the timeline is**: a `ListTimeline` (`lib/photos/list.svelte.ts`) groups what's read into months for `ScopeView`, so every grid of photos has the same rows, picking, bar and viewer. A page's own actions go on the bar (`more`); never a second grid or picking mode. `AnalysisNote` says when the models behind a page aren't installed, are downloading, are still reading, or couldn't read some, so an empty page means nothing was found.
- **The Locked Folder is `/photos/locked`**, and it locks when the page is left as well as when its ten minutes run out: nothing locked stays on screen behind another page. Its photos come from `lockedPhotos`, never the timeline, and moving one in from the timeline's viewer asks for the passphrase in a dialog portalled into the viewer (`UnlockDialog`, the viewer's `element`).
- **Whether a library is encrypted on disk is `EncryptionChoice`**, in both the welcome and Account → Photos, with the trade-off spelled out each time: losing `photos.key` against files any tool opens. A change converts on the server; the tab follows `photoConversion` (polling only while the socket is down) whenever `conversion` isn't null.
- **Zips download from a signed link** (`components/photos/download.ts`): `preparePhotoDownload` gives a URL the browser fetches as an `<a download>`, so a month streams to disk and is never held in memory.
- **Every download asks what to leave out first** (`downloadPhotos`, `downloadFile`): one step (`DownloadStep`, mounted in `routes/photos/+layout.svelte` and in Account → Photos, which never show together, opened by `downloadStep.ask` from `lib/photos/privacy.svelte.ts`) with "Remove location" on and "Remove all other details" off, remembered per device in `localStorage`, apart for the library export, which keeps location by default. A zip passes the choice as `strip`, one file as `?strip=` (`withStrip`); the server never sends more than the viewer's share allows, so the step only ever takes away. Never save a photo's file with a bare `<a href download>`. It shows over the viewer as any dialog does; portalled into the viewer, bits-ui leaves the body's pointer lock behind when it closes.
- **A Takeout's archives go up outside any component** (`components/photos/takeout.svelte.ts`), resumable as photo uploads are, so closing the sheet doesn't stop them; the import's own progress follows `photoImports` (polling only while the socket is down) while one is under way.
- **Photos is one of the app's sections, not an app inside it.** Its places and how they group (the timeline; People & pets, Places, Albums, Favorites; Sharing; the utilities Archive, Locked Folder, Trash, Duplicates) live once in `lib/photos/nav.ts`: on `/photos/**` the sidebar's Photos entry opens onto them (the rail shows them in a hover flyout), and a phone, with no sidebar, gets a "Photos | Collections" switch above the timeline and the hub (`/photos/collections`). Never add a strip or tabs of Photos' own.
- **Every Photos page's header is `PhotosHeader`**: back, cover, title, subtitle, actions and an overflow `menu`. Back goes through history while the page before was in Photos (`nav.ts`' `track`, fed by the layout's `afterNavigate`), else to the page's parent (`parentOf`). Pages the sidebar lists take `back="phone"`.
- **There is one search box, the top bar's.** In Photos it reads "Search your photos…" and the palette puts photos first (`lib/photos/find.svelte.ts`: `photoSearch`, and names of people, places and albums), with Enter going to `/photos/search`; elsewhere photos are a short section after titles, and `/search` shows them too. Photos has no search field of its own.
- **Upload lives in the top bar on every Photos page** (`PhotosUpload`: files, a folder, a Takeout), and the tray in Photos' layout; pages that take a drop or have their own Upload button call its `queuePhotos`/`pickPhotos`.
- **Photos' settings are Account → Photos** (`components/account/PhotosTab.svelte`), linked from the account menu, the sidebar group's gear, the hub and the palette: the library, encryption, what downloads leave out, the Locked Folder, sharing, export and import, and smart features. Never a sheet on one page.
- A page of photos is a `Timeline(scope)` (`photoTimeline`'s scope: a view, an album, a partner) drawn by `ScopeView`, which owns picking, the action bar (its download is one zip), the viewer with its Locked Folder move, and the album, link, edit and unlock dialogs. The viewer sits under dialogs. Photos shows in the navigation to anyone others share with too (`app.photos.shared`).
- **Picking**: a tile's check, shift-click for a range of what's loaded, a day's check for the day, a long press on touch, where checks show only once picking has started. Actions take only the viewer's own photos (`ownerId`), saying how many were left; a partner's or another member's can only be saved.
- Adding to an album from its page is the timeline in picking mode (`/photos?addTo={album}`), not a second picker; uploading into an album lands in the uploader's library first.
- **Likes and comments live in `lib/photos/social.svelte.ts`** (`Thread`: one album, or one photo in it) and `components/photos/social/`. An album page follows `photoAlbumActivity` through `LiveQuery`, and its viewer (`ScopeView`'s `social`) reads its photo's thread again whenever that feed changes, so nothing polls. Its panel is a sticky column on wide screens and a sheet below 1100 px. Opening an album marks it seen (`markPhotoAlbumSeen`), which is what clears an `AlbumCard`'s "new" badge.
- The viewer's keys stand down while focus is in a text field, or typing a comment would step through photos.
- **`/s/[token]` is a public link, drawn without the shell for anyone, signed in or not** (`+layout.svelte`). It reads `publicPhotoShare` and nothing else, and its picture URLs come signed for the link, so they don't go through `mediaUrl`. A video plays its `videoUrl`, remuxed as it's sent, so it seeks only within what has arrived.
- **A motion photo's or Live Photo's clip (`motionUrl`) plays muted over its still** while the picture is held (280 ms in) or the play toggle is on (`m`). A burst is one tile, its cover with a count; the viewer shows its frames as a strip (`burstFrames`), and Top Shot's other frames (`files`' `FRAME`) in the same strip, each shown in the photo's place. None can be made the photo: an edit's recipe has no frame to start from. **A video, or a clip, plays through a session as a title does** (`lib/photos/stream.ts`, `startPhotoPlayback` with `clientCapabilities()`): the file itself where the browser decodes it, else HLS through hls.js with the player's options (`lib/hls.ts`). The trim is the player's: it starts at the trim and `keepInTrim` stops at its end. A clip's session opens a quarter second after its photo is shown, so holding it plays at once where it's transcoded. A failure shows the poster and says why; never pick a file by `canPlayType`. A public link's page plays with the link's `token` (`startSharedPhotoPlayback`).
- Pictures are fetched as plain `<img>`s: the browser's own `Accept` gets AVIF where it decodes it. Use a photo URL as GraphQL gives it: the owner's carry a version (`?v=`) that lets the browser keep them for good, so scrolling back over the timeline asks the server for nothing. Never rebuild one or drop its query.
- **The editor draws the server's recipe on the GPU** (`lib/photos/edit/render.ts`, `components/photos/editor/`). The formulas are written once in `noflex-server/src/photos/edit.rs`; change both together and check the shader against that crate's golden picture. It edits the original's preview (`originalPreviewUrl`), never the edited one.
- A crop is in shares of the straightened frame. `lib/photos/edit/recipe.ts` keeps it on the picture (`fit`) and carries it through a turn or a flip, which also swap the flips and turn the straighten the other way.
- An edit's picture is made after the save answers; the viewer and timeline follow `photoLibraryEvents` until `edit.state` leaves `PENDING`, falling back to polling only when the socket is down.
- **Memories are asked for on the viewer's own date** (`photoMemories(today:)`), and open as stories (`MemoryStory`): a short tap steps, a held press pauses.
- A panorama opens in `PanoramaView` (WebGL, from the original when the browser reads its format), an animation shows its original while it's kept since its preview is one frame, and a video's trim plays as a media fragment on the file it plays.
- **Where photos were taken is shared only when their owner says**: the album's members sheet and the partner share each have an "Include location" switch (`setPhotoAlbumShareLocation`, `setPartnerShareLocation`, `sharePhotoLibrary(shareLocation:)`), off by default. Without it `location` reads null for them and their downloads come without it.
- **Downloading saves what's kept**: the original, or once it's discarded the optimized copy (`files`' `PRIMARY`/`OPTIMIZED`); an edited photo or trimmed video offers that beside it. The editor opens only for the viewer's own photos outside the Locked Folder.
- **Places' map is MapLibre, loaded only there** (`PlacesMap`): its worker loads from this origin (`?url`), which `script-src 'self'` allows, so the CSP needs nothing more. The style's `noflex-map://` URLs go through `addProtocol` to `/photos/map/`, with the session's headers; nothing reaches the map's host from the browser. Clicking a dot picks it: its photos (`getClusterLeaves`, read by id through `photoAssets`) fill the column beside it behind a chip that clears the pick, and the map never moves by itself. Without a pick the column lists the places.
- **Every Photos card opens one menu** (`CardMenu`, mounted by the Photos layout, opened through `lib/photos/cardMenu.svelte.ts`): the kebab over its cover, a right click, or a long press as a bottom sheet, as `WorkCard` does. An album's rows follow the viewer's role there and open the album page's own sheets; a person's are rename, hide and merge into. A new card kind adds its rows there, not a menu of its own.
- Faces are cut from the cover photo's thumbnail by its box with `style:` directives (`FaceCover`), not a separate image. "Not this person" rejects each picked photo's detections in that person, which the server never puts back.

## Books

- **`$lib/books.ts` is what books share**: credits by role, series lines, file formats, and an audiobook's parts as one timeline (`timeline`, `locate`, `chaptersOf`). An edition's chapters and a reported position are whole-book; only the player maps them onto parts.
- **An audiobook plays in `AudiobookPlayer`, never `Player`**: `$lib/audiobook.svelte.ts` owns two detached `<audio>` elements (the part playing and the next, loaded a minute early), the Media Session, the sleep timer and `reportProgress` with the whole-book position. A video starting pauses it; `listen()` and `resume()` close a video through `transport.current.stop()`, and a pause wins over a part still loading (`wanted`).
- **Speed and the sleep timer are tuned with `StepSelector`** on `$listening`'s rules (`lib/ts/listening.ts`). A book's speed is the viewer's on the server (`setPlaybackSpeed`, `userData.playbackSpeed`, else `playbackPreferences.audiobookSpeed`), never the browser's.
- **The reader draws EPUBs into a shadow root, never a frame** (`lib/reader/epub.ts`): the CSP allows no frames, inline styles or `data:`, so a book's CSS becomes constructed stylesheets (`html`/`body` scoped to `.nf-body`), its `style` attributes go through the CSSOM, its resources become blob URLs, and handlers are stripped from the markup before it's parsed. Every format is an `Engine` (`lib/reader/types.ts`); add a format as another engine.
- **A reading place is `reportReadingProgress`**: an EPUB CFI (`epubcfi(...)`, so other readers find it) or `page:N`, with a 0–1 fraction that is exactly 1 on the last page, which marks the book read. A locator of another format falls back to the fraction. Theme, type and layout are per device (`lib/reader/settings.svelte.ts`).
- Book files are fetched only from the server (`MediaFile.fileUrl`, six hours); never hand a book's bytes or URL to anything else.
- **The shelf (`BookShelf`) pages in the server's order**: `works` sorted `AUTHOR_ASC` or `SERIES_ASC` for Books, `bookGroups` for Series and Authors (`sortName` heads an author by surname). Never read a whole library to sort or group it in the browser.

## Music

- **Tracks, albums and artists play through `$lib/music/player.svelte.ts`, never `Player`**: pages import only that facade (`music`, `playMusic`, `enqueue`, `startRadio`, …); `playTitle` routes music kinds there. The engine (`engine.svelte.ts`) works through the server's play queue (`queue.ts`), follows its `playQueue` subscription, and reports `playQueuePosition` on every skip and every ten seconds, which is what refills radios and autoplay and lets the guest DJ pick.
- **Gapless joins are one MediaSource run** (`run.ts`), each track's fMP4 (or Chrome's bare MP3) placed by `$music/gapless` from the delivery's delay, padding and length. A lossy fMP4 is rewritten as it's appended (`$music/fmp4`: no edit list, no Opus pre-skip, whole-frame samples) so the append window alone cuts it; never append one unrewritten. Where a browser's MSE path still drops more or less, `lateSamples` corrects it, from measurements joining a continuous tone across tracks of uneven lengths: re-measure every codec's joins (both of a three-track album, not only the first) before changing either, and add an engine only from a measurement.
- **The mix builder's seeds live in `$lib/music/mix.svelte.ts`** for the tab, with what it keeps to (`narrow`, sent as the `MIX`'s `value` by `$music/browse`'s `mixValue`); its preview is a real `MIX` queue (made, read, deleted unless played) keyed by both (`seedKey`), so never show a preview Play wouldn't play.
- A sweet fade is the server's plan (`musicTransition`) carried out on the AudioContext's clock on the other deck (`$music/fades`); never invent a fade on the client.
- **What a client decides of music without a browser is in `lib/ts/music/` (`$music/*`)**, shared with the TV: gapless placement, fade curves, leveling, the equalizer's bands and presets, moving through a queue, delivery formats and the output line, the sleep timer (`$music/sleep`), smart playlists' conditions (`$music/smart`), and how pages group albums and tracks and what Browse offers (`$music/browse`), and the browser engine's parts that touch no Svelte or GraphQL: the MediaSource run (`$music/run`), the Web Audio graph (`$music/output`) and what the browser plays (`$music/support`).
- **Where a track's sound comes from is `source()` in `$lib/music/media.ts`**, one object (`useTrackSource`) an offline copy replaces; `LocalQueue` plays a list of tracks without a server queue.
- **Ask for a waveform only where one is drawn**: `source().waveform(file)` for the playing track (`music.waveform`, drawn by `WaveformBar`) and for a download being kept; never for a list, since every unread file starts a decode on the server.
- **The spectrum is a tap on the graph** (`spectrum()`/`releaseSpectrum()` in `$lib/music/player.svelte.ts`): draw it through `components/music/player/Spectrum.svelte`, which holds it only while music plays here, it's on screen and the tab is shown, and never under reduced motion.
- **Music's art is drawn by `Cover` (cards and rows) or the player's `Art`**: tracks carry no art, so both find a track's album's through `$lib/music/covers.svelte.ts`, which reads the albums of the tracks on screen in batches of 60 (`MusicAlbumCovers`). `tests/musicArt.test.mjs` fails on a music view drawing `Artwork` itself.
- **Music's transport, favorite and loading shapes are shared**: `TransportButton`, `components/music/Heart.svelte`, `EqGlyph` for what's playing, `SquareSkeleton` and `TrackSkeleton`; use them rather than another play button, heart or slab.
- The browser mixes at one rate through its own output: the output line (`outputLine`) says when a track is resampled and never claims bit-perfect output.
- **Playlists written from Music go through `$lib/music/playlists.ts`**: `setPlaylistWorks` for an edited order, `saveQueueAsPlaylist` for the queue (`savePlayQueueAsPlaylist`, which keeps all of it, past what's loaded).
- **Your listening (`/music/listening`) shapes its series with `$music/stats`**, shared with the TV and ported by the app: change the periods, the bars' grouping or the words there.
- The sleep timer is the engine's (`setSleep`, `music.sleep`): it fades through a gain on top of the listener's volume, so it never changes the saved volume.
- Music settings are per viewer in `localStorage` (`settings.svelte.ts`), loaded by the layout; call `applySettings()` after changing them.
- A dev server exposes the engine as `window.__music` for driving and measuring it headlessly; builds leave it out.

### Offline

`lib/music/offline/` keeps music in the browser, PlexAmp's way, as the app's `features/music/offline/` does; `plan.ts` is its pure part, tested in `tests/musicOffline.test.mjs`.

- **`offline` (`offline.svelte.ts`) is the engine's `source()` while someone is signed in**: a download, then the playback cache, then the server. It also carries `transition` (kept sweet fades while the server is away) and `report` (listens), and `local` answers `playMusic` with a `LocalQueue` of what's kept when the server can't be reached. Never reach the server for a track's bytes, a fade or a report anywhere else.
- **Everything kept is one account's** (`<server id>:<user id>`): an IndexedDB database and two Cache Storage caches named after it (`store.ts`). Signing out (`logout`, `accountDeleted`) deletes them after telling the server what waited; a session expiring only detaches. Downloads are offered only for the page's own server (`canKeep`), never a linked one.
- **A source's tracks are what the server's queue of it holds**: `createPlayQueue`, `MusicQueuePage` read whole, `deletePlayQueue`. Kept sources are read again on attach, when the server answers again and every 30 minutes; a station is kept as heard (`keepStation` reports the queue's last item until it lasts long enough).
- **A kept track stores its session's `audio` delivery (less the URL), its loudness, tags and waveform**, and sweet fades between kept neighbours are asked for once fetching settles, so it plays offline as it streams. Downloads are asked in the formats playback asks for here, at `downloadQuality`, three at a time, outside any component; `queued` tracks carry on after a reload.
- **The journal** replays listens, favorites and ratings in order once the server answers; a listen goes PLAYING to STOPPED with a gap after, or the server doesn't count it. Favorites and ratings in Music's menu go through `offline.setFavorite`/`offline.rate` for this reason.
- **Whether the server's there is `offline.away`**, set by every GraphQL outcome (`$lib/reach.ts`, told by `client.ts`) and the browser's `offline` event, and probed with `serverInfo` every 8 s while away. Don't poll for it elsewhere.
- **Opening with the server away**: a tab whose session is kept (`noflex.offlineIdentity` in `sessionStorage`) opens straight into `app.offline` with only Music working; a tab without one offers each account in `keptAccounts()` on the error screen. Effects that need the server run on `live` in the root layout, never on `app.phase` alone. When the server answers, `start()` runs again.
- Kept art is shown from blob URLs (`offline.art`); `sized()` passes `blob:` through.
- **The service worker (`src/service-worker.ts`) only keeps this build's own files** and answers a page with the kept shell (`/`) when the server doesn't (unreachable, a gateway's 502–504, or 5 s). It never touches GraphQL, media, art, `/rest` or any other server route, and deletes only its own `noflex-shell-` caches. It's registered only while some account keeps music here (`shell.ts`), unregistered with the last, and never on a dev server (`kit.serviceWorker.register` is off). Verify offline behaviour against a build (`vite preview` with both it and the server stopped), never `npm run dev`.

## Playback

The player's design (theater dim, mini player, touch, the upright page, subtitles) is in [`DESIGN.md`](../DESIGN.md#the-player).

- **A video transcode's playlist is the whole title** ([on demand](../backend/crates/noflex-transcoder/AGENTS.md#on-demand-transcoding)): `startPositionMs` is `0`, hls.js starts at the resume point, and every seek is native.
- Close the player only through its `close()`, which brings the lights up; `closePlayer()` alone cuts it.
- The mini player is the same `<video>`, so nothing restarts; only full size owns a history entry.
- In the upright page, place everything that sits on the picture within `.stage`, never the whole player.
- A dialog in the player mounts in it (`portal={root}`), or it won't show in fullscreen.
- **Dialogue boost is shaped in the browser** (`$lib/dialogueBoost.ts`) wherever it can be, as a port of the server's `dialogue_boost_filter` (`noflex-transcoder/src/ffmpeg_argv.rs`): change both together. Only where it can't (`boostOnServer`: no Media Source, AirPlay, a linked server's file) does a session ask the server to filter the sound.
- **Playing elsewhere** shares one Play-on menu: NoFlex Connect (`lib/connect.svelte.ts`), Cast (`lib/cast.svelte.ts`; [`cast/AGENTS.md`](../cast/AGENTS.md)) and AirPlay. AirPlay has never run against a real Apple TV. A music queue moves to a Cast device as one (`cast.castQueue`, through the engine's `moveTo`), which then reports it as a Connect device does (`queueId`, `queueItemId`), so the music bar follows it unchanged.
- **App-wide keys live in `$lib/shortcuts.svelte.ts`**: `SHORTCUT_GROUPS` is what `?` lists, `musicKey` what music answers from any page. Add a shortcut there; none fires while focus is in a text field.
