# Svelte TV client

- Follow [web's Svelte conventions](../web/AGENTS.md#code): runes, snippets, feature components, and aliases for imports outside the feature. The TV scene uses Svelte TV nodes and snippets, not HTML/CSS controls.
- Use `View` and `Text` for scene prop spreads, and `Row`, `Column` or keyed virtual lists to move and reveal focus. A key handler returns true only when it consumes the key.
- Keep app-wide reactive services in `src/lib/*.svelte.ts`. Houdini validates `src/lib/graphql/*.gql` against the same committed SDL as web. Preserve the TV's per-viewer device sessions and pass asset/stream paths through the owning server's URL helpers.
- Keep ten-foot layout and focus treatments in line with [DESIGN.md](../DESIGN.md). Use `theme.ts` and the shared TV artwork, font and icon assets.
- Android uses the shared host in `../solidtv/hosts/android/`. Keep the canvas transparent over native playback. Read that host's instructions before changing its WebView or Media3 integration.
- Keep the webOS preview's app ID distinct from SolidTV's. The packaged app runs from `file://`, which needs a classic bundle and sends `null` as its origin.
