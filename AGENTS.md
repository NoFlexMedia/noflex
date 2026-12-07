# NoFlex

NoFlex is a self-hosted media server: a Rust backend whose only client surface is a GraphQL API, WASM plugins for every provider integration, a SvelteKit web client, a Flutter app for phones, tablets, foldables and desktops, and a SolidTV app for TVs.

## Read every `AGENTS.md` on your path

Each project directory has an `AGENTS.md` for its stack, commands, and conventions, and many subdirectories (a crate, a feature folder, a host) have their own for what only they need. **Before changing anything, read the `AGENTS.md` of every directory on the path to it.** This file holds only what spans the repo.

- [`backend/AGENTS.md`](backend/AGENTS.md) — Rust workspace and cross-crate invariants; each major crate and `plugins/` has its own.
- [`web/AGENTS.md`](web/AGENTS.md) — SvelteKit client.
- [`flutter/AGENTS.md`](flutter/AGENTS.md) — Flutter app: signals, navigation, GraphQL, test devices; player, downloads, Cast, auth and admin under `lib/features/`.
- [`solidtv/AGENTS.md`](solidtv/AGENTS.md) — TV app: targets, rendering, focus; each host and the player have their own.
- [`sveltetv/AGENTS.md`](sveltetv/AGENTS.md) — Svelte TV port for Android TV, LG webOS and browsers.
- [`cast/AGENTS.md`](cast/AGENTS.md) — the Google Cast receiver and how senders drive it.
- [`lib/AGENTS.md`](lib/AGENTS.md) — source shared between clients.
- [`site/AGENTS.md`](site/AGENTS.md) — noflex.dev: marketing, legal and support pages, and the Cast receiver's host.
- [`packaging/AGENTS.md`](packaging/AGENTS.md) — release packaging and the pinned ffmpeg build; `libmpv/` (the apps' libmpv) and `third-party/` (what the apps ship) have their own.

### What goes where

- **`AGENTS.md`** holds what someone needs before changing a directory and can't get from reading the code in front of them: invariants, rules that reach across files, and hard-won gotchas whose cost is high. If a fact matters only to one function or file, it belongs there instead.
- **Code comments** hold the minutia: why a constant has its value, the platform bug a workaround dodges, the measurement behind a threshold, the case a branch exists for. Put the comment on the code it explains, so whoever changes that code reads it.
- **[`DESIGN.md`](DESIGN.md)** holds the design language: principles, tokens, and the interactions every client shares.
- **Commit messages** hold history: what changed and why at the time. Neither `AGENTS.md` nor a comment says what used to be.

### Writing an `AGENTS.md`

- Short bullets, one rule or fact each. A heading gets a sentence of lead-in at most.
- Lead with the rule and name the exact symbol, file, or command. Add the reason in a clause when it isn't obvious.
- Present tense. Rules are imperatives; facts are plain sentences. No plans, status, or open questions.
- Put each fact in the deepest directory it concerns, and link to it rather than repeating it. A parent names its children's `AGENTS.md` files in its layout.
- Prune as you add. If a bullet only restates the code, or a comment there already says it, delete it.

### Writing a code comment

- Say **why**, never what: the constraint, the failure it prevents, the measurement behind a number. If the code already says it, write nothing.
- Be concrete and short: `// Intel's driver crashes on 10-bit AV1 at 256x144, so probe at 640x360.` beats a paragraph.
- Present tense, about the code as it is. No history ("we used to", "switched from"), no names, no TODO prose.
- Doc comments on public items state the caller's contract (see [`backend/AGENTS.md`](backend/AGENTS.md#code-style)).

## Layout

- `backend/` — Cargo workspace: crates in `backend/crates/`, first-party WASM plugins in `backend/plugins/`, `cargo xtask` in `backend/xtask/`.
- `web/` — SvelteKit client, embedded into the server binary at build time.
- `flutter/` — Flutter app for Android, iOS, macOS, Windows and Linux.
- `solidtv/` — SolidTV app for Samsung, LG, Android TV, RDK and Apple TV, and any browser.
- `sveltetv/` — Svelte TV port reusing the Android host, with an LG webOS preview and a browser build for development.
- `cast/` — the Google Cast receiver, served from the site.
- `lib/` — source shared between clients, split by language: `lib/ts/` for `web/`, `solidtv/` and `sveltetv/`.
- `site/` — the website at noflex.dev, a prerendered SvelteKit site.
- `packaging/` — release bundles, the pinned ffmpeg build, client builds, and the record of third-party code the apps ship.
- `nix/` — NixOS module. `flake.nix` at the root provides the dev shell, packages, and checks.
- `justfile`, `tasks/`, `scripts/tasks/` — the command interface: one `mod` per group, with anything longer than a few lines in a script.
- `docs/` — operator and contributor docs, linked from `README.md`.

## Domain

- The data model has three levels: a _Work_ has one or more _Editions_ (Theatrical, Director's Cut), each with one or more _MediaFiles_ (versions: multi-disc parts, HDR and SDR encodes). Never conflate these levels.
- The **GraphQL API** is canonical. New features land there first; clients consume nothing else.
- **Tags are the one taxonomy.** Genres, moods, studios, people, ratings, quality badges, edition labels, and user tags share one `tags` table split by `namespace`. Add a namespace, never a taxonomy table.
- **A profile is a user.** Nothing sits beneath an account. A shared device keeps a session for each person who has signed in on it and asks who's watching; the server never lists its accounts. A PIN unlocks a session the device already holds and never signs anyone in.
- **Self-hosted.** No cloud services in core paths; optional plugins may reach the internet.
- **Complete hardware and codec support.** Aim for full hardware acceleration on the server and every client. Prioritize open codecs like AV1: treat them as first-class, never as a fallback.

## Design

Read [`DESIGN.md`](DESIGN.md) before building UI in any client: one design language for every client, `web/src/app.css` as the canonical tokens, and the shared moments (theater dim, poster morph, rollout, seek bubble) each client implements.

## Conventions

- The toolchain comes from the Nix flake — enter it with `nix develop` or `direnv`. Never `rustup`, never a system `cargo`, `node` or `flutter`. Need a tool? Add it to `flake.nix`, in the group its shell composes from.
- `just` is the entry point for common tasks: `just` lists every recipe, `just <group>` one group. A command people run more than once gets a recipe.
- `just demo up [--servers N]` starts throwaway servers with a real library and linked to each other. Use it to see a change working, rather than building a library by hand.
- Shell scripts pass `shfmt --indent 2` and `shellcheck`, justfiles `just --fmt` (`just check tasks`).
- License is AGPL-3.0-only. Every source file starts with an SPDX header (`// SPDX-License-Identifier: AGPL-3.0-only`, or the file type's comment equivalent).
- Contributions come in under [`CLA.md`](CLA.md), which is what lets the apps ship on app stores. Code from elsewhere goes in a commit of its own, keeps its notice, and names its source and license in the message.
- Comments explain **why**, not what (see [Writing a code comment](#writing-a-code-comment)).
- No back-compat shims for hypothetical changes. Pre-1.0, breaking changes land cleanly.
- Test behavior that can break in a way that matters. Never test trivial or framework behavior; match the surrounding code's test conventions.
- Commit to the current branch in small, logical commits: `area: imperative summary`, then a wrapped prose body explaining why.
- Never commit `target/`, `result*`, `data.db*`, `cache/`, `.cache/`, or `.env*`. Review your diff before committing.
- **Never credit yourself.** AI agents must not add `Co-Authored-By`, "Generated with", or any other AI attribution or self-reference to commits, pull requests, code, or docs.

## Quality gates

CI runs these; run them before committing (details in each subdirectory's `AGENTS.md`). `just check` has them as recipes, along with `just check crate <name>` for one crate:

```sh
cd backend && cargo fmt --all && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace
cd web && npm run check
cd flutter && flutter analyze --no-pub && flutter test --no-pub
cd solidtv && npm run check
cd sveltetv && npm run check
```

`nix flake check` builds the release package, the site and every first-party plugin, so it's slow, and CI runs it. Run it locally only when a change reaches what Nix builds: `flake.nix`, `nix/`, or a lockfile Nix builds from (`web/` or `site/` `package-lock.json`, a plugin's `Cargo.lock`). `nix build .#<package>` checks just one.
