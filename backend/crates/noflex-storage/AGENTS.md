# noflex-storage

The backend-agnostic `Storage` trait, the storage-shape domain types, and the conformance suite every backend runs.

## Invariants

- **The `Storage` trait is backend-agnostic**: no SQL, engine types, or row types in its surface. Methods are operation-level (`upsert_work`, `search_hybrid`), never query-level (`execute`).
- Pagination uses opaque cursors, never `OFFSET`/`LIMIT`.
- Migrations are per backend, applied in lexical order, and idempotent.
- **Model subtypes with Class Table Inheritance (CTI)** whenever relevant. The parent table holds the shared columns and a `kind` discriminator; each subtype's table holds only what's specific to it, with a primary key that references the parent `ON DELETE CASCADE`. See `media_streams` and `video_streams` in `noflex-storage-turso`.
- **Every backend passes the conformance suite** (`test_suite.rs`). New `Storage` methods get conformance tests.
- **Storage-shape domain types (`Library`, `Work`, `Edition`, `HistoryRow`, ...) derive `async_graphql::SimpleObject` here** and GraphQL uses them directly: no `XxxGql` mirrors, `pub type` aliases, or re-tagging `From` impls. The trait surface itself stays GraphQL-free.
- Search modes are lexical, vector, and hybrid (default). Hybrid fuses both with reciprocal rank fusion. Every backend implements `upsert_embedding` and `search_vector`.
- **"Is it still indexing" is `Work.indexing`, never `metadataStatus`.** A work with no match stays `Unconfirmed` for good. `IndexingProgress` (`indexing.rs`) is in memory, fed by scan events and the metadata worker, and a rescan or a retry doesn't count as new work. Its field has zero complexity, so cards can afford it.

## Adding a storage backend

1. Create `crates/noflex-storage-<engine>` depending on `noflex-storage` and the engine's client.
2. Implement `Storage` and `Transaction`; map engine errors to `StorageError` at the boundary.
3. Add migrations in the crate's `migrations/`.
4. Implement lexical, vector, and hybrid search with whatever the engine offers.
5. Add `tests/conformance.rs` running `noflex_storage::test_suite`. It must pass before merge.
6. Add a config variant in `noflex-server` so operators can select it.
