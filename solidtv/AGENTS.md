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
| `android`     | `hosts/android`: Android TV, Google TV, Fire TV                                  | modern + legacy    | Media3 ExoPlayer            |
| `firebolt`    | hosted URL on RDK (Comcast, Sky, Xumo)                                           | modern + legacy    | same                        |
| `tvos`, `ios` | `hosts/nativescript`                                                             | webpack            | AVPlayerLayer               |

- **Only `android` has run on a TV** (a TCL Google TV). Test `browser` in Chrome, `tizen` and `webos` as their bundle from `file://` in Chrome, `android` on an emulator or a TV. The Apple targets have never run.
- **Legacy chunks must parse as ES5** for webOS 3's Chrome 38, and CI doesn't check it: after changing the build, parse `dist/<target>/assets/*-legacy-*.js` with acorn at `ecmaVersion: 5`.
- PlayStation isn't a target: it needs Canvas2D, and the renderer is WebGL only.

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
- `$codecs`, `$devices`, `$format`, `$tracks`, `$player`, `$refresh` come from [`lib/ts/`](../lib/AGENTS.md), shared with `web/` rather than ported.
- `tokens.ts` and `playback.ts` are ports of the web's: a timing fix in `web/` belongs here too.

## Host seam

Everything that differs goes through `host` (`lib/host.ts`): storage, capabilities, `createPlayer`, `exit`, `keepAwake`, `deviceName`, `awaitSetUp`, `listen`. Vite targets branch on `__TARGET__` inside it, so another target's code is dropped.

- **Nothing in `src/` may touch `document` or `window` at import.** NativeScript has no DOM: `hosts/nativescript/app/app.ts` calls `configureHost` before importing the app.

## Reactivity

Signals only, no stores: Solid's stores are Proxies, and webOS 3's Chrome 38 has none. `reactive({...})` (`lib/state.ts`) is the web's `$state`.

- **`on(() => obj().field)` runs whenever `obj` changes, not when `field` does.** Key on a memo, which notifies only when the value differs (`Player` keys on `mediaFileId`).
- `createQuery` (`lib/graphql.ts`) is what a page draws: it redraws whenever the cache learns something about what it shows.
- **Lists fetched with `request` are plain values the cache can't redraw** (grids, search, a series' seasons and episodes). Their changes live beside them: `userDataOf(work)` for play state (`lib/watch.ts`), `latest(work)` for a title still indexing (`lib/indexing.ts`).

## Rendering

The motion and loading design is in [`DESIGN.md`](../DESIGN.md); these are the renderer's rules.

- **No DOM, no CSS.** `<view>` and `<text>` in a 2133×1200 space (`SCREEN`) fitted inside the window (`lib/viewport.ts`). Lay out against `SCREEN`, never a literal 1920 or 1080: a panel's resolution changes only sharpness.
- **The canvas's size is fixed at startup**, so `browser` reloads on resize.
- **Video sits behind the canvas**, which clears to transparent, so anything drawn covers it. Never draw video into a GL texture: it loses HDR and hardware composition.
- **Text draws after quads**, until a quad with a non-zero `zIndex` flushes it. Put `zIndex` on the quad that covers text, not a parent, or text shows through.
- **Text measures itself a frame late** (`onEvent={{ loaded }}`). Never estimate a width from the character count where text gets clipped to it.
- **The renderer only loads textures it would draw.** A node at `alpha={0}` never fires `loaded`, so a fade-in starts at `0.001`.
- **Anything moving keeps the renderer drawing every frame**, which old TVs can't afford: rich motion checks `richMotion()` (`lib/motion.ts`).
- **A node's `transition` settings must be one constant object per prop**: the renderer retargets an animation in flight only when it's handed the same settings object. A signal that picks a transition is set in `createComputed`, not `createEffect`, or the props change under the old one first.
- **Motion from a `ref` goes through `enter`, `leave`, `fadeIn` or `rollIn`** (`lib/motion.ts`): a ref runs before its node is rendered, where `animate` does nothing.
- A flex row doesn't relayout when a child changes width; a row's `width` is its content's, so compare against the screen to ask what's in view (`revealInRow`).
- Never name a prop `on` on anything spread onto a node: it replaces the node's event method.
- Gradients go through `gradient(colors, toward.down)` (`theme.ts`), which `lib/dither.ts` dithers; never a bare `linearGradient` angle.
- SDF text only, in atlases covering Latin, Latin Extended-A, Greek and Cyrillic. CJK, Arabic, Hebrew and Indic titles don't render: one atlas can't hold them, and tvOS has no Canvas2D.
- Ask the server for the size a box needs (`sized`): texture memory is the budget on a TV.

## Focus and keys

- `App.tsx` maps keys. The framework reads `event.key` before `keyCode`, so list the names TVs report, not just codes.
- Anything that takes focus gives it back (`Sheet`, `Player` restore `activeElement`). The page stays mounted under the player, so Back lands on the same card.
- Don't let focus jump when data arrives: show a control from the start (`Title`'s Play for a series).
- A `Row`'s or `Column`'s children need sizes; rails state `height`.
- `useMouse` focuses a child directly, which a row's scroller never hears about: whatever sits in a row calls `revealInRow` a tick after focus.
- **Rows whose items line up across rows are `KeyRow`s, not `Row`s**: a `Row` refocuses the item it last held, so Up and Down wander.
- **`KeepAliveRoute` pages still react while hidden**: `useParams` goes blank and late data still autofocuses, so `Shell` moves focus off them. Add any new one to `KEPT_ALIVE` in `Shell`.
- **Every other page is rebuilt on Back and finds its place again** (`lib/focus.ts`): what focus should return to carries a `place` prop, and calls `offer` when it mounts.
- **Don't hold focus in `<For>` over refetched data.** New objects rebuild every row, destroying the focused one with no event. Use `<Index>`.
- **Something removed while it holds focus hands it on** with `onDestroy={handFocusOn}`. `onDestroy` runs only on the node removed itself, not on what's inside it.
- **A page with nothing to focus gives focus to the nav** (`focusNavigation`).
- A numbered `forwardFocus` counts children as they stand: put what takes focus first and use `0`.
- What a title offers lives in `lib/actions.ts`, shared by `Title` and `CardMenu`.

## GraphQL

urql (`@urql/core`) with graphcache's normalized cache, typed by gql.tada. `lib/graphql.ts` is the client; `lib/graphql/` holds the rest.

- **Write operations in `graphql/documents.ts` with `graphql()`.** Types come from `graphql-env.d.ts`, which `npm run check` regenerates from the SDL snapshot: commit it with the schema change. Never type a result by hand.
- **Every query has a policy in `graphql/policies.ts`**, pinned by `graphql.test.ts`. Change it on purpose.
- **Graphcache keys entities by `id`; a type without one is listed in `graphql/cache.ts`.** Select `id` on anything that has one, or graphcache can't share it across queries.
- **A mutation whose answer doesn't name what it changed needs an updater** in `graphql/cache.ts`.
- A GraphQL field added to a card costs every card on Home. Detail-only fields go on `WORK_DETAIL`.

## Signing in

- **A phone sets the TV up** (`lib/setUp.ts`): a host with `awaitSetUp` announces the TV as `_noflex-tv._tcp`, and the phone sends `{server, code, from}` for a device code it approved. Only Android listens: webOS and Tizen apps can't accept a connection.

## Who's watching

A TV keeps a session for everyone who has signed in on it (`lib/tokens.ts`), and `pages/Profiles.tsx` asks whose to use.

- **A PIN is checked by the server, never here** (`unlockSession`, `lockSession`).
- **Each account has its own device id** (`Account.deviceId`): the server refuses an id that's another user's.
- **Switching viewer drops everything of the last one's** (`resetCache`, `resetLive`): every `createQuery` starts over empty.

## NoFlex Connect

The viewer's other devices play on this TV and steer it. `lib/remote.ts` is the receiver; `lib/live.ts` is `graphql-ws` with every subscription on one socket.

- `Player` hands over its transport (`setTransport`), so a command acts as the remote would.
- tvOS and iOS don't listen: NativeScript has no `WebSocket` (`canSubscribe`).

## What's trimmed

Administration stays in the web client and the apps; admins get the status dot (`ServerStatus`). Also left out: watch together, linked servers, external login, Live TV's grid and recording rules, photo slideshows, downloads, library management, filters, per-title admin.

## Conventions

- Import through `$lib`, `$components`, `$pages`, never `../../`. Only `theme.js` is relative.
- Nothing smaller than `type.caption`, except secondary lines at 22.
- Icons go through `Icon`; device brands are `mark-*` in the committed sprite (`BRAND_ICONS`). Add either to `ICONS` or `MARKS` in `scripts/build-icons.mjs`, then `just tv assets`.
