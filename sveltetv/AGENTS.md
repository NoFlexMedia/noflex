# Svelte TV client

- Follow [web's Svelte conventions](../web/AGENTS.md#code): runes, snippets, feature components, and aliases for imports outside the feature. The TV scene uses Svelte TV nodes and snippets, not HTML/CSS controls.
- Use `View` and `Text` for scene prop spreads, and `Row`, `Column` or keyed virtual lists to move and reveal focus. A key handler returns true only when it consumes the key.
- Keep app-wide reactive services in `src/lib/*.svelte.ts`. Houdini validates `src/lib/graphql/*.gql` against the same committed SDL as web. Preserve the TV's per-viewer device sessions and pass asset/stream paths through the owning server's URL helpers.
- Keep ten-foot layout and focus treatments in line with [DESIGN.md](../DESIGN.md). Use `src/theme.ts` and the artwork, font and icon assets in `public/`.
- **Chips and counts are only `Chip`, `StatusChip` and `Badge`** in `src/components/` ([DESIGN.md](../DESIGN.md#chips-and-badges)). A chip is a flex row padded alike on both sides, so its width is its label as the renderer measures it: never size one from the label's length, and never build a capsule with a label of your own. `src/components/Chip.test.ts` mounts them under jsdom and holds both insets equal; `src/components/chips.test.ts` fails on a capsule with a label anywhere else.
- **Titles and names go through `ScriptText`**, never a bare `text`. The Inter atlases hold only Latin, Greek and Cyrillic (`src/lib/atlasRanges.ts`, which `scripts/build-fonts.mjs` renders), and the renderer has no font fallback: `ScriptText` draws any other script with the platform's fonts on a canvas (`src/lib/scripts.ts`, `src/lib/canvasText.ts`), and falls back to an `alternatives` name the atlas can draw where it can't.
- Read and send provider ids only through `src/lib/externalIds.ts`. They're opaque `{namespace, value}` pairs: send every one a title has, and never branch on a namespace.
- **Draw scene icons and the mark as vectors** so the renderer rasterizes them at device size. Add icons as `?vector` imports in `src/lib/icons.ts` and draw them through `Icon`. Keep them to filled paths: text, strokes and effects pull the framework's full SVG rasterizer into the bundle, so outline them at authoring time instead, as `npm run assets:icons` does for the player's skip arrows (`src/icons/seek-*.svg`, one per step) besides the launcher and pre-canvas splash artwork.
- **Gradients are dithered** (`src/lib/shaders.ts`, registered in `main.ts` with `defaultShaders: false`): an 8-bit framebuffer bands a dark gradient, and crossing scrims band into blocks.
- A view's `color` tints its `src` texture. Put artwork in a view of its own over a coloured placeholder.
- A `Sheet` whose list arrives after it opens passes `page`, so the list rebuilds and its `autofocus` row takes focus with the column's selection.
- **Home and a category's shelves are `HeroRails`**: `FocusHero` describes the card `WorkCard` reports through the `FOCUSED_WORK` context, and the rails sit clipped under it, so cards there pass `captions={false}`. Keep `FocusHero` a fixed height (`HERO_TEXT`): the rails' place is computed from it.
- Audiobooks play in `AudiobookPlayer` through `src/lib/audiobook.svelte.ts`, which stitches a recording's parts into one book; `playWork` hands an `AUDIO_BOOK` to it.
- The TV has no ebook reader. Ebooks stay out of its navigation, Home, search and grids, and an ebook's page says to read it on another device.
- Keep the canvas transparent over native playback on Android. Read [`hosts/android/AGENTS.md`](hosts/android/AGENTS.md) before changing its WebView or Media3 integration.
- The webOS and Tizen packages run from `file://`: keep the code in one classic ES5 script and embed fonts and `?vector` data so the renderer needs no local-file fetch for them. Test sign-in and playback against the server from the app's actual origin.

## Signing in

- **TVs nearby is Android-only.** While the TV is choosing a server or signing in, [`src/lib/setUp.svelte.ts`](src/lib/setUp.svelte.ts) calls `awaitSetUp` in `src/lib/host.ts` to advertise `_noflex-tv._tcp`. The signed-in phone approves a device code and sends `{server, code, from}` to `POST /setup`; the TV uses that code to sign in.
