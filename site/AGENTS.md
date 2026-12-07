# Website

`site/` is noflex.dev: the marketing pages, the pages the app stores ask for (privacy, terms, support, account deletion), and the home of the Cast receiver. It's SvelteKit with every page prerendered, so the build is plain files for any static host.

## Commands

Run inside `nix develop` from the repo root:

```bash
just site install
just site dev       # http://localhost:5175
just check site     # svelte-check, then a build: the CI gate
just site build     # site/build, with the Cast receiver at /cast/receiver/
just site deploy    # build, then `wrangler deploy` to Cloudflare; needs `nix develop .#site`
```

- **The build is the link checker**: prerendering fails on any internal link or `#anchor` that doesn't resolve.
- `nix build .#site` builds the same output from `package-lock.json`, so a lockfile change needs no hash in `flake.nix`.

## Layout

- `src/routes/` — one page each; the home page's sections are `src/lib/components/home/`.
- `src/lib/site.ts` — links, `DEMO_URL`, and the demo library's titles. Link through `links`, never a hard-coded GitHub URL; GitHub is the only contact.
- `src/lib/actions.ts` — `tilt`, `reveal`, `scrollProgress`, `trackPress`.
- `src/lib/components/Doc.svelte` — the legal and help pages' layout.
- `wrangler.toml` — a static-assets-only Worker on `noflex.dev`; `static/_headers` sets its response headers.
- `scripts/cast-receiver.js` — copies `cast/receiver/` into the build with the codec probe beside it (see [`cast/AGENTS.md`](../cast/AGENTS.md)).

## Design

The site follows [`DESIGN.md`](../DESIGN.md), and may move more than the app.

- **Tokens are ported from `web/src/app.css`** into `src/app.css`, with the same shared classes. Change a value in `web/` first. Site-only classes are layout, `[data-reveal]` and `.prose`.
- **Prerendered HTML must read without JS**: `reveal` hides only after hydration, and a demo's markup shows a finished state before its loop starts.
- Every motion honors reduced motion, and every loop clears its timer on unmount.
- **The CSP allows style attributes** (`style-src-attr 'unsafe-inline'`), unlike `web/`'s, because prerendering writes `style:` directives as attributes. Scripts and stylesheets stay `'self'`.

## Content

- **Every claim is one the code backs.** When behavior changes, change the page. TV platform status follows [`sveltetv/README.md`](../sveltetv/README.md) and [`docs/PACKAGING.md`](../docs/PACKAGING.md#tv-app).
- **The privacy policy describes what leaves a device or a server.** A new outbound call, SDK, permission, or stored personal data means updating `/privacy`, and `/delete-account` if it's about deletion.
- **Artwork is Blender Studio's open movies**, credited on `/credits`. Tears of Steel's footage may not advertise, so only its poster shows (`stills`).
- Screenshots come from `just demo up`; never publish one showing a real host's name or paths.
- Semantic search examples are real results from the demo's index.
- **Photos demos paint their pictures** (`src/lib/scenes.ts`): the site has no photos it may show as someone's library. The storage saver's size claim on `/photos` is the mean in `docs/IMAGE_ENCODING.md` ("Optimized photos"); change it when the default encode does.
