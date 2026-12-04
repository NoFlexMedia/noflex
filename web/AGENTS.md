# Web Client

`web/` is the SvelteKit client (Svelte 5 runes, static adapter with an `index.html` fallback), talking to the server only through GraphQL via [Houdini](https://houdinigraphql.com). The server embeds `build/` at compile time and serves it same-origin.

## Commands

Run inside `nix develop` from `web/`:

```bash
npm install
npm run dev     # Vite dev server; proxies the API to http://127.0.0.1:28793
npm run check   # svelte-kit sync + svelte-check — CI gate
npm run build   # writes build/, which the next noflex-server build embeds
```

## Layout

- `src/routes/` — one route per page. `+page.ts` loaders start the page's query so hover-preloaded links paint from the cache.
- `src/components/` — shell, cards, rails, player, and one folder per feature (`admin/`, `account/`, `detail/`, `livetv/`).
- `src/components/ui/` — bits-ui primitives (dialog, menu, select, tabs, tooltip, segmented) wrapped in the app's styles. Reach for these before writing a new control.
- `src/lib/` — session, playback, and UI state, plus helpers: `ui.svelte.ts` (`toast`, `attempt`, `confirmAction`, `poll`), `graphql.ts` (store helpers), `format.ts` (display formatting).
- `src/lib/graphql/*.gql` — shared fragments and documents used by loaders and `lib/`. Component-only documents sit inline in `graphql(...)`.
- `$codecs` — `lib/ts/codecSupport.ts`, shared with `solidtv/`. See [`lib/AGENTS.md`](../lib/AGENTS.md).
- `src/client.ts` — the Houdini client: auth headers, one refresh-and-retry, transport errors as GraphQL errors. `src/lib/live.ts` carries subscriptions over `graphql-ws`, and `src/lib/liveQuery.svelte.ts` follows a query the server pushes.
- `src/app.css` — design tokens (`--bg`, `--text-2`, `--accent`, `--r`, ...) and shared classes (`btn`, `field`, `chip`, ...).

## Conventions

- **Import through aliases.** Anything outside the current feature folder comes from `$components/...` or `$lib/...`, never `../../`. Relative imports are only for files within one feature folder (`admin/` ↔ `admin/status/`).
- Components are Svelte 5 with runes (`$state`, `$derived`, `$effect`, `$props`) and plain-JS `<script>` blocks; `src/lib/` modules are TypeScript.
- Every file starts with an SPDX header — `<!-- SPDX-License-Identifier: AGPL-3.0-only -->` in `.svelte`.
- GraphQL documents are validated against the server's committed SDL snapshot (`backend/crates/noflex-graphql/tests/snapshots/schema.graphql`). A backend schema change regenerates that snapshot first; then update documents here.
- Home lists 24 `WorkFull`s, so each field there costs 24 times over. What only the title page draws goes on `WorkDetail` instead, as `attributions` does.
- `Artwork` handles a title still indexing, and asks `lib/indexing.svelte.ts` to watch it. One `worksById` covers the screen, and the answer goes through the normalized cache, so nothing else has to refetch. A linked server's title isn't followed.
- **Don't poll what the server pushes.** Admin status (`serverActivity`, `activeStreams`, `scannerStatus`, `searchIndexStatus`) goes through `LiveQuery`: its subscriptions while the socket is up, its query on a timer only while it's down, which is also how `error` says the server isn't answering. So do the transcoding queue's counts and page (`optimizedVersionStats`, `optimizedVersions`). A view following scans uses `ScanWatch` (`$lib/scans.svelte.ts`), which rides `scannerStatus`; its `found` (works added so far) is when an empty Home reads its rows again. Logs and plugin events follow their ring with `Tail` (`$lib/tail.svelte.ts`): the page from the query, what the server captures after it pushed in front (`merged`), the first page refetched on a timer only while the socket is down.
- Wrap user-triggered mutations in `attempt(...)` so failures surface as toasts and successes can confirm with one.
- **Removals are declarative.** Select `id @Session_delete` on what the mutation returns, or `...Preferences_remove` for a type keyed on something else, and tag the query's field with `@list`; a connection needs `edges { node }` for that. Refetch only where a row leaving mid-action has side effects: `leaveWatchRoom` would otherwise re-trigger the page's auto-join.
- A list returned by a mutation doesn't update a query: Houdini stores it under the mutation's own key. Only records it can key update, and `cache.get(...).delete()` repaints no list without `@list` (`Session` rows stayed on screen until a reload).
- Icons are [Phosphor](https://phosphoricons.com), imported per icon from `phosphor-svelte/lib/<Name>` (deep imports keep dev builds fast) and rendered directly — no wrapper component, no hand-drawn icons. The root `IconContext` defaults them to 20px and `aria-hidden`; pass `weight` for emphasis (`"fill"` for transport controls and ratings) and an `aria-label` plus `aria-hidden="false"` when an icon carries meaning alone. Import the `*Icon` alias when a name shadows a global (`ImageIcon`). Data that picks an icon holds the component, not a name string.
- Device brands Phosphor lacks are [Simple Icons](https://simple-icons.org), through `DeviceIcon` and nowhere else; see the design language in the root `AGENTS.md`. It has no per-icon entry points, so its named imports are what tree-shaking keeps.
- Hand-drawn SVG is for the particular non-icon graphics an icon set can't provide: the logo (`BrandMark`), data drawings (`admin/status/Spark`), and progress rings (the up-next countdown in `Player`).
- Style with the tokens in `app.css`; don't hard-code colors or radii.
- The CSP is strict (`style-src 'self'`, no `data:`). Never write static `style="…"` attributes — use `style:prop={…}` directives, which Svelte applies through the CSSOM.
- Auth and refresh tokens live in `sessionStorage`, never `localStorage`, and are sent only to same-origin routes. Linked servers' keys stay in memory and go only to the server that issued them.
- **A new tab starts signed in as the open tab used last** (`lib/tabs.ts`). Tokens never cross tabs, since two tabs spending one refresh token read as replay and the server revokes both: the new tab makes a device code, the open one approves it over a `BroadcastChannel`, and the new tab redeems it for a session of its own. A duplicated tab (cloned `sessionStorage`) drops what it inherited and does the same. With no tab open, it's the sign-in screen.
- **No profile switcher here.** A TV and the apps keep a session per person and ask who's watching; a tab's session dies with the tab, so signing out of one tab and in as someone else makes two people, and remembering several would mean `localStorage`. The web's part is the PIN that guards a profile there (Account → Profile) and approving a device's code, as someone else for an administrator (`DevicesTab`).
- **Deleting an account** is Account → Profile (`DeleteAccount`), and `accountDeletion` says whether it asks for a password or the username and whether it erases the server. The last administrator is warned, then types "delete everything" with their password. Afterwards `accountDeleted` forgets the device id and lands on the `gone` phase, or `resetting`, which polls `serverInfo` through the server's restart until setup. Anyone else's tab follows a reset there when its session ends.
- **This browser is a device per user** (`deviceId`, keyed by who's signed in). The server keeps a device per user and refuses an id that's someone else's, so one id shared by two people left the second unregistered.
- API responses use paths relative to the server that sent them. Pass any URL you render through `mediaUrl` (`$lib/tokens.js`), so it works while a linked server is active.
- A smart transcode mark is a hard signal to prepare a title next (`markForSmartTranscoding`). "Mark for smart transcoding" is for every device with it on, "Smart transcode for this device" for this browser alone; the queue is Account → Smart transcoding (`SmartTranscodingTab`). An offline copy is different: the original repackaged as one file to save.
- A dropdown's `SubContent` goes in its own `DropdownMenu.Portal`, or the parent menu's `overflow` clips it to nothing.
- **First run is `/welcome`** (`routes/welcome`, drawn without the shell by `+layout.svelte`). Creating the administrator goes there before signing in, so an empty home is never seen. It adds libraries (kind → folders through `FolderBrowser` → name, with advanced options folded away), follows their first scans with `ScanWatch` (`lib/scans.svelte.ts`), and offers storage folders (`StorageFolders`, also in Administration → Server). The TV links to it by QR code, so keep the path.
- **Server paths are picked by browsing, never only typed**: the browser can't see the server's disk. `FolderBrowser` is the browser itself, inline where a page has room (`/welcome`), and `FolderPicker` puts it in a dialog. `allowNew` lets a typed folder that doesn't exist yet be picked, for a new storage folder.
- Layouts must work at phone width; check the mobile nav and sheets when you change a page.
- **Playing on another device** has two shapes, and the player and the top bar look alike for both. NoFlex Connect (`lib/connect.svelte.ts`, `RemoteBar`, `ConnectPicker`) sends a title to another signed-in device of the viewer's, and `playWork` hands off while one is chosen. AirPlay is Safari's own: the player shows the system picker (`webkitShowPlaybackTargetPicker`) with the AirPlay mark from Simple Icons, since Phosphor has none. For a stream played through MSE, Safari offers AirPlay only with the playlist beside it as a `<source>`; that is untested on a real Apple TV.
- **Cast is the third way to play elsewhere**, in `lib/cast.svelte.ts` and `cast/AGENTS.md`: a session shows in the same Play-on menu and bar as a NoFlex device, and Google's own launcher button sits beside the menu, not in it.
- **Leaving the player keeps it playing small** (`player.mini`): back, Escape and the back arrow shrink it to a card in a corner, dragged to any corner and resized from the one facing in, or a bar above the phone navigation, swiped down to close. It's the same `<video>` either way, so nothing restarts. Only full size owns a history entry. Playing something else ends what was playing first (`showPlayback`). It's per browser (`noflex.miniPlayer`, the player's settings), and a linked server's title closes instead, since the pages under it would be asking that server.
- **Quality is Original until the viewer picks** (the player's settings menu, kept per browser in `localStorage`). Auto asks for `adaptive` sessions and runs `AutoQuality` (`$quality`): stalls on the original reopen the session at the same place on the server's ladder, below the original's bitrate, and hls.js adapts along it from there; a connection comfortably above the original for a minute, three minutes on, goes back. A pinned step is its `bitrateBps` as `maxBitrateBps`. Seen working against throttled Chrome: the 1080p original stalled at 1.2 Mb/s and settled on 360p.
- **Subtitles from online** are the player's subtitle menu → Search online… (`SubtitleSearch`). Its `Dialog` mounts in the player (`portal={root}`) so it shows in fullscreen, and the player's keys stand down while it's open. A download joins `subtitleTracks` at once, but a session lists what it delivers when it starts, so picking one restarts the session at the same place.
- **A video transcode's playlist is the whole title** (on demand, see `backend/AGENTS.md`), so `startPositionMs` is `0`, hls.js starts at the resume point itself, and every seek is native. Its fragments can wait on the encoder, hence `fragLoadPolicy`'s 50 s.

