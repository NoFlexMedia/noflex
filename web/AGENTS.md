# Web Client

`web/` is the SvelteKit client (Svelte 5 runes, static adapter with an `index.html` fallback). It talks to the server only through GraphQL via [Houdini](https://houdinigraphql.com). The server embeds `build/` at compile time and serves it same-origin.

## Commands

Run inside `nix develop` from `web/`:

```bash
npm install
npm run dev     # Vite dev server; proxies the API to http://127.0.0.1:28793
npm run check   # svelte-kit sync + svelte-check — CI gate
npm run build   # writes build/, which the next noflex-server build embeds
```

## Layout

- `src/routes/` — one route per page; `+page.ts` loaders start the query so hover-preloaded links paint from the cache.
- `src/components/` — shell, cards, rails, `Player.svelte`, and one folder per feature (`admin/`, `account/`, `detail/`, `livetv/`, `filters/`, `onboarding/`).
- `src/components/ui/` — bits-ui primitives (dialog, menu, select, tabs, tooltip, segmented) in the app's styles. Use these before writing a new control.
- `src/lib/` — session, playback, and UI state, plus helpers: `ui.svelte.ts` (`toast`, `attempt`, `confirmAction`, `poll`), `graphql.ts` (store helpers), `format.ts`.
- `src/lib/graphql/*.gql` — fragments and documents shared by loaders and `lib/`. Component-only documents sit inline in `graphql(...)`.
- `$codecs`, `$devices`, `$quality`, `$segments` — `lib/ts/`, shared with `solidtv/`; see [`lib/AGENTS.md`](../lib/AGENTS.md).
- `src/client.ts` — the Houdini client: auth headers, one refresh-and-retry, transport errors as GraphQL errors. `src/lib/live.ts` carries subscriptions over `graphql-ws`; `src/lib/liveQuery.svelte.ts` follows a query the server pushes.
- `src/app.css` — design tokens (`--bg`, `--text-2`, `--accent`, `--r`, ...) and shared classes (`btn`, `field`, `chip`, ...).

## Code

- **Import through aliases.** Anything outside the current feature folder comes from `$components/...` or `$lib/...`, never `../../`. Relative imports stay within one feature folder (`admin/` ↔ `admin/status/`).
- Components use plain-JS `<script>` blocks; `src/lib/` modules are TypeScript. Every file starts with an SPDX header (`<!-- SPDX-License-Identifier: AGPL-3.0-only -->` in `.svelte`).
- Style with the tokens in `app.css`; never hard-code colors or radii.
- The CSP is strict (`style-src 'self'`, no `data:`). Never write a static `style="…"` attribute; use `style:prop={…}` directives, which Svelte applies through the CSSOM.
- Layouts must work at phone width; check the mobile nav and sheets when you change a page.
- A dropdown's `SubContent` goes in its own `DropdownMenu.Portal`, or the parent menu's `overflow` clips it to nothing.
- A submenu beside a menu has nowhere to go on a phone. Open it in place as a page of the same menu instead, with a back row and Left/Right keys, as the player's Settings → Quality does.
- **What a viewer can do to a title lives in `$lib/workActions.svelte.ts`**, shared by the title page's action bar and the menu on every `WorkCard`. Add an action there, never to one of them alone. Cards open one `WorkMenu` the layout mounts (`openWorkMenu`), not a menu each: Home draws dozens of cards. It reads what it needs (versions, marks, up next) when it opens.
- A card's menu is a kebab on hover or focus, and a right click; a touch screen's long press opens it as a bottom sheet (`Dialog variant="bottom"`), and the press's `touchend` is cancelled so no click opens the title or takes focus out of the sheet.
- **Lists roll in with `.stagger`** on the container and `style:--i={index}` on each item (modulo the page size in paged grids), never a delay rule of their own: the step, cap and rise are tokens. A placeholder holds the real layout's shape (`PosterSkeleton` for poster cards, `RailSkeleton` for rails), never a bare slab.
- Svelte JS transitions take `expoOut` (`--ease-out`) and their durations through `motionMs`, since the stylesheet's reduced-motion rule doesn't reach them.
- **The poster morph** (card ↔ title page) hands out its `view-transition-name` itself, one element a side per navigation (`lib/transition.ts`): two of one name in a snapshot skip the whole transition. Mark what may morph with `data-morph` (and `data-work` on cards, as `WorkCard` does), never with the name directly.

- **Icons are [Phosphor](https://phosphoricons.com)**, deep-imported per icon from `phosphor-svelte/lib/<Name>` (keeps dev builds fast) and rendered directly, with no wrapper. The root `IconContext` makes them 20px and `aria-hidden`; pass `weight="fill"` for transport controls and ratings, and `aria-label` plus `aria-hidden="false"` when an icon carries meaning alone. Use the `*Icon` alias when a name shadows a global (`ImageIcon`). Data that picks an icon holds the component, not a name.
- Device brands Phosphor lacks come from [Simple Icons](https://simple-icons.org), through `DeviceIcon` only.
- Hand-drawn SVG is only for non-icon graphics: `BrandMark`, `admin/status/Spark`, progress rings (the up-next countdown in `Player`), and the step inside the player's skip arrows (`SkipIcon`, laid on Phosphor's 256-unit grid so it scales with the icon; keep those icons 28px or larger).

## GraphQL and the cache

- Documents are validated against the committed SDL snapshot `backend/crates/noflex-graphql/tests/snapshots/schema.graphql`. A schema change regenerates that snapshot first; then update documents here.
- Home lists 24 `WorkFull`s, so every field there costs 24 times over. Fields only the title page draws go on `WorkDetail` (as `attributions` does).
- `Artwork` registers titles still indexing with `lib/indexing.svelte.ts`: one `worksById` covers the screen and lands in the normalized cache, so nothing else refetches.
- Wrap user-triggered mutations in `attempt(...)` so failures surface as toasts.
- **Removals are declarative.** Select `id @Session_delete` on what the mutation returns, or `...Preferences_remove` for a type keyed on something else, and tag the query's field with `@list`; a connection needs `edges { node }` for that. Refetch only where a row leaving mid-action has side effects: `leaveWatchRoom` would otherwise re-trigger the page's auto-join.
- A list returned by a mutation never updates a query: Houdini stores it under the mutation's own key. Only keyed records update, and `cache.get(...).delete()` repaints no list without `@list`.
- **Never poll what the server pushes.** Admin status (`serverActivity`, `activeStreams`, `scannerStatus`, `searchIndexStatus`) and the transcoding queue (`optimizedVersionStats`, `optimizedVersions`) go through `LiveQuery`: subscriptions while the socket is up, the query on a timer only while it's down (which is also how `error` reports the server not answering).
- Views following scans use `ScanWatch` (`$lib/scans.svelte.ts`), which rides `scannerStatus`; its `found` (works added so far) tells an empty Home to read its rows again.
- Logs and plugin events use `Tail` (`$lib/tail.svelte.ts`): the page from the query, server pushes prepended (`merged`), the first page refetched on a timer only while the socket is down.
- API responses carry paths relative to the server that sent them. Pass every URL you render through `mediaUrl` (`$lib/tokens.ts`) so it works while a linked server is active.

## Sessions and devices

- Auth and refresh tokens live in `sessionStorage`, never `localStorage`, and go only to same-origin routes. Linked servers' keys stay in memory and go only to the server that issued them.
- **A new tab signs in as the open tab used last** (`lib/tabs.ts`) without sharing tokens: two tabs spending one refresh token read as replay and the server revokes both. The new tab makes a device code, the open one approves it over a `BroadcastChannel`, and the new tab redeems it for its own session. A duplicated tab drops its cloned `sessionStorage` and does the same. With no tab open, it's the sign-in screen.
- **No profile switcher**: a tab's session dies with the tab, and remembering several people would need `localStorage`. The web sets profile PINs (Account → Profile) and approves device codes (`DevicesTab`).
- **This browser is a device per user** (`deviceId`, keyed by who's signed in): the server refuses a device id that belongs to someone else.
- **Account deletion** (`DeleteAccount`): `accountDeletion` says what to ask for and whether it erases the server (the last administrator types "delete everything"). `accountDeleted` forgets the device id and lands on `gone`, or on `resetting`, which polls `serverInfo` through the restart until setup; other tabs follow when their session ends.

## Setup and admin

- **First run is `/welcome`** (drawn without the shell by `+layout.svelte`): create the administrator, add libraries through `FolderBrowser`, follow first scans with `ScanWatch`, offer `StorageFolders`. The TV links to it by QR code, so keep the path.
- **Server paths are picked by browsing, never only typed**: the browser can't see the server's disk. `FolderBrowser` is inline where a page has room; `FolderPicker` puts it in a dialog. `allowNew` accepts a typed folder that doesn't exist yet, for a new storage folder.
- A smart transcode mark (`markForSmartTranscoding`) is a hard signal to prepare a title next. "Mark for smart transcoding" covers every device with it on, "Smart transcode for this device" this browser alone; the queue is Account → Smart transcoding (`SmartTranscodingTab`). An offline copy is different: the original repackaged as one file to save.

## Playback

- **Quality starts where the viewer's `playbackPreferences.quality` says** (`startingChoice`: Original only when they asked for it) until they pick in the player, which is kept in `localStorage`. Its ceilings are the server's to hold. Auto asks for `adaptive` sessions and runs `AutoQuality` (`$quality`): stalls on the original reopen the session at the same position on the server's ladder below the original's bitrate, and hls.js adapts from there; a connection comfortably above the original for a minute, three minutes on, goes back. A pinned step sends its `bitrateBps` as `maxBitrateBps`.
- **A video transcode's playlist is the whole title** (on demand; see [`noflex-transcoder`](../backend/crates/noflex-transcoder/AGENTS.md#on-demand-transcoding)), so `startPositionMs` is `0`, hls.js starts at the resume point itself, and every seek is native. Fragments can wait on the encoder, hence `fragLoadPolicy`'s 50 s time to first byte.
- **Playback starts and ends in the dark** (`theater` in `Player`): the page dims under a curtain before the picture fades in, and the picture fades out before the page comes back. Stop it only through the player's `close()`; `closePlayer()` alone cuts it. Moving to the next episode keeps the player mounted, so it doesn't dim.
- **Leaving the player keeps it playing small** (`player.mini`, per browser in `noflex.miniPlayer`): a card that stays wherever it's dragged, held by its nearest corner (and against an edge within 24px of it), on a phone too, where it clears the bottom nav. It's the same `<video>`, so nothing restarts; only full size owns a history entry. Its buttons are play or pause at the top left and close at the top right, as in the app; a click anywhere else expands it. `showPlayback` ends what was playing first. A linked server's title closes instead, since the pages under it would query that server.
- **Touch screens drive the player from the middle** (`@media (hover: none)`): a tap shows or hides the controls rather than pausing, and further taps on one half skip by the viewer's step (`noflex.skipStep`, which the skip buttons and arrow keys share). The page under a full-size player can't scroll, or a drag on the player would move it, and Firefox for Android's toolbar with it.
- **A phone held upright gets the player as a page** (`pageMode`: `(hover: none) and (pointer: coarse) and (orientation: portrait) and (max-width: 599px)`, not in fullscreen unless the rotation is locked): the picture in a sticky 16:9 `.stage` with its controls (Subtitles and Settings at its top, the scrubber on its bottom edge), and `PlayerDetails` scrolling beneath: the title, then tabs (`Tabs line`, held under the picture) of an episode's seasons, the file's chapters or scenes to seek to, the cast, and More like this. A title or person opened from there keeps playing small, and the player gives up its history entry before navigating (`openFromDetails`): a replaced entry would leave the page beneath as a shallow state of the same navigation, which SvelteKit doesn't render again on Back. Everything that sits on the picture is placed within `.stage`, never the whole player; the up-next card and Playback info move below it there. Turning the phone sideways is the full-screen player; its fullscreen button also locks landscape where `screen.orientation.lock` works, and leaving fullscreen lets go.
- Settings → Lock rotation holds the current orientation, entering fullscreen for it as Chrome on Android requires. It's offered only on touch screens with fullscreen and `screen.orientation.lock`, so never on an iPhone, and hides once the browser refuses.
- **Text subtitles draw in `.cues`, not the browser's cue box**, which sits at the bottom of the whole `<video>`, letterbox bars and all. The chosen track runs `hidden` and its `cuechange` feeds the overlay, placed by `subtitleBottom` (`$player`) for the viewer's Position (`noflex.subtitlePlace`) and lifted clear of the controls while they show. Picture-in-picture hands the track back to the browser (`showing`), since the system's window draws it.
- **Online subtitles** are the subtitle menu → Search online… (`SubtitleSearch`). Its `Dialog` mounts in the player (`portal={root}`) so it shows in fullscreen, and the player's keys stand down while it's open. A download joins `subtitleTracks` at once, but a session lists its tracks when it starts, so picking one restarts the session at the same position.
- **Playing elsewhere** shares one Play-on menu and bar in the player and top bar:
  - NoFlex Connect (`lib/connect.svelte.ts`, `RemoteBar`, `ConnectPicker`) sends a title to another of the viewer's signed-in devices; `playWork` hands off while one is chosen.
  - Cast (`lib/cast.svelte.ts`; see [`cast/AGENTS.md`](../cast/AGENTS.md)) lists sessions in the same menu; Google's launcher button sits beside the menu, not in it.
  - AirPlay is Safari's own picker (`webkitShowPlaybackTargetPicker`) with the Simple Icons AirPlay mark. For an MSE stream Safari offers AirPlay only with the playlist beside it as a `<source>`; this has never run against a real Apple TV.
