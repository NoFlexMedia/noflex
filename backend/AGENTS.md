# Rust Backend

All Rust lives in `backend/` under a single Cargo workspace. Run cargo from here, inside `nix develop`. First-party WASM plugins in `plugins/` sit **outside** the workspace and target `wasm32-wasip3`.

## Build/Lint/Test Commands

```bash
cargo build --all-targets                              # Build everything
cargo test --workspace                                 # Run all tests (or: cargo nextest run --workspace)
cargo test -p <crate>                                  # Test one crate
cargo nextest run -p noflex-storage-turso --test conformance  # Storage conformance suite
cargo fmt --all                                        # Format (nightly rustfmt via $RUSTFMT)
cargo clippy --workspace --all-targets -- -D warnings  # Lint
cargo xtask plugin-build <name>                        # Build a plugin + embed its manifest
cargo xtask plugin-dev <name>                          # ...and symlink it into the local plugin dir
cargo xtask third-party check|sync|source <out>        # Third-party code the apps ship; see packaging/AGENTS.md
```

The dev shell routes `rustc` through `sccache`, shared by every worktree, with incremental builds off; see [`docs/GIT_WORKTREES.md`](../docs/GIT_WORKTREES.md).

## Layout

A crate's `lib.rs` is the right starting point. Crates marked with an `AGENTS.md` have their own invariants; read it before working there.

- `noflex-core`: domain enums, typed IDs, plugin provider traits (`src/providers/`), shared errors.
- `noflex-storage` ([`AGENTS.md`](crates/noflex-storage/AGENTS.md)): `Storage` trait, storage-shape domain types, query DTOs, conformance suite (`test_suite.rs`).
- `noflex-storage-turso` ([`AGENTS.md`](crates/noflex-storage-turso/AGENTS.md)): the Turso backend and its `migrations/`. Each engine gets its own `noflex-storage-<engine>`.
- `noflex-graphql` ([`AGENTS.md`](crates/noflex-graphql/AGENTS.md)): canonical GraphQL schema and resolvers; the SDL snapshot is `tests/snapshots/schema.graphql`.
- `noflex-scanner`: filesystem walker, Plex-style filename/folder parser, local artwork discovery.
- `noflex-metadata`: shared metadata helpers (payload application, merging). Providers ship as plugins.
- `noflex-transcoder` ([`AGENTS.md`](crates/noflex-transcoder/AGENTS.md)): ffmpeg subprocess manager, playback decisions, HLS planning.
- `noflex-segments` ([`AGENTS.md`](crates/noflex-segments/AGENTS.md)): pure intro, recap and credits detection. Its `README.md` records the measurements behind it.
- `noflex-auth`: accounts, sessions, tokens.
- `noflex-crypto`: encryption at rest: key files, wrapped keys, and the seekable segmented file format.
- `noflex-photos`: what a photo's bytes say about it (capture time, place, camera, orientation) and the parts multi-frame captures carry: motion clips, gain maps, depth maps, Top Shot frames, the offline gazetteer that names places, the AVIF container its optimized copies are written in, gain map included, and `strip`, which leaves location or every detail out of a file by rewriting its metadata in place. Pure: no pixels, no filesystem; it reads files a capped range at a time (`source::Source`).
- `noflex-vision` ([`AGENTS.md`](crates/noflex-vision/AGENTS.md)): what Photos' models see: each model's pre- and post-processing, face and pet clustering, duplicate grouping. Runs graphs only through its `Runner` trait; `cargo run -p noflex-vision --example analyse -- <assets> <pictures>` measures a model pin on real files, and the `verify` example a face pin on verification pairs.
- `noflex-plugin-wit`: the canonical WIT world, the single source of truth for the plugin ABI.
- `noflex-plugin-host` ([`AGENTS.md`](crates/noflex-plugin-host/AGENTS.md)): Wasmtime runtime: registry, dispatch, hot-reload, audit, and the metadata and subtitle services built on it.
- `noflex-plugin-sdk`: plugin-author crate: bindings macro, caching and singleflight helpers.
- `noflex-server` ([`AGENTS.md`](crates/noflex-server/AGENTS.md)): the binary: config, wiring, HTTP routes, background workers.
- `plugins/` ([`AGENTS.md`](plugins/AGENTS.md)): first-party plugins, and how to add one.

## Dependencies

- Versions are defined once in `[workspace.dependencies]`; crates use `{ workspace = true }`, `noflex-*` crates listed first.
- Time is `time` (`OffsetDateTime`), never `chrono`.
- **Turso comes from `NoFlexMedia/turso`** (`[patch.crates-io]` in `Cargo.toml`), the pinned release plus fixes upstream hasn't taken. Bumping `turso` means rebasing that branch onto the new tag and moving every patched crate's `rev`; a patch whose version no longer matches is dropped with only a warning.
- No ORMs. Storage backends write SQL and prepared statements directly.

## Code Style

- Run `cargo fmt --all` after every edit; it groups imports (`StdExternalCrate`), so don't hand-format them.
- Public APIs take typed newtypes over `Uuid` (v7), never a raw `Uuid`; see `WorkId`.
- Prefer trait implementations, then inherent methods, over free functions.
- Document every `pub` and `pub(crate)` item, and significant private ones, with stdlib-bar Rustdoc: the caller's contract (preconditions, errors, edge cases, ownership) in terse Markdown with intra-doc links. If the signature already says it, delete the sentence.
- No panicking `unwrap()`/`expect()` outside tests and obvious static initialization.
- Justify any `#[allow(clippy::...)]` with a one-line comment above it. No blanket allows.
- Non-test code never bakes in its checkout's path, as `env!("CARGO_MANIFEST_DIR")` does: such a crate, and every crate above it, can't hit the shared build cache from another worktree. `include!` from `OUT_DIR` is fine.
- Unit tests go in an inline `#[cfg(test)] mod tests` at the bottom of the file; cross-crate and end-to-end tests in the crate's `tests/`.

## Error Handling

| Use Case                  | Error Type                                        | Reason                                     |
| ------------------------- | ------------------------------------------------- | ------------------------------------------ |
| Library crates            | Custom `thiserror` enum                           | Stable API, specific variants              |
| Storage backends          | Engine errors mapped to the shared `StorageError` | Engine types never leave the backend crate |
| GraphQL resolvers         | `async_graphql::Error`                            | Client-safe messages, `code` extensions    |
| Binary edge (server main) | `anyhow::Result`                                  | Simple propagation with `.context()`       |

Resolver errors never leak internals (paths, SQL, stack traces); [`noflex-graphql`](crates/noflex-graphql/AGENTS.md#errors) says how.

## Logging

- Keep incidental values (IDs, counts, paths, states) in named `tracing` fields, not the message: `tracing::warn!(plugin = %id, error = %e, "metadata fetch: dispatch failed")`.
- Report a failure once along its propagation path: helpers return contextual errors, the handler logs. Keep breadcrumbs for errors that are retried or swallowed.
- Never log credentials, tokens, or full egress URLs.

## Architecture Invariants

Don't break these, or those in a crate's `AGENTS.md`, without an architecture discussion in the PR description.

- Domain logic lives behind services and traits, never in HTTP handlers.
- **Plugins are WASM components.** First-party providers ship as `.wasm` too; the server has no native `MetadataProvider`, so first-party code exercises the plugin ABI on every startup.
- **Plugins own egress.** The host never fetches provider URLs itself; network access goes through `host-net`, allowlisted and audit-logged. The exceptions are the embeddings endpoint an administrator configures, the Hugging Face models they download for local embedding (`noflex-plugin-host/src/model_store.rs`), the accelerator packs they download, only from the URLs pinned in `packaging/accelerators.toml` (`noflex-inference/src/packs.rs`), and pinned model downloads ([`noflex-server`](crates/noflex-server/AGENTS.md#models)).
- **Every background sweep reports through a `BackgroundTaskHandle`** (`noflex-plugin-host/src/background.rs`), registered in `noflex-server/src/main.rs` and listed as `serverActivity.tasks`. Waits go through `RunGuard::admit`, not `BackgroundGate::admit`, so a pressure wait shows.
- **A sweep's gate names what it uses** (`PressureHandle::gate`), and waits only on those and memory. Pressure is for making way for other programs, playback and scans; sweeps never yield to each other through it.
- **A sweep that reads media files whole takes a turn per item** (`RunGuard::take_turn`, with the one `noflex_core::turns::Turns` from `main.rs`): one at a time across sweeps, none while a scan runs, ranked by `BackgroundTaskKind::turn_rank`.
- **The scanner writes serially, in walk order**; only ffprobe runs ahead (`noflex-scanner/src/prefetch.rs`). A book is written whole, in one transaction, at its first file (`noflex-scanner/src/scan/books.rs`): its parts' order, runtime and chapters depend on all of them.

### Plugin ABI versioning

- The WIT in `noflex-plugin-wit/wit/` is canonical; each provider trait in `noflex-core/src/providers/` mirrors one hook.
- Pre-1.0, the WIT, host runtime, SDK, every shipped plugin, and the fixture guests under `noflex-plugin-host/tests/fixtures/` move together in **one co-versioned change**. The ABI stays at `0.1` until the first release; after it, bump `noflex-plugin-wit`'s `VERSION`/`API_MINOR` and every manifest's `noflex_api_version` with each change. No shims, no mixed versions. wasmtime and wit-bindgen bumps follow the same rule.
- **Only opaque payloads carry a version of their own** (custom event topics, plugin-defined provider contracts, extension analysis results). What the WIT types (built-in topics, core `noflex/…` contracts) is covered by the API version and carries none; never add a per-topic or per-contract version to it.
- Guests import WASI 0.3 alone; the host links `wasmtime_wasi::p3` and nothing from 0.2. `wit/deps/` is the WASI 0.3 WIT the pinned `wasmtime-wasi` ships: replace it when wasmtime moves.
- From 1.0, the trait surface is semver-stable: add methods with default implementations; change a signature by shipping `FooProvider2`, deprecating the old trait, and removing it after two minor versions. Review the `cargo public-api` diff of `noflex-core` whenever a provider trait changes.

See [`docs/PLUGINS.md`](../docs/PLUGINS.md) for hooks, host imports, and manifest fields.
