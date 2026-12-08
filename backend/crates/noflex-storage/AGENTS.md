# noflex-storage

The backend-agnostic `Storage` trait, the storage-shape domain types, and the conformance suite every backend runs.

## Invariants

- **The `Storage` trait is backend-agnostic**: no SQL, engine types or row types in its surface. Methods are operation-level (`upsert_work`, `search_hybrid`), never query-level (`execute`).
- Pagination uses opaque cursors, never `OFFSET`/`LIMIT`.
- Migrations are per backend, applied in lexical order, and idempotent.
- **Model subtypes with Class Table Inheritance**: the parent table holds the shared columns and a `kind` discriminator, and each subtype's table only its own, keyed by the parent's id `ON DELETE CASCADE` (`media_streams` and `video_streams` in `noflex-storage-turso`).
- **Every backend passes the conformance suite** (`test_suite.rs`); a new `Storage` method gets conformance tests.
- **Storage-shape domain types (`Library`, `Work`, `Edition`, ...) derive `async_graphql::SimpleObject` here** and GraphQL uses them directly: no `XxxGql` mirrors, aliases or re-tagging `From` impls. The trait surface itself stays GraphQL-free.
- **Every read on a caller's behalf is filtered for them, administrators included** (`RequestUser::access_user_id` is always `Some`). An administrator's pass over every library is the backend's to apply, since it stops at other users' Photos libraries; never short-circuit a visibility check on `is_admin`. Only the server's own work reads unfiltered.
- Search is lexical, vector or hybrid (the default, by reciprocal rank fusion); every backend implements all three.
- **"Is it still indexing" is `Work.indexing`, never `metadataStatus`**: a work with no match stays `Unconfirmed` for good.
- **External ids are open `{namespace, value}` pairs**, read leniently: an entry that doesn't parse is skipped, an unknown namespace kept. The scanner's own keys are `Work.scan_key`, never an external id.

## Adding a storage backend

1. Create `crates/noflex-storage-<engine>` depending on `noflex-storage` and the engine's client.
2. Implement `Storage` and `Transaction`; map engine errors to `StorageError` at the boundary.
3. Add migrations in the crate's `migrations/`.
4. Implement lexical, vector and hybrid search with whatever the engine offers.
5. Add `tests/conformance.rs` running `noflex_storage::test_suite`. It must pass before merge.
6. Add a config variant in `noflex-server` so operators can select it.
