// SPDX-License-Identifier: AGPL-3.0-only
//
// Music planner: reads a listener's description of what they want to hear
// into a plan, by asking an OpenAI-compatible language model the operator
// configured. The server's own sound model finds the music; this only
// understands the request.
//
// The prompt and the answer's parsing live in `plan`, pure Rust with no WIT
// bindings, so `cargo test` exercises them on the host target.

pub mod plan;

#[cfg(target_arch = "wasm32")]
mod guest;
