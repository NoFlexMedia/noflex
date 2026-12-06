# noflex-storage-turso

The Turso implementation of `Storage`, with its migrations in `migrations/`. The trait's own rules are in [`../noflex-storage/AGENTS.md`](../noflex-storage/AGENTS.md).

## Transactions

- **Turso runs in MVCC mode; every write is a `transact!` on a `Lane`** (`src/transaction.rs`). `Lane::Concurrent` is the default: a write-write conflict reruns the whole operation, so it must touch nothing but the database.
- **Deletes of referenced rows and checks spanning rows go on `Lane::Serial`.** MVCC catches only write-write conflicts: an insert referencing a row a concurrent transaction deletes commits dangling, foreign keys notwithstanding. `Storage::begin` is serial.

## Lexical search

- **Turso consults an FTS index only for a single-table query.** A join, an `OR` across two indexes, or a `LIMIT` beside a multi-key `ORDER BY` silently falls back to a scan scoring 0; put each `fts_match` alone in a subquery (`repo/search.rs`).
- Build query strings with `LexicalQuery`, never from raw input, which is query syntax.
- **`TursoOptions::encryption_key` encrypts every page, the MVCC log and the FTS indexes (AEGIS-256).** A database is made encrypted or not and opens only with its key. `VACUUM INTO` writes plaintext, so `backup_to` checkpoints under the schema gate and copies the sealed file instead.

## Derived and guarded data

- **`works.community_rating` is the store's to derive** from `work_ratings` in `rating_sources` order (`repo/ratings.rs`). `upsert_work` writes the caller's value only while `WorkField::CommunityRating` is locked. Never compute it in a service.
- **A Photos library is its owner's alone.** `photo_libraries` is the `libraries` subtype that makes it so: `accessible_work_predicate` and `visible_library_ids` let an administrator's pass stop there, and a grant to it does nothing. Deleting a user deletes their library first; the owner FK restricts so nothing can leave it behind as a server library.
- **A locked photo is no one's.** `accessible_work_predicate` refuses `photo_assets.locked` works to their owner too, and the timeline, checksum, derive and optimize reads leave them out; only `locked_photo_assets`, `locked_photo_assets_to_derive` and the saver's reads given `open_locked` read them. A new read of photos adds itself to `locked_photos_are_hidden_everywhere` in the conformance suite. Organizing writes (`change_assets`, the owner's `purge_trashed`, albums, links) skip them too, as `owner_changes_leave_locked_photos_alone` checks. Uploads, pairing and bursts match only on their own side of the folder: a checksum is unique per library and side (`UNIQUE (library_id, locked, checksum)`), so an upload from outside can't learn what's inside.
- **Sharing a photo is a grant in the predicate, never a copy** (`shared_photo_predicate`, `repo/photo_sharing.rs`): an album's owner and members see its items, a partner sees the owner's library from the share's `since` on, archived photos aside. Trashed and locked photos are their owner's alone. An album item is always from its adder's own library, so membership never reaches further into anyone's library; a member who leaves takes what they added.
- **Likes and comments are an album's, and read under `SHOWN`** (`repo/photo_social.rs`): a photo's show only while the album holds it neither trashed nor locked, a like counts only while its author is in the album, and a comment outlives its author's membership. The activity feed reads them from their own tables, never from `album_activity`, so taking one back takes it out of the feed.
- **A write recording files checks they're kept as it says** (`photo_locked::sealed_asset`, given a `SealedUnder`: plain, the library's key or the folder's, each key by check value) in its own transaction. It holds for a concurrent transaction too, as an asset's side of the folder, a folder's key and a library's key change only in serial ones.
- **A Photos file's form is its path's suffix** (`FileForm`: `.sealed`, `.locked` or plain), so converting a library is a query on paths (`repo/photo_encryption.rs`): never add a column that could disagree with the name. A library's data key is cleared only in `release_key`'s serial transaction, once it isn't encrypted and nothing outside its Locked Folder, no upload and no import under way, is sealed.
- **Purging trash deletes rows first and files after**: `purge_trashed` queues every sealed path in `photo_file_removals` in the same transaction, so a restart never strands a file.
- **A photo's file counts toward its owner's quota exactly when its `photo_files.source_id` is null**: an upload never has one, and a copy (optimized or extracted) loses it when the file it was made from is discarded. Never sum `media_files` of a Photos library directly.
- **How a photo is kept (`photo_assets.fidelity`) is resolved in the store** (`refresh_fidelity` in `repo/photo_saver.rs`): re-resolve after any rule above an asset changes. An album's rule goes between `fidelity_override` and `fidelity_hint`.
- **Captures that arrive apart are put together in `commit_photo_upload`'s serial transaction**, so a still and its clip landing at once still find each other.
- **Photos stay in Photos.** A listing that spans libraries (`list_works` without a library, categories, recommendations' features, media search, facets) adds `outside_photo_libraries`, so an owner's photos never show among films or a server's photo folders; only asking for the library itself, or the photo queries, reaches them.
- **`accessible_work_predicate` (`repo/restrictions.rs`) is the one place a parental rating is checked**; every visibility read goes through it.
- **Photos' analysis is read through its library** (`repo/photo_intelligence.rs`): every query names the library and joins `photo_assets`, and `ANALYSABLE` is the one fragment that keeps trashed photos out. Photo and detection vectors live in `embeddings` under target kinds `photo` and `detection`, which the text embedder's `prune_embeddings` leaves be.
- **A re-detected face keeps its person**: replacing a photo's detections carries each old one's cluster, owner placement and rejections to the new one covering it (IoU ≥ 0.5). Detections an owner placed (`by_user`) and confirmed clusters are never moved or dissolved by a clustering plan.
- **A partner share limited to people** (`partner_shares.people_only`) grants the owner's photos with a detection in one of `partner_share_people`'s clusters, in `shared_photo_predicate` and the partner's views alike (`SharedTo::filter`). Only the owner's own clusters can be named, and a merge carries them over.
- **`place` and `photo_label` tags are left out of `list_tags`**: they name what's in someone's photos, and are read only through their own library.
- **`erase_all_data` empties every table but `KEPT`** (`repo/erasure.rs`), so a new table needs nothing unless it must survive an erasure.
