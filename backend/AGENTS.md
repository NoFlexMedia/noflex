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

The dev shell routes `rustc` through a shared `sccache`; see [`docs/GIT_WORKTREES.md`](../docs/GIT_WORKTREES.md).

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
- `noflex-plugin-wit`: the canonical WIT world, the single source of truth for the plugin ABI.
- `noflex-plugin-host` ([`AGENTS.md`](crates/noflex-plugin-host/AGENTS.md)): Wasmtime runtime: registry, dispatch, hot-reload, audit, and the metadata and subtitle services built on it.
- `noflex-plugin-sdk`: plugin-author crate: bindings macro, caching and singleflight helpers.
- `noflex-server` ([`AGENTS.md`](crates/noflex-server/AGENTS.md)): the binary: config, wiring, HTTP routes, background workers.
- `plugins/` ([`AGENTS.md`](plugins/AGENTS.md)): first-party plugins, and how to add one.

## Dependencies

- Versions are defined once in `backend/Cargo.toml` `[workspace.dependencies]`; crates use `{ workspace = true }`.
- List `noflex-*` crates first, then external dependencies.
- Time is `time` (`OffsetDateTime`). Never `chrono`.
- No ORMs. Storage backends write SQL and prepared statements directly.

## Code Style

- `cargo fmt` enforces nested, `StdExternalCrate`-grouped imports. Don't hand-format imports; always run `cargo fmt --all` after finishing edits.
- Use `#[derive(...)]` for common traits (`Clone`, `Debug`, `PartialEq`, ...). Shared state is `Arc<T>`.
- snake_case for functions and variables, CamelCase for types and enums.
- Public APIs take typed newtypes over `Uuid` (v7), never a raw `Uuid`; see `WorkId`.
- Prefer trait implementations, then inherent methods and associated functions, over standalone free functions.
- Document every `pub` and `pub(crate)` item, and significant private ones, with stdlib-bar Rustdoc: a precise contract for the caller (preconditions, errors, edge cases, ownership) in terse Markdown with intra-doc links. If the signature already says it, delete the sentence.
- No panicking `unwrap()`/`expect()` outside tests and obvious static initialization. Library code returns `Result`.
- Justify any `#[allow(clippy::...)]` with a one-line comment above it. No blanket allows.
- Unit tests live in an inline `#[cfg(test)] mod tests` at the bottom of the file; cross-crate and end-to-end tests live in the crate's `tests/`.

## Error Handling

| Use Case                  | Error Type                                        | Reason                                     |
| ------------------------- | ------------------------------------------------- | ------------------------------------------ |
| Library crates            | Custom `thiserror` enum                           | Stable API, specific variants              |
| Storage backends          | Engine errors mapped to the shared `StorageError` | Engine types never leave the backend crate |
| GraphQL resolvers         | `async_graphql::Error`                            | Client-safe messages, `code` extensions    |
| Binary edge (server main) | `anyhow::Result`                                  | Simple propagation with `.context()`       |

Resolver errors must not leak internals (paths, SQL, stack traces). Log the detail before converting it; [`noflex-graphql`](crates/noflex-graphql/AGENTS.md#errors) says how.

## Logging

- Keep incidental values (IDs, counts, paths, states) in named `tracing` fields, not interpolated into messages: `tracing::warn!(plugin = %id, error = %e, "metadata fetch: dispatch failed")`. `%` for `Display`, `?` for `Debug`.
- Report a failure once along its propagation path: helpers return contextual errors, the handler logs. Keep breadcrumbs for errors that are retried or swallowed.
- Never log credentials, tokens, or full egress URLs.

## Architecture Invariants

Don't break these, or those in a crate's `AGENTS.md`, without an architecture discussion in the PR description.

- Domain logic lives behind services and traits, never in HTTP handlers.
- **Plugins are WASM components.** First-party providers (TMDb, TVDB, MusicBrainz) ship as `.wasm` too; the server has no native `MetadataProvider`, so first-party code exercises the plugin ABI on every startup.
- **Plugins own egress.** The host never fetches provider URLs itself; network access goes through `host-net`, allowlisted and audit-logged. The one exception is the embeddings endpoint an administrator configures.
- **Every background sweep reports through a `BackgroundTaskHandle`** (`noflex-plugin-host/src/background.rs`), registered in `noflex-server/src/main.rs` and listed as `serverActivity.tasks`: a `RunGuard` per run, a `step` with its size when it's known up front, the `Work` in hand, and `RunGuard::admit` in place of `BackgroundGate::admit` so a pressure wait shows. Under sustained pressure a gate admits one item per `max_defer` (10 min), which is what a stuck sweep usually is.

### Scanner

- **Probes run ahead; writes stay in walk order.** `noflex-scanner/src/prefetch.rs` probes new and changed files on background tasks, adding slots while a typical probe stays within `TOLERANCE` (1.5×) of the quickest and shedding them once probes slow (cores, disk or share saturated, by us or a transcode), never more than one per core. The scan loop plans and writes each file serially.
- **A cold scan is bound by the serial writes and ffprobe's start-up, not the walk**: about 5 ms a file to write, a quarter of it the works FTS indexes, and 0.1 s of CPU a probe, nearly all of it loading the ~300 libraries of nixpkgs' `ffmpeg-full`, which the dev shell ran when this was measured.
- **ffprobe gives up on a whole file when any stream's decoder won't open** (a VobSub header saying `size: 0x0`), and no option skips one. It says so only as a warning, so probes run at `-v warning`. `probe_without_subtitles` then probes a stream copy of the first millisecond without subtitle and data streams, mapping indices, container, duration and bitrate back to the source. The copy needs a packet: Matroska on a pipe writes no tracks until one arrives.
- **Plex's extras folders inside a title's folder are skipped** (`EXTRAS_FOLDERS` in `walker.rs`): their files are neither episodes nor films. At a library's top level they're ordinary folders.

### Plugin ABI versioning

- The WIT in `noflex-plugin-wit/wit/` is canonical; each provider trait in `noflex-core/src/providers/` mirrors one hook (`background` is host plumbing and has no trait).
- Pre-1.0, the WIT, host runtime, SDK, every shipped plugin, and the fixture guests under `noflex-plugin-host/tests/fixtures/` move together in **one co-versioned change**: bump `noflex-plugin-wit`'s `VERSION`/`API_MINOR` and every manifest's `noflex_api_version`. No shims, no mixed host/guest versions. wasmtime and wit-bindgen bumps follow the same rule.
- Guests import WASI 0.3 alone; the host links `wasmtime_wasi::p3` and nothing from 0.2. `wit/deps/` is the WASI 0.3 WIT the pinned `wasmtime-wasi` ships: replace it when wasmtime moves, or a guest's imports and std's disagree.
- From 1.0, the trait surface is semver-stable: add methods with default implementations; change a signature by shipping `FooProvider2`, deprecating the old trait, and removing it after two minor versions. Review the `cargo public-api` diff of `noflex-core` whenever a provider trait changes.

See [`docs/PLUGINS.md`](../docs/PLUGINS.md) for hooks, host imports, and manifest fields.
