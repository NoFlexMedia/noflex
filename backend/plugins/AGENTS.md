# plugins

First-party WASM plugins, each its own crate outside the Cargo workspace, targeting `wasm32-wasip3`. Host-side rules are in [`../crates/noflex-plugin-host/AGENTS.md`](../crates/noflex-plugin-host/AGENTS.md); hooks, host imports and manifest fields are in [`docs/PLUGINS.md`](../../docs/PLUGINS.md).

## Invariants

- **A guest's `thread_local!` lives for one call**: wasip3 runs each export call on its own thread. Instance state goes in a `static` (`noflex_plugin_sdk::Shared`, `OnceLock`, atomics); the concurrency fixture fails otherwise.
- getrandom 0.3 fails to compile for `wasm32-wasip3`; a plugin depending on it selects its `custom` backend in its `.cargo/config.toml` (see `noflex-embeddings-local`). xtask builds each plugin from its own directory so that file applies.
- Tests parse recorded or hand-written fixtures; no network in tests.
- **A plugin that reaches a public service on viewers' behalf is off until an administrator turns it on** (`noflex-maptiles`' `enabled` setting): until then it answers `unavailable` and makes no request.
- Plugins may use any license; see [`docs/PLUGIN_LICENSING.md`](../../docs/PLUGIN_LICENSING.md).

## Adding a first-party plugin

1. Create a `cdylib` crate under `plugins/<name>/`, with the same `wit-bindgen` version and features as the others.
2. Write its manifest in `src/manifest.toml` and embed it as the `noflex:manifest` section with `include_bytes!`. It's the only copy; xtask reads `plugin_id` from it.
3. Implement the WIT `Guest` traits; stub `background::run_task` if you register no tasks.
4. `cargo xtask plugin-build <name>`, then `cargo xtask plugin-dev <name>` to hot-reload it into a running server.
5. The flake (`nix/plugins.nix`) finds it: `nix build .#plugin-<id>` builds it and the NixOS module loads it by default. Add its id to `offByDefault` in `nix/module.nix` if it does nothing until an operator sets it up.
