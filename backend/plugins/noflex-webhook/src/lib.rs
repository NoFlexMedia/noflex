// SPDX-License-Identifier: AGPL-3.0-only
//
// Generic outbound webhook notifier — first-party WASM plugin.
//
// Bridges NoFlex domain events to any HTTP endpoint that accepts a JSON
// POST (Gotify, ntfy, Discord, Slack, ...). Each subscribed event becomes
// one POST to the operator-configured URL, performed by the host
// through the capability-gated `host-net` import. A refused request or a
// denied capability is logged and dropped; an unreachable or overloaded
// endpoint answers `unavailable`, which a durable subscription retries
// with the same event ID.
//
// The event→JSON mapping and config parsing live in `payload` — pure
// Rust with no WIT bindings, so `cargo test` exercises them on the
// host target (the bindings themselves only compile for wasm32).

// `pub` so the host build doesn't see the module as dead code — on
// wasm it is consumed by `guest`, on the host only by its unit tests.
pub mod payload;

#[cfg(target_arch = "wasm32")]
mod guest;
