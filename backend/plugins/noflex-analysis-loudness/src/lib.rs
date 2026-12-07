// SPDX-License-Identifier: AGPL-3.0-only

#[cfg(target_arch = "wasm32")]
mod guest;
#[cfg(any(target_arch = "wasm32", test))]
mod levels;
