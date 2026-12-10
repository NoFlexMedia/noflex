-- SPDX-License-Identifier: AGPL-3.0-only
--
-- Full schema for the Turso backend, squashed before the first release.
-- Going forward, schema changes land as new numbered files after this
-- one; a file that has shipped is never edited.

CREATE TABLE IF NOT EXISTS schema_meta (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

-- `config_*` fields are JSON blobs / simple scalars so per-field
-- evolution doesn't require a migration per field.
CREATE TABLE IF NOT EXISTS libraries (
    id                     BLOB PRIMARY KEY,
    name                   TEXT NOT NULL,
    kind                   TEXT NOT NULL,
    paths_json             TEXT NOT NULL,
    config_languages_json  TEXT NOT NULL DEFAULT '[]',
    config_providers_json  TEXT NOT NULL DEFAULT '[]',
    config_excluded_json   TEXT NOT NULL DEFAULT '[]',
    config_watch_enabled   INTEGER NOT NULL DEFAULT 1,
    config_scan_schedule   TEXT NOT NULL DEFAULT 'DISABLED',
    -- Choice between provider and local artwork; provider-first by default.
    config_artwork_preference TEXT NOT NULL DEFAULT 'PREFER_PROVIDER',
    -- Override of anime classification for content-type browsing; by
    -- default a library classifies per work.
    config_content_category TEXT NOT NULL DEFAULT 'AUTO'
);

-- A Work whose `index_end` is non-NULL spans an inclusive index range
-- (`index_number` .. `index_end`). The canonical case is a multi-episode
-- file like `s01e01-e02` ⇒ index_number=1, index_end=2. Single-indexed
-- Works leave it NULL.
--
-- `metadata_status` is the per-Work confidence flag on the canonical
-- metadata columns (`title`, `year`, `overview`, …). Scanner-created
-- rows live at `unconfirmed`; metadata providers escalate to
-- `confirmed`; users escalate to `user_edited`. Frontends use this
-- to badge unverified entries and decide whether refreshes are safe.
CREATE TABLE IF NOT EXISTS works (
    id                  BLOB PRIMARY KEY,
    kind                TEXT NOT NULL,
    parent_id           BLOB,
    library_id          BLOB NOT NULL REFERENCES libraries(id) ON DELETE CASCADE,
    title               TEXT NOT NULL,
    sort_title          TEXT NOT NULL,
    year                INTEGER,
    release_date        TEXT,
    overview            TEXT,
    external_ids_json   TEXT NOT NULL DEFAULT '[]',
    index_number        INTEGER,
    index_end           INTEGER,
    parent_index        INTEGER,
    metadata_status     TEXT NOT NULL DEFAULT 'unconfirmed',
    added_at            TEXT NOT NULL,
    updated_at          TEXT NOT NULL,
    tagline             TEXT,
    original_title      TEXT,
    community_rating    REAL,
    -- JSON array of snake_case `WorkField` names the user locked against
    -- provider refreshes; empty means nothing is locked.
    locked_fields_json  TEXT NOT NULL DEFAULT '[]',
    -- The plugin whose fetch last supplied this work's fields.
    metadata_provider   TEXT,
    -- The top of the work's parent chain, itself for a top-level work: what
    -- a file or a play counts towards, without walking up to it.
    root_id             BLOB,
    -- A book's place on a shelf ordered by author (then series, position and
    -- title) and by series (then position and title), derived by the store
    -- from its `person` and `series` tags (`repo/book_shelf.rs`). Null for
    -- anything but a book or an audiobook.
    author_key          TEXT,
    series_key          TEXT,
    -- What a title sort orders by: the title folded and without a leading
    -- article (`noflex_core::text::title_sort_key`), so "The Expanse" sorts
    -- under E. Written by the store with every write of `title`.
    title_key           TEXT NOT NULL DEFAULT '',
    -- The scanner's key for what it found this work as, which a rescan finds
    -- it by. Never a provider's id.
    scan_key            TEXT
);

CREATE INDEX IF NOT EXISTS works_library_kind     ON works(library_id, kind);
CREATE INDEX IF NOT EXISTS works_parent_idx       ON works(parent_id, parent_index, index_number);
CREATE INDEX IF NOT EXISTS works_root ON works(root_id);
-- These let a grid sorted by them read in order and stop once a page is full.
CREATE INDEX IF NOT EXISTS works_added ON works(added_at, id);
CREATE INDEX IF NOT EXISTS works_title ON works(title_key, id);
CREATE INDEX IF NOT EXISTS works_year ON works(year, id);
CREATE INDEX IF NOT EXISTS works_released ON works(release_date, id);
CREATE INDEX IF NOT EXISTS works_rating ON works(community_rating, id);
-- A shelf reads down these from the first key (`author_key >= ''`, past every
-- non-book's null) and stops once its page is full.
CREATE INDEX IF NOT EXISTS works_author_shelf ON works(author_key, id);
CREATE INDEX IF NOT EXISTS works_series_shelf ON works(series_key, id);
CREATE INDEX IF NOT EXISTS works_scan_key ON works(scan_key);

-- Several works may carry one id: a film in two libraries, a book's ebook and
-- its audiobook. A namespace is open: `isbn`, `asin` and `imdb` are core's,
-- any other a plugin's, kept whether or not that plugin is still loaded.
CREATE TABLE IF NOT EXISTS work_external_ids (
    namespace TEXT NOT NULL,
    value     TEXT NOT NULL,
    work_id   BLOB NOT NULL REFERENCES works(id) ON DELETE CASCADE,
    PRIMARY KEY (namespace, value, work_id)
);

CREATE INDEX IF NOT EXISTS work_external_ids_work ON work_external_ids(work_id);

-- An edition is a cut, and can hold several files with different pictures and
-- sound, so facts about a file can't live on it. They're in `media_streams`.
CREATE TABLE IF NOT EXISTS editions (
    id                         BLOB PRIMARY KEY,
    work_id                    BLOB NOT NULL REFERENCES works(id) ON DELETE CASCADE,
    name                       TEXT NOT NULL,
    runtime_ms                 INTEGER,
    chapters_json              TEXT NOT NULL DEFAULT '[]',
    -- `file`, `provider` or `manual`: what may replace the chapters.
    chapters_source            TEXT NOT NULL DEFAULT 'file'
);

-- One edition per name within a work; also serves work_id lookups.
CREATE UNIQUE INDEX IF NOT EXISTS editions_work_name ON editions(work_id, name);
CREATE INDEX IF NOT EXISTS editions_name ON editions(name);

-- The `editions` subtype of a book's or an audiobook's edition: the printing
-- or recording its files hold.
CREATE TABLE IF NOT EXISTS edition_books (
    edition_id     BLOB PRIMARY KEY REFERENCES editions(id) ON DELETE CASCADE,
    subtitle       TEXT,
    edition_title  TEXT,
    publisher      TEXT,
    imprint        TEXT,
    language       TEXT,
    release_date   TEXT,
    page_count     INTEGER,
    abridged       INTEGER,
    dramatized     INTEGER NOT NULL DEFAULT 0,
    isbn           TEXT,
    asin           TEXT,
    format         TEXT
);

-- The `works` subtype of a music album: what its tracks' tags say of the
-- release beyond the work's own columns. The album's artist is its parent.
CREATE TABLE IF NOT EXISTS music_albums (
    work_id        BLOB PRIMARY KEY REFERENCES works(id) ON DELETE CASCADE,
    -- The album artist as the tags credit it, like "Simon & Garfunkel".
    artist_credit  TEXT NOT NULL,
    -- `album`, `ep`, `single`, `compilation`, `live`, `soundtrack`, `remix`, `other`.
    album_type     TEXT NOT NULL DEFAULT 'album',
    -- Who says `album_type`: `file` (the tags), `provider` (a metadata
    -- provider's match, kept only where the tags say nothing), or NULL for
    -- the default. The files always win; a rescan keeps a provider's.
    album_type_source TEXT,
    compilation    INTEGER NOT NULL DEFAULT 0,
    -- When the release first came out, where a reissue's `year` is later.
    original_year  INTEGER,
    label          TEXT,
    catalog_number TEXT
);

CREATE INDEX IF NOT EXISTS music_albums_type ON music_albums(album_type);

-- The `works` subtype of a music track: its file's tags beyond the work's
-- own columns. The disc is `works.parent_index`, the track `index_number`.
CREATE TABLE IF NOT EXISTS music_tracks (
    work_id         BLOB PRIMARY KEY REFERENCES works(id) ON DELETE CASCADE,
    -- The performers as the tags credit them, like "Daft Punk feat. Pharrell Williams".
    artist_credit   TEXT NOT NULL,
    disc_total      INTEGER,
    track_total     INTEGER,
    composer        TEXT,
    isrc            TEXT,
    bpm             REAL,
    -- Musical key as tagged, like `Am` or `8A`.
    musical_key     TEXT,
    -- ReplayGain from the tags, in dB; the server's own loudness analysis
    -- outranks it where present.
    rg_track_gain   REAL,
    rg_track_peak   REAL,
    rg_album_gain   REAL,
    rg_album_peak   REAL,
    -- Lyrics embedded in the file or in a sidecar `.lrc`/`.txt` beside it
    -- (`MusicTrack.has_lyrics` adds those found online).
    has_lyrics      INTEGER NOT NULL DEFAULT 0
);

-- What online lyrics providers answered for a track whose files carry none:
-- the words (LRC when `synced`) and whom to credit for them, or that none
-- had any, with when to ask again. A track's own lyrics always win.
CREATE TABLE IF NOT EXISTS track_online_lyrics (
    work_id      BLOB PRIMARY KEY REFERENCES works(id) ON DELETE CASCADE,
    -- The plugin that answered; NULL when none had words for it.
    provider     TEXT,
    text         TEXT,
    synced       INTEGER NOT NULL DEFAULT 0,
    -- A provider said it has no words.
    instrumental INTEGER NOT NULL DEFAULT 0,
    source_name  TEXT,
    source_url   TEXT,
    license      TEXT,
    license_url  TEXT,
    fetched_at   TEXT NOT NULL,
    -- When to ask the providers again; NULL while the answer stands.
    retry_at     TEXT
);

-- Who performs a track, in credit order: each an `artist` work of the same
-- library, which may hold no albums of its own.
CREATE TABLE IF NOT EXISTS music_track_artists (
    track_id    BLOB NOT NULL REFERENCES works(id) ON DELETE CASCADE,
    position    INTEGER NOT NULL,
    artist_id   BLOB NOT NULL REFERENCES works(id) ON DELETE CASCADE,
    -- `main` or `featured`.
    role        TEXT NOT NULL DEFAULT 'main',
    PRIMARY KEY (track_id, position)
);

CREATE INDEX IF NOT EXISTS music_track_artists_artist ON music_track_artists(artist_id);

-- Every listen to a track's end (`record_listen`), one row each: a
-- listener's history and stats, where `user_data` keeps only the last.
CREATE TABLE IF NOT EXISTS music_listens (
    id          BLOB PRIMARY KEY,
    user_id     BLOB NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    track_id    BLOB NOT NULL REFERENCES works(id) ON DELETE CASCADE,
    listened_at TEXT NOT NULL,
    listened_ms INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS music_listens_user_time ON music_listens(user_id, listened_at);

-- A listener's play queue (`noflex_storage::play_queue`): the tracks a
-- player works through, kept so another device can pick it up or steer it.
CREATE TABLE IF NOT EXISTS play_queues (
    id            BLOB PRIMARY KEY,
    owner_id      BLOB NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    -- What the queue was made from, as the client named it.
    source_json   TEXT NOT NULL,
    title         TEXT NOT NULL,
    shuffle       INTEGER NOT NULL DEFAULT 0,
    repeat_mode   TEXT NOT NULL DEFAULT 'off',
    -- Keep the music going past the end with similar tracks.
    autoplay      INTEGER NOT NULL DEFAULT 0,
    -- A guest DJ's persona (`GuestDj`), slipping picks in; null for none.
    dj            TEXT,
    current_item  INTEGER,
    position_ms   INTEGER NOT NULL DEFAULT 0,
    version       INTEGER NOT NULL DEFAULT 0,
    next_item_id  INTEGER NOT NULL DEFAULT 0,
    created_at    TEXT NOT NULL,
    updated_at    TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS play_queues_owner ON play_queues(owner_id, updated_at);

-- A queue's tracks in play order. A track deleted from the library leaves
-- its queues with it.
CREATE TABLE IF NOT EXISTS play_queue_items (
    queue_id  BLOB NOT NULL REFERENCES play_queues(id) ON DELETE CASCADE,
    position  INTEGER NOT NULL,
    item_id   INTEGER NOT NULL,
    track_id  BLOB NOT NULL REFERENCES works(id) ON DELETE CASCADE,
    origin    TEXT NOT NULL DEFAULT 'source',
    -- Place in the unshuffled order.
    original  INTEGER NOT NULL,
    PRIMARY KEY (queue_id, position)
);

CREATE INDEX IF NOT EXISTS play_queue_items_track ON play_queue_items(track_id);

CREATE TABLE IF NOT EXISTS media_files (
    id          BLOB PRIMARY KEY,
    edition_id  BLOB NOT NULL REFERENCES editions(id) ON DELETE CASCADE,
    path        TEXT NOT NULL UNIQUE,
    part_index  INTEGER NOT NULL DEFAULT 0,
    size_bytes  INTEGER NOT NULL,
    mtime       TEXT NOT NULL,
    container   TEXT,
    probe_json  TEXT NOT NULL DEFAULT '{}',
    subtitle_tracks_json TEXT NOT NULL DEFAULT '[]'
);

CREATE INDEX IF NOT EXISTS media_files_edition ON media_files(edition_id);

CREATE TABLE IF NOT EXISTS scan_events (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    library_id  BLOB NOT NULL,
    started_at  TEXT NOT NULL,
    finished_at TEXT NOT NULL,
    added       INTEGER NOT NULL,
    updated     INTEGER NOT NULL,
    removed     INTEGER NOT NULL,
    errored     INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS scan_events_library_started ON scan_events(library_id, started_at);

-- `password_hash` is Argon2id text; OIDC/LDAP-only users write the empty
-- string. `role` is canonical; `is_admin` mirrors `role = 'admin'` for the
-- access queries that filter on it.
-- `username` is what they sign in with, `display_name` what they're called.
-- `pin_hash` is the Argon2id hash of the PIN that unlocks their sessions on a
-- device they share; NULL without one. It never signs anyone in on its own.
CREATE TABLE IF NOT EXISTS users (
    id            BLOB PRIMARY KEY,
    username      TEXT NOT NULL UNIQUE,
    display_name  TEXT,
    password_hash TEXT NOT NULL,
    pin_hash      TEXT,
    is_admin      INTEGER NOT NULL,
    role          TEXT NOT NULL DEFAULT 'user',
    created_at    TEXT NOT NULL,
    -- An administrator let them see who else is on the server when sharing.
    browses_people INTEGER NOT NULL DEFAULT 0
);

-- Apart from `users`, which every request reads and has no use for the bytes.
CREATE TABLE IF NOT EXISTS user_avatars (
    user_id    BLOB PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    image      BLOB NOT NULL,
    updated_at TEXT NOT NULL
);

-- Sessions FK CASCADE on user delete, so revoking a user also revokes
-- their active sessions.
CREATE TABLE IF NOT EXISTS sessions (
    id                 BLOB PRIMARY KEY,
    user_id            BLOB NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    client             TEXT,
    device             TEXT,
    device_id          TEXT,
    app_version        TEXT,
    remote_addr        TEXT,
    created_at         TEXT NOT NULL,
    last_seen_at       TEXT NOT NULL,
    -- SHA-256 hex of the refresh token; the plaintext never touches the
    -- DB. Nullable so legacy rows and non-token sessions stay valid;
    -- SQLite treats NULLs as distinct under UNIQUE.
    refresh_token_hash TEXT,
    expires_at         TEXT NOT NULL,
    -- Set while the session waits for its user's PIN: nothing it issued
    -- works until then. `pin_failures` counts wrong ones since it last opened.
    locked_at          TEXT,
    pin_failures       INTEGER NOT NULL DEFAULT 0
);

CREATE INDEX IF NOT EXISTS sessions_user ON sessions(user_id);
CREATE INDEX IF NOT EXISTS sessions_last_seen ON sessions(last_seen_at);
CREATE UNIQUE INDEX IF NOT EXISTS sessions_refresh_token ON sessions(refresh_token_hash);

-- Every refresh-token hash a session has rotated away from, kept for the
-- session's lifetime so replay of any superseded token is detectable
-- (RFC 9700 §4.14.2), and deleted with the session row. `replaced_by`
-- is the hash that rotation installed; it equals the session's current
-- hash exactly when this is the immediately-previous token.
CREATE TABLE IF NOT EXISTS retired_refresh_tokens (
    token_hash  TEXT PRIMARY KEY,
    session_id  BLOB NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    replaced_by TEXT NOT NULL,
    retired_at  TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS retired_refresh_tokens_session
    ON retired_refresh_tokens(session_id);

CREATE TABLE IF NOT EXISTS user_data (
    user_id      BLOB NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    target_kind  TEXT NOT NULL,
    target_id    BLOB NOT NULL,
    played       INTEGER NOT NULL DEFAULT 0,
    position_ms  INTEGER,
    play_count   INTEGER NOT NULL DEFAULT 0,
    rating       REAL,
    favorite     INTEGER NOT NULL DEFAULT 0,
    -- When it was made a favorite here; NULL for an import's.
    favorited_at TEXT,
    last_played  TEXT,
    -- When it was last played to the end; `last_played` is any activity.
    played_at    TEXT,
    rated_at     TEXT,
    -- Where a reader left an ebook, as the reader wrote it, and how far
    -- through it that is (0 to 1); `position_ms` is for what plays.
    book_locator  TEXT,
    book_progress REAL,
    -- The speed the viewer plays this title at (0.5 to 4); NULL follows
    -- their default.
    playback_speed REAL,
    -- When the listener said never to pick this track for them ("Don't
    -- play this"): radios, shuffles, mixes and play-throughs pass it by.
    -- NULL while it plays as any other.
    hidden_at      TEXT,
    -- The plugin whose import set the play, rating or favorite, so its own
    -- sync never reads them back as new; NULL once this server changes them.
    played_source   TEXT,
    rating_source   TEXT,
    favorite_source TEXT,
    PRIMARY KEY (user_id, target_kind, target_id)
);

CREATE INDEX IF NOT EXISTS user_data_user_played
    ON user_data(user_id, played, last_played);

CREATE INDEX IF NOT EXISTS user_data_user_favorite
    ON user_data(user_id, favorite);

CREATE INDEX IF NOT EXISTS user_data_target
    ON user_data(target_kind, target_id);

-- `hidden_tracks`, newest first.
CREATE INDEX IF NOT EXISTS user_data_hidden
    ON user_data(user_id, hidden_at);

-- `list_play_history` keyset order.
CREATE INDEX IF NOT EXISTS user_data_history
    ON user_data(user_id, last_played DESC, target_kind DESC, target_id DESC);

-- How far a viewer shifts a subtitle track of a file, in ms, later when
-- positive. A track is keyed by `SubtitleTrack::timing_key`, not its index,
-- which moves as sidecars and downloaded subtitles come and go. Only
-- non-zero shifts are kept.
CREATE TABLE IF NOT EXISTS subtitle_offsets (
    user_id       BLOB NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    media_file_id BLOB NOT NULL REFERENCES media_files(id) ON DELETE CASCADE,
    track_key     TEXT NOT NULL,
    offset_ms     INTEGER NOT NULL,
    PRIMARY KEY (user_id, media_file_id, track_key)
);

CREATE INDEX IF NOT EXISTS subtitle_offsets_media
    ON subtitle_offsets(media_file_id);

CREATE TABLE IF NOT EXISTS tags (
    id         BLOB PRIMARY KEY,
    namespace  TEXT NOT NULL,
    slug       TEXT NOT NULL,
    display    TEXT NOT NULL,
    parent_id  BLOB REFERENCES tags(id) ON DELETE SET NULL,
    metadata   TEXT NOT NULL DEFAULT '{}',
    -- What the display name is ordered by, derived as the tag is written: a
    -- person's surname first, a title without its article, both folded.
    sort_key   TEXT NOT NULL DEFAULT '',
    UNIQUE (namespace, slug)
);

CREATE INDEX IF NOT EXISTS tags_namespace ON tags(namespace);
CREATE INDEX IF NOT EXISTS tags_sorted ON tags(namespace, sort_key, id);

CREATE TABLE IF NOT EXISTS tag_assignments (
    tag_id      BLOB NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
    target_kind TEXT NOT NULL,
    target_id   BLOB NOT NULL,
    weight      REAL NOT NULL DEFAULT 1.0,
    source      TEXT NOT NULL,
    -- What's true of a tag on one target rather than of the tag: a person's
    -- role and character belong to the work, not to the person.
    metadata    TEXT NOT NULL DEFAULT '{}',
    PRIMARY KEY (tag_id, target_kind, target_id)
);

CREATE INDEX IF NOT EXISTS tag_assignments_target
    ON tag_assignments(target_kind, target_id);

-- Removing a plugin's data finds its assignments by source.
CREATE INDEX IF NOT EXISTS tag_assignments_source
    ON tag_assignments(source);

-- A book's authors and series, as a shelf groups them: derived by the store
-- from the book's `person` tags credited as Author and its `series` tags
-- (`repo/book_shelf.rs`), so listing a shelf's authors passes over the
-- actors in `person` with one probe each.
CREATE TABLE IF NOT EXISTS book_shelf_groups (
    tag_id   BLOB NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
    work_id  BLOB NOT NULL REFERENCES works(id) ON DELETE CASCADE,
    -- The book's place within the group: a series' by position, an author's
    -- by series, position and title.
    work_key TEXT NOT NULL,
    PRIMARY KEY (tag_id, work_id)
);

CREATE INDEX IF NOT EXISTS book_shelf_groups_work ON book_shelf_groups(work_id);

-- `source` is part of the primary key, so a work can hold a local and a
-- provider poster at once and readers choose between them by preference. The
-- primary key also serves lookups by target.
CREATE TABLE IF NOT EXISTS images (
    target_kind TEXT NOT NULL,
    target_id   BLOB NOT NULL,
    kind        TEXT NOT NULL,
    source      TEXT NOT NULL CHECK (source IN ('local', 'provider', 'generated')),
    path        TEXT NOT NULL,
    width       INTEGER,
    height      INTEGER,
    language    TEXT,
    -- The plugin behind a `provider` row.
    provider    TEXT,
    PRIMARY KEY (target_kind, target_id, kind, source)
);

-- How each metadata plugin asks to be credited. Kept past the plugin's removal,
-- because the titles it described still show what it supplied.
CREATE TABLE IF NOT EXISTS provider_attributions (
    provider    TEXT PRIMARY KEY,
    name        TEXT NOT NULL,
    text        TEXT NOT NULL,
    url         TEXT,
    logo        BLOB,
    logo_mime   TEXT,
    logo_digest TEXT
);

-- One rating per work and source, from whichever plugin last reported that
-- source. `normalized` is `value` out of 10; `works.community_rating` is the
-- `normalized` of the work's first row in `rating_sources` order.
CREATE TABLE IF NOT EXISTS work_ratings (
    work_id    BLOB NOT NULL REFERENCES works(id) ON DELETE CASCADE,
    source     TEXT NOT NULL,
    provider   TEXT NOT NULL,
    value      REAL NOT NULL,
    scale      REAL NOT NULL,
    normalized REAL NOT NULL,
    votes      INTEGER,
    PRIMARY KEY (work_id, source)
);

-- What a provider other than the one that matched a work filled while it was
-- empty: a work field (`overview`) or one of its editions'
-- (`edition/<id>/publisher`). The work credits it for them, and only it
-- replaces them.
CREATE TABLE IF NOT EXISTS work_fills (
    work_id  BLOB NOT NULL REFERENCES works(id) ON DELETE CASCADE,
    field    TEXT NOT NULL,
    provider TEXT NOT NULL,
    PRIMARY KEY (work_id, field)
);

-- Where a work's overview is quoted from, when its license asks for credit
-- (`noflex_core::providers::TextSource`): written with the overview by
-- whichever provider wrote it, and gone when an overview without one
-- replaces it.
CREATE TABLE IF NOT EXISTS work_overview_sources (
    work_id     BLOB PRIMARY KEY REFERENCES works(id) ON DELETE CASCADE,
    name        TEXT NOT NULL,
    url         TEXT,
    license     TEXT,
    license_url TEXT
);

-- Works matched or refreshed since the providers that fill in what a match
-- left empty were last asked, oldest first. `ticket` changes each time a
-- work is queued again, so finishing an older pass leaves the new one queued.
CREATE TABLE IF NOT EXISTS work_fill_queue (
    work_id BLOB PRIMARY KEY REFERENCES works(id) ON DELETE CASCADE,
    ticket  INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS work_fill_queue_order ON work_fill_queue (ticket);

-- The plugins that have rated a work, whether or not they had a rating, so one
-- loaded later is asked about the works it hasn't seen.
CREATE TABLE IF NOT EXISTS work_rating_checks (
    work_id  BLOB NOT NULL REFERENCES works(id) ON DELETE CASCADE,
    provider TEXT NOT NULL,
    PRIMARY KEY (work_id, provider)
);

-- The sources `works.community_rating` is taken from, `rank` 0 first. The
-- server writes them whenever its configuration or its plugins change: the
-- configured list, else what the loaded plugins' manifests rank.
CREATE TABLE IF NOT EXISTS rating_sources (
    rank   INTEGER PRIMARY KEY,
    source TEXT NOT NULL UNIQUE
);

-- Lexical search ranks with BM25 over Tantivy indexes. Names index every
-- 1- to 3-gram so part of a word finds them as someone types; a synopsis
-- indexes whole words, as grams of prose would match nearly anything.
-- Hybrid fusing lives in `noflex-storage/src/search.rs` (RRF).
CREATE INDEX IF NOT EXISTS works_title_fts ON works USING fts (title, sort_title)
    WITH (tokenizer = 'ngram', min_gram = 1, max_gram = 3);
CREATE INDEX IF NOT EXISTS works_overview_fts ON works USING fts (overview);
CREATE INDEX IF NOT EXISTS tags_display_fts ON tags USING fts (display)
    WITH (tokenizer = 'ngram', min_gram = 1, max_gram = 3);

-- Vectors are raw little-endian f32, which is the engine's `vector32`
-- format, so `vector_distance_cos` reads them as stored.
CREATE TABLE IF NOT EXISTS embeddings (
    target_kind TEXT NOT NULL,
    target_id   BLOB NOT NULL,
    namespace   TEXT NOT NULL,
    model_id    TEXT NOT NULL,
    dimensions  INTEGER NOT NULL,
    vector_blob BLOB NOT NULL,
    updated_at  TEXT NOT NULL,
    PRIMARY KEY (target_kind, target_id, namespace, model_id)
);

CREATE INDEX IF NOT EXISTS embeddings_target
    ON embeddings(target_kind, target_id);
CREATE INDEX IF NOT EXISTS embeddings_namespace ON embeddings(namespace);

-- Vectors from different models can't be compared, so the index records the model
-- it belongs to, and notices when that changes. The endpoint is what an
-- administrator configured instead of the local embedder, when they did.
CREATE TABLE IF NOT EXISTS embedding_index (
    id           INTEGER PRIMARY KEY CHECK (id = 1),
    namespace    TEXT NOT NULL,
    model_id     TEXT NOT NULL,
    dimensions   INTEGER NOT NULL,
    activated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS embedding_endpoint (
    id                 INTEGER PRIMARY KEY CHECK (id = 1),
    url                TEXT NOT NULL,
    api_key            TEXT,
    model              TEXT NOT NULL,
    dimensions         INTEGER NOT NULL,
    request_dimensions INTEGER,
    query_prefix       TEXT NOT NULL,
    document_prefix    TEXT NOT NULL
);

-- How the local embedder runs: where an administrator wants it to (over the
-- server's `search.device`), and the model they chose over its built-in one,
-- as JSON (`LocalEmbeddingModel`).
CREATE TABLE IF NOT EXISTS search_settings (
    id          INTEGER PRIMARY KEY CHECK (id = 1),
    local_model TEXT
);

-- Where an administrator set each kind of model to run (`search`,
-- `photos.faces`), over its default. A JSON InferenceDevice.
CREATE TABLE IF NOT EXISTS inference_workloads (
    workload TEXT PRIMARY KEY,
    device   TEXT NOT NULL
);

-- Admins see every library; non-admins only see rows in
-- user_library_access. Guests default to no-access.
CREATE TABLE IF NOT EXISTS user_library_access (
    user_id    BLOB NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    library_id BLOB NOT NULL REFERENCES libraries(id) ON DELETE CASCADE,
    granted_at TEXT NOT NULL,
    PRIMARY KEY (user_id, library_id)
);

CREATE INDEX IF NOT EXISTS user_library_access_user
    ON user_library_access(user_id);

-- Per-(plugin, hook, work_kind) priority overrides. The host reads the
-- active set on startup to build the PriorityTable, and the GraphQL
-- `setPluginOverride` mutation writes here.
CREATE TABLE IF NOT EXISTS plugin_overrides (
    plugin_id   TEXT NOT NULL,
    hook        TEXT NOT NULL,
    work_kind   TEXT NOT NULL,
    priority    INTEGER NOT NULL,
    PRIMARY KEY (plugin_id, hook, work_kind)
);

-- Plugin settings an administrator set from the admin UI, over the
-- server's config.toml stanza; clearing a row falls back to it. Secrets
-- sit in a table of their own, which only the host's `host-secrets.read`
-- reads values from. No FK on plugin_id: plugins are not storage rows.
CREATE TABLE IF NOT EXISTS plugin_settings (
    plugin_id   TEXT NOT NULL,
    key         TEXT NOT NULL,
    value       TEXT NOT NULL,
    updated_at  TEXT NOT NULL,
    PRIMARY KEY (plugin_id, key)
);

CREATE TABLE IF NOT EXISTS plugin_secret_settings (
    plugin_id   TEXT NOT NULL,
    key         TEXT NOT NULL,
    value       TEXT NOT NULL,
    updated_at  TEXT NOT NULL,
    PRIMARY KEY (plugin_id, key)
);

-- Append-only activity log. Three flavors of event:
--   - admin actions (user create/delete, library create/delete, ...)
--   - scan events (already persisted in scan_events; logged here
--     too for a unified "what just happened?" view)
--   - play events (resume position changes, played/unplayed,
--     scrobble notifications)
CREATE TABLE IF NOT EXISTS activity_log (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    kind        TEXT    NOT NULL,
    actor       TEXT,
    subject     TEXT,
    detail      TEXT,
    occurred_at TEXT    NOT NULL
);

CREATE INDEX IF NOT EXISTS activity_kind_time
    ON activity_log(kind, occurred_at DESC);

CREATE INDEX IF NOT EXISTS activity_time
    ON activity_log(occurred_at DESC);

-- A user kicks off an export of an Edition, the worker consumes the
-- queue, and the user can download the result with HTTP range support.
-- Mirrors Plex's /SyncJobs endpoint.
CREATE TABLE IF NOT EXISTS export_jobs (
    id           BLOB PRIMARY KEY,
    user_id      BLOB NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    edition_id   BLOB NOT NULL REFERENCES editions(id) ON DELETE CASCADE,
    format       TEXT NOT NULL,           -- "mp4" | "mkv"
    status       TEXT NOT NULL,           -- "queued" | "running" | "completed" | "failed" | "cancelled"
    progress     REAL NOT NULL DEFAULT 0.0,
    output_path  TEXT,
    error        TEXT,
    created_at   TEXT NOT NULL,
    started_at   TEXT,
    finished_at  TEXT,
    -- Lease held by the worker running the job; an expired lease lets
    -- another worker reclaim it.
    worker_id        TEXT,
    lease_token      TEXT,
    lease_expires_at TEXT,
    attempt_count    INTEGER NOT NULL DEFAULT 0
);

CREATE INDEX IF NOT EXISTS export_jobs_user ON export_jobs(user_id, created_at);
CREATE INDEX IF NOT EXISTS export_jobs_claim ON export_jobs(status, lease_expires_at, created_at);

CREATE TABLE IF NOT EXISTS user_preferences (
    user_id      BLOB NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    key          TEXT NOT NULL,
    value        TEXT NOT NULL,
    updated_at   TEXT NOT NULL,
    PRIMARY KEY (user_id, key)
);

-- Collections are admin-curated and library-scoped; playlists are
-- user-owned. Item lists live in side tables with an explicit `position`
-- (unique per list); all membership rows cascade away with their parent.
CREATE TABLE IF NOT EXISTS collections (
    id          BLOB PRIMARY KEY,
    library_id  BLOB NOT NULL REFERENCES libraries(id) ON DELETE CASCADE,
    title       TEXT NOT NULL,
    sort_title  TEXT NOT NULL,
    overview    TEXT,
    created_at  TEXT NOT NULL,
    updated_at  TEXT NOT NULL,
    -- Set on a collection a plugin syncs; a manual one has neither.
    plugin_id   TEXT,
    plugin_key  TEXT
);

CREATE INDEX IF NOT EXISTS collections_library_sort
    ON collections(library_id, sort_title, id);

-- NULLs are distinct, so manual collections never collide.
CREATE UNIQUE INDEX IF NOT EXISTS collections_plugin_key
    ON collections(plugin_id, plugin_key, library_id);

-- Keys whose collection an administrator detached in a library, so the
-- plugin's later syncs leave that library alone. Kept when the plugin's
-- data is removed: the detached collection still exists.
CREATE TABLE IF NOT EXISTS detached_plugin_collections (
    plugin_id  TEXT NOT NULL,
    plugin_key TEXT NOT NULL,
    library_id BLOB NOT NULL REFERENCES libraries(id) ON DELETE CASCADE,
    PRIMARY KEY (plugin_id, plugin_key, library_id)
);

CREATE TABLE IF NOT EXISTS collection_items (
    collection_id BLOB NOT NULL REFERENCES collections(id) ON DELETE CASCADE,
    work_id       BLOB NOT NULL REFERENCES works(id) ON DELETE CASCADE,
    position      INTEGER NOT NULL,
    PRIMARY KEY (collection_id, work_id)
);

CREATE UNIQUE INDEX IF NOT EXISTS collection_items_position
    ON collection_items(collection_id, position);
CREATE INDEX IF NOT EXISTS collection_items_page
    ON collection_items(collection_id, position, work_id);

CREATE TABLE IF NOT EXISTS playlists (
    id         BLOB PRIMARY KEY,
    owner_id   BLOB NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    title      TEXT NOT NULL,
    overview   TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    -- A smart playlist's rules (`noflex_storage::domain::SmartRules`), whose
    -- tracks are found as it's read; null for a list of chosen items.
    smart_json TEXT,
    -- Goes up with every change to its items, so an edit made against an
    -- older list is refused rather than undoing someone else's.
    version    INTEGER NOT NULL DEFAULT 0
);

CREATE INDEX IF NOT EXISTS playlists_owner_title
    ON playlists(owner_id, title, id);

-- Who a playlist's owner shared it with, each to listen or to edit its
-- items. Only the owner renames, deletes or shares it.
CREATE TABLE IF NOT EXISTS playlist_shares (
    playlist_id BLOB NOT NULL REFERENCES playlists(id) ON DELETE CASCADE,
    user_id     BLOB NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    can_edit    INTEGER NOT NULL DEFAULT 0,
    shared_at   TEXT NOT NULL,
    PRIMARY KEY (playlist_id, user_id)
);

CREATE INDEX IF NOT EXISTS playlist_shares_user
    ON playlist_shares(user_id, playlist_id);

CREATE TABLE IF NOT EXISTS playlist_items (
    playlist_id BLOB NOT NULL REFERENCES playlists(id) ON DELETE CASCADE,
    target_kind TEXT NOT NULL,            -- "work" | "edition"
    target_id   BLOB NOT NULL,
    position    INTEGER NOT NULL,
    PRIMARY KEY (playlist_id, target_kind, target_id)
);

CREATE UNIQUE INDEX IF NOT EXISTS playlist_items_position
    ON playlist_items(playlist_id, position);
CREATE INDEX IF NOT EXISTS playlist_items_page
    ON playlist_items(playlist_id, position, target_kind, target_id);
-- Reverse lookup when a work or edition is pruned.
CREATE INDEX IF NOT EXISTS playlist_items_target
    ON playlist_items(target_kind, target_id);

-- API keys and device-linking codes. Both FK CASCADE on user delete, so
-- revoking a user wipes every credential they ever minted. The key hash
-- and code are the lookup paths; plaintexts never touch the DB.
CREATE TABLE IF NOT EXISTS api_keys (
    id         BLOB PRIMARY KEY,
    user_id    BLOB NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name       TEXT NOT NULL,
    -- SHA-256 hex of the presented key; UNIQUE so authentication is a
    -- single index probe.
    key_hash   TEXT NOT NULL UNIQUE,
    created_at TEXT NOT NULL,
    -- NULL = active. Revocation keeps the row for audit; callers check
    -- revoked_at on a hash hit.
    revoked_at TEXT,
    -- `full` for the whole API, `music` for a music client's API alone
    -- (`noflex_storage::domain::ApiKeyScope`).
    scope      TEXT NOT NULL DEFAULT 'full',
    -- When it last let something in, to the minute.
    last_used_at TEXT
);

CREATE INDEX IF NOT EXISTS api_keys_user ON api_keys(user_id);

-- `user_id` is NULL until a signed-in user authorizes the code; an
-- expired row is garbage the backend may delete lazily on lookup.
CREATE TABLE IF NOT EXISTS device_codes (
    id         BLOB PRIMARY KEY,
    code       TEXT NOT NULL UNIQUE,
    user_id    BLOB REFERENCES users(id) ON DELETE CASCADE,
    client     TEXT,
    device     TEXT,
    created_at TEXT NOT NULL,
    expires_at TEXT NOT NULL
);

-- External sign-in identities, keyed by the verified (issuer, subject)
-- pair a plugin reports. One identity per (user, plugin).
CREATE TABLE IF NOT EXISTS external_identities (
    plugin_id    TEXT NOT NULL,
    issuer       TEXT NOT NULL,
    subject      TEXT NOT NULL,
    user_id      BLOB NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    username     TEXT,
    display_name TEXT,
    email        TEXT,
    linked_at    TEXT NOT NULL,
    PRIMARY KEY (plugin_id, issuer, subject),
    UNIQUE (user_id, plugin_id)
);

-- Per-user playback policy. An empty rating list allows every rating;
-- unrated works are governed by `allow_unrated` alone.
CREATE TABLE IF NOT EXISTS user_restrictions (
    user_id                   BLOB PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    allow_unrated             INTEGER NOT NULL,
    max_stream_bitrate_bps    INTEGER,
    max_concurrent_transcodes INTEGER
);

CREATE TABLE IF NOT EXISTS user_restriction_ratings (
    user_id BLOB NOT NULL REFERENCES user_restrictions(user_id) ON DELETE CASCADE,
    tag_id  BLOB NOT NULL REFERENCES tags(id) ON DELETE RESTRICT,
    PRIMARY KEY (user_id, tag_id)
);

-- What an administrator lets a user do with Photos. Without a row a user
-- can't create a Photos library (administrators always can). NULL quota is
-- no limit.
CREATE TABLE IF NOT EXISTS user_photo_policies (
    user_id                     BLOB PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    can_create_library          INTEGER NOT NULL,
    quota_bytes                 INTEGER,
    allow_original              INTEGER NOT NULL,
    allow_pregenerated_previews INTEGER NOT NULL,
    -- The user's library must be encrypted on disk.
    require_encryption          INTEGER NOT NULL DEFAULT 0
);

-- A user's own Photos library: the `libraries` subtype that makes a library
-- private to its owner, administrators included (`accessible_work_predicate`).
-- The owner FK restricts so a user is never deleted out from under their
-- library, which would leave it a server library every administrator sees;
-- deleting a user deletes their library first. NULL grace days is the
-- server's default.
CREATE TABLE IF NOT EXISTS photo_libraries (
    library_id           BLOB PRIMARY KEY REFERENCES libraries(id) ON DELETE CASCADE,
    owner_id             BLOB NOT NULL UNIQUE REFERENCES users(id) ON DELETE RESTRICT,
    default_fidelity     TEXT NOT NULL,
    original_grace_days  INTEGER,
    pregenerate_previews INTEGER NOT NULL,
    created_at           TEXT NOT NULL,
    -- Whether its files are sealed on disk. A file's own path says how it's
    -- kept (`.sealed`, `.locked`, or plain), so a library converting after
    -- this changes is read a file at a time.
    encrypted            INTEGER NOT NULL DEFAULT 1,
    -- The library's data key, wrapped under the server's photos.key, and
    -- its check value (`SecretKey::check_value`). Set the first time
    -- something is sealed, and cleared only once nothing is: a library
    -- that isn't encrypted needs no key.
    wrapped_key          BLOB,
    key_check            BLOB,
    -- What the storage saver makes a still's copy as, 'avif' or 'jpeg', and
    -- the most megapixels it keeps; NULL keeps every pixel. A change applies
    -- to copies made after it.
    saver_format         TEXT NOT NULL DEFAULT 'avif',
    saver_max_megapixels INTEGER DEFAULT 50,
    -- How the storage saver makes a video's copy (`PhotoVideoEncoding`);
    -- NULL takes what the server recommends. The effort applies to the
    -- processor's encoders, up to the server's most.
    video_encoding       TEXT,
    video_effort         TEXT NOT NULL DEFAULT 'balanced'
);

-- A photo or video in a Photos library: the `works` subtype carrying what
-- the timeline orders and filters by. `taken_at` is UTC; `taken_offset_min`
-- the offset the camera recorded, NULL when it recorded none. `checksum`
-- is the SHA-256 of the original as uploaded, which stays the asset's
-- identity after the original itself is discarded.
CREATE TABLE IF NOT EXISTS photo_assets (
    work_id             BLOB PRIMARY KEY REFERENCES works(id) ON DELETE CASCADE,
    library_id          BLOB NOT NULL REFERENCES libraries(id) ON DELETE CASCADE,
    media               TEXT NOT NULL,
    taken_at            TEXT NOT NULL,
    taken_offset_min    INTEGER,
    latitude            REAL,
    longitude           REAL,
    altitude            REAL,
    width               INTEGER,
    height              INTEGER,
    orientation         INTEGER NOT NULL DEFAULT 1,
    camera_make         TEXT,
    camera_model        TEXT,
    lens                TEXT,
    has_motion          INTEGER NOT NULL DEFAULT 0,
    has_gain_map        INTEGER NOT NULL DEFAULT 0,
    is_panorama         INTEGER NOT NULL DEFAULT 0,
    -- An animated GIF, WebP, PNG or AVIF, which plays from its original.
    is_animated         INTEGER NOT NULL DEFAULT 0,
    -- It says it carries a part after its picture (a motion photo's clip)
    -- that couldn't be found: it's kept as uploaded, never optimized.
    parts_unread        INTEGER NOT NULL DEFAULT 0,
    fidelity            TEXT NOT NULL,
    original_discard_at TEXT,
    checksum            BLOB NOT NULL,
    device_asset_id     TEXT,
    favorite            INTEGER NOT NULL DEFAULT 0,
    archived            INTEGER NOT NULL DEFAULT 0,
    trashed_at          TEXT,
    -- In its library's Locked Folder: its files are sealed under the folder's
    -- key, and only the Locked Folder shows it, while unlocked.
    locked              INTEGER NOT NULL DEFAULT 0,
    -- `YYYY-MM` where it was taken, which the timeline groups by.
    taken_month         TEXT NOT NULL,
    -- A ~25-byte sketch of the picture, shown while its thumbnail loads.
    thumbhash           BLOB,
    -- Whether its thumbnail and preview are made: 0 not yet, 1 made,
    -- 2 the file couldn't be read.
    derived             INTEGER NOT NULL DEFAULT 0,
    -- Fidelity asked for this asset alone, and by the device folder it was
    -- uploaded from; `fidelity` is what applies, kept current by
    -- `photo_fidelity`'s resolver.
    fidelity_override   TEXT,
    fidelity_hint       TEXT,
    -- Whether its optimized copies are made: 0 not yet, 1 made, 2 they
    -- couldn't be.
    optimized           INTEGER NOT NULL DEFAULT 0,
    -- Why the storage saver kept its still's original instead of a copy
    -- (`PhotoKeptReason`), as its last look said; NULL when it made one.
    kept_original       TEXT,
    -- What groups it with other captures: an Apple ContentIdentifier pairs
    -- a Live Photo's still and clip, a burst id its frames (`burst_pick` the
    -- camera's own choice of cover), the file name's stem a RAW+JPEG pair.
    content_id          TEXT,
    burst_id            TEXT,
    burst_pick          INTEGER NOT NULL DEFAULT 0,
    file_stem           TEXT,
    -- The last revision an edit of it was saved as. It outlives the edit, so
    -- an edit saved after a revert never takes a revision a render of the
    -- one reverted may still carry.
    edit_revision       INTEGER NOT NULL DEFAULT 0,
    -- A file can be both in the Locked Folder and out of it: an upload
    -- outside the folder never learns what's inside.
    UNIQUE (library_id, locked, checksum)
);

-- With `work_id`, a page newest first (`taken_at DESC, work_id DESC`) is
-- read in its order and stops at its end, sorting nothing.
CREATE INDEX IF NOT EXISTS photo_assets_timeline
    ON photo_assets(library_id, taken_at, work_id);

CREATE INDEX IF NOT EXISTS photo_assets_underived
    ON photo_assets(derived);

-- What a device backing up its roll asks after a reinstall.
CREATE INDEX IF NOT EXISTS photo_assets_device
    ON photo_assets(library_id, device_asset_id);

-- Sealed pictures made from a photo or video: a thumbnail for grids, a
-- preview for viewing, each as AVIF and JPEG. Caches, but sealed like
-- everything in a Photos library. They belong to the asset, not a file, so
-- they outlive the original they were made from.
CREATE TABLE IF NOT EXISTS photo_derivatives (
    work_id    BLOB NOT NULL REFERENCES works(id) ON DELETE CASCADE,
    kind       TEXT NOT NULL,
    format     TEXT NOT NULL,
    path       TEXT NOT NULL,
    width      INTEGER NOT NULL,
    height     INTEGER NOT NULL,
    size_bytes INTEGER NOT NULL,
    PRIMARY KEY (work_id, kind, format)
);

-- An upload in flight. Its id is the media file it becomes, whose key seals
-- the bytes as they arrive; what has arrived is the temporary file's to
-- say. Its declared size counts against the owner's quota until it lands
-- or is abandoned.
CREATE TABLE IF NOT EXISTS photo_uploads (
    id              BLOB PRIMARY KEY,
    library_id      BLOB NOT NULL REFERENCES libraries(id) ON DELETE CASCADE,
    file_name       TEXT NOT NULL,
    size_bytes      INTEGER NOT NULL,
    checksum        BLOB NOT NULL,
    device_asset_id TEXT,
    fidelity        TEXT,
    taken_at_hint   TEXT,
    created_at      TEXT NOT NULL,
    -- Bound for the Locked Folder: sealed under its key as it arrives.
    locked          INTEGER NOT NULL DEFAULT 0,
    -- Sealed as it arrives: always for the Locked Folder, else as the
    -- library was when the upload began.
    sealed          INTEGER NOT NULL DEFAULT 1,
    -- The asset whose discarded original this brings back, if it does.
    restores        BLOB REFERENCES works(id) ON DELETE CASCADE,
    UNIQUE (library_id, locked, checksum)
);

-- Storage saver and multi-frame captures.
--
-- Every file of a photo or video: the `media_files` subtype saying what it
-- holds and where it came from. An upload has no source. A copy made from
-- another file names it, and loses it when that file is discarded, so a
-- file counts toward its owner's quota exactly when it has no source:
-- uploads always, an optimized copy or an extracted clip once its original
-- is gone. `checksum` is an upload's SHA-256, so a clip or RAW paired into
-- another asset still isn't sent twice, and `original_checksum` a copy's
-- discarded original's, so it isn't sent again either; `verified` that an
-- optimized copy was decoded and matched its original before the original
-- was discarded.
CREATE TABLE IF NOT EXISTS photo_files (
    media_file_id BLOB PRIMARY KEY REFERENCES media_files(id) ON DELETE CASCADE,
    work_id       BLOB NOT NULL REFERENCES works(id) ON DELETE CASCADE,
    -- primary, motion, frame or raw.
    role          TEXT NOT NULL,
    -- upload, optimized or extracted.
    origin        TEXT NOT NULL,
    source_id     BLOB REFERENCES media_files(id) ON DELETE SET NULL,
    mime          TEXT NOT NULL,
    width         INTEGER,
    height        INTEGER,
    checksum      BLOB,
    verified      INTEGER NOT NULL DEFAULT 0,
    original_checksum BLOB
);

CREATE INDEX IF NOT EXISTS photo_files_work ON photo_files(work_id);
CREATE INDEX IF NOT EXISTS photo_files_source ON photo_files(source_id);
CREATE INDEX IF NOT EXISTS photo_files_checksum ON photo_files(checksum);
CREATE INDEX IF NOT EXISTS photo_files_original_checksum
    ON photo_files(original_checksum) WHERE original_checksum IS NOT NULL;
CREATE INDEX IF NOT EXISTS photo_assets_content ON photo_assets(library_id, content_id);
CREATE INDEX IF NOT EXISTS photo_assets_burst ON photo_assets(library_id, burst_id);
CREATE INDEX IF NOT EXISTS photo_assets_stem ON photo_assets(library_id, file_stem);
CREATE INDEX IF NOT EXISTS photo_assets_unoptimized ON photo_assets(optimized);
CREATE INDEX IF NOT EXISTS photo_assets_discard ON photo_assets(original_discard_at);

-- Host-side bookkeeping for plugin background tasks. Plugins never see
-- these tables; the plugin-host scheduler is the only writer. No FKs —
-- rows belong to plugins, not users, and uninstall cleanup is an
-- explicit host call, not a cascade.

-- Progress cursor + health, one row per (plugin, task).
CREATE TABLE IF NOT EXISTS plugin_task_state (
    plugin_id            TEXT NOT NULL,
    task                 TEXT NOT NULL,
    cursor               TEXT,
    last_run_at          TEXT,
    consecutive_failures INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (plugin_id, task)
);

-- FIFO of dynamically enqueued payloads (host-tasks.enqueue). `id`
-- AUTOINCREMENT gives the dequeue order; one queue per (plugin, task).
CREATE TABLE IF NOT EXISTS plugin_task_queue (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    plugin_id   TEXT NOT NULL,
    task        TEXT NOT NULL,
    payload     TEXT,
    enqueued_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_plugin_task_queue_order
    ON plugin_task_queue (plugin_id, task, id);

-- Per-user plugin credentials (OAuth tokens, API keys) written by the
-- host after a plugin link flow. Plugins never see `Storage` — the host
-- reads these on a plugin's behalf. No FK on plugin_id: plugins are not
-- storage rows, and uninstall cleanup is an explicit host call.
CREATE TABLE IF NOT EXISTS user_plugin_secrets (
    user_id    BLOB NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    plugin_id  TEXT NOT NULL,
    key        TEXT NOT NULL,
    value      TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    PRIMARY KEY (user_id, plugin_id, key)
);

-- A plugin's key-value store. The empty scope blob is plugin-wide: NULL
-- couldn't take part in the primary key, and the nullable user_id gives a
-- user's keys the cascade.
CREATE TABLE IF NOT EXISTS plugin_kv (
    plugin_id  TEXT NOT NULL,
    scope      BLOB NOT NULL,
    user_id    BLOB REFERENCES users(id) ON DELETE CASCADE,
    key        BLOB NOT NULL,
    value      BLOB NOT NULL,
    revision   TEXT NOT NULL,
    expires_at TEXT,
    size_bytes INTEGER NOT NULL CHECK (size_bytes = length(key) + length(value)),
    CHECK ((user_id IS NULL AND scope = X'') OR (user_id IS NOT NULL AND scope = user_id)),
    PRIMARY KEY (plugin_id, scope, key)
);

CREATE INDEX IF NOT EXISTS plugin_kv_user ON plugin_kv(user_id);
CREATE INDEX IF NOT EXISTS plugin_kv_usage ON plugin_kv(plugin_id, expires_at, size_bytes);

-- What administrators let plugins do beyond what their manifests declare,
-- one table per kind of target. Keyed by plugin ID with no FK, so grants
-- outlive an uninstall as `plugin_kv` does; a grant naming a user or library
-- goes with it.

-- Libraries a plugin may read through `host-media` (`media_read`) or analyse
-- (`analysis`).
CREATE TABLE IF NOT EXISTS plugin_library_grants (
    plugin_id  TEXT NOT NULL,
    kind       TEXT NOT NULL CHECK (kind IN ('media_read', 'analysis')),
    library_id BLOB NOT NULL REFERENCES libraries(id) ON DELETE CASCADE,
    PRIMARY KEY (plugin_id, kind, library_id)
);

CREATE INDEX IF NOT EXISTS plugin_library_grants_library ON plugin_library_grants(library_id);

-- Users whose direct events on `topic` a plugin receives (`event`), and
-- owners whose Photos previews it may read (`photos_preview`, no topic). An
-- event grant without a user is for everyone; the empty scope keys it, as in
-- `plugin_kv`.
CREATE TABLE IF NOT EXISTS plugin_user_grants (
    plugin_id TEXT NOT NULL,
    kind      TEXT NOT NULL CHECK (kind IN ('event', 'photos_preview')),
    topic     TEXT NOT NULL,
    scope     BLOB NOT NULL,
    user_id   BLOB REFERENCES users(id) ON DELETE CASCADE,
    CHECK ((kind = 'event') = (topic <> '')),
    CHECK ((user_id IS NULL AND scope = X'' AND kind = 'event')
        OR (user_id IS NOT NULL AND scope = user_id)),
    PRIMARY KEY (plugin_id, kind, topic, scope)
);

CREATE INDEX IF NOT EXISTS plugin_user_grants_user ON plugin_user_grants(user_id);

-- Grants naming something of a plugin's or the host's: `public_route` keys,
-- `api_mount` prefixes, `durable_event` topics, and `provider_route`
-- contracts, each row one provider the plugin's calls may reach, preferred
-- in `position` order.
CREATE TABLE IF NOT EXISTS plugin_named_grants (
    plugin_id TEXT NOT NULL,
    kind      TEXT NOT NULL CHECK (kind IN ('public_route', 'api_mount', 'durable_event', 'provider_route')),
    name      TEXT NOT NULL,
    provider  TEXT NOT NULL DEFAULT '',
    position  INTEGER NOT NULL DEFAULT 0,
    CHECK ((kind = 'provider_route') = (provider <> '')),
    PRIMARY KEY (plugin_id, kind, name, provider)
);

-- Users' secret URLs for plugins' per-user webhook routes, one per user and
-- route. `selector` finds the row from a URL; only the whole token's SHA-256
-- is kept. Revoking the route's public grant takes its URLs with it
-- (`set_plugin_grant`), as does deleting the user.
CREATE TABLE IF NOT EXISTS plugin_webhooks (
    plugin_id  TEXT NOT NULL,
    route_key  TEXT NOT NULL,
    user_id    BLOB NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    selector   TEXT NOT NULL UNIQUE,
    token_hash TEXT NOT NULL,
    created_at TEXT NOT NULL,
    PRIMARY KEY (plugin_id, route_key, user_id)
);

CREATE INDEX IF NOT EXISTS plugin_webhooks_user ON plugin_webhooks(user_id);

-- Media analysis jobs; `state_json` is the whole job. Deleting the file
-- deletes its jobs, so the work and edition need no column of their own.
-- `queued`, `user_id` and `caller` are what the quotas count by.
CREATE TABLE IF NOT EXISTS plugin_analysis_jobs (
    id         BLOB PRIMARY KEY,
    revision   BLOB NOT NULL,
    user_id    BLOB REFERENCES users(id) ON DELETE CASCADE,
    caller     TEXT NOT NULL,
    file_id    BLOB NOT NULL REFERENCES media_files(id) ON DELETE CASCADE,
    queued     INTEGER NOT NULL,
    due_at     TEXT,
    expires_at TEXT NOT NULL,
    state_json TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS plugin_analysis_due ON plugin_analysis_jobs(due_at, id);
CREATE INDEX IF NOT EXISTS plugin_analysis_expiry ON plugin_analysis_jobs(expires_at, id);
CREATE INDEX IF NOT EXISTS plugin_analysis_owner ON plugin_analysis_jobs(user_id, caller);
CREATE INDEX IF NOT EXISTS plugin_analysis_queued ON plugin_analysis_jobs(queued, expires_at);
CREATE INDEX IF NOT EXISTS plugin_analysis_file ON plugin_analysis_jobs(file_id);

-- What the loudness sweep measured of each music track's file
-- (`noflex_storage::loudness`): `value_json` is the `noflex/loudness` result,
-- NULL where the provider couldn't measure the file. It holds only while the
-- file still has the `size_bytes` and `mtime` it was measured at.
CREATE TABLE IF NOT EXISTS media_loudness (
    file_id     BLOB PRIMARY KEY REFERENCES media_files(id) ON DELETE CASCADE,
    size_bytes  INTEGER NOT NULL,
    mtime       TEXT NOT NULL,
    provider    TEXT NOT NULL,
    model       TEXT NOT NULL,
    value_json  TEXT,
    measured_at TEXT NOT NULL
);

-- Each music track's file's amplitude along its length, for waveform seek
-- bars (`noflex_storage::waveform`): `peaks` and `rms` are a byte a bin,
-- both NULL where the file had nothing to read, tried again after a week.
-- It holds only while the file still has the `size_bytes` and `mtime` it
-- was read at.
CREATE TABLE IF NOT EXISTS media_waveforms (
    file_id     BLOB PRIMARY KEY REFERENCES media_files(id) ON DELETE CASCADE,
    size_bytes  INTEGER NOT NULL,
    mtime       TEXT NOT NULL,
    peaks       BLOB,
    rms         BLOB,
    duration_ms INTEGER,
    measured_at TEXT NOT NULL
);

-- What music's sonic analysis made of each track: the file and the bytes
-- it read (`size_bytes`, `mtime`) and the model it heard them with. The
-- track's vector is in `embeddings` under target kind `sonic`, beside its
-- albums' and artists'; `heard = 0` records a track with nothing to hear,
-- tried again after a week.
CREATE TABLE IF NOT EXISTS music_sonic (
    work_id     BLOB PRIMARY KEY REFERENCES works(id) ON DELETE CASCADE,
    file_id     BLOB NOT NULL REFERENCES media_files(id) ON DELETE CASCADE,
    size_bytes  INTEGER NOT NULL,
    mtime       TEXT NOT NULL,
    model       TEXT NOT NULL,
    heard       INTEGER NOT NULL,
    analysed_at TEXT NOT NULL,
    -- The version of the mood and style captions and thresholds its tags
    -- came from; a track tagged under another is tagged again from its
    -- vector, without hearing it again.
    tagged_with TEXT
);

CREATE INDEX IF NOT EXISTS music_sonic_file ON music_sonic(file_id);

-- The durable outbox plugins replay: scan completions and scanned file
-- changes, in commit order per topic.
CREATE TABLE IF NOT EXISTS plugin_events (
    sequence    INTEGER PRIMARY KEY AUTOINCREMENT,
    id          BLOB NOT NULL UNIQUE CHECK (length(id) = 16),
    topic       TEXT NOT NULL,
    library_id  BLOB NOT NULL REFERENCES libraries(id) ON DELETE CASCADE,
    occurred_at INTEGER NOT NULL,
    payload     TEXT NOT NULL CHECK (length(CAST(payload AS BLOB)) <= 16384)
);

CREATE INDEX IF NOT EXISTS plugin_events_topic ON plugin_events(topic, sequence);
CREATE INDEX IF NOT EXISTS plugin_events_expiry ON plugin_events(occurred_at);
CREATE INDEX IF NOT EXISTS plugin_events_library ON plugin_events(library_id);

-- Each subscribing plugin's position in a topic: everything through `acked`
-- is delivered, and `failures` and `retry_at` belong to the event `pending`.
CREATE TABLE IF NOT EXISTS plugin_event_cursors (
    plugin     TEXT NOT NULL,
    topic      TEXT NOT NULL,
    acked      INTEGER NOT NULL,
    pending    INTEGER NOT NULL,
    failures   INTEGER NOT NULL,
    retry_at   INTEGER NOT NULL,
    touched_at INTEGER NOT NULL,
    PRIMARY KEY (plugin, topic)
);

CREATE INDEX IF NOT EXISTS plugin_event_cursors_idle ON plugin_event_cursors(touched_at);

-- Scrubbing thumbnails: one asset per edition, sprite sheets beneath it.
-- `source_fingerprint` identifies the media it was rendered from (see the
-- field's contract in noflex-storage) so stale assets regenerate.
CREATE TABLE IF NOT EXISTS trickplay_assets (
    edition_id          BLOB PRIMARY KEY REFERENCES editions(id) ON DELETE CASCADE,
    vtt_path            TEXT NOT NULL,
    thumb_width         INTEGER NOT NULL,
    thumb_height        INTEGER NOT NULL,
    tile_columns        INTEGER NOT NULL,
    tile_rows           INTEGER NOT NULL,
    interval_ms         INTEGER NOT NULL,
    source_media_mtime  TEXT NOT NULL,
    source_fingerprint  TEXT NOT NULL,
    generated_at        TEXT NOT NULL,
    chapter_cues_json   TEXT NOT NULL DEFAULT '[]'
);

CREATE TABLE IF NOT EXISTS trickplay_sheets (
    edition_id  BLOB NOT NULL REFERENCES trickplay_assets(edition_id) ON DELETE CASCADE,
    sheet_index INTEGER NOT NULL,
    path        TEXT NOT NULL,
    tile_count  INTEGER NOT NULL,
    PRIMARY KEY (edition_id, sheet_index)
);

-- An edition's recaps, intros, credits and previews, by the source that found
-- them; readers show each kind from its most trusted source. A source's
-- segments of one kind never overlap, as credits split by a mid-credits scene
-- are two. What chapter titles name is read from `chapters_json`, never stored
-- here.
CREATE TABLE IF NOT EXISTS edition_segments (
    edition_id  BLOB NOT NULL REFERENCES editions(id) ON DELETE CASCADE,
    kind        TEXT NOT NULL,
    source      TEXT NOT NULL,
    start_ms    INTEGER NOT NULL,
    end_ms      INTEGER NOT NULL,
    PRIMARY KEY (edition_id, kind, source, start_ms)
);

-- When an edition's marker providers were last asked. Its remote segments
-- are in `edition_segments` under source 'remote'; `provider` says whose.
CREATE TABLE IF NOT EXISTS edition_segment_fetches (
    edition_id     BLOB PRIMARY KEY REFERENCES editions(id) ON DELETE CASCADE,
    provider       TEXT,
    provider_name  TEXT,
    provider_url   TEXT,
    fetched_at     TEXT NOT NULL,
    next_fetch_at  TEXT NOT NULL,
    outcome        TEXT NOT NULL,
    failures       INTEGER NOT NULL DEFAULT 0,
    message        TEXT
);

CREATE INDEX IF NOT EXISTS edition_segment_fetches_due
    ON edition_segment_fetches(next_fetch_at);

-- Viewers' requests for titles outside the library. Requests of a kind
-- sharing any id in `media_request_ids` are for the same title, so a second
-- request joins the first. Status is NoFlex's; `upstream_state` is the
-- service's own word.
CREATE TABLE IF NOT EXISTS media_requests (
    id                 BLOB PRIMARY KEY,
    kind               TEXT NOT NULL,
    title              TEXT NOT NULL,
    year               INTEGER,
    external_ids_json  TEXT NOT NULL DEFAULT '[]',
    quality            TEXT NOT NULL,
    seasons_json       TEXT NOT NULL DEFAULT '[]',
    episodes_json      TEXT NOT NULL DEFAULT '[]',
    monitor_future     INTEGER NOT NULL DEFAULT 0,
    status             TEXT NOT NULL,
    origin             TEXT NOT NULL DEFAULT 'noflex',
    requested_by       BLOB REFERENCES users(id) ON DELETE SET NULL,
    requested_by_name  TEXT,
    -- The administrator who made it for its requester; such a request
    -- charges no quota.
    made_by            BLOB REFERENCES users(id) ON DELETE SET NULL,
    created_at         TEXT NOT NULL,
    updated_at         TEXT NOT NULL,
    decided_by         BLOB REFERENCES users(id) ON DELETE SET NULL,
    decided_at         TEXT,
    decision_note      TEXT,
    comment            TEXT,
    -- The poster's file name in the image cache's `title-art/`.
    poster             TEXT,
    -- Season number to episodes aired, as discovery last said.
    aired_json         TEXT NOT NULL DEFAULT '{}',
    aired_checked_at   TEXT,
    anime              INTEGER NOT NULL DEFAULT 0,
    language           TEXT,
    library_id         BLOB REFERENCES libraries(id) ON DELETE SET NULL,
    plugin_id          TEXT,
    connection_id      TEXT,
    options_json       TEXT NOT NULL DEFAULT '{}',
    upstream_ref       TEXT,
    upstream_url       TEXT,
    upstream_state     TEXT,
    monitored          INTEGER NOT NULL DEFAULT 0,
    progress           REAL,
    downloads_json     TEXT NOT NULL DEFAULT '[]',
    message            TEXT,
    attempts           INTEGER NOT NULL DEFAULT 0,
    next_sync_at       TEXT,
    last_synced_at     TEXT,
    work_id            BLOB REFERENCES works(id) ON DELETE SET NULL
);

-- Every id a request's title carries, so requests and watchlists find each
-- other by any of them, whichever providers are loaded.
CREATE TABLE IF NOT EXISTS media_request_ids (
    request_id BLOB NOT NULL REFERENCES media_requests(id) ON DELETE CASCADE,
    namespace  TEXT NOT NULL,
    value      TEXT NOT NULL,
    PRIMARY KEY (request_id, namespace, value)
);

CREATE INDEX IF NOT EXISTS media_request_ids_id ON media_request_ids(namespace, value);
CREATE INDEX IF NOT EXISTS media_requests_due ON media_requests(next_sync_at);
CREATE INDEX IF NOT EXISTS media_requests_user ON media_requests(requested_by, id);
CREATE INDEX IF NOT EXISTS media_requests_upstream
    ON media_requests(plugin_id, connection_id, upstream_ref);

-- Everyone else who asked for a request's title: they're told too, and it
-- counts toward nobody's quota but its requester's.
CREATE TABLE IF NOT EXISTS media_request_watchers (
    request_id  BLOB NOT NULL REFERENCES media_requests(id) ON DELETE CASCADE,
    user_id     BLOB NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    added_at    TEXT NOT NULL,
    PRIMARY KEY (request_id, user_id)
);

CREATE INDEX IF NOT EXISTS media_request_watchers_user ON media_request_watchers(user_id);

-- What was done to each request and by whom; append-only.
CREATE TABLE IF NOT EXISTS media_request_events (
    request_id   BLOB NOT NULL REFERENCES media_requests(id) ON DELETE CASCADE,
    seq          INTEGER NOT NULL,
    at           TEXT NOT NULL,
    actor        BLOB,
    action       TEXT NOT NULL,
    from_status  TEXT,
    to_status    TEXT,
    detail       TEXT,
    changes_json TEXT NOT NULL DEFAULT '[]',
    PRIMARY KEY (request_id, seq)
);

-- What an administrator lets one user request beyond the defaults.
CREATE TABLE IF NOT EXISTS user_request_policies (
    user_id     BLOB PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    policy_json TEXT NOT NULL,
    updated_at  TEXT NOT NULL
);

-- Viewers' reports of problems with something in the library. Only NoFlex's
-- own ids: a report goes with its work, and keeps `file_signature` when its
-- file goes, so it can say the file changed since. One open report per
-- work and category; whoever reports it again joins it.
CREATE TABLE IF NOT EXISTS problem_reports (
    id               BLOB PRIMARY KEY,
    category         TEXT NOT NULL,
    status           TEXT NOT NULL,
    work_id          BLOB NOT NULL REFERENCES works(id) ON DELETE CASCADE,
    edition_id       BLOB REFERENCES editions(id) ON DELETE SET NULL,
    media_file_id    BLOB REFERENCES media_files(id) ON DELETE SET NULL,
    file_signature   TEXT,
    reported_by      BLOB REFERENCES users(id) ON DELETE SET NULL,
    description      TEXT,
    playback_json    TEXT,
    client           TEXT,
    device           TEXT,
    created_at       TEXT NOT NULL,
    updated_at       TEXT NOT NULL,
    resolved_at      TEXT,
    resolved_by      BLOB REFERENCES users(id) ON DELETE SET NULL,
    resolution_note  TEXT
);

CREATE INDEX IF NOT EXISTS problem_reports_open ON problem_reports(work_id, category, status);
CREATE INDEX IF NOT EXISTS problem_reports_status ON problem_reports(status, id);
CREATE INDEX IF NOT EXISTS problem_reports_user ON problem_reports(reported_by, id);

-- Everyone else who reported the same problem: they follow its thread too.
CREATE TABLE IF NOT EXISTS problem_report_watchers (
    report_id  BLOB NOT NULL REFERENCES problem_reports(id) ON DELETE CASCADE,
    user_id    BLOB NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    added_at   TEXT NOT NULL,
    PRIMARY KEY (report_id, user_id)
);

CREATE INDEX IF NOT EXISTS problem_report_watchers_user ON problem_report_watchers(user_id);

-- A report's thread: its filing, joins, comments, resolving and reopening.
-- Append-only.
CREATE TABLE IF NOT EXISTS problem_report_entries (
    report_id  BLOB NOT NULL REFERENCES problem_reports(id) ON DELETE CASCADE,
    seq        INTEGER NOT NULL,
    at         TEXT NOT NULL,
    actor      BLOB REFERENCES users(id) ON DELETE SET NULL,
    kind       TEXT NOT NULL,
    body       TEXT,
    PRIMARY KEY (report_id, seq)
);

CREATE TABLE IF NOT EXISTS notifications (
    id          BLOB PRIMARY KEY,
    user_id     BLOB NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    kind        TEXT NOT NULL,
    title       TEXT NOT NULL,
    body        TEXT,
    request_id  BLOB REFERENCES media_requests(id) ON DELETE SET NULL,
    report_id   BLOB REFERENCES problem_reports(id) ON DELETE SET NULL,
    work_id     BLOB REFERENCES works(id) ON DELETE SET NULL,
    created_at  TEXT NOT NULL,
    read_at     TEXT
);

CREATE INDEX IF NOT EXISTS notifications_user ON notifications(user_id, id);

-- A user's watchlist: titles in the library or not, each under a key of
-- NoFlex's own. One user's items of a kind share no id.
CREATE TABLE IF NOT EXISTS watchlist_items (
    user_id            BLOB NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    key                TEXT NOT NULL,
    kind               TEXT NOT NULL,
    title              TEXT NOT NULL,
    year               INTEGER,
    external_ids_json  TEXT NOT NULL DEFAULT '[]',
    -- The poster's file name in the image cache's `title-art/`.
    poster             TEXT,
    added_at           TEXT NOT NULL,
    PRIMARY KEY (user_id, key)
);

-- Every id a watchlist item's title carries, as `media_request_ids`.
CREATE TABLE IF NOT EXISTS watchlist_item_ids (
    user_id   BLOB NOT NULL,
    key       TEXT NOT NULL,
    namespace TEXT NOT NULL,
    value     TEXT NOT NULL,
    PRIMARY KEY (user_id, namespace, value, key),
    FOREIGN KEY (user_id, key) REFERENCES watchlist_items(user_id, key) ON DELETE CASCADE
);

-- Typed JSON documents administrators save for integrations (marker
-- settings, request defaults, acquisition routes), one per key.
CREATE TABLE IF NOT EXISTS integration_settings (
    key         TEXT PRIMARY KEY,
    value       TEXT NOT NULL,
    updated_at  TEXT NOT NULL
);

-- Chromaprints of the start and end of a media file's audio, kept so an
-- episode arriving later is matched against its neighbours without decoding
-- them again. Empty prints mean the file has no audio to print.
-- `source_fingerprint` is the media version they were made from, as for
-- trickplay.
CREATE TABLE IF NOT EXISTS audio_prints (
    media_file_id       BLOB PRIMARY KEY REFERENCES media_files(id) ON DELETE CASCADE,
    source_fingerprint  TEXT NOT NULL,
    head                BLOB NOT NULL,
    tail                BLOB NOT NULL,
    tail_start_ms       INTEGER NOT NULL,
    runtime_ms          INTEGER NOT NULL,
    printed_at          TEXT NOT NULL
);

-- The media versions whose picture has been searched for credits, so each is
-- decoded once. What the search found is in edition_segments.
CREATE TABLE IF NOT EXISTS video_scans (
    media_file_id       BLOB PRIMARY KEY REFERENCES media_files(id) ON DELETE CASCADE,
    source_fingerprint  TEXT NOT NULL,
    scanned_at          TEXT NOT NULL
);

-- Synchronised playback rooms. `sequence` increments on every control
-- event so clients can discard stale updates.
CREATE TABLE IF NOT EXISTS watch_rooms (
    id            BLOB PRIMARY KEY,
    host_user_id  BLOB NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    edition_id    BLOB NOT NULL REFERENCES editions(id) ON DELETE CASCADE,
    media_file_id BLOB REFERENCES media_files(id) ON DELETE SET NULL,
    state         TEXT NOT NULL CHECK (state IN ('waiting', 'playing', 'paused', 'ended')),
    position_ms   INTEGER NOT NULL CHECK (position_ms >= 0),
    sequence      INTEGER NOT NULL CHECK (sequence >= 0),
    created_at    TEXT NOT NULL,
    updated_at    TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS watch_rooms_host ON watch_rooms(host_user_id);

CREATE TABLE IF NOT EXISTS watch_room_members (
    room_id   BLOB NOT NULL REFERENCES watch_rooms(id) ON DELETE CASCADE,
    user_id   BLOB NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    joined_at TEXT NOT NULL,
    PRIMARY KEY (room_id, user_id)
);

CREATE INDEX IF NOT EXISTS watch_room_members_user ON watch_room_members(user_id);

-- Play history: one row per viewing, assembled from progress
-- heartbeats. `root_work_id` (series / artist / movie) and
-- `library_id` are denormalised at write time so per-library and
-- top-played rollups need no parent-chain walk.

CREATE TABLE IF NOT EXISTS play_sessions (
    id           BLOB PRIMARY KEY,
    user_id      BLOB NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    work_id      BLOB NOT NULL REFERENCES works(id) ON DELETE CASCADE,
    root_work_id BLOB NOT NULL REFERENCES works(id) ON DELETE CASCADE,
    library_id   BLOB NOT NULL REFERENCES libraries(id) ON DELETE CASCADE,
    started_at   TEXT NOT NULL,
    last_seen_at TEXT NOT NULL,
    watched_ms   INTEGER NOT NULL DEFAULT 0,
    position_ms  INTEGER NOT NULL DEFAULT 0,
    playing      INTEGER NOT NULL DEFAULT 0,
    ended        INTEGER NOT NULL DEFAULT 0,
    device       TEXT
);

CREATE INDEX IF NOT EXISTS play_sessions_started
    ON play_sessions(started_at DESC, id DESC);

-- `open_play_session`: a user's latest live viewing of one work.
CREATE INDEX IF NOT EXISTS play_sessions_user_work
    ON play_sessions(user_id, work_id, last_seen_at);

CREATE INDEX IF NOT EXISTS play_sessions_user_started
    ON play_sessions(user_id, started_at);

-- Registered client devices, and the optimized versions prepared for them.
-- A version is derived from a media file and is never one itself: scans
-- prune media_files, and clients list those rows as real versions.

CREATE TABLE IF NOT EXISTS devices (
    -- Chosen by the client, so it survives signing out.
    id                    BLOB PRIMARY KEY,
    user_id               BLOB NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name                  TEXT NOT NULL,
    -- The app it's running, which often says what a bare model or hostname doesn't.
    client                TEXT,
    capabilities_json     TEXT NOT NULL,
    smart_transcode       INTEGER NOT NULL DEFAULT 0,
    max_bitrate_bps       INTEGER,
    allowed_video_codecs_json TEXT NOT NULL DEFAULT '[]',
    smart_downloads       INTEGER NOT NULL DEFAULT 0,
    download_budget_bytes INTEGER,
    downloads_wifi_only   INTEGER NOT NULL DEFAULT 1,
    created_at            TEXT NOT NULL,
    last_seen_at          TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS devices_user ON devices(user_id);

CREATE TABLE IF NOT EXISTS device_series_subscriptions (
    device_id     BLOB NOT NULL REFERENCES devices(id) ON DELETE CASCADE,
    series_id     BLOB NOT NULL REFERENCES works(id) ON DELETE CASCADE,
    episode_count INTEGER NOT NULL CHECK (episode_count BETWEEN 1 AND 20),
    paused        INTEGER NOT NULL CHECK (paused IN (0, 1)),
    PRIMARY KEY (device_id, series_id)
);

CREATE INDEX IF NOT EXISTS device_series_subscriptions_series
    ON device_series_subscriptions(series_id);

CREATE TABLE IF NOT EXISTS optimized_versions (
    id            BLOB PRIMARY KEY,
    media_file_id BLOB NOT NULL REFERENCES media_files(id) ON DELETE CASCADE,
    -- What the version contains; the same plan is never prepared twice.
    variant_key   TEXT NOT NULL,
    status        TEXT NOT NULL,           -- "queued" | "running" | "ready" | "failed"
    -- Lower runs sooner.
    priority      INTEGER NOT NULL,
    plan_json     TEXT NOT NULL,
    -- The source this was made from; a version of an older file is stale.
    source_size   INTEGER NOT NULL,
    source_mtime  TEXT NOT NULL,
    progress      REAL NOT NULL DEFAULT 0.0,
    attempts      INTEGER NOT NULL DEFAULT 0,
    path          TEXT,
    size_bytes    INTEGER,
    index_json    TEXT,
    probe_json    TEXT,
    error         TEXT,
    created_at    TEXT NOT NULL,
    finished_at   TEXT,
    last_used_at  TEXT,
    -- Since when no plan has wanted this; each plan that does clears it.
    unwanted_since TEXT,
    UNIQUE (media_file_id, variant_key)
);

CREATE INDEX IF NOT EXISTS optimized_versions_claim ON optimized_versions(status, priority, created_at);

-- A subtitle a viewer fetched from a provider for a media file. The text is a
-- file in the server's subtitle cache, never in the media folder; it goes with
-- the media file, and the sweep removes it once unused for long enough.
CREATE TABLE IF NOT EXISTS downloaded_subtitles (
    id               BLOB PRIMARY KEY,
    media_file_id    BLOB NOT NULL REFERENCES media_files(id) ON DELETE CASCADE,
    provider         TEXT NOT NULL,
    handle           TEXT NOT NULL,
    language         TEXT NOT NULL,
    format           TEXT NOT NULL,         -- SubtitleCodec::as_str
    release          TEXT,
    hearing_impaired INTEGER NOT NULL,
    forced           INTEGER NOT NULL,
    hash_match       INTEGER NOT NULL,
    file_name        TEXT NOT NULL,
    downloaded_by    BLOB REFERENCES users(id) ON DELETE SET NULL,
    created_at       TEXT NOT NULL,
    last_used_at     TEXT NOT NULL,
    UNIQUE (media_file_id, provider, handle)
);

CREATE INDEX IF NOT EXISTS downloaded_subtitles_last_used ON downloaded_subtitles(last_used_at);

-- A viewer marking a title they're going to watch: a hard signal to prepare it,
-- ahead of anything the planner guesses at, until they unmark it or watch it.
CREATE TABLE IF NOT EXISTS smart_transcode_marks (
    user_id             BLOB NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    work_id             BLOB NOT NULL REFERENCES works(id) ON DELETE CASCADE,
    -- The one device this is for. Empty, not null, for all of the viewer's
    -- devices with smart transcoding on: a null would escape the primary key.
    -- The planner drops a mark whose device has been forgotten.
    device_id           BLOB NOT NULL,
    created_at          TEXT NOT NULL,
    -- What the planner last made of it, null until it has looked.
    outcome             TEXT,            -- "planned" | "not_needed" | "too_large" | "no_devices"
    -- The files it stands for right now; a series moves on as it's watched.
    media_file_ids_json TEXT NOT NULL DEFAULT '[]',
    PRIMARY KEY (user_id, work_id, device_id)
);

CREATE INDEX IF NOT EXISTS smart_transcode_marks_queue ON smart_transcode_marks(created_at);

-- Sharing a server by invite, and the other servers a user has linked.

CREATE TABLE IF NOT EXISTS invites (
    id               BLOB PRIMARY KEY,
    -- SHA-256 hex; the plaintext only ever exists in the link.
    token_hash       TEXT NOT NULL UNIQUE,
    created_by       BLOB NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    library_ids_json TEXT NOT NULL,
    max_uses         INTEGER NOT NULL,
    uses             INTEGER NOT NULL DEFAULT 0,
    expires_at       TEXT NOT NULL,
    revoked_at       TEXT,
    created_at       TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS linked_servers (
    id           BLOB PRIMARY KEY,
    user_id      BLOB NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    origin       TEXT NOT NULL,
    name         TEXT NOT NULL,
    -- This user's key on that server, returned to their clients after sign-in
    -- so linked servers follow them between devices. Held the way
    -- user_plugin_secrets holds other services' credentials.
    api_key      TEXT NOT NULL,
    sync_enabled INTEGER NOT NULL DEFAULT 1,
    synced_until TEXT,
    created_at   TEXT NOT NULL,
    UNIQUE (user_id, origin)
);

-- The web CSP is generated from every linked origin.
CREATE INDEX IF NOT EXISTS linked_servers_origin ON linked_servers(origin);

-- What an administrator changed about smart transcoding from the web UI. A null
-- column falls back to the server's configuration.

CREATE TABLE IF NOT EXISTS smart_transcoding_settings (
    id             INTEGER PRIMARY KEY CHECK (id = 1),
    dir            TEXT,
    max_storage_gb INTEGER,
    max_version_gb INTEGER
);

-- Server-wide choices an administrator made. A null column falls back to the
-- server's configuration.

CREATE TABLE IF NOT EXISTS server_settings (
    id                INTEGER PRIMARY KEY CHECK (id = 1),
    downloads_allowed INTEGER NOT NULL DEFAULT 1,
    -- JSON array of base URLs; null leaves them to the configuration.
    local_urls        TEXT,
    -- JSON array of the pinned models whose terms an administrator accepted,
    -- by dir; the server downloads those only once they're here.
    enabled_models    TEXT,
    -- JSON array of the encodings Photos libraries may make video copies
    -- with (`PhotoVideoEncoding`); null allows every one. And the most
    -- effort a library may ask of the processor's encoders.
    photo_video_allowed    TEXT,
    photo_video_max_effort TEXT,
    -- How long background work waits for a busy host (`BackgroundPriority`);
    -- null leaves it to the configuration's `pressure.max_defer_secs`.
    background_priority    TEXT,
    -- JSON array of plugin IDs an administrator disabled at runtime; null means none.
    disabled_plugins       TEXT
);

-- Transcoding choices an administrator made from the web UI. A null column falls
-- back to the server's configuration.

CREATE TABLE IF NOT EXISTS transcoding_settings (
    id            INTEGER PRIMARY KEY CHECK (id = 1),
    tonemap_curve TEXT
);

-- What a file holds, in columns that can be indexed: filters, and anything else
-- asking "which titles are 4K", shouldn't have to read every probe to find out.
-- `media_files.probe_json` stays the raw record these are derived from.
--
-- Class table inheritance: every stream has a kind, codec and language, and only
-- its kind's table holds what's specific to it. Filled when a file is written.

CREATE TABLE IF NOT EXISTS media_streams (
    id            BLOB PRIMARY KEY,
    media_file_id BLOB NOT NULL REFERENCES media_files(id) ON DELETE CASCADE,
    kind          TEXT NOT NULL CHECK (kind IN ('video', 'audio', 'subtitle')),
    position      INTEGER NOT NULL,
    codec         TEXT,
    -- Canonical (`canonical_language`), null when undetermined.
    language      TEXT
);

CREATE INDEX IF NOT EXISTS media_streams_file ON media_streams(media_file_id);
CREATE INDEX IF NOT EXISTS media_streams_codec ON media_streams(kind, codec);
CREATE INDEX IF NOT EXISTS media_streams_language ON media_streams(kind, language);

CREATE TABLE IF NOT EXISTS video_streams (
    stream_id     BLOB PRIMARY KEY REFERENCES media_streams(id) ON DELETE CASCADE,
    width         INTEGER NOT NULL,
    height        INTEGER NOT NULL,
    resolution    TEXT NOT NULL,
    dynamic_range TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS video_streams_resolution ON video_streams(resolution);
CREATE INDEX IF NOT EXISTS video_streams_dynamic_range ON video_streams(dynamic_range);

CREATE TABLE IF NOT EXISTS audio_streams (
    stream_id   BLOB PRIMARY KEY REFERENCES media_streams(id) ON DELETE CASCADE,
    channels    INTEGER NOT NULL,
    layout      TEXT NOT NULL,
    sample_rate INTEGER,
    -- Bits per sample of a lossless stream; null for a lossy one, which has none.
    bit_depth   INTEGER,
    -- The file's bit rate, for an audio-only file; a video file's is the picture's.
    bit_rate    INTEGER,
    lossless    INTEGER NOT NULL DEFAULT 0
);

CREATE INDEX IF NOT EXISTS audio_streams_layout ON audio_streams(layout);

CREATE TABLE IF NOT EXISTS subtitle_streams (
    stream_id BLOB PRIMARY KEY REFERENCES media_streams(id) ON DELETE CASCADE,
    -- A sidecar file beside the video, rather than muxed into it.
    external  INTEGER NOT NULL,
    forced    INTEGER NOT NULL
);

-- Deleting an account. The user row and everything cascading from it go at
-- once; what can't cascade waits here to be cleared in the background: rows
-- naming them in `activity_log`, which has no foreign key, and files on disk.
-- A row left by a restart is finished at the next start. No foreign key, as
-- the user it names is already gone.
CREATE TABLE IF NOT EXISTS account_purges (
    user_id      BLOB PRIMARY KEY,
    -- Their export copies and photos. A copy someone else's job shares stays.
    files_json   TEXT NOT NULL,
    requested_at TEXT NOT NULL
);

-- The last administrator deleted their account, which erases the server back
-- to first-run setup. Every other table is emptied at the next start, and this
-- row goes last, so an erasure cut short is taken up again.
CREATE TABLE IF NOT EXISTS server_reset (
    id           INTEGER PRIMARY KEY CHECK (id = 1),
    -- Folders the configuration doesn't name that hold optimized versions.
    folders_json TEXT NOT NULL,
    requested_at TEXT NOT NULL
);

-- Photos: locked folder and imports

-- A Photos library's Locked Folder: a second data key, wrapped under its
-- owner's passphrase (Argon2id, peppered with the server's photos.key). The
-- server holds it open only in memory, for a session its owner unlocked, so
-- neither the database nor the disk can show what `photo_assets.locked`
-- items hold.
CREATE TABLE IF NOT EXISTS photo_locked_folders (
    library_id  BLOB PRIMARY KEY REFERENCES libraries(id) ON DELETE CASCADE,
    wrapped_key BLOB NOT NULL,
    -- The key's check value (`SecretKey::check_value`), which opens nothing:
    -- what's sealed under a key a reset retired is never recorded.
    key_check   BLOB NOT NULL,
    created_at  TEXT NOT NULL,
    changed_at  TEXT NOT NULL
);

-- Sealed files nothing refers to any more, waiting to be removed from disk:
-- a moved asset's files under the key it left, a reset Locked Folder's. The
-- row is written with the change that orphans the file, so a crash between
-- the database and the disk leaves nothing behind.
CREATE TABLE IF NOT EXISTS photo_file_removals (
    path      TEXT PRIMARY KEY,
    queued_at TEXT NOT NULL
);

-- A folder on the server an administrator attached to a user's Photos
-- library. It's read, never written: importing copies what it holds into the
-- library, sealed, and a later import takes only what's new.
CREATE TABLE IF NOT EXISTS photo_attached_folders (
    id          BLOB PRIMARY KEY,
    library_id  BLOB NOT NULL REFERENCES libraries(id) ON DELETE CASCADE,
    path        TEXT NOT NULL,
    attached_at TEXT NOT NULL,
    UNIQUE (library_id, path)
);

-- An import into a Photos library, from Google Takeout archives the owner
-- sent, or from an attached folder. `state` is receiving (archives still
-- arriving), queued, running, done, failed or cancelled; the counts are of
-- photos and videos found, landed, already in the library, and unreadable.
CREATE TABLE IF NOT EXISTS photo_imports (
    id          BLOB PRIMARY KEY,
    library_id  BLOB NOT NULL REFERENCES libraries(id) ON DELETE CASCADE,
    source      TEXT NOT NULL,
    folder_id   BLOB REFERENCES photo_attached_folders(id) ON DELETE SET NULL,
    state       TEXT NOT NULL,
    total       INTEGER,
    imported    INTEGER NOT NULL DEFAULT 0,
    skipped     INTEGER NOT NULL DEFAULT 0,
    failed      INTEGER NOT NULL DEFAULT 0,
    error       TEXT,
    created_at  TEXT NOT NULL,
    finished_at TEXT
);

CREATE INDEX IF NOT EXISTS photo_imports_library
    ON photo_imports(library_id, created_at);

-- A Takeout archive of an import, sealed at `path` as it arrives, and
-- removed once the import is over.
CREATE TABLE IF NOT EXISTS photo_import_archives (
    import_id  BLOB NOT NULL REFERENCES photo_imports(id) ON DELETE CASCADE,
    position   INTEGER NOT NULL,
    file_name  TEXT NOT NULL,
    size_bytes INTEGER NOT NULL,
    path       TEXT NOT NULL,
    PRIMARY KEY (import_id, position)
);

-- Photos: albums and sharing

-- An album: an owner's selection of photos, shown in the order they were
-- taken, which other users on the server can be given. `fidelity` is how
-- photos in it are kept, when it says; NULL leaves it to each photo and its
-- library.
CREATE TABLE IF NOT EXISTS albums (
    id            BLOB PRIMARY KEY,
    owner_id      BLOB NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    title         TEXT NOT NULL,
    description   TEXT,
    -- NULL is the newest item still in the album.
    cover_work_id BLOB REFERENCES works(id) ON DELETE SET NULL,
    fidelity      TEXT,
    created_at    TEXT NOT NULL,
    updated_at    TEXT NOT NULL,
    -- Whether members see where its photos were taken. Off, they get them,
    -- and their originals and downloads, without it.
    share_location INTEGER NOT NULL DEFAULT 0
);

CREATE INDEX IF NOT EXISTS albums_owner ON albums(owner_id, updated_at);

-- What an album holds. An item is always from the library of whoever added
-- it, so a member sees what was put in, never more of anyone's library, and
-- goes when that photo or its owner does.
CREATE TABLE IF NOT EXISTS album_items (
    album_id BLOB NOT NULL REFERENCES albums(id) ON DELETE CASCADE,
    work_id  BLOB NOT NULL REFERENCES works(id) ON DELETE CASCADE,
    added_by BLOB NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    added_at TEXT NOT NULL,
    PRIMARY KEY (album_id, work_id)
);

-- The access predicate looks albums up by item.
CREATE INDEX IF NOT EXISTS album_items_work ON album_items(work_id);

-- Who else an album is shared with: `viewer` sees it, `contributor` also
-- adds their own photos to it. The owner isn't a member.
CREATE TABLE IF NOT EXISTS album_members (
    album_id BLOB NOT NULL REFERENCES albums(id) ON DELETE CASCADE,
    user_id  BLOB NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    role     TEXT NOT NULL,
    added_at TEXT NOT NULL,
    PRIMARY KEY (album_id, user_id)
);

CREATE INDEX IF NOT EXISTS album_members_user ON album_members(user_id);

-- What happened in a shared album, newest last: `added` photos (`work_ids`
-- names up to a few of them, `item_count` all), and members who `joined` or
-- `left`.
CREATE TABLE IF NOT EXISTS album_activity (
    id         BLOB PRIMARY KEY,
    album_id   BLOB NOT NULL REFERENCES albums(id) ON DELETE CASCADE,
    actor_id   BLOB NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    kind       TEXT NOT NULL,
    work_ids   TEXT NOT NULL,
    item_count INTEGER NOT NULL,
    at         TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS album_activity_album ON album_activity(album_id, at);

-- An owner's whole Photos library shared with one partner, taken from
-- `since` on (NULL is all of it). Trashed and archived photos aren't
-- shared. The partner chooses whether it joins their own timeline; it stays
-- the owner's, on the owner's quota, and only the owner changes it.
CREATE TABLE IF NOT EXISTS partner_shares (
    owner_id    BLOB PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    partner_id  BLOB NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    since       TEXT,
    -- Only photos with someone in `partner_share_people` in them.
    people_only INTEGER NOT NULL DEFAULT 0,
    in_timeline INTEGER NOT NULL DEFAULT 0,
    created_at  TEXT NOT NULL,
    -- Whether the partner sees where photos were taken, as album members do.
    share_location INTEGER NOT NULL DEFAULT 0
);

CREATE INDEX IF NOT EXISTS partner_shares_partner ON partner_shares(partner_id);

-- The people (or pets) a `people_only` partner share is limited to, from
-- `photo_clusters` in the owner's library. A merge carries them over.
CREATE TABLE IF NOT EXISTS partner_share_people (
    owner_id   BLOB NOT NULL REFERENCES partner_shares(owner_id) ON DELETE CASCADE,
    cluster_id BLOB NOT NULL REFERENCES photo_clusters(id) ON DELETE CASCADE,
    PRIMARY KEY (owner_id, cluster_id)
);

-- A public link to photos, opened at `/s/{token}` by anyone holding it,
-- signed in or not. Its token is derived from its id under the server's
-- signing key, so nothing here opens it, and deleting the row revokes it.
-- It shows an album as the album is now, what members added included, or
-- those of its owner's photos in `share_link_assets`.
CREATE TABLE IF NOT EXISTS share_links (
    id             BLOB PRIMARY KEY,
    owner_id       BLOB NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    album_id       BLOB REFERENCES albums(id) ON DELETE CASCADE,
    title          TEXT,
    created_at     TEXT NOT NULL,
    expires_at     TEXT,
    password_hash  TEXT,
    allow_download INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS share_links_owner ON share_links(owner_id, created_at);

CREATE TABLE IF NOT EXISTS share_link_assets (
    link_id BLOB NOT NULL REFERENCES share_links(id) ON DELETE CASCADE,
    work_id BLOB NOT NULL REFERENCES works(id) ON DELETE CASCADE,
    PRIMARY KEY (link_id, work_id)
);

-- The trash sweep finds what has been there longest.
CREATE INDEX IF NOT EXISTS photo_assets_trashed ON photo_assets(trashed_at);

-- Photos: likes and comments

-- A like of a shared album as a whole (`work_id` NULL) or of one photo in it.
-- `target` is the photo, or the album itself, so one person likes each once.
-- A photo's likes are the album's: the same photo in two albums is liked in
-- each apart. They're read only while it's in the album and neither trashed
-- nor locked, and only while whoever liked it is still in the album, so they
-- come back with the photo or the person.
CREATE TABLE IF NOT EXISTS album_likes (
    album_id BLOB NOT NULL REFERENCES albums(id) ON DELETE CASCADE,
    target   BLOB NOT NULL,
    work_id  BLOB REFERENCES works(id) ON DELETE CASCADE,
    user_id  BLOB NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    id       BLOB NOT NULL UNIQUE,
    at       TEXT NOT NULL,
    PRIMARY KEY (album_id, target, user_id)
);

-- A comment on a shared album, or on one photo in it (`work_id`), read under
-- the same rule as a like's photo. It outlives its author's membership, as
-- part of the conversation, and goes with their account.
CREATE TABLE IF NOT EXISTS album_comments (
    id        BLOB PRIMARY KEY,
    album_id  BLOB NOT NULL REFERENCES albums(id) ON DELETE CASCADE,
    work_id   BLOB REFERENCES works(id) ON DELETE CASCADE,
    author_id BLOB NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    body      TEXT NOT NULL,
    at        TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS album_comments_album ON album_comments(album_id, at);

-- When each of an album's people last looked at it, for what's new since.
CREATE TABLE IF NOT EXISTS album_reads (
    album_id BLOB NOT NULL REFERENCES albums(id) ON DELETE CASCADE,
    user_id  BLOB NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    seen_at  TEXT NOT NULL,
    PRIMARY KEY (album_id, user_id)
);

-- A public link to an album that shows its comments too, with their
-- authors' names, which its owner chose; without a row it shows none.
CREATE TABLE IF NOT EXISTS share_link_comments (
    link_id BLOB PRIMARY KEY REFERENCES share_links(id) ON DELETE CASCADE
);

-- Photos: edits and memories

-- A photo or video's edit: the recipe (JSON) its Edited edition is rendered
-- from, an `editions` row named 'Edited' beside 'Original' with one media
-- file, whose pictures are the work's `edited-thumb` and `edited-preview`
-- rows in `photo_derivatives`. Replacing or reverting it queues what it
-- made in `photo_file_removals`. `revision` counts saves,
-- so a render of one since replaced isn't recorded over it. `state` is
-- 'pending' until the picture is made, then 'ready' or 'failed'; a video's
-- trim is applied as it plays, so it's 'ready' at once. `rendition_id`,
-- `width`, `height` and `thumbhash` are the picture last made, which shows
-- while a newer save is pending.
CREATE TABLE IF NOT EXISTS photo_edits (
    work_id      BLOB PRIMARY KEY REFERENCES photo_assets(work_id) ON DELETE CASCADE,
    recipe_json  TEXT NOT NULL,
    revision     INTEGER NOT NULL,
    saved_at     TEXT NOT NULL,
    state        TEXT NOT NULL,
    rendition_id BLOB,
    width        INTEGER,
    height       INTEGER,
    thumbhash    BLOB
);

CREATE INDEX IF NOT EXISTS photo_edits_state ON photo_edits(state);

-- Memories the owner hid, by the key `photoMemories` gives each. A key
-- names its day or week, so a hidden memory stays hidden only while it
-- would show.
CREATE TABLE IF NOT EXISTS photo_memory_dismissals (
    library_id   BLOB NOT NULL REFERENCES libraries(id) ON DELETE CASCADE,
    memory_key   TEXT NOT NULL,
    dismissed_at TEXT NOT NULL,
    PRIMARY KEY (library_id, memory_key)
);

-- Photos: intelligence
--
-- What the server's models made of each photo. Everything is read through
-- the photo's library, which only its owner reaches.

-- Which model last analysed a photo in each slot (`semantic`, `faces`,
-- `pets`, `ocr`, `labels`, `places`, `hash`). A photo whose row names
-- another model than the slot's current one is analysed again; `state` 1
-- analysed, 2 the model couldn't read it.
CREATE TABLE IF NOT EXISTS photo_analysis (
    work_id     BLOB NOT NULL REFERENCES works(id) ON DELETE CASCADE,
    slot        TEXT NOT NULL,
    model       TEXT NOT NULL,
    state       INTEGER NOT NULL,
    analysed_at TEXT NOT NULL,
    PRIMARY KEY (work_id, slot)
);

-- A person or pet: the faces or animals taken to be one. `confirmed` once
-- the owner has named, merged, split or hidden it, after which clustering
-- adds to it but never dissolves it. The cover is a detection, cleared by
-- hand as detections go. `centroid` is the sum of its members' vectors, so
-- new members are added in without reading the rest; null when a change by
-- hand, or a member analysed again, means it has to be worked out again.
CREATE TABLE IF NOT EXISTS photo_clusters (
    id              BLOB PRIMARY KEY,
    library_id      BLOB NOT NULL REFERENCES libraries(id) ON DELETE CASCADE,
    kind            TEXT NOT NULL CHECK (kind IN ('face', 'pet')),
    name            TEXT,
    cover_id        BLOB,
    hidden          INTEGER NOT NULL DEFAULT 0,
    confirmed       INTEGER NOT NULL DEFAULT 0,
    created_at      TEXT NOT NULL,
    centroid        BLOB,
    centroid_count  INTEGER NOT NULL DEFAULT 0
);

CREATE INDEX IF NOT EXISTS photo_clusters_library ON photo_clusters(library_id, kind);

-- A face or pet found in a photo. The box and landmarks are fractions of the
-- upright picture's sides; its vector is in `embeddings` under
-- target_kind 'detection'. `by_user` when the owner put it where it is,
-- which nothing automatic undoes. `considered` once a clustering pass has
-- looked at it: one left in no cluster is looked at again only beside a new
-- detection near it, or by a full pass.
CREATE TABLE IF NOT EXISTS photo_detections (
    id         BLOB PRIMARY KEY,
    work_id    BLOB NOT NULL REFERENCES works(id) ON DELETE CASCADE,
    library_id BLOB NOT NULL REFERENCES libraries(id) ON DELETE CASCADE,
    kind       TEXT NOT NULL CHECK (kind IN ('face', 'pet')),
    x          REAL NOT NULL,
    y          REAL NOT NULL,
    w          REAL NOT NULL,
    h          REAL NOT NULL,
    landmarks  TEXT NOT NULL DEFAULT '[]',
    score      REAL NOT NULL,
    quality    REAL NOT NULL,
    label      TEXT,
    cluster_id BLOB REFERENCES photo_clusters(id) ON DELETE SET NULL,
    by_user    INTEGER NOT NULL DEFAULT 0,
    considered INTEGER NOT NULL DEFAULT 0
);

CREATE INDEX IF NOT EXISTS photo_detections_work ON photo_detections(work_id);
CREATE INDEX IF NOT EXISTS photo_detections_cluster ON photo_detections(cluster_id);
CREATE INDEX IF NOT EXISTS photo_detections_library ON photo_detections(library_id, kind);

-- When a library's people or pets were last regrouped from scratch, and how
-- many detections were in no cluster right after, so the next full pass
-- comes a day later or once that many more have gathered.
CREATE TABLE IF NOT EXISTS photo_clustering (
    library_id BLOB NOT NULL REFERENCES libraries(id) ON DELETE CASCADE,
    kind       TEXT NOT NULL CHECK (kind IN ('face', 'pet')),
    full_at    TEXT NOT NULL,
    unplaced   INTEGER NOT NULL,
    PRIMARY KEY (library_id, kind)
);

-- "Not this person": a detection is never put back in a cluster its owner
-- took it out of.
CREATE TABLE IF NOT EXISTS photo_detection_rejections (
    detection_id BLOB NOT NULL REFERENCES photo_detections(id) ON DELETE CASCADE,
    cluster_id   BLOB NOT NULL REFERENCES photo_clusters(id) ON DELETE CASCADE,
    PRIMARY KEY (detection_id, cluster_id)
);

-- Text read from a photo, for search.
CREATE TABLE IF NOT EXISTS photo_text (
    work_id    BLOB PRIMARY KEY REFERENCES works(id) ON DELETE CASCADE,
    library_id BLOB NOT NULL REFERENCES libraries(id) ON DELETE CASCADE,
    text       TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS photo_text_fts ON photo_text USING fts (text);

-- A still's 64-bit perceptual hash, for finding the same picture twice.
CREATE TABLE IF NOT EXISTS photo_hashes (
    work_id    BLOB PRIMARY KEY REFERENCES works(id) ON DELETE CASCADE,
    library_id BLOB NOT NULL REFERENCES libraries(id) ON DELETE CASCADE,
    phash      INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS photo_hashes_library ON photo_hashes(library_id);

-- Photos the owner said aren't duplicates of each other, lower id first.
CREATE TABLE IF NOT EXISTS photo_duplicate_dismissals (
    library_id BLOB NOT NULL REFERENCES libraries(id) ON DELETE CASCADE,
    work_a     BLOB NOT NULL REFERENCES works(id) ON DELETE CASCADE,
    work_b     BLOB NOT NULL REFERENCES works(id) ON DELETE CASCADE,
    PRIMARY KEY (work_a, work_b)
);

-- Each byte of a perceptual hash, as `byte * 256 + value`, beside the hash.
-- Hashes at most six bits apart share at least two of their eight bytes, so
-- a photo's look-alikes are found among those sharing one, not by comparing
-- them all.
CREATE TABLE IF NOT EXISTS photo_hash_bands (
    library_id BLOB NOT NULL REFERENCES libraries(id) ON DELETE CASCADE,
    band       INTEGER NOT NULL,
    work_id    BLOB NOT NULL REFERENCES works(id) ON DELETE CASCADE,
    phash      INTEGER NOT NULL,
    PRIMARY KEY (library_id, band, work_id)
);

CREATE INDEX IF NOT EXISTS photo_hash_bands_work ON photo_hash_bands(work_id);

-- Photos that look alike, lower id first, found as each is analysed:
-- `same_picture` when their perceptual hashes are close, `same_moment` when
-- their semantic vectors are and they were taken close in time. A pair goes
-- when neither holds, and with either photo; trashed and locked photos keep
-- theirs, left out as they're read.
CREATE TABLE IF NOT EXISTS photo_duplicate_pairs (
    library_id   BLOB NOT NULL REFERENCES libraries(id) ON DELETE CASCADE,
    work_a       BLOB NOT NULL REFERENCES works(id) ON DELETE CASCADE,
    work_b       BLOB NOT NULL REFERENCES works(id) ON DELETE CASCADE,
    same_picture INTEGER NOT NULL DEFAULT 0,
    same_moment  INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (work_a, work_b)
);

CREATE INDEX IF NOT EXISTS photo_duplicate_pairs_b ON photo_duplicate_pairs(work_b);
CREATE INDEX IF NOT EXISTS photo_duplicate_pairs_library
    ON photo_duplicate_pairs(library_id);
