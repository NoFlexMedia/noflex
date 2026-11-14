// SPDX-License-Identifier: AGPL-3.0-only
//
// Detecting an edition's recap, intro and credits. Everything here is pure:
// callers decode the media and store the results.

pub mod align;
pub mod audio;
pub mod consensus;
pub mod landmarks;
