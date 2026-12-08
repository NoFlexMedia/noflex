// SPDX-License-Identifier: AGPL-3.0-only
//
// Radarr acquisition — first-party WASM plugin.
//
// NoFlex owns requests and their approval; this plugin hands an approved
// film request to one of the administrator's Radarr servers (a
// `[connections]` entry each) and reports what Radarr is doing with it. It
// never says whether NoFlex can play something; the host decides that
// from its own library.
//
// - `submit` is idempotent: a film Radarr already has is adopted (monitored
//   if it wasn't, its profile and folder left alone), the request id is
//   remembered against the film in `host-storage`, and a lost or failed
//   POST is followed by looking the film up again.
// - `update` changes a film a request already added: its profile, folder
//   (moving its files), tags and minimum availability, only where the
//   request's options changed, and monitors it again.
// - `cancel` unmonitors the film. Nothing here ever deletes a film or a
//   file.
// - Every PUT writes back the raw resource Radarr returned with only the
//   changed fields replaced, so fields this plugin doesn't model survive.
//
// The decisions live in `radarr` and `common` as functions of Radarr's
// JSON, testable on the host; `guest` is only the WIT glue and HTTP.

pub mod common;
pub mod radarr;

#[cfg(target_arch = "wasm32")]
mod guest;
