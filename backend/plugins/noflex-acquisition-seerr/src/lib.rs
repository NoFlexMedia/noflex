// SPDX-License-Identifier: AGPL-3.0-only
//
// Seerr acquisition — first-party WASM plugin, for Seerr, Jellyseerr and
// Overseerr alike.
//
// NoFlex owns requests and their approval; this plugin hands an approved
// request to Seerr, which sends it on to one of its Radarr or Sonarr
// servers, and reports what Seerr says of it. It never says whether NoFlex
// can play something; the host decides that from its own library.
//
// - Requests go in with the administrator's API key and the requester's
//   Seerr user as `userId`, so Seerr records them approved and in that
//   person's name. Requesters map to Seerr users by email, then by a unique
//   username; with `create_missing_users` one without an account gets one.
//   An unmapped requester's request is the key owner's.
// - Seerr sends a request naming an unknown server, or one of the other
//   quality, to its default without a word, so the server is checked here
//   first.
// - `submit` is idempotent: the request id is remembered against Seerr's
//   request in `host-storage`, and a duplicate (409), a request with
//   nothing left to ask for (202) or a lost answer resolves to the request
//   or title Seerr already has.
// - `update` edits the request Seerr holds with Seerr's own edit (its
//   server, profile, folder, tags and seasons). That edit keeps a request's
//   quality, so a change of quality withdraws the request and makes it
//   again. Seerr applies an edit to what it sends on later; Radarr or
//   Sonarr keep the profile and folder of what they already have, and
//   seasons taken off stay monitored there.
// - `cancel` withdraws the request in Seerr; it never deletes media.
// - `list-requests` and `decide` mirror requests people make in Seerr
//   itself, for NoFlex to approve or decline.
//
// The decisions live in `seerr` and `common` as functions of Seerr's JSON,
// testable on the host; `guest` is only the WIT glue and HTTP.

pub mod common;
pub mod seerr;

#[cfg(target_arch = "wasm32")]
mod guest;
