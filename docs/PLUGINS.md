# Plugins

Every integration with the outside world (metadata and artwork providers, external login, scrobblers, notifications, embeddings) is a plugin: a WebAssembly component (`.wasm`) exporting hook interfaces from the WIT package `noflex:plugin@0.1.0` in [`noflex-plugin-wit`](../backend/crates/noflex-plugin-wit/wit/). The server loads plugins at startup, hot-reloads them on change, and calls into them when it needs work done. First-party plugins cross the same boundary yours do.

## First-party plugins

They live in `backend/plugins/`, outside the main Cargo workspace because they build for `wasm32-wasip3`.

| Path                              | Plugin ID       | Purpose                                                                   |
| --------------------------------- | --------------- | ------------------------------------------------------------------------- |
| `noflex-metadata-tmdb/`           | `tmdb`          | The Movie Database: movie and series metadata and artwork                 |
| `noflex-metadata-tvdb/`           | `tvdb`          | TheTVDB: series and movie metadata and artwork                            |
| `noflex-metadata-musicbrainz/`    | `musicbrainz`   | MusicBrainz: albums, artists, tracks                                      |
| `noflex-ratings-omdb/`            | `omdb`          | OMDb: IMDb, Rotten Tomatoes and Metacritic ratings; needs your own key    |
| `noflex-auth-oidc/`               | `oidc`          | OpenID Connect login and local-account linking                            |
| `noflex-embeddings-local/`        | `local-embeddings` | Embeddings for vector search from an ONNX model on this server         |
| `noflex-siglip/`                  | `siglip`        | Text queries for the Photos image-embedding index                        |
| `noflex-analysis-loudness/`       | `audio-levels`  | Incremental RMS and peak audio levels through `noflex/loudness`         |
| `noflex-maptiles/`                | `maptiles`      | Opt-in map tile proxy for Photos' Places                                 |
| `noflex-webhook/`                 | `webhook`       | Outbound webhooks for domain events (Gotify, ntfy, Discord, Slack, ...)   |
| `noflex-trakt/`                   | `trakt`         | Trakt scrobbling and two-way history sync, linked per user by device flow |
| `noflex-subtitles-opensubtitles/` | `opensubtitles` | OpenSubtitles.com subtitle search; needs the operator's own API key       |

`noflex-embeddings-local`, `noflex-webhook` and `noflex-subtitles-opensubtitles` have READMEs with setup steps. NoFlex ships no shared OpenSubtitles key, so that plugin answers `unavailable` until an administrator sets one.

## Hooks

| Hook            | Exports                                                        | Called                                                           |
| --------------- | -------------------------------------------------------------- | ---------------------------------------------------------------- |
| `metadata`      | `attribution`, `supports`, `search`, `fetch`, `fetch-children` | Identifying and refreshing works                                 |
| `image`         | `fetch`, `list-candidates`, `fetch-candidate`                  | A work's artwork, a credited person's photo, a hand-picked image |
| `ratings`       | `attribution`, `fetch`                                         | After a work's metadata is applied; for works it hasn't rated    |
| `subtitle`      | `search`, `download`                                           | A viewer searches online for a file's subtitles                  |
| `event-consumer` | `on-event(event-envelope)`                                   | A subscribed library, playback, or derived scrobble event        |
| `http-routes`   | `handle-request(request)`                                      | An authenticated request for a declared plugin route             |
| `provider-operations` | `handle-operation(invocation)`                          | An authorized call from another plugin                           |
| `user-link`     | `link-start`, `link-complete`, `unlink`                        | A user links or unlinks an upstream account (OAuth, device flow) |
| `external-auth` | `start` (authorization URL), `complete` (`VerifiedIdentity`)   | Interactive login through an external IdP                        |
| `embedder`      | `embed` (one vector per input)                                 | Work texts while the host is idle, queries at search time        |
| `map-tiles`     | `style-path`, `attribution`, `fetch(path)`                     | Photos' Places map: the host serves and caches what it fetches   |
| `background`    | `run-task(task, cursor, payload)` → `done` / `more(cursor)`    | A manifest `[[tasks]]` schedule or `host-tasks.enqueue`          |

- Choose a convenience world or compose your imports and exports. If your world exports `background`, stub it when you register no tasks.
- At load the host checks the manifest's `hooks` against the component's exports and rejects a plugin claiming a hook it doesn't export.
- Hooks use the WASI 0.3 native-async ABI so one instance can serve concurrent calls. Artwork and subtitle downloads use `stream<u8>`; other contracts document their own payload limits.
- Every hook returns `result<T, plugin-error>`: `unavailable(msg)`, `bad-input(msg)`, `not-found`, `rate-limited(seconds)`, `internal(msg)`, `trapped(msg)`, `capability-denied(msg)`.
- Convenience worlds in `world.wit` (`metadata-plugin`, `metadata-image-plugin`, `ratings-plugin`, `event-consumer-plugin`, ...) pair a hook set with `background` and the `host-log`, `-secrets`, `-config`, `-library`, `-metrics`, `-tasks`, `-net` and `-load` imports; `embedder-plugin` adds `host-assets` and `host-inference`. The umbrella `plugin` world covers general-purpose plugins; `provider-plugin` and `http-routes-plugin` pair those exports with the imports they commonly need.
- One component can export any mix of hooks, with one exception: a plugin holding users' data (`user_secrets_read`/`_write`, `storage.user`, `user-state.read`/`.write`) can't also export `provider-operations`, `analysis-provider` or a `public` route that isn't `per_user`. Those answer callers without a user binding, and every export shares one guest memory, so what the plugin read for one user could leave through an answer to anyone. Such a plugin is refused at load. A [per-user route](#per-user-webhooks) is bound to the user its URL belongs to, so it's allowed.
- While a provider operation or an analysis step runs for someone else, the plugin computes, caches and reads, but can't write tags, collections or user state, or queue background work; its service secrets and egress need `provider_service`.

## Write a plugin

1. Enter the dev shell (`nix develop`). It provides the `wasm32-wasip3` target, `wasm-tools` and `wit-bindgen`. Run cargo from `backend/`.

2. Create a crate under `backend/plugins/`, where `cargo xtask` discovers it. Use the same `wit-bindgen` version and features as the first-party plugins:

   ```toml
   # backend/plugins/my-plugin/Cargo.toml
   [package]
   name = "my-plugin"
   version = "0.1.0"
   edition = "2024"
   license = "MIT"   # any license; see PLUGIN_LICENSING.md
   publish = false

   [lib]
   crate-type = ["cdylib"]

   [dependencies]
   noflex-plugin-sdk = { path = "../../crates/noflex-plugin-sdk" }
   wit-bindgen = { version = "…", default-features = false, features = ["macros", "realloc", "bitflags", "async"] }
   ```

   Write its [manifest](#manifest) beside the source:

   ```toml
   # backend/plugins/my-plugin/src/manifest.toml
   manifest_version = 1
   plugin_id = "my-plugin"
   display_name = "My Plugin"
   version = "0.1.0"
   noflex_api_version = "0.1"
   hooks = ["metadata"]
   capabilities = ["http.egress"]
   http_egress_hosts = ["api.example.com"]

   [priority]
   metadata = 50

   # Optional: lead for some work kinds only (kebab-case kind names).
   [priority_by_kind.metadata]
   episode = 60
   ```

3. Implement the hooks:

   ```rust
   // backend/plugins/my-plugin/src/lib.rs
   #![cfg(target_arch = "wasm32")]

   wit_bindgen::generate!({
       path: "../../crates/noflex-plugin-wit/wit",
       world: "metadata-plugin",
       generate_all,
   });

   use exports::noflex::plugin::{background, metadata};

   // The host reads the manifest from this custom section at load.
   #[unsafe(link_section = "noflex:manifest")]
   #[used]
   static NOFLEX_MANIFEST: [u8; include_bytes!("manifest.toml").len()] =
       *include_bytes!("manifest.toml");

   struct MyPlugin;

   impl metadata::Guest for MyPlugin {
       fn attribution() -> Option<metadata::ProviderAttribution> {
           None
       }

       fn supports(kind: metadata::WorkKind) -> bool {
           matches!(kind, metadata::WorkKind::Movie)
       }

       async fn search(
           query: metadata::SearchQuery,
       ) -> Result<Vec<metadata::MetadataMatch>, metadata::PluginError> {
           // Call api.example.com through `host-net.request`.
           Ok(vec![])
       }

       async fn fetch(
           id: metadata::ExternalId,
       ) -> Result<metadata::MetadataPayload, metadata::PluginError> {
           Err(metadata::PluginError::NotFound)
       }

       async fn fetch_children(
           _parent: metadata::ExternalId,
           _parent_work: metadata::WorkId,
       ) -> Result<Vec<metadata::MetadataPayload>, metadata::PluginError> {
           Ok(vec![])
       }
   }

   impl background::Guest for MyPlugin {
       async fn run_task(
           task: String,
           _cursor: Option<String>,
           _payload: Option<String>,
       ) -> Result<background::TaskOutcome, background::PluginError> {
           Err(background::PluginError::BadInput(format!("unknown task `{task}`")))
       }
   }

   export!(MyPlugin);
   ```

4. Build, and link it into your user plugin directory:

   ```sh
   cargo xtask plugin-build my-plugin   # compiles to a component
   cargo xtask plugin-dev my-plugin     # builds, then symlinks into $XDG_CONFIG_HOME/noflex/plugins/
   ```

   A running `noflex-server` picks up the change within about half a second.

`noflex-metadata-musicbrainz` is the end-to-end reference: HTTP through `host-net`, request pacing, and parse tests against recorded fixtures.

## Install locations

NoFlex loads from three directories at startup and watches all three. A later tier shadows an earlier one on `plugin_id` collision.

| Tier   | Path                               | Typical source               |
| ------ | ---------------------------------- | ---------------------------- |
| System | `/etc/noflex/plugins/`             | NixOS module, distro package |
| State  | `/var/lib/noflex/plugins/`         | Downloads                    |
| User   | `$XDG_CONFIG_HOME/noflex/plugins/` | Dev installs, home-manager   |

- Secrets follow the same tiers under `secrets/`, one flat `<plugin-id>.toml` per plugin. A value set from the admin UI wins over every tier; see [Settings](#settings).
- `[plugin.overrides.<id>] disabled = true` in the server config keeps a plugin from loading in any tier: no hook, task, event or account link reaches it (see [`CONFIGURATION.md`](CONFIGURATION.md#pluginoverridesid)).
- Any plugin in a plugin directory loads immediately, as the host assumes an admin put it there. **Never let untrusted users write to plugin directories.**

## Manifest

The manifest is TOML in a `.wasm` custom section named `noflex:manifest`. Keep it in `src/manifest.toml` and embed it with `include_bytes!`, as above, so it's the only copy; `cargo xtask` reads `plugin_id` from it. The host validates it before instantiating the component, and any violation fails the load.

| Field                                      | Required   | Notes                                                                                                           |
| ------------------------------------------ | ---------- | --------------------------------------------------------------------------------------------------------------- |
| `manifest_version`                         | yes        | `1`                                                                                                             |
| `plugin_id`                                | yes        | Unique, stable across versions. ASCII letters, digits, `-`, `_`, `.`; kebab-case by convention                  |
| `display_name`                             | yes        | Shown in the admin UI                                                                                           |
| `version`                                  | yes        | The plugin's version                                                                                            |
| `noflex_api_version`                       | yes        | `MAJOR.MINOR` of the WIT package (`"0.1"`); pre-1.0 hosts require an exact match                                |
| `hooks`                                    | yes        | Interfaces you export: `["metadata", "image", ...]`                                                             |
| `capabilities`                             | yes        | See below                                                                                                       |
| `http_egress_hosts`                        | optional   | `host-net` allowlist: exact hosts (IP literals without brackets), `*.suffix`, or `"*"`                          |
| `secrets_read`                             | optional   | Keys for `host-secrets.read`, at most 128 bytes each                                                            |
| `user_secrets_read` / `user_secrets_write` | optional   | Keys for `host-secrets.read-for-user` / `write-for-user`                                                        |
| `tag_namespaces`                           | optional   | Namespaces `host-tags` writes: lowercase letters, digits, `-`; see [Tags](#tags)                                |
| `settings`                                 | optional   | `[[settings]]`; see [Settings](#settings)                                                                       |
| `tasks`                                    | optional   | `[[tasks]]`: `name`, `interval_ms`, optional `payload` or `per_user`; see [Background tasks](#background-tasks) |
| `embedding`                                | `embedder` | `[embedding]`: `namespace` vectors are stored under, `model_id`, `dimensions` every vector must have, `custom_models` (see [Custom embedding models](#custom-embedding-models)), and `purpose`: `works` (default) or `photos` (photo-search queries, compared with the image model named by `namespace`) |
| `events`                                   | optional   | `event-consumer` topics to receive; an empty list subscribes to nothing. See [Events](#events).                 |
| `routes`                                   | optional   | `[[routes]]` for `http-routes`. See [HTTP routes](#http-routes).                                                  |
| `providers`                                | optional   | `[[providers]]` for `provider-operations`. See [Providers](#providers).                                        |
| `priority.<hook>`                          | optional   | Per-hook default priority; server config can override                                                           |
| `deadlines_secs.<hook>`                    | optional   | Per-hook call deadline in seconds, default 30                                                                   |
| `memory_limit_mb`                          | optional   | Linear memory cap, default 64                                                                                   |
| `inference`                                | optional   | `[inference]`: what the models the plugin runs through `host-inference` need of the hardware. `gpu_only = true`: they run only on a GPU, never falling back to the CPU. `min_memory_gb = N` (1 to 1024): they won't load with less than N GiB free where they'd run, a discrete GPU's VRAM or else the system's RAM. A device that falls short is skipped; with none left the call fails, and Administration → Acceleration says why. |
| `license`, `author`, `homepage`            | optional   | Display only                                                                                                    |

| Capability                  | Grants                                                                  |
| --------------------------- | ----------------------------------------------------------------------- |
| `http.egress`               | `host-net.request` to `http_egress_hosts`                               |
| `http.private-network`      | Egress to private and special-purpose addresses; requires `http.egress` |
| `secrets.read`              | `host-secrets.read` of `secrets_read`                                   |
| `user-secrets.read`         | `host-secrets.read-for-user` of `user_secrets_read`                     |
| `user-secrets.write`        | `host-secrets.write-for-user` of `user_secrets_write`                   |
| `assets.read`               | `host-assets.read-file`                                                 |
| `storage.plugin`            | `host-storage` in the plugin-wide scope                                |
| `storage.user`              | `host-storage` in the invocation user's scope                           |
| `inference.run`             | `host-inference.embed-tokens` and `run` on an approved model             |
| `media.read`                | `host-media` with a separate operator grant for the source library      |
| `photos.preview`            | Owner-only managed Photos pixels with a separate operator grant       |
| `providers.call`            | `host-providers` with an operator route to compatible providers          |
| `background`                | `[[tasks]]` and `host-tasks.enqueue`                                    |
| `library.tags.write`        | `host-tags.set-tags` in `tag_namespaces`; requires at least one         |
| `library.collections.write` | `host-collections.sync-collection`                                      |
| `user-state.read`           | `host-user-state.user-history`                                          |
| `user-state.write`          | `host-user-state.import-user-state`                                     |

- An unknown or duplicate capability fails the load, and so does a list field (`http_egress_hosts`, `secrets_read`, `tag_namespaces`, `[[tasks]]`, ...) without its capability.
- `[embedding]` is required with the `embedder` hook and allowed only with it.
- Calling an import without its capability answers `capability-denied`.

## HTTP routes

Export `noflex:plugin/http-routes@0.1.0` (the `http-routes-plugin` world) and declare each route in the manifest:

```toml
hooks = ["http-routes"]

[[routes]]
method = "POST"
path = "items/{id}"
key = "update-item"
```

This registers `/api/plugins/<plugin_id>/items/{id}`. Use `GET`, `HEAD`, `POST`, `PUT`, `PATCH` or `DELETE`; `HEAD` is explicit. A plugin can declare up to 32 routes. Paths are relative, with ASCII literals and whole-segment `{name}` captures, no wildcards, empty segments, or `.`/`..`. Keys are unique in a manifest, and two templates that can match the same method and path are rejected on load. Disable and unload remove the routes; reload uses the new declarations.

Protected routes take an access token or API key in a credential header, not a media token or a query API key. The guest receives the matched route, decoded captures, repeated query pairs, `Accept`, `Accept-Language`, `Content-Type` and any headers the route lists in `headers`, and body bytes. Credentials, cookies and hop-by-hop headers can't be listed and never cross the boundary. The authenticated user and role are revalidated after the upload and bound to the call. A protected route's call acts for its caller, so its imports (`host-library`, `host-tasks`, `host-user-state`, `host-storage`, `host-media`, ...) work as in any user-bound call, subject to their capabilities.

A route declared `public = true` is disabled unless an administrator [grants](#grants) its exact key. Public handlers run anonymously even if credentials accompany the request. Verify the external service's signature in the handler, naming the headers it signs with in the route's `headers`, such as `headers = ["x-hub-signature-256"]`. Keep host-managed OAuth on `external-auth` and `user-link`.

### Per-user webhooks

An external service that pushes events for one person (a media player's play webhooks, a scrobble push, a request tracker's notifications) can't sign in to NoFlex, but its handler must act for that person. Declare such a route `per_user = true`, which requires `public = true`, and optionally a `label` (up to 64 characters) shown beside its URL:

```toml
[[routes]]
method = "POST"
path = "plays/{event}"
key = "plays"
public = true
per_user = true
label = "Play events"
headers = ["x-hub-signature-256"]
```

The route still needs the administrator's public-route grant. Once granted, every signed-in user can make their own secret URL for it in Account → Integrations, or through GraphQL (`myPluginWebhooks`, `createPluginWebhookUrl`, `revokePluginWebhookUrl`): `/api/plugins/<plugin_id>/hooks/<token>/plays/{event}`, absolute when the server has a `public_url`. The URL is shown once, as the server keeps only a hash of its token; making another replaces it, and revoking it, deleting the user, or revoking the route's grant stops it for good. A per-user route answers nowhere else, and a request without a current token for it is `404`.

A request through a user's URL runs exactly as a protected route's call for that user: `caller` is set, with their role as it is now, and per-user imports (`host-user-state`, `host-secrets.read-for-user`, `storage.user`, ...) work for them alone. The token never reaches the handler, and the route keeps the plugin's rate and concurrency limits. A plugin's paths can't begin with `hooks`, which leads to these URLs. Still verify the service's signature where it sends one: the URL is a bearer secret, and services log URLs.

Requests are buffered by default, up to 256 KiB. An operator-enabled public route can declare `stream_request = true` to receive up to 8 MiB as a backpressured byte stream. Bytes are provisional: the host validates the full upload before committing the HTTP response, not before guest code runs. EOF can also mean the upload failed. Only the handler can read the request, not its response producer. Keep buffered routes when side effects must not start until after upload validation.

Responses are buffered by default, up to 1 MiB within five seconds; `stream_response = true` forwards the guest stream with backpressure, up to 64 MiB within a minute once the head comes within five seconds. Disconnect closes the pipe and revokes any user binding without tearing down unrelated calls. The host limits each plugin to four outstanding requests and eight admissions per second with a burst of eight; other requests have a five-second deadline.

Guests select JSON, plain text, or an attachment. The only guest-set response headers are `Retry-After` (seconds, up to one day) and `Content-Language` (one language, optionally with script and region, such as `zh-Hant-TW`). The host owns framing, cookies, caching and security headers, and rejects redirects, upgrades, and invalid status/body combinations.

## Persistent storage

Import `noflex:plugin/host-storage@0.1.0` alongside your world. `get` reads an entry, `list-entries` pages through a key prefix, and `apply` atomically checks revisions and then writes or deletes entries. A check with no revision requires the key to be absent. Use the returned revisions to protect a read-modify-write, not as ordered versions. Pages are not a point-in-time snapshot.

Keys are up to 256 UTF-8 bytes; values are byte strings of up to 64 KiB. A batch takes up to 32 operations and 256 KiB of values, a page up to 32 records. Each plugin gets 4,096 live records and 8 MiB of live key and value bytes shared by all its scopes. An optional TTL between one second and one year makes an expired key absent. Use `current-user` only in a user-bound call; there is no way to choose a different user.

Use the same database for backup and restore. Disable, update and uninstall keep this state; deleting a user drops that user's keys. Administrators can inspect and erase all scopes with `pluginStorageUsage` and `clearPluginStorage`, even for an uninstalled plugin. Secrets, settings and task cursors are separate. To migrate structured data, version your keyspace or advance a schema marker in a checked batch. OMDb uses an expiring cache of parsed ratings to save its API allowance across reloads.

## Media access

Import `noflex:plugin/host-media@0.1.0` and declare `media.read`. An administrator must [grant](#grants) each library it may read. Calls must be bound to a user who can currently access the media. Name the **media file**, not the work or edition. `info` returns its current revision and bounded scanner summary. Use the revision for `read-at` or a seekable `open-range` reader, which answers `expired` after two minutes; reopen it to continue. Reads are capped at 1 MiB per call; a changed source is rejected rather than silently switching files.

`video-frame`, `audio-range`, and `image-pixels` return bounded native transforms with explicit output size and format, described by the `media-types` interface that `analysis-source` shares: an `image-request` (`rgb24`, `rgba` or `gray8`) or an `audio-format` (8–48 kHz, mono or stereo, `s16-le` or `f32-le`). Frame seeks are approximate; no presentation timestamp is returned. Image metadata is limited to dimensions and orientation. `media.read` cannot open managed Photos files, and never exposes filesystem paths to guests. Files open the way playback opens them, confined to the library's folders.

### Managed Photos previews

From a protected HTTP route, use `host-media.photo-preview` with `photos.preview` to read the authenticated owner's managed still photo by **work ID**. An administrator must [grant](#grants) each owner by name. The request is the same `image-request`, and the result is upright pixels in its format and size, up to 1,024 pixels per edge. Only the current preview is eligible: a pending edit or a missing preview does not fall back to the original. Shared photos, trash, and Locked Folder are excluded. The guest never sees original or encoded bytes, EXIF, encryption data, or file paths. The grant does not give analysis jobs access to Photos.

## Media analysis

The `analysis-provider` export declares `[[analysis]]` claims: a `contract`, the `model` its results are attributed to, the `source` kind it reads (`audio`, the default, `video` or `still`), and a nonzero `version` for an extension contract. A core `noflex/…` contract is typed in the WIT and has no version: its claim omits it, its requests carry 0, and `requestMediaAnalysis` takes none. An administrator [grants](#grants) the libraries each analyzer may use; Audio Levels analyses nothing until one is. A job borrows only its current source, as its claim declares: audio from its track in the `audio-format` the analyzer asks for (8–48 kHz, mono or stereo, `s16-le` or `f32-le`), video frames, or still pixels, each bounded per step. An audio read shorter than its span means the track ended, which can be before the container's duration. Read on from where the last read ended: the host keeps the job's decode running between reads and steps, and any other read starts a new one. The `analysis-plugin` world also imports `host-inference`, `host-providers`, `host-storage`, `host-net` and the rest a step needs to run a local model, call another provider (a fingerprinter, a classifier), cache, or reach a service on its egress allowlist; a step can't write the library or queue background work. Jobs checkpoint between steps. A step that can't run (the source unreachable, the provider answering `unavailable`, or the step out of time) runs again from its last checkpoint, backing off from a minute to an hour, and the job fails after eight in a row. A finished job is checked hourly and analysed again when its source, provider or model changes; reading a job's status or result never does that, and returns what is stored. Results are tied to the target, source revision, and provider implementation and model.

Request analysis of visible media with GraphQL `requestMediaAnalysis` or the capability-gated `host-analysis` import. `mediaAnalysisJob` reads or pushes progress and the result, whose `value` is a `MediaAnalysisValue` union member for each core contract (`MediaAnalysisLoudness`); `cancelMediaAnalysis` cancels work. `host-analysis.read` returns the same attributed result with its `payload`, typed or opaque. A job is readable only by the plugin that submitted it, acting for the same user with live access, so an extension contract's opaque value reaches its submitter alone; GraphQL shows such a job's phase and no result. Audio Levels implements `noflex/loudness` and reports RMS and peak dBFS, not LUFS.

## Providers

A provider exports `provider-operations.handle-operation` and declares `[[providers]]` with `contract` (for example `example/normalize-title`), `major`, `minor` and `operations`. A consumer imports `noflex:plugin/host-providers@0.1.0` and declares `providers.call`. An administrator [grants](#grants) which providers can serve it per contract, in preference order; a route that would close a cycle of required dependencies is refused. `discover` matches the operation, exact major, and minimum minor among live allowed providers. `invoke` tries the first compatible provider (or an allowed explicit ID); `invoke-fallback` retries only across providers declaring the operation idempotent. Custom payloads are byte lists of up to 8 MiB each way; pass media by reference (a media file ID and revision the provider reads through `host-media`), not as bytes. Nested calls retain the original deadline, caller budget, and causal identity, and reject cycles. Use `[[provider_dependencies]]` to declare contracts you need; missing required dependencies prevent serving provider calls until resolved.

`noflex/ratings` and `noflex/text-embeddings` use the existing first-party hooks through `fetch-ratings` and `embed-text`. They're typed in the WIT, so they carry no version: discover or depend on them at 0.0, omitting `major`. Embedding selection and fallback require the exact model identity. A custom provider must opt in with `provider_service = true` before using its own service credentials or allowlisted egress; delegated user IDs are attribution, not permission to read user storage or media.

## Grants

What a manifest declares is never permission. An administrator grants each plugin what it may do beyond its own sandbox from Administration → Plugins → Access, or through GraphQL (`Plugin.access`, and `setPluginEventUsers`, `setPluginMediaLibraries`, `setPluginAnalysisLibraries`, `setPluginPhotoPreviewOwners`, `setPluginProviderRoute`, `setPluginPublicRoutes`, `setPluginDurableEvents`):

| Grant                                                    | Offered when the manifest declares                  | Names                            |
| -------------------------------------------------------- | --------------------------------------------------- | -------------------------------- |
| [User events](#events)                                   | a consumed topic about a user                       | users, or everyone               |
| [Media](#media-access)                                   | `media.read`                                        | libraries                        |
| [Photos previews](#managed-photos-previews)              | `photos.preview`                                    | owners                           |
| [Analysis](#media-analysis)                              | `[[analysis]]` claims                               | libraries                        |
| [Providers](#providers)                                  | `providers.call`                                    | providers per contract, in order |
| [Public routes](#http-routes)                            | `[[routes]]` with `public = true`, per-user or not  | route keys                       |
| [Durable events](CONFIGURATION.md#durable-plugin-events) | a consumed `scan-completed` or `media-file-changed` | topics                           |

- A grant is refused for anything the manifest doesn't declare, and a Photos library is never granted.
- Grants apply at once, without a reload: new work sees a grant, work already under way never gains from one made after it began, and a revocation stops the next call, event, request, read or replay.
- Grants live in the database. They outlast a plugin's uninstall, so reinstalling it restores them, and go with a deleted user or library.

## Settings

A manifest's `[[settings]]` define what an administrator can configure; the admin UI's Plugins tab draws a form from them. Each is a top-level key of the plugin's config stanza, or of its secrets:

```toml
secrets_read = ["auth_token"]

[[settings]]
key = "url"
label = "URL"
description = "Every event is posted here as JSON."
kind = "url"
required = true

[[settings]]
key = "auth_token"
label = "Bearer token"
kind = "secret"
```

| Field         | Required | Notes                                                                                                  |
| ------------- | -------- | ------------------------------------------------------------------------------------------------------ |
| `key`         | yes      | Unique within the manifest                                                                             |
| `label`       | yes      | Shown beside the field, in sentence case. Refusals lead with it: "Retries must be a whole number"      |
| `description` | optional | One short line under the field                                                                         |
| `kind`        | yes      | `text`, `url` (absolute `http` or `https`), `secret`, `boolean`, `integer`, or `choice`                |
| `choices`     | `choice` | The values a `choice` allows; `choices` on any other kind fails the load                               |
| `required`    | optional | Default `false`. The plugin still loads without a value, but an administrator can't clear the last one |
| `default`     | optional | Must fit `kind` (`default = 3` for an integer). Not allowed for a `secret`                             |

- **Values keep their kind.** A non-secret setting is a key of the document `host-config.read` returns: a TOML boolean or integer for those kinds, a string otherwise.
- **A `secret` is read with `host-secrets.read(key)`**, never through config, and its key must be in `secrets_read`, the one list of secrets a plugin reads. Its value never leaves the server: the admin UI shows only whether one is set, and where from.
- **Precedence:** the admin UI's value, then `config.toml` (for a secret, the secret files), then `default`. Clearing a value in the admin UI falls back.
- **A change reloads the plugin**, secrets included, so read config and secrets once at start.

### Custom embedding models

An embedder plugin that sets `[embedding] custom_models = true` can run an ONNX model an administrator picks in Administration → Indexing instead of its own; the rest of its `[embedding]` table describes its built-in model. The host then puts the model in the plugin's config, under a key reserved for it (whatever config.toml sets there is replaced), and reloads the plugin:

```toml
[embedding_model]
model = "models/BAAI--bge-small-en-v1.5--5c38ec7/onnx/model.onnx"  # asset names for host-assets and host-inference
tokenizer = "models/BAAI--bge-small-en-v1.5--5c38ec7/tokenizer.json"
query_template = "Represent this sentence for searching relevant passages: {query}"
document_template = "{title}. {text}"
max_tokens = 512
dimensions = 256  # keep this many leading dimensions; absent keeps them all
pooling = "cls"   # the host's; plugins ignore it, like the keys below
namespace = "local-3f2a9c01d4e5b677"
model_id = "BAAI/bge-small-en-v1.5"
claimed_dimensions = 384
```

The plugin tokenizes with that `tokenizer.json`, fills `{query}`, `{title}` and `{text}` into the templates, cuts each vector to `dimensions` and normalizes it. Its vectors are stored under the table's namespace, which changes whenever anything that changes them does, so a change reindexes. Before saving, the host runs the model once in a separate instance, on a search and two titles, and refuses a model that ranks them wrongly.

## Host imports

Plugins have no sockets, files or database of their own. They call back into the host through imports gated by the [capabilities](#manifest) above, and every capability use is audit-logged.

- `host-log.log(level, namespace, message, fields)`: structured logs into the server's `tracing` output. Use level `audit` for security-relevant events.
- `host-secrets.read(key)`: the admin UI's value, else the secret files. `read-for-user(user, key)` / `write-for-user(user, key, value)`: per-user tokens; see [Acting for a user](#acting-for-a-user).
- `host-config.read()`: TOML, the `[plugin.per_plugin_config.<id>]` stanza with administrator [settings](#settings) over it and manifest defaults for the rest.
- `host-library.lookup-work-by-id(id)` / `lookup-edition-by-id(id)`: read-only lookups. `find-works(id)` / `find-episode(series-ids, season, episode)`: the works carrying a provider id, and an episode by its show's ids and numbers. Ids match as providers store them: TMDb and TheTVDB ids are paths (`movie/603`, `tv/1399`, `series/81189`), IMDb ids bare (`tt0133093`).
- `host-tags`, `host-collections`, `host-user-state`: see [Library writes](#library-writes).
- `host-tasks.enqueue(task, payload)`: queue a run of one of your `[[tasks]]`.
- `host-assets.read-file(name)`: a host-managed asset such as model weights, up to 512 MiB. Names under `models/` read from the models directory (`plugin.models_dir`), the rest from the assets directory. A file of a model the server pins downloads the first time it's asked for, and answers `unavailable` until it's in place.
- `host-inference.embed-tokens(model, tokens)`: runs an ONNX embedding model, named as for `read-file`, natively where the administrator set search to run (Administration → Acceleration), or Photos' search for an embedder whose `purpose` is `photos`, held to the manifest's `[inference]` needs. The graph takes `input_ids`, optionally `attention_mask` (SigLIP's text tower takes none) and optionally `token_type_ids`; the host reads its `sentence_embedding` or `pooler_output`, or pools `last_hidden_state` when the model an administrator chose says to. Vectors come back unnormalized.
- `host-inference.run(model, inputs, outputs)`: runs a self-contained ONNX graph already installed under `models/`. The operator approves the relative `models/...` name and SHA-256 in `[plugin.per_plugin_config.<id>.inference_models]`. `list-models`, `load-model`, and `unload-model` discover those approvals and manage cached sessions. Supply named row-major tensors with the model's scalar type and request specific outputs in order. Values are limited to 16 tensors, rank 8, 4 Mi elements and 16 MiB per direction. Outputs have fixed shapes or axes bound by input dimensions. Approve only graphs whose native execution and intermediate memory use you trust.
- `host-net.request(req)`: HTTP performed by the host; see [Network egress](#network-egress).
- `host-metrics.histogram(name, value)` / `counter(name, delta)`.
- `host-load.read-pressure()` / `read-memory-budget()`: see [Host load](#host-load).

### Network egress

- **Destinations are vetted after DNS, at connect time.** Loopback, private (RFC 1918, ULA), link-local, CGNAT and other special-purpose addresses, including IPv6 forms that embed them (NAT64, 6to4, IPv4-mapped), are refused unless the manifest also declares `http.private-network` (LAN webhooks, self-hosted IdPs).
- A name resolving to a mix of public and forbidden addresses is refused outright.
- Proxy environment variables are ignored, and redirects are never followed.
- Requests are audit-logged by origin and a digest of the path and query, never the full URL.

### Acting for a user

`host-secrets.read-for-user` / `write-for-user` and `host-user-state` are bound to the call they run in: `user` must be the user that call acts for, or the import answers `capability-denied` (`unavailable` in a call that acts for no one).

- A `user-link` call acts for its user.
- A derived `scrobble` delivery acts for the linked user. Other event deliveries are not user-bound.
- A `background` run acts for whoever's call enqueued it, through its `more(...)` chain, or for its user under `per_user`.

## Library writes

Plugins never see `Storage`. They write through three audit-logged imports, and what they write is marked as the plugin's.

- No convenience world includes them; import them beside yours (`import noflex:plugin/host-user-state@0.1.0;`, as `noflex-trakt` does).
- A call carries at most 500 tags, works or entries. Chunk a bigger sync across `background` runs with `more(cursor)`.

### Tags

- **`set-tags(work, namespace, tags)`** replaces this plugin's tags in `namespace` on `work` with `tags` (`slug`, `display`, `weight` in [0, 1]). It is idempotent, so a retried task can resend it.
- **Claim each namespace in `tag_namespaces`.** Claiming a core namespace (`genre`, `keyword`, `scale`, `studio`, `person`, `parental`, `category`, `mood`, `quality`, `edition`, `user`), or one another loaded plugin claims, fails the load.
- Assignments are sourced `plugin:<id>` and show to everyone who can see the title, like any tag in the namespace. Plugin namespaces don't feed search, embeddings or recommendations, which read the core ones.

### Collections

- **`sync-collection(key, title, overview, works)`** creates or replaces this plugin's collections under `key`.
- Collections are library-scoped: a list spanning libraries becomes one collection per library under the same key, each in list order. Missing works are skipped, a library the list no longer reaches loses its collection, and an empty list deletes them all.
- Clients see the owner as `Collection.pluginId`. Administrators can't edit a plugin-owned collection (`PLUGIN_OWNED_COLLECTION`). **Detach** (`detachCollection`) makes it theirs, and the key is remembered for that library so the plugin's later syncs never recreate it there.

### User state

- **`user-history(user, since, cursor)`** pages through what a user played, rated and favorited. **`import-user-state(user, items)`** applies what they did elsewhere. Both act only for the call's user ([Acting for a user](#acting-for-a-user)); titles the user can't see are skipped.
- **Imports only add.** Nothing is un-played, un-rated or un-favorited. A play counts when it's newer than the recorded one, a rating when its time is, and the play count takes the larger value, so importing the same history twice changes nothing.
- A play within an hour of the recorded one is the same viewing reported twice (a scrobble coming back) and becomes the import's.
- **No echo.** What an import changes stays marked as the importing plugin's until this server changes it, and `user-history` omits it for that plugin. Import first, then export what's left.
- Imported state is never sent to scrobblers or notifiers as a new play, to its source or any other plugin. Another sync plugin picks it up from `user-history`, with its original times.
- Ratings are on a 0–10 scale. Times are milliseconds since the Unix epoch; a future time counts as now.

### Removal

- Removing or disabling a plugin keeps its data.
- **Remove its data** on the plugin's card in the admin Plugins tab (`removePluginData`, which takes any plugin id, installed or not) deletes its tags and the collections it still owns. Detached collections and imported watch state (the users' own) stay.
- A plugin that's still installed writes its data again at its next sync.

## Priority and fallback

When several plugins implement `metadata`, the host:

1. Calls `search()` on every candidate concurrently and ranks by plugin priority, then match confidence. A work is matched automatically when the best confidence is at least 0.85 and leads the runner-up by 0.05; score results with `noflex-plugin-sdk`'s `matching::confidences` so every provider agrees on what that means, and pick an episode from the series' listing with `matching::episode_in`, which falls back to the file's episode title when its number names another episode or none.
2. Calls `fetch()` on exactly one provider, the top match's source, and uses its payload as-is. Fields are never merged across providers.
3. Falls back to the next candidate only when `fetch()` fails (unavailable, not found, rate limited, internal error, or timeout). `Overloaded` isn't a failure, as the fetch never ran: the host retries the same provider briefly, then leaves the work for later.

`image` has its own priority, so one plugin can lead for metadata and another for artwork. A library's provider order (admin UI) and `[plugin.overrides]` in the server config both reorder candidates.

## Artwork and people

- **`image.fetch(id, kind, language)`** returns the best `kind` image of the record `id` names, up to 32 MiB. After applying a payload, the host calls it for each kind the payload's `images` named (or the work kind's defaults), trying the winning provider first, then the library's other image providers.
- **`list-candidates(id, kind)`** lists every image a provider has, best first, for an administrator picking artwork by hand. Each `ImageCandidate` carries a `handle` the host passes back unchanged to **`fetch-candidate(handle, preview)`**; `preview` asks for a picker-sized rendition, otherwise the original. Clients only see a host-made id for the handle, valid for 30 minutes.
- A picked image is locked on the work (`*_IMAGE` fields), so refreshes and backfills leave it alone until it's unlocked.
- **People.** Each `metadata-person` carries `external-ids` in the provider's work-id path style (TMDb `person/<id>`, TheTVDB `people/<id>`). After applying a payload, the host asks the supplying plugin for photos of the first 20 people billed who have none: `image.fetch` with one of those ids and kind `primary`. It runs in the background and never fails the payload; answer `not-found` for someone with no photo. The host keeps every provider's ids on the person's tag.

## Ratings

A work keeps one rating per source, each on that source's scale, beside the single number that cards show and that the rating filter, smart lists and recommendations compare.

```rust
Rating {
    source: "rotten-tomatoes".into(), // whose rating it is, not who reports it
    value: 87.0,
    scale: 100.0,                     // the best `value` can be
    votes: None,
}
```

- **`source` is a slug** of lowercase letters, digits and hyphens: `imdb`, `tmdb`, `tvdb`, `musicbrainz`, `rotten-tomatoes`, `metacritic`. A new source needs no interface change. The host names the sources it knows ("Rotten Tomatoes") and spells out the rest from the slug.
- A rating whose source isn't a slug, whose value is outside `0..=scale`, or that repeats a source is dropped with a warning.
- **A metadata provider reports its own** in `metadata-payload.ratings` (TMDb its users' average out of 10, MusicBrainz out of 5).
- **`ratings.fetch(ids, kind)` is for providers that only add ratings** to works someone else described, as OMDb adds IMDb's, Rotten Tomatoes' and Metacritic's. Target the `ratings-plugin` world; `noflex-ratings-omdb` is the reference.
  - After any payload is applied, the host asks every ratings plugin at once with the work's ids. Answer empty when you can look up none of them.
  - The metadata worker also asks each ratings plugin about every identified work it hasn't rated, so one installed later still rates the library. Answer `rate-limited` or `unavailable` when you can't answer now; the rest wait for the next sweep.
- **An answer replaces only what that plugin reported before.** A failed call keeps its last ratings and changes nobody else's. When two plugins report the same source, the later report holds it.
- **The single rating is picked, not merged**: the first source in the server's [`metadata.rating_sources`](CONFIGURATION.md#metadatarating_sources) the work has, out of 10. An unlisted source never supplies it. An administrator's rating, set from the title's admin sheet, is locked and stands in until unlocked.
- `ratings.attribution()` credits a ratings plugin as `metadata.attribution()` does a metadata one, and `Work.attributions` names it on every title it rated.

## Account linking

- **`link-start(user)`** returns a `LinkChallenge`: the `auth-url` the user opens, the `state` the host echoes back, and for a device flow the `user-code` they enter there, which clients show beside the link.
- **`link-complete(user, state, callback-query)`** finishes a redirect flow with the query string the provider sent the host's callback route.
- A device flow returns an empty list from `link-complete` and polls from a `background` task instead (`host-tasks.enqueue` from `link-start`), storing tokens with `host-secrets.write-for-user`.
- **`unlink(user)`** abandons a link in progress and revokes the grant upstream, best effort. The host first stops the user's background chains and waits for any run in flight. The user's secrets are readable during the call and deleted when it returns, whatever it returns.
- Anyone signed in can link a plugin that exports `user-link` once its operator secrets are all set.

## Events

Export `event-consumer.on-event` and list desired topics explicitly in the manifest, for example `events = ["work-added", "scan-completed"]`. The handler gets a nonempty list of envelopes, each with its own occurrence ID, scope, typed payload and, for a custom topic, schema version. One occurrence keeps its ID across recipients. `scan-completed` includes counts and the affected work IDs the scanner knows.

Delivery is best-effort by default. Each plugin has a bounded queue and can miss events without stalling playback or another plugin. Set `event_batching = true` to let the host coalesce up to 16 consecutive transient events with the same topic, version, and scope, within a 10 ms collection window and a 64 KiB batch budget. The default, scrobbles, and durable deliveries always use one envelope per call. A transient batch is not retried if its handler fails.

Use `[[event_subscriptions]]` to match an exact topic/version and optionally filter by library, user, or media kind. Scope IDs are descriptive, not grants. Administrators can [grant](#grants) durable delivery of scan completions or scanned file changes; see [durable plugin events](CONFIGURATION.md#durable-plugin-events). Use the occurrence ID to deduplicate side effects on replay.

Custom topics have a publisher namespace, explicit recipient IDs (or `"*"`), and a schema version in `[[event_publications]]`. `host-events.publish` requires `events.publish` and an independent manifest timer tick. Guest-enqueued tasks and consuming callbacks cannot republish, so chains cannot feed themselves.

A direct event about a user requires a separate [grant](#grants) for that plugin and topic: chosen users, or everyone, those added later included. The topics about a user are `work-played`, `favorite`, `progress-at-stop`, the `playback-*` topics, `transcode-attempted`, `user-changed` and `user-logged-in`. Webhook notifications keep their configured outbound formats; grant only the user events you intend to forward.

### Scrobbling

Subscribe to `scrobble` for playback transitions and mark-played events. The host enriches the `scrobble-event` payload from storage, and binds the call to the user only if that user linked the receiving plugin. Imported watch state is never emitted as a new play.

- `action` is `started` when playback starts, and `stopped` with `position-ms` for the progress reported when it stops. A `stopped` without a position is a title marked played. The session's end isn't scrobbled otherwise.
- When a session's progress reports turn from playing to paused, `paused` comes once with `position-ms`, and `started` again with one when they turn back (Trakt's `/scrobble/pause` and `/scrobble/start`). Heartbeats in the same state send nothing.
- `external-ids` are the work's provider ids, without the scanner's own keys. Match on these, never on titles.
- For an episode, `series-external-ids`, `season-number` and `episode-number` name it by its show, since an episode's provider ids are paths through its series.
- `runtime-ms` is the edition's runtime when known; derive your own progress percent and watched threshold.

### Scoped subscriptions and custom events

`events` is shorthand for unfiltered built-in subscriptions. To narrow one, remove it from `events` and declare it here instead:

```toml
[[event_subscriptions]]
topic = "playback-paused"
libraries = ["<library UUID>"]
users = ["<user UUID>"]
media_kinds = ["Movie", "Episode"]
```

All populated filters must match; a missing scope field cannot match a populated filter. Filters never replace a user grant. Scan summaries are library-scoped, not tied to any one work kind.

Custom topics use `<publisher-plugin-id>:<name>`, where `name` is lowercase ASCII letters, digits and hyphens. The publishing plugin needs `events.publish`, an unbound manifest `[[tasks]]` registration, and an exact `[[event_publications]]` topic, nonzero `version`, and `subscribers` list of approved plugin IDs. Use `subscribers = ["*"]` only to allow any plugin to subscribe. Approved recipients also need `events.subscribe`, `event-consumer`, and an exact `[[event_subscriptions]]` entry with the same topic and version; custom subscriptions cannot name scopes.

Call `host-events.publish(topic, version, data)` from a fresh unbound timer tick. Each tick can publish once, subject to a per-plugin and shared bus rate limit. All other invocations, including event handling, plugin-to-plugin calls, guest-enqueued tasks and resumed cursors, cannot publish. The bytes (up to 16 KiB) are a contract between plugins, not a host authority or a place for credentials. Delivery is transient and carries no user principal.

## Subtitles

The host asks every subtitle plugin at once, so one that's down or out of quota hides nothing the others offer.

- **`search(subtitle-query)`** gets the OpenSubtitles `moviehash` and `file-size` (the host reads the file; plugins never see it), `file-name`, `title`, `year`, `kind`, `external-ids` (without the scanner's own keys), for an episode `series-external-ids`, `season` and `episode`, and the wanted `languages` as ISO 639-2/T (`eng`, `deu`; empty for any). Search by hash, then ids, then title: a hash match often misses.
- Answer `subtitle-match`es with your own `handle`, the `language` in the same spelling (a `locale` like `pt-BR` where regions differ), the `format` `download` will return, `release`, `hearing-impaired`, `forced`, `hash-match`, and `download-count` and `score` when the provider has them. The host ranks hash matches first, then by downloads.
- **`download(handle)`** returns the format (`srt`, `vtt`, `ass` or `ssa`) and the bytes, up to 8 MiB. The host decodes them to UTF-8 and keeps them in its subtitle cache (`cache.subtitle_dir`), never the media folder, as a track of the file for everyone who can see the title. It plays and burns in like a sidecar, and is deleted once unused for `cache.subtitle_keep_days`.
- A used-up quota is `rate-limited(seconds-until-reset)`, which the player shows as when to retry. A provider that isn't set up is `unavailable` with a sentence saying what's missing.

## Attribution

`metadata` and `ratings` plugins answer `attribution()` with the credit the provider's terms require wherever its data shows, or `None` for none:

```rust
fn attribution() -> Option<metadata::ProviderAttribution> {
    Some(metadata::ProviderAttribution {
        text: "Metadata provided by Example.".into(), // at most 300 characters
        url: Some("https://example.com".into()),      // http or https
        logo: Some(include_bytes!("../assets/logo.svg").to_vec()),
    })
}
```

- `logo` is SVG, PNG, JPEG, WebP or GIF, at most 256 KiB; the host tells them apart by content. Clients draw it unchanged at small sizes on a dark surface, so ship the dark-background variant. A rejected logo or URL is dropped with a warning and the text stands alone.
- The host reads it once per load and stores it, so titles stay credited after the plugin is removed.
- A title is credited to the plugin that supplied its fields, then any plugin whose artwork it shows, then those whose ratings it has. Clients read `Work.attributions`; `providerAttributions` lists every credit by plugin id.
- Logos are served from `/attributions/<plugin-id>/logo` without a credential, sandboxed by a content security policy.
- Check the provider's terms before shipping its logo, and keep a `NOTICE.md` beside it naming its source and license: your plugin's license doesn't cover it.

## Concurrency, deadlines, and backpressure

- One instance serves every call. Up to 64 calls run at once (8 while host memory is critical), and 64 more may queue before callers get `Overloaded`.
- Each call has a wall-clock deadline (30 s, or the hook's `deadlines_secs`) from when the instance starts it. Time awaiting `host-net` counts, so size deadlines and request `timeout-ms` for slow upstreams.
- A call past its deadline is cut off and the instance recycled. The component model can't cancel one task, so in-flight siblings fail too. CPU-heavy work isn't otherwise penalized; the host yields between epoch ticks.
- To sleep without blocking the instance (pacing a rate-limited API), import `wasi:clocks/monotonic-clock@0.3.0` and await `wait-until` / `wait-for`.
- `metadata.fetch` and `image.fetch` for the same id arrive back to back on the same instance. Use `noflex-plugin-sdk`'s `TtlCache` (bounded LRU with expiry) and `SingleFlight` (coalesces concurrent requests for one key) so the upstream is hit once.

## Host load

The server rates its host's pressure every 2 s as `normal`, `elevated` or `critical`, for CPU, memory, disk and network (see [Host pressure](CONFIGURATION.md#host-pressure)), and enforces it whatever a plugin does:

| Level      | What the host does                                                                                                                                                                                                                |
| ---------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `elevated` | Holds background calls back: scheduled `run-task`s, `more(cursor)` continuations, queued payloads, and the host's metadata, artwork, ratings and embedding sweeps. Each runs anyway after `pressure.max_defer_secs` (10 minutes). |
| `critical` | The same, waiting six times as long. When memory is the cause, it also runs at most 8 calls at once per plugin, recycles idle plugins that grew, and unloads idle models.                                                         |

Calls someone is waiting on (searches, identifying a title by hand, subtitles, linking, sign-in) and `on-event` deliveries aren't held at the background pressure gate.

Use `host-load` to size the work you control:

- `read-pressure()` gives the overall level and each resource's: levels only, never figures.
- `read-memory-budget()` gives this instance's linear memory and its cap, in bytes.
- Check between chunks of a long `run-task`, and return `more(cursor)` sooner while the host isn't `normal`; the host decides when the next chunk runs.
- Check before fanning out upstream requests or prefetching.
- Size caches against `read-memory-budget()`. Linear memory never shrinks: freeing a cache makes room inside the instance but returns nothing to the host, and growth past the cap fails and usually traps the instance.
- While host memory is critical, an instance idle for 30 s may be recycled. Keep nothing in memory a fresh instance can't rebuild; cursors and queued payloads are the host's and survive.

## Background tasks

A guest can't run unprompted; the host drives periodic work (re-indexing, sweeping an upstream, polling a device-flow link) through `background`.

```toml
[[tasks]]
name = "sweep"
interval_ms = 60_000
# payload = "..."   # optional static payload
```

- **Registration is declarative.** The host reads the schedule from the manifest before the plugin runs, so it's auditable from the artifact and a malformed entry is rejected without starting a guest. There is no `register()` import.
- **Chunk long work.** Return `more(cursor)` and the host runs the task again promptly with that cursor instead of waiting for the interval. Background calls get no deadline exception.
- **State survives.** Cursors and `host-tasks.enqueue` payloads (up to 1 MiB) persist host-side across instance recycling and restarts. Enqueued payloads run FIFO per task, before the scheduled payload.
- **User binding.** A payload enqueued from a user-bound call (`user-link`, a linked `scrobble` event, or a bound run) runs bound to that user, as does its `more(...)` chain. Each user gets a chain of their own beside the task's unbound one, which the schedule and unbound enqueues drive. A user's payload only continues or replaces their own chain, and every due chain runs together. Chains persist with their user, so after a restart a user's chain resumes at once, still bound.
- **Per-user schedules.** A task with `per_user = true` (requires the `user-link` hook and no `payload`) runs on its schedule once for every user who linked an account through the plugin and has no chain running, bound to them with their id as the payload, in place of the unbound run. A user whose unlink is in progress gets none.
- **Supervision.** A trap recycles the instance with exponential backoff; five consecutive traps open the circuit breaker until the plugin is reloaded. The GraphQL `plugins` query reports health: `instanceRestarts`, `circuitOpen`, and per task `lastRun`, `consecutiveFailures`, `totalRuns`.

## ABI stability

Plugins build for `wasm32-wasip3` on the component-model async ABI, which upstream still changes. Until Component Model 1.0 / WASI 1.0 freeze it, the host and plugins are co-versioned: `noflex_api_version` must match the host exactly, and an upstream break bumps the WIT, host, SDK and every first-party plugin together, with no compatibility shims. Rebuild your plugin against the matching `noflex-plugin-wit` when you upgrade NoFlex.

What carries a version of its own depends on whether the API can see its shape:

- **Typed in the WIT** (built-in event topics, `noflex/ratings`, `noflex/text-embeddings`, typed analysis results): the API version covers it, and it carries none. Built-in events have `version` 0; core contracts are discovered at 0.0.
- **Opaque bytes** (custom event topics, plugin-defined provider contracts, extension analysis results): the bytes' owner versions their schema, and consumers match it.
- **Implementations** (a provider's `implementation` and `model` on an analysis result) are recorded for provenance, so changing one reanalyses rather than mixing results.

`wasm32-wasip3` differs from native targets:

- **`thread_local!` is per call.** Each export call runs on its own component-model thread with its own thread-locals. Keep state that calls share (pacers, caches, tokens) in a `static`: `noflex_plugin_sdk::Shared`, a `OnceLock`, or an atomic.
- **No threads.** `std::thread::spawn` returns `Unsupported`; take concurrency from async.
- **getrandom 0.3 doesn't build**; only 0.4 supports WASI 0.3. A dependency still on 0.3 (tokenizers, ahash, rand 0.9) needs its `custom` backend: see `noflex-embeddings-local`' `.cargo/config.toml` and `__getrandom_v03_custom`.

## Licensing

Plugins are independent works across the WIT boundary and may use any license; see [`PLUGIN_LICENSING.md`](PLUGIN_LICENSING.md).
