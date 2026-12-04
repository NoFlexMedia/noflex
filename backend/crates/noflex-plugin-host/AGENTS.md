# noflex-plugin-host

The Wasmtime runtime that loads, dispatches and audits plugins, and the services built on it: metadata matching, ratings, artwork, subtitles, embeddings, scrobbling and background tasks. The ABI's versioning rules are in [`../../AGENTS.md`](../../AGENTS.md#plugin-abi-versioning); guest-side rules are in [`../../plugins/AGENTS.md`](../../plugins/AGENTS.md).

## Runtime

- **One instance per plugin** (WASI 0.3 native async). Plugins own their concurrency, batching, and rate limiting.
- **Plugins never see `Storage`.** Data access goes through narrow, named host imports (`host-library.lookup-work-by-id`). Add an import per query type, never a general query interface.
- **A host import finds its call through the store's `TaskGroupHook`** (`CallTable::hook` in `src/dispatch.rs`), which tracks the task group running; read it (`current_principal`) before the import's first `.await`.
- Args and returns are owned, serializable and `Send`, as they cross the WIT boundary. No `&dyn Trait`, no host-pinned lifetimes.
- **Models run in the host.** Plugins bring the tokenizer and prompts and call `host-inference`; the operator chooses the device. WASM can't reach an accelerator, and a plugin holding the GPU couldn't coordinate with transcodes.
- Plugins in the search path load without approval, and every capability use is audit-logged.
- **Disabled means not loaded.** `[plugin.overrides.<id>] disabled` reaches `PluginRegistry::with_disabled`, which refuses the load, and the watcher treats the file as absent: no hook, task, event or link reaches it. It isn't a priority of `0`.

## Settings and secrets

- **Admin-set settings win over `config.toml` and the secret files.** The registry builds a plugin's config on every load (`config_for`), so a file-triggered sync keeps them, and `update_settings` reloads the plugin, a secret change included. The host fills in defaults, so a guest reads one document.
- **A secret setting is still a `secrets_read` key**, the one audited list of what a plugin reads. Its value lives in `plugin_secret_settings`, which only `host-secrets.read` reads; GraphQL says whether one is set and never what.

## Library writes and user state

- **A plugin writes only what is marked as its own** (`src/library_writes.rs`): tag assignments sourced `plugin:<id>` in namespaces its manifest claims (never `CORE_TAG_NAMESPACES`, never another loaded plugin's), collections keyed by (plugin, key) one per library, and `user_data` parts tagged with it in `played_source`/`rating_source`/`favorite_source`. Each import has its own capability; user state is bound to the call's principal like `read-for-user`. At most `MAX_BATCH` (500) items a call.
- **Imported user state is never echoed.** `UserStateImported` maps to no scrobble or notify event, and `user-history` hides from a plugin what it imported; a local write clears the source (the `CASE`s in `user_data::UPSERT`). An import within `SAME_PLAY` (1 h) of the recorded play is the same viewing, so a scrobble coming back isn't exported twice. Imports only add: newer wins, play counts take the max.
- **A detached collection stays the administrator's.** `detached_plugin_collections` remembers (plugin, key, library) so syncs skip it, and `remove_plugin_data` keeps both; it deletes the plugin's tags and owned collections, never imported user state.
- **A background chain belongs to one user.** Each user a task's enqueues act for gets their own `more(cursor)` chain beside the unbound one, persisted with that binding, so a restart resumes it as them. Unlinking runs `cancel_user_tasks` before the plugin's `unlink` and the secrets' deletion. A `per_user` task's tick starts a chain, with the user's id as payload, for each user `plugin_linked_users` lists (anyone with a secret), except those whose chain was just cancelled, until they're seen unlinked or enqueue again.

## Metadata

- **Provider-exclusive fetch.** `fetch()` runs on exactly one candidate per work; fields never mix across providers. Fall back to the next candidate only on `fetch()` failure.
- **Credit follows the data.** `metadata.attribution()` (or `ratings.attribution()` for a plugin without `metadata`) is stored per plugin in `provider_attributions` when it loads and outlives the plugin. `Work.metadata_provider`, `Image.provider` and `WorkRating.provider` say who to credit; every provider-written row sets them.
- **The metadata worker matches `MATCHING_AT_ONCE` (8) works at a time** (`src/metadata_worker.rs`), tier by tier, each after the first of its parent's, which warms the provider's per-season caches for its siblings. A rate limit stops new starts, never the matches under way. Matching starts while a scan runs: `WorkAdded` wakes the worker, which matches what `SCAN_SETTLE` (5 s) gathers; artwork and ratings wait for `ScanCompleted`'s sweep.
- **`MetadataService` holds a per-work lock (`WorkLocks`) from the read it decides on to the write**, in `refresh`, `identify`, `auto_identify`, `pick_artwork` and `backfill_artwork`, so a sweep can't overwrite a match or pick an administrator just made.
- **Provider tags land in one transaction** (`Storage::replace_provider_tags`): tags are found or created by (namespace, slug), and a writer that loses the race to create one reruns and finds it. Never create tags with `tag_by_slug` then `upsert_tag`: two works crediting the same new person would collide on `UNIQUE (namespace, slug)`.
- **Ratings are kept per source, never merged.** A payload's `ratings` and every ratings plugin's `fetch` answer land in `work_ratings`, one row per work and source, and an answer replaces only its own plugin's rows (`replace_work_ratings`), so a plugin that fails keeps what it had. `MetadataService::apply` asks every ratings plugin at once after each payload; the worker's ratings pass asks each about identified works it hasn't rated (`work_rating_checks`), and stops a plugin's pass on `RatingsFetch::Unavailable` rather than failing every work in turn.

## Artwork

- **Artwork candidates and person photos go through plugins too.** `artworkCandidates` asks every image provider's `list-candidates`; clients only ever name the host's offer ids (`OFFER_TTL` in `src/metadata_service.rs`), never a plugin's handle, and `fetch-candidate` fetches the pick.
- **Picked artwork survives refresh.** `setWorkArtwork` locks the kind's `*_IMAGE` work field, which `fetch_artwork` (and so `backfill_artwork`) skips like any locked field.
- **Person photos land on `ImageTarget::Tag`**, the person tag's `Primary`. After an apply, the crediting plugin's `image.fetch` is asked off the request path for the first `MAX_PHOTOS` billed without one, through the ids that payload gave; a failure never fails the apply. The tag's metadata keeps every provider's ids under `PERSON_IDS_KEY`, merged by `merge_tag_metadata`.

## Subtitles

- **Downloaded subtitles are cache, never media.** `SubtitleService` (`src/subtitles.rs`) writes them as `<id>.<ext>` under `cache.subtitle_dir`, never beside the file, with a `downloaded_subtitles` row that cascades with its media file. `spawn_subtitle_sweeper` removes rows unused for `cache.subtitle_keep_days` and files left without a row; serving or burning one in is a use.
- **`MediaFile.subtitle_tracks` is only the scanner's.** Every reader of tracks clients index (`subtitleTracks`, the session's deliveries and burn-in, the subtitle route) goes through `subtitle_tracks_with`, which appends downloads oldest first. `SubtitleTrack.downloaded` is `serde(skip)`, so a merged list written back loses them rather than storing them twice.
- **`downloadSubtitle` takes only what a recent search offered** for that media file (`OFFER_TTL`, an hour), and the record's language and flags come from that offer, not the client. A search asks every loaded subtitle plugin at once and keeps each answer, so one out of quota hides nothing; matches by hash rank first.

## Embeddings

- Embeddings are computed locally unless an administrator configures an OpenAI-compatible endpoint (`src/remote_embedder.rs`), which is never a default.
- **A vector index belongs to one model.** Anything that changes a model's output changes its namespace, and the sweep (`src/embeddings.rs`) reindexes; old vectors are pruned only once the new index is complete.
