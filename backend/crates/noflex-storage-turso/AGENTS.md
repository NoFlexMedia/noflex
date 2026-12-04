# noflex-storage-turso

The Turso implementation of `Storage`, with its migrations in `migrations/`. The trait's own rules are in [`../noflex-storage/AGENTS.md`](../noflex-storage/AGENTS.md).

## Transactions

- **Turso runs in MVCC mode; every write is a `transact!` on a `Lane`** (`src/transaction.rs`). `Lane::Concurrent` (`BEGIN CONCURRENT`) is the default: a write-write conflict surfaces as `StorageError::Transient` and the whole operation reruns, so it must touch nothing but the database.
- **`Lane::Serial` runs alone, for deletes of referenced rows and checks spanning rows.** MVCC catches only write-write conflicts: an insert referencing a row a concurrent transaction deletes commits dangling (foreign keys don't help), and two writers acting on each other's stale reads both commit. `Storage::begin` is serial, as the scanner's transactions prune.

## Lexical search

- **Lexical search is BM25 over Tantivy indexes** (`CREATE INDEX … USING fts`): 1–3-grams for titles and person names, so part of a word matches; whole words for synopses. Titles, credits and synopses are separate queries merged in that order (`repo/search.rs`).
- **Turso consults an FTS index only for a single-table query.** A join, an `OR` across two indexes, or a `LIMIT` beside a multi-key `ORDER BY` silently falls back to a scan scoring 0; put each `fts_match` alone in a subquery.
- Build query strings from quoted words (`LexicalQuery`), never from raw input, which is query syntax.

## Derived and guarded data

- **`works.community_rating` is the store's to derive**: the normalized rating from the work's first `work_ratings` row in `rating_sources` order, which the server rewrites from `metadata.rating_sources` at every start (`set_rating_sources`, rederiving every work). `upsert_work` writes the caller's value only while `WorkField::CommunityRating` is locked, and rederives when the lock comes off, so no stale `Work` read elsewhere can put an old rating back. Never compute it in a service.
- **A season or episode is rated as its nearest rated ancestor**: its own `parental` tags if it has any, else its season's, else its series'. Providers rate only series. `accessible_work_predicate` (`repo/restrictions.rs`) is the one place a rating is checked; every visibility read goes through it.
- **`erase_all_data` empties every table but `schema_meta` and `server_reset`**, found in `sqlite_schema`, so a new table needs nothing. A table that must survive an erasure goes in `KEPT` (`repo/erasure.rs`).
