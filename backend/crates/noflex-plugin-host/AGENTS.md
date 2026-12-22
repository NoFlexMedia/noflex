# noflex-plugin-host

The Wasmtime runtime that loads, dispatches and audits plugins, and the services built on it: metadata matching, ratings, artwork, subtitles, embeddings, scrobbling and background tasks. The ABI's versioning rules are in [`../../AGENTS.md`](../../AGENTS.md#plugin-abi-versioning); guest-side rules are in [`../../plugins/AGENTS.md`](../../plugins/AGENTS.md).

## Runtime

- **One instance per plugin** (WASI 0.3 native async). Plugins own their concurrency, batching and rate limiting.
- **Plugins never see `Storage`.** Data access goes through narrow, named host imports (`host-library.lookup-work-by-id`): one per query type, never a general query interface.
- Hook args and returns are owned, serializable and `Send`: no `&dyn Trait`, no host-pinned lifetimes.
- **Models run in the host.** Plugins bring the tokenizer and prompts and call `host-inference`: WASM can't reach an accelerator, and a plugin holding the GPU couldn't coordinate with transcodes.
- Plugins in the search path load without approval; every capability use is audit-logged.
- **Disabled means not loaded** (`PluginRegistry::with_disabled`): no hook, task, event or link reaches it. It isn't a priority of `0`.

## Generations and exports

- **A load's authority is one `Activation`** (`src/activation.rs`): media, provider routing, routes and imports all hold it, and `LoadedPlugin::retire` revokes everything at once. A new capability holds the same `Activation`, never its own flag.
- **A plugin holding users' data can't answer without a user binding** (`providers::per_user_authority`, checked at load in `plugin.rs`): with user secrets, `storage.user` or user-state it may not export provider operations, analysis or a plain public route. Its exports share one guest memory, so this is a load-time rule, not a per-call one.
- **A call serving someone else (`CallTable::serving_others`: a delegated provider operation or an analysis step) can't write the library or queue background work**, and a provider operation uses the plugin's secrets and egress only with `provider_service`. Gate a new import with plugin-wide write authority the same way.

## Events

- **A durable topic's outbox row commits in the same transaction as the change it reports** (the scanner's `upsert_scanned_media_file`, `remove_scanned_media_file`, `complete_scan`); the bus announcement after commit only wakes the replay workers (`src/durable_events.rs`). Only topics with such a commit point are replayable.
- **One mailbox per consumer** (`EventWorker` in `src/plugin.rs`) serves live and durable deliveries in order; a full mailbox drops a live event rather than slowing the bus.

## Analysis

- **Reading a job never runs or rewrites it** (`src/analysis.rs`): status and results come from storage after an access check; only the worker resolves sources, checks freshness and advances jobs.
- **A job's audio decodes once while it reads on** (`noflex-server/src/plugin_media/sessions.rs`); every read still re-authorizes, and ffmpeg reads only the already-open descriptor.
- **The worker's gate is a step's only pressure check** (`AnalysisService::spawn`): the host's decodes for a step never refuse or stop under pressure (`noflex-server/src/plugin_media/decode.rs`), as a refusal there would undo the gate's defer limit and starve analysis on a host that never quiets.
- **A track's loudness outlives its job** (`Storage::keep_media_loudness`, from `noflex-server/src/music_loudness.rs`): the sweep keeps each result per file and deletes the job, so a whole library isn't rechecked hourly. Read a track's loudness from `media_loudness`, never from jobs.

## Grants

- **A declaration is never a grant** (`src/grants.rs`): what a plugin may do beyond its sandbox is an administrator's `PluginGrant`, which `PluginRegistry::set_grant` accepts only for what the manifest declares. Every use still checks the declaration too. The one default: a `noflex/loudness` provider that can only analyse (`sealed` in `noflex-server/src/music_loudness.rs`) is granted each music library once, and an administrator's revocation sticks.
- **Read `PluginGrants::current()` at each use; never copy grants into anything long-lived.** What holds authority over time checks again before each step (a durable replay, an open range's read, a queued delegation, an analysis step), so a revocation stops new work at once.
- **A grant never widens a call already under way**: a call records when it began (`CallTable::started`), and host imports refuse a kind granted more since then (`GrantSet::unchanged_since`).

## HTTP routes

- **A per-user route answers only at its user's URL** (`PluginRegistry::webhook_route`, served by `noflex-server/src/plugin_routes.rs`), binding the token's user as a protected route binds its caller. The token is checked against its hash in constant time (`noflex_auth::webhook_for_token`) and is never logged or handed to the guest.
- **A revoked public-route grant deletes its routes' URLs** in the same write (`set_plugin_grant`), so granting it again wakes none of them.

## API mounts

- **The host checks a mount's API key, never the plugin** (`noflex-server/src/api_mounts.rs`): `api-mount.handle` runs bound to the key's user, or to no one with an `AuthFailure`. The credential and the `[api_mount] refused` fields never reach the guest.
- **A mount answers no one with only a short body** (`api_mount::checked`, `MAX_UNBOUND_BODY_BYTES`): it holds users' music state, so `per_user_authority` counts `music.read` and `music.write`, and a refusal is all an unbound call may carry out of its shared memory.
- **`host-music` reads and writes through `MusicService`** (`src/music.rs`, served by `noflex_graphql::MusicApi`), always for the call's principal; the import only checks the declaration, the binding and the generation.

## Settings and secrets

- **Admin-set settings win over `config.toml` and the secret files.** The registry rebuilds a plugin's config on every load (`config_for`), and `update_settings` reloads the plugin.
- **A secret setting is still a `secrets_read` key**, the one audited list of what a plugin reads. Only `host-secrets.read` reads its value; GraphQL says whether one is set, never what.

## Library writes and user state

- **A plugin writes only what is marked as its own** (`src/library_writes.rs`): tags sourced `plugin:<id>` in namespaces its manifest claims, collections keyed by (plugin, key), and `user_data` parts tagged with it as their source. User state is bound to the call's principal.
- **Imported user state is never echoed.** It raises no scrobble or notify event, `user-history` hides it from the plugin, and a local write clears the source.
- `remove_plugin_data` deletes the plugin's tags and owned collections, never imported user state or what an administrator detached.
- **A background chain belongs to one user** (`src/scheduler.rs`), so a restart resumes it as them. Unlinking cancels the user's chains before the plugin's `unlink` and the secrets' deletion.

## Metadata

- **Ids are open namespaces** (`noflex_core::external_id`): normalize what plugins answer with `registry::from_wit_id(s)`, read scope, labels and links from the registry's `Vocabulary` (its manifests' `[[id_namespaces]]`), and never branch on a namespace. Core knows only `isbn`, `asin` and `imdb`.
- **A work is matched by the ids it carries first, else by search** (`MetadataService::match_by_ids`): an unmatched work's from its files' tags (an album's MusicBrainz release group or release), or those of a provider that's gone, whose works `needs_match` matches again.
- **Provider-exclusive fetch.** `fetch()` runs on exactly one candidate per work, whose answer is applied whole. Fall back to the next candidate only on `fetch()` failure.
- **Other providers only fill in** (`metadata_service/fill_in.rs`, rules in `noflex_metadata::fill`): an `enrich` provider writes only empty, unlocked fields and namespaces nobody else tagged, recorded per field in `work_fills` so it's credited and replaces only its own. Works wait in the store's fill queue (`queue_work_fill`), never in memory, so a first scan's matches survive a restart. `MetadataService::matched` hands the matching provider back whatever its new answer holds.
- **Credit follows the data.** Every provider-written row sets `Work.metadata_provider`, `Image.provider` or `WorkRating.provider`, and `provider_attributions` outlives the plugin.
- **`MetadataService` holds a per-work lock (`WorkLocks`) from the read it decides on to the write**, so a sweep can't overwrite a match or pick an administrator just made. Any new read-decide-write path takes it.
- **Provider tags land in one transaction** (`Storage::replace_provider_tags`). Never create tags with `tag_by_slug` then `upsert_tag`: two works crediting the same new person collide on `UNIQUE (namespace, slug)`.
- **Ratings are kept per source, never merged** (`work_ratings`): an answer replaces only its own plugin's rows, so a plugin that fails keeps what it had.
- **What a book's files say is tagged `provider:file`** (`noflex-scanner/src/scan/books.rs`), written only while the work is unmatched, so a provider's answer takes over each namespace it names and leaves the rest.
- **A recording's chapters are an administrator's first** (`noflex_metadata::provider_chapters`): a provider's replace only the files' generic or per-part ones, or an earlier provider's, and only when timed for this recording. `set_edition_chapters` checks the source again as it writes.

## Artwork

- **Clients only ever name the host's offer ids** for artwork candidates (`artworkCandidates`), never a plugin's handle.
- **Picked artwork survives refresh**: `setWorkArtwork` locks the kind's `*_IMAGE` work field, which `fetch_artwork` skips like any locked field.

## Subtitles

- **Downloaded subtitles are cache, never media** (`src/subtitles.rs`): written under `cache.subtitle_dir`, never beside the file, and swept when unused.
- **`MediaFile.subtitle_tracks` is only the scanner's.** Every reader of tracks clients index goes through `subtitle_tracks_with`, which appends downloads; `SubtitleTrack.downloaded` is `serde(skip)` so a list written back doesn't store them.
- **`downloadSubtitle` takes only what a recent search offered**; the language and flags come from that offer, not the client.

## Embeddings

- Embeddings are computed locally unless an administrator configures an OpenAI-compatible endpoint (`src/remote_embedder.rs`), never a default.
- **One source at a time**: the embedder plugin's built-in model, a model an administrator chose (`src/local_model.rs`), or the endpoint. Saving one clears the others.
- **A chosen model reaches the plugin only through its config** (`[embedding_model]`, reserved), and each `LoadedPlugin` carries the claim of the config it was loaded with (`LoadedPlugin::embedding`), so a vector is never stored under another instance's claim. Never read `manifest.embedding` to label vectors.
- **A model is tried before it's saved**, in a throwaway instance (`PluginRegistry::probe_local_model`); the live one keeps serving until the new config reloads it.
- **Inference lives in `noflex-inference`**, re-exported as `noflex_plugin_host::inference`. Plugins' runs go to the `search` workload (`SEARCH_WORKLOAD`), held to their manifest's `[inference]` needs.
- **Search's model is loaded before anyone searches, and kept** (`src/search_model.rs`): after startup, and again when its device or model changes. Only the reclaimer (`src/reclaim.rs`) unloads it, and the keeper loads it again only with memory to spare, so the two never take turns.
- **A vector index belongs to one model.** Anything that changes a model's output changes its namespace and reindexes (`src/embeddings.rs`); old vectors go only once the new index is complete.
- **An embedder serves one purpose** (`[embedding] purpose`): `works` (the default) feeds the works index, `photos` embeds photo searches for the image model whose pinned dir is its namespace (`noflex-siglip`), and `music` embeds music searches and mood and style prompts for the sound model whose pinned dir is its namespace (`noflex-clap-text`). None stands in for another, and an embeddings API never replaces a `photos` or `music` embedder: its vectors must be the server's model's, and those searches stay on the server. Their `host-inference` runs as `PHOTO_SEARCH_WORKLOAD` and `MUSIC_SEARCH_WORKLOAD`, not search's. The ABI's `embedding-purpose` names no `music`, so a music embedder is never another plugin's `noflex/embeddings` provider.
- **Vision graphs run through `Inference::run`** (`noflex-inference`; named tensors in, every output back), each of Photos' models as its own workload (`workloads` in `noflex-server/src/photos/analysis.rs`), registered at startup before the stored device choices apply. Pre- and post-processing are the caller's (`noflex-vision`).

## Connections

- **A connection is settings, not a plugin instance**: one loaded plugin serves every `[connections]` entry, kept under the reserved settings key `connections` (`src/settings.rs`). A connection's secret is the `secrets_read` key of its field, read as `connection/<id>/<field>`; deleting a connection deletes its secrets in the same write.

## Requests

- **NoFlex owns approval** (`src/requests/`): an acquisition plugin only ever receives an approved request, and only the library makes one available (`lifecycle::with_library`). A service's own "available" is importing until a scan says otherwise.
- **Every read-decide-write on a request holds its lock** (`RequestService::locks`), as the reconciler and administrators act on the same rows.
- **A request is updated in place** (`ON CONFLICT … DO UPDATE`, never `INSERT OR REPLACE`): replacing the row cascades away its watchers and audit trail.
- **A failed sync keeps what the request said**; only a service saying it lost the title, or refusing it, fails a request.
- **An administrator's change reaches the request's service before it's saved** (`requests/edit.rs`): the same connection's `update`, or withdrawn as `cancel` does and handed to the new one. A change the service refuses saves nothing.
- **One open request per title, quality and seasons** (`lifecycle::covers`): asking, editing and reopening all join the open request that covers it rather than make a second. A title is the same when requests of one kind share any work-scoped id (`lifecycle::identity`, `media_request_ids`), in any namespace; never key it by a preferred provider.
- **A series is available only against aired counts kept on the request** (`MediaRequest.aired`, `RequestService::refresh_aired`), refreshed through any discovery provider that knows its ids; with none known it's partly available at most.
- **A stored plugin or connection id may be gone** (`RequestService::serves`): routing passes over it, retry routes afresh, and a request made in a removed service is decided here alone.
- **Acquisition options are the plugin's to describe** (`acq::OptionField`); the host carries values by key and never names one.
- **A 4K request is available only in 4K** (`library_availability`): a version at least 3,200 pixels wide.
- **Discovery is off until an administrator turns it on** (`RequestSettings::discovery_enabled`), as browsing sends what viewers look at to the providers; `policy_for` folds it into every user's `discover`.

## Problem reports

- **A report names only NoFlex's work, edition and file** (`src/reports.rs`), never a provider's ids, in storage, GraphQL and `report-changed` alike.
- **One open report per work and category**: filing joins the open one inside `Storage::file_problem_report`'s serial transaction, and reopening is refused while another is open. Never check-then-insert in the service.
- **A report's bell rings through `RequestService`'s notification feed** (`RequestService::notified`), so clients follow one `unreadNotificationCount` subscription for everything.
- **`fileChanged` compares `file_signature`s** (size, mtime and probe); a report is never resolved by a change to its file, only by an administrator.

## Segment providers

- **The first provider with a usable answer wins** (`src/segment_providers.rs`), and its answer is checked against the edition by `noflex_segments::remote::accept` before it's stored as the edition's `remote` segments. A failed fetch keeps them; every provider not knowing the edition clears them.
