# TV App

`solidtv/` is the NoFlex app for TVs: [SolidTV](https://solid-tv.github.io/solid/) (SolidJS over a WebGL renderer, with no DOM) from one `src/`, wrapped by a host per device family. Like every client it talks to the server only through GraphQL.

## Commands

Run inside `nix develop` from the repo root:

```bash
just tv install          # add `apple` for the NativeScript project's too
just tv dev              # http://localhost:5174, pointed at the demo server's address
just tv check            # gql.tada's schema types, tsc, documents against the schema, tests: the CI gate
just tv build [target]   # solidtv/dist/<target>; default: every web-based target
just tv package <target> # dist/tv/: tizen, webos, android, browser, firebolt, tvos, ios
just tv run [tvos|ios]   # simulator or paired device; needs a Mac
just tv assets           # regenerate the committed sprites, icons and font atlases
```

## Targets

A Vite mode per way a browser engine loads the app, with `__TARGET__` folding away the rest, and NativeScript where there's no browser.

| Target        | Host                                                                             | Build              | Plays through               |
| ------------- | -------------------------------------------------------------------------------- | ------------------ | --------------------------- |
| `browser`     | any page, including TV browsers (Vizio, Hisense, Titan OS, Xbox) as a hosted app | modern + legacy    | `<video>`, hls.js           |
| `tizen`       | `hosts/tizen`: Samsung, 2017 on (Tizen 3+)                                       | one classic bundle | same                        |
| `webos`       | `hosts/webos`: LG, 2016 on (webOS 3+)                                            | one classic bundle | same                        |
| `android`     | `hosts/android`: Android TV, Google TV, Fire TV                                  | modern + legacy    | same, in the system WebView |
| `firebolt`    | hosted URL on RDK (Comcast, Sky, Xumo)                                           | modern + legacy    | same                        |
| `tvos`, `ios` | `hosts/nativescript`                                                             | webpack            | AVPlayerLayer               |

- **Only `android` has run on a TV**, a TCL Google TV (Android TV 14) over `adb connect`. Test `browser` in Chrome, `tizen` and `webos` as their bundle from `file://` in Chrome, and `android` on an emulator or a TV. The Apple targets need a Mac and have never run.
- **Legacy chunks must parse as ES5** for webOS 3's Chrome 38, and CI doesn't check it: after changing the build, parse `dist/<target>/assets/*-legacy-*.js` with acorn at `ecmaVersion: 5`.
- **PlayStation isn't a target:** it needs Canvas2D, and renderer 2.x is WebGL only.

## Layout

Deliberately `web/`'s shape: the same aliases, and `pages/` for its `routes/`.

```
src/
├── index.tsx        # renderer setup, routes
├── theme.ts         # tokens ported from web/src/app.css, as 0xRRGGBBAA
├── lib/             # session, settings, playback, tokens, graphql, watch, ui, host, viewport, rows, focus
│   ├── graphql/     # documents (every operation), policies, cache (graphcache keys, updaters), tada + generated graphql-env.d.ts
│   └── player/      # VideoPlayer, the <video> engine, capability probe, WebVTT, trickplay
├── components/
│   └── player/      # the transport
└── pages/
hosts/               # tizen, webos, android, nativescript (tvOS and iOS)
scripts/             # asset generators
public/              # committed: Inter atlases, icon sprite, brand mark, their licenses
```

- Child files: [`src/components/player/AGENTS.md`](src/components/player/AGENTS.md), [`hosts/AGENTS.md`](hosts/AGENTS.md), [`hosts/android/AGENTS.md`](hosts/android/AGENTS.md), [`hosts/nativescript/AGENTS.md`](hosts/nativescript/AGENTS.md).
- `$codecs` is `lib/ts/codecSupport.ts`, shared with `web/` rather than ported; the Apple host reuses its codec strings and level walks. `$devices` is `lib/ts/device.ts`. See [`lib/AGENTS.md`](../lib/AGENTS.md).
- `tokens.ts` and `playback.ts` are ports of the web's: a fix to timing in `web/` belongs here too. Formatting, track choice, chapter stops and the token refresh are shared from `lib/ts/` (`$format`, `$tracks`, `$player`, `$refresh`).

## Host seam

Everything that differs goes through `host` (`lib/host.ts`): storage, capabilities, `createPlayer`, `exit`, `keepAwake`, `deviceName`, `awaitSetUp`, `listen`. Vite targets branch on `__TARGET__` inside it, so another target's code is dropped.

- **Nothing in `src/` may touch `document` or `window` at import.** NativeScript has no DOM: `hosts/nativescript/app/app.ts` calls `configureHost` before importing the app.
- Sessions are stored durably under `noflex.accounts`, one per person signed in: a TV is an appliance. Two tabs of the `browser` target share a refresh token and trip reuse detection, as the web's tab locks aren't ported.

## Reactivity

Signals only, no stores: Solid's stores are Proxies, and webOS 3's Chrome 38 has none.

- `reactive({...})` (`lib/state.ts`) is the web's `$state`: an object of signals read and written as plain properties (`app`, `player`, `ui`).
- **`on(() => obj().field)` runs whenever `obj` changes, not when `field` does.** Key on a memo, which notifies only when the value differs: `Player` keys per-title state on `mediaFileId`, as a restarted session is a new `playback` for the same file.
- `createQuery` (`lib/graphql.ts`) is what a page draws: a subscription that redraws whenever the cache learns something about what it shows. Variables returning null hold it with nothing to show.
- **Lists fetched with `request` are plain values the cache can't redraw:** grids, search, a series' seasons and episodes. Their changes live beside them: `userDataOf(work)` for play state (`lib/watch.ts`), `latest(work)` for a title still indexing (`lib/indexing.ts`). `Artwork` watches what it shows, so one `worksById` every 4 s covers the screen.

## Rendering

- **No DOM, no CSS.** `<view>` and `<text>` in a 2133×1200 space (`SCREEN`) fitted inside the window (`lib/viewport.ts`), colors as `0xRRGGBBAA` from `theme.ts`. A panel's resolution changes only sharpness, never how much fits: sizes are in that space, so lay out against `SCREEN`, never a literal 1920 or 1080.
- **The canvas's size is fixed at startup**, so `browser` reloads on resize. A window that isn't 16:9 gets bands by centering the root node, never by moving the canvas: `useMouse` reads window coordinates.
- **Video sits behind the canvas**, which clears to transparent, so anything drawn covers it. Never draw video into a GL texture: it loses HDR and hardware composition.
- **Text draws after quads**, until a quad with a non-zero `zIndex` flushes it. Put `zIndex` on the quad that covers text, not a parent (`Sheet`, `Nav`), or text shows through.
- **Text measures itself a frame late**, through `onEvent={{ loaded }}`'s `dimensions` (`Button`, `TextField`). Never estimate a width from the character count where text gets clipped to it.
- **The renderer only loads textures it would draw.** A node at `alpha={0}` never fires `loaded`, so a fade-in starts at `0.001` (`Artwork`). A node given an image it already has fires no `loaded` either (`Backdrop`).
- **Anything moving keeps the renderer drawing every frame.** No shimmer on skeletons, no spinning rings, `Spinner` only after a delay. The one exception is `indexingPulse`, shared, and only while a title on screen is indexing.
- **White means focused, and nothing else.** The primary action rests in the accent.
- A flex row doesn't relayout when a child changes width: `Button` asks its parent to. A row's `width` is its content's, so compare against the screen to ask what's in view (`revealInRow`).
- Never name a prop `on` on anything spread onto a node: it replaces the node's event method.
- SDF text only, in atlases covering Latin, Latin Extended-A, Greek and Cyrillic. CJK, Arabic, Hebrew and Indic titles don't render: one atlas can't hold them, and tvOS has no Canvas2D. Inter's `cv11`/`ss01`/`ss03` aren't applied: the generator can't select stylistic sets.
- **A poster flies between a card and its title**, both ways (`lib/morph.ts`, drawn by `Morph` in `Shell`), as the web's view-transition morph does: it carries the texture the source already shows, lands where the other side offers (`offerTitle`, `offerCard`), and fades in place if nothing does within 600 ms. Pages fade in as the route changes, rising a little unless a poster is in flight, since its landing spot is measured as the page stands.
- **Both ends of a flight hide their poster** (`hidden`), as the web's view transition does, so what flies is the poster and not a copy over it. **Nothing heavy draws under a flight** (`settled`): the title page holds its lower sections and `Backdrop` its crossfade until it lands, as on a TV that work takes the flight's frames and it lands in a jump. A card is measured at the lift it springs to (`LIFT`).
- **Rich motion is `richMotion()`** (`lib/motion.ts`): animations on (no reduced-motion preference) and an engine newer than the ES5 bundle's, whose TVs can't hold the frame rate. Anything beyond a node's own `transition` checks it. The values are the web's (`web/src/app.css`), and the app's too.
- **Motion from a `ref` goes through `enter`, `leave`, `fadeIn` or `rollIn`** (`lib/motion.ts`): a ref runs before its node is rendered, where `animate` does nothing, and a node hidden to animate in must never be left hidden.
- **Lists roll out as on the web** (`rollIn`): each card of a rail, a grid or a title page's chapters fades up `RISE`, 28 ms after the one before, at most 14 steps, as the list first appears. A grid's cards built by scrolling just appear. A card a poster is flying back to doesn't roll.
- Toasts rise in on the spring and drift out (`Toaster`); sheets slide in from the right and away on Back (`Sheet`), but a pick acts and closes at once.
- **Loading holds its shape** (`components/Skeleton.tsx`): each placeholder is the real layout's geometry: `TitleSkeleton`, `HomeSkeleton`, `GridSkeleton` (posters with captions, or Live TV's cards), and `RailSkeleton` standing in a `Column` where a rail will be, posters or wide. Never one shape for every page.
- **Playing dims the lights, and leaving brings them up** (`theater` in `theme.ts`): `App` fades the page to the video plane's black and the controls come up into it; leaving, `Player.close` raises a black veil over the video (`player.veiled`), the player goes, and the veil lifts off the page. Every way in and out goes through these.
- Gradients are dithered (`lib/dither.ts` replaces the renderer's `linearGradient`): a tint fading across the screen bands in 8 bits otherwise.
- Use `gradient(colors, toward.down)` from `theme.ts`, not a bare `linearGradient` angle: the shader's π/2 runs right to left.
- Ask the server for the size a box needs (`sized`): texture memory is the budget on a TV.

## Focus and keys

- `App.tsx` maps keys. The framework reads `event.key` before `keyCode`, so list the names TVs report, not just codes.
- `useMouse` focuses a child directly, which a row's scroller never hears about: whatever sits in a row calls `revealInRow` a tick after focus.
- `Keyboard` and `PinPad` take keys in the capture phase, ahead of focus: Backspace erases until a field is empty and then means Back, and a remote with digits types a PIN. The Siri Remote's Menu arrives as Backspace, so tvOS skips it.
- Back (`Shell.tsx`): a title goes back, a destination opens the nav, the nav goes Home, Home's nav leaves. On tvOS leaving returns false so the system takes the press, as App Review expects.
- Anything that takes focus gives it back (`Sheet`, `Player` restore `activeElement`). The page stays mounted under the player at `alpha={0}`, so Back lands on the same card.
- Don't let focus jump when data arrives: `Title` shows Play for a series from the start.
- A `Row`'s or `Column`'s children need sizes; rails state `height`.
- **Rows stacked in a `Column` whose items line up across rows are `KeyRow`s, not `Row`s.** A `Row` refocuses the item it last held, so Up and Down wander; `KeyRow` takes the one under the item focused (`Keyboard`, `PinPad`, `Login`'s fields and buttons).
- **Holding OK opens a card's menu** (`useHold` in `WorkCard`): a key still down at the threshold is a hold, except on webOS, whose OK may send no key-up, so a key there must have repeated by then. Android's WebView marks no repeats, so `index.tsx` sets `Config.inferKeyRepeat` there, which also drops the hold's trailing repeats.
- `Keyboard` owns the caret and types at it; a page hands `onCaret` to its `TextField`. Given `onVoice`, a mic key beside Backspace dictates through `host.listen` (Search, where the host can listen). Given `shortcuts`, it keeps a row above the keys for whole strings, empty or not, so the keys never move as it changes (`addressShortcuts`).
- A keyboard beside fields takes `onLeft` back to them (`Login`), and a field chosen before it's typed into draws its focus.
- `KeepAliveRoute` keeps Home and Browse with their focus and scroll; `props.isAlive` says whether they're showing. **A hidden kept page still reacts:** `useParams` goes blank (`Browse` holds its last value) and late data still autofocuses, so `Shell` moves focus off any hidden page.
- **Every other page is rebuilt on Back, and finds its place again** (`lib/focus.ts`). What focus should return to carries a `place` prop: `WorkCard` (`work:<id>`, or `grid:<index>` in a `WorkGrid`), `SettingRow`. Shell keeps the last one per page, and one that mounts or changes into the place sought calls `offer` and takes focus, selecting and scrolling each row and column above it. A grid claims its index and opens there; `createPagedWorks` keeps every page it fetched for it. A key press ends the search, so late data never moves the viewer. Focus inside something `aside` (a `Sheet`) leaves the page's place as it was. Add `KEPT_ALIVE` in `Shell` with any new `KeepAliveRoute`.
- **Don't hold focus in `<For>` over refetched data.** New objects rebuild every row, destroying the focused one with no event. Use `<Index>`.
- **Something that can be removed while it holds focus hands it on** with `onDestroy={handFocusOn}` (`WorkCard`, `Rail`): a rail losing the card, or a shelf emptying. `onDestroy` runs only on the node removed itself, not on what's inside it.
- **A page with nothing to focus gives focus to the nav** (`focusNavigation`): an empty state with no action does, rather than hold it where nothing's drawn.
- A numbered `forwardFocus` counts children as they stand. Put what takes focus first and use `0` (`Search`, `Login`).
- The nav's rows shrink (`itemSize`) before the list runs under the status dot.
- **Holding OK on a `WorkCard` opens its menu** (`CardMenu`, which `Shell` draws), through `useHold`: a tap opens the title as OK comes up, or once the hold time passes on a remote that sends no key-up. The `Menu` key (ContextMenu, Info) opens it at once.
- What a title offers lives in `lib/actions.ts`, which `Title` and `CardMenu` share. A change to how one plays, marks or labels a title goes there.

## GraphQL

urql (`@urql/core`) with graphcache's normalized cache, typed by gql.tada. `lib/graphql.ts` is the client; `lib/graphql/` holds the rest.

- **Write operations in `graphql/documents.ts` with `graphql()`**, fragments passed as dependencies. Types come from `graphql-env.d.ts`, which `npm run gql:generate` writes from the SDL snapshot and `npm run check` regenerates first: commit it with the schema change it follows. Never type a result by hand at the call site.
- **Every query has a policy in `graphql/policies.ts`**, which `createQuery` and `request` both follow and `graphql.test.ts` pins. Change it on purpose, with a reason where it isn't the default:

  | Policy              | Queries                                                                                                                                       | Why                                                   |
  | ------------------- | --------------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------- |
  | `cache-and-network` | `Home`, `CategoryShelves`, `CategoryWorks`, `LibraryWorks`, `Collections`, `Search`, `WorkDetail`, `MediaFiles`, `ChildPage`, `LiveChannels`   | what pages browse: paint from the cache, then refresh |
  | `network-only`      | `ServerInfo`, `Bootstrap`, `Libraries`, `RememberedProfiles`, `MyDevices`, `WorksById`, `MySmartMarks`, `PreparedVersions`, `SmartMarksForWork`, `LiveGuide`, `ServerActivity` | live, session-bound or status: the cache can't know it |
  | `cache-first`       | `WorkCrumb`                                                                                                                                   | stable; mutations keep the cache's copy current       |

- A `request` under `cache-and-network` answers from the cache when it has the whole answer, and the refresh runs on into the cache.
- **What playing a title or a card's menu needs goes through `lookup`**, cache-first, as the web's `CacheOrNetwork`: `WorkDetail`, `MediaFiles` and `ChildPage`, listed in `LOOKUPS`. `preload` fills the cache the same way, without asking when it already has the answer.
- Mutations and subscriptions always go to the server.
- **Graphcache keys entities by `id`; a type without one is listed in `graphql/cache.ts`**, embedded (`UserData`, connections, images) or keyed by a natural key (`UserPreference` by `key`). Select `id` on anything that has one, or graphcache can't share it across queries.
- **A mutation whose answer doesn't name what it changed needs an updater** in `graphql/cache.ts`: the play-state mutations answer with a bare `UserData`, written onto the work they targeted. Marking a series or season invalidates its children's lists and play state, which the server changed without saying.
- Auth is `send`, urql's `fetch`: the active viewer's token from `tokens.ts`, one refresh and retry when refused, and the same `ApiError` or unreachable messages the pages show. `noRefresh` is for signing in and asking about sessions this TV holds.
- `lib/live.ts` stays on `graphql-ws` directly rather than urql's `subscriptionExchange`: its retries, refusal handling and `onLive` are the TV's own, and nothing it receives belongs in the cache.

## Signing in

- A code comes first (`createDeviceCode`, then `pollDeviceCode` every 3 s); the password is the fallback. `QrCode` draws the approval URL with `&code=`, which the web's Devices tab fills in, as quads, so no host draws anything.
- **A phone sets the TV up** (`lib/setUp.ts`). On Find your server and Sign in, a host with `awaitSetUp` announces the TV as `_noflex-tv._tcp`; the viewer's phone approves a device code made out to it and sends `{server, code, from}`. The TV hands out nothing, and never leaves a server someone is signed in to here. Only Android listens: webOS and Tizen apps can't accept a connection.
- A code lives 10 minutes and renews three times. A TV's clock can be wrong, so a nonsensical `expiresAt` counts as 10 minutes.
- **What a remote is no good at goes to a browser** through `HandOff`: the address and a QR code of it, except for a loopback address. An unconfigured server polls `serverInfo` every 5 s (`checkSetup`); an admin's empty Home points at the web's `/welcome` and refetches as `serverActivity` reports a scan adding things.

## Who's watching

A TV keeps a session for everyone who has signed in on it (`lib/tokens.ts`), and `pages/Profiles.tsx` asks whose to use. The tiles are only people who signed in here: the server lists its users to nobody.

- **One active account launches straight in; anything else asks.** Switch profile is always in the nav, as it's also how a second person gets added.
- **A PIN is checked by the server, never here:** `unlockSession` and `lockSession`. A refresh refused with `SESSION_LOCKED` returns to the tiles and keeps the account.
- **An account whose session ended keeps its tile**, marked "Sign in again", so the row doesn't reshuffle. Only Sign out and Remove take anyone off the TV. `rememberedProfiles` finds these and refreshes names, pictures and PINs; a tile's picture comes from it, as `viewer.avatarUrl` stops loading once its session locks.
- **Each account has its own device id** (`Account.deviceId`, `thisDeviceId`): the server refuses an id that's another user's. So the TV is in the Connect list of whoever is watching only.
- **Switching viewer calls `resetCache` and `resetLive`.** A new urql client and an empty cache replace the last viewer's, and every `createQuery` starts over empty, so an answer still on its way lands where nobody reads it; the shared socket reconnects as the new viewer. `App` clears kept pages, closes the player and returns to `/`.
- Sign out removes only the active account. Change server forgets everyone, since sessions belong to the server that issued them, so Settings asks first, with Stay chosen.

## NoFlex Connect

The viewer's other devices play on this TV and steer it. `lib/remote.ts` is the receiver; `lib/live.ts` is `graphql-ws` with every subscription on one socket. A subscription the server rejects retries with backoff and never counts as live.

- `startRemote` subscribes to `deviceCommands` and calls `reportDeviceState` every 5 s, which also keeps the TV listed as online, and at once when the player starts, pauses or seeks. Live TV isn't reported: a state needs a work.
- **`Player` hands over its transport** (`setTransport`), so a command acts as the remote would. `LOAD` ends the session (`Transport.finish`) and calls `playWork` with only the title's id, so the TV picks the version it plays best.
- tvOS and iOS don't listen: NativeScript has no `WebSocket` (`canSubscribe`).

## What's trimmed

Administration stays in the web client and the apps; admins get the status dot (`ServerStatus`). Settings (`pages/Account.tsx`) has what a viewer changes from the couch. Also left out: watch together, linked servers (rails and search stay on the home server), external login (a device code covers it), Live TV's grid and recording rules, photo slideshows, downloads, library management, filters, per-title admin.

## Conventions

- Files start with the SPDX header; `package.json` carries `license`.
- Import through `$lib`, `$components`, `$pages`, never `../../`. Only `theme.js` is relative.
- Type sizes are the web's scaled for ten feet. Nothing under `type.caption` except secondary lines at 22.
- Icons are Phosphor through `Icon`. Device brands are `simple-icons` marks (a dev dependency) packed into the committed sprite as `mark-*`, so nothing ships but pixels; `BRAND_ICONS` in `pages/Account.tsx` maps them. Add either to `ICONS` or `MARKS` in `scripts/build-icons.mjs`, then `just tv assets`.
- A GraphQL field added to a card costs every card on Home. Detail-only fields go on `WORK_DETAIL`.
