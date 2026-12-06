// SPDX-License-Identifier: AGPL-3.0-only
//
// Local embedding provider — first-party WASM plugin.
//
// Embeds with an ONNX model on this server, no external inference API
// (self-hosted invariant): EmbeddingGemma 2 unless an administrator picked
// another in Administration → Indexing. The guest owns what's particular to
// the model: its prompts, its tokenizer, and cutting its output to the claimed
// dimensionality. The graph runs natively in the host, behind the
// capability-gated `host-inference` import, because WASM can't reach the
// vector instructions or accelerators a transformer needs.
//
// Which model, and how to talk to it, lives in `spec` — pure Rust with no WIT
// bindings, so `cargo test` exercises it on the host target (the bindings
// themselves only compile for wasm32).

// `pub` so the host build doesn't see the module as dead code — on wasm it
// is consumed by `guest`, on the host only by its unit tests.
pub mod spec;

#[cfg(target_arch = "wasm32")]
mod guest;
