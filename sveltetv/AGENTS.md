# Svelte TV client

- Follow [web's Svelte conventions](../web/AGENTS.md#code): runes, snippets, feature components, and aliases for imports outside the feature. The TV scene uses Svelte TV nodes and snippets, not HTML/CSS controls.
- Use `View` and `Text` for scene prop spreads, and `Row`, `Column` or keyed virtual lists to move and reveal focus. A key handler returns true only when it consumes the key.
- Keep app-wide reactive services in `src/lib/*.svelte.ts`. Houdini validates `src/lib/graphql/*.gql` against the same committed SDL as web. Preserve the TV's per-viewer device sessions and pass asset/stream paths through the owning server's URL helpers.
- Keep ten-foot layout and focus treatments in line with [DESIGN.md](../DESIGN.md). Use `src/theme.ts` and the artwork, font and icon assets in `public/`.
- Keep the canvas transparent over native playback on Android. Read [`hosts/android/AGENTS.md`](hosts/android/AGENTS.md) before changing its WebView or Media3 integration.
- The webOS and Tizen packages run from `file://`: keep the code in one classic ES5 script and embed fonts and local sprites so they need no local-file fetch. Test sign-in and playback against the server from the app's actual origin.

## Signing in

- **TVs nearby is Android-only.** While the TV is choosing a server or signing in, [`src/lib/setUp.svelte.ts`](src/lib/setUp.svelte.ts) calls `awaitSetUp` in `src/lib/host.ts` to advertise `_noflex-tv._tcp`. The signed-in phone approves a device code and sends `{server, code, from}` to `POST /setup`; the TV uses that code to sign in.
