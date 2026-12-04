<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# NoFlex Web

The SvelteKit client for NoFlex: a static single-page app that the server embeds and serves from its own origin, so deep links work and no separate API host is exposed.

## Development

From `web/`, inside `nix develop`:

```sh
npm install
npm run dev     # http://localhost:5173, proxying the API to http://127.0.0.1:28793
npm run check
npm run build
```

To reach a backend on another port, change the proxy target in `vite.config.ts`.

`npm run build` writes `build/`, which the next Rust build of `noflex-server` embeds. If the server was first built before `build/` existed, Cargo isn't watching it: touch `web/package.json` (or set `NOFLEX_WEB_DIR`) once to re-embed. Without a build, the server serves a development placeholder. Nix builds embed the client automatically.

Layout and conventions are in [`AGENTS.md`](AGENTS.md).
