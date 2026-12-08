// SPDX-License-Identifier: AGPL-3.0-only
//
// Sonarr acquisition — first-party WASM plugin.
//
// NoFlex owns requests and their approval; this plugin hands an approved
// series, season or episode request to one of the administrator's Sonarr
// servers (a `[connections]` entry each: an HD, a 4K and an anime server
// are common) and reports what Sonarr is doing with it. It never says
// whether NoFlex can play something; the host decides that from its own
// library.
//
// - Sonarr keys series by TheTVDB id; a title with only an IMDb or TMDb id
//   is looked up by it, and one with none is refused.
// - `submit` is idempotent: a series Sonarr already has is adopted, with
//   only the requested seasons and episodes monitored and its profile and
//   folder left alone; the request id is remembered against the series in
//   `host-storage`; a lost or failed POST is followed by looking the
//   series up again. A repeated submit doesn't search again.
// - `update` changes a series a request already added: its profile, folder
//   (moving its files), tags, series type and future seasons only where
//   the request's options changed, the seasons and episodes it now names
//   monitored and those it no longer names unmonitored, searching for
//   what it newly names.
// - `cancel` unmonitors what the request named (the series itself for a
//   whole-series request) and never deletes a series or a file.
// - Every PUT writes back the raw resource Sonarr returned with only the
//   changed fields replaced, so fields this plugin doesn't model survive.
// - Sonarr 3 needs a language profile on every series it adds; 4 has
//   none. Only 4 has `monitorNewItems`.
//
// The status query carries a request's seasons but not its episodes, so a
// request naming episodes records them in its upstream ref.
//
// The decisions live in `sonarr` and `common` as functions of Sonarr's
// JSON, testable on the host; `guest` is only the WIT glue and HTTP.

pub mod common;
pub mod sonarr;

#[cfg(target_arch = "wasm32")]
mod guest;
