# plugins

First-party WASM plugins, each its own crate outside the Cargo workspace, targeting `wasm32-wasip3`. Host-side rules are in [`../crates/noflex-plugin-host/AGENTS.md`](../crates/noflex-plugin-host/AGENTS.md); hooks, host imports and manifest fields are in [`docs/PLUGINS.md`](../../docs/PLUGINS.md).

## Invariants

- **A guest's `thread_local!` lives for one call**: wasip3 runs each export call on its own component-model thread. Instance state goes in a `static` (`noflex_plugin_sdk::Shared`, `OnceLock`, atomics); the concurrency fixture fails if it doesn't.
- getrandom 0.3 fails to compile for `wasm32-wasip3`; a plugin depending on it selects its `custom` backend (`noflex-embeddings/.cargo/config.toml`). xtask builds each plugin from its own directory so that file applies.
- **TMDb and TheTVDB ship shared API keys** (`SHARED_API_KEY`), so metadata needs no setup. An operator's `api_key` secret overrides them.
- Tests parse recorded or hand-written fixtures; no network in tests.
- Plugins may use any license; see [`docs/PLUGIN_LICENSING.md`](../../docs/PLUGIN_LICENSING.md).

## Adding a first-party plugin

1. Create a `cdylib` crate under `plugins/<name>/`, using the same `wit-bindgen` version and features as the existing plugins.
2. Write its manifest in `src/manifest.toml` (`plugin_id`, `hooks`, `capabilities`, ...) and embed it as the `noflex:manifest` section with `include_bytes!`. It's the only copy; xtask reads `plugin_id` from it.
3. Implement the WIT `Guest` traits; stub `background::run_task` if you register no tasks.
4. `cargo xtask plugin-build <name>`, then `cargo xtask plugin-dev <name>` to hot-reload it into a running server.
5. The flake (`nix/plugins.nix`) finds it too: `nix build .#plugin-<id>` builds it, and the NixOS module loads it by default. Add its id to `offByDefault` in `nix/module.nix` if it does nothing useful until an operator sets it up.
