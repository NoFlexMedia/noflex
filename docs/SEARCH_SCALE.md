<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Media search storage scale probe

This provides storage-side evidence for search performance requirement 1.14, not an end-to-end test or a performance threshold. Run from the checkout root on Linux, with GNU `time` and `timeout` on `PATH` inside the Nix shell. Use a scratch filesystem with room for the build and fixtures: the 1M case writes about 1.43 GiB of vector payloads alone, before database and index overhead. If `/tmp` is a tmpfs, use a disk-backed directory instead when comparing with the runs below.

```bash
(
  set -e
  run=$(mktemp -d /tmp/search-scale.XXXXXX)
  export run
  printf 'Scratch directory: %s\n' "$run"
  nix develop .#no-flutter --command bash -ec '
    gnu_time=$(type -P time)
    command -v timeout >/dev/null
    cd backend
    export CARGO_TARGET_DIR="$run/target"
    cargo build --locked --offline -j 8 --release -p noflex-storage-turso --example search_scale

    export TOKIO_WORKER_THREADS=8
    probe() {
      local label=$1 bound=$2
      shift 2
      export TMPDIR="$run/db-$label"
      mkdir -p "$TMPDIR" || return
      "$gnu_time" -o "$run/$label.time" \
        -f "wall_s=%e user_s=%U sys_s=%S cpu=%P peak_rss_KiB=%M exit=%x" \
        timeout --kill-after=5s "$bound" \
        "$run/target/release/examples/search_scale" "$@" \
        > "$run/$label.log" 2>&1
    }
    probe online-10k 120s 10000 8 128
    probe bulk-100k 240s --bulk 100000 8 24
    probe bulk-1m 240s --bulk 1000000 8 16 || test "$?" -eq 124
    probe bulk-10k-limit 120s --bulk 10000 8 24 100
  '
)
```

Omit `--offline` if Cargo's dependencies aren't cached. To run only one case, keep only that `probe` call. The 1M command allows the deadline exit (124) so the last case can still run. The example removes its temporary database on a normal exit; after a timeout, its files may remain in the printed scratch directory. Copy out the `.log` and `.time` files before removing that directory.

## What this measures

- Each size starts with a fresh unencrypted on-disk database and applies the normal migrations. The corpus size counts total work rows and there is one embedding per work. Two libraries hold copies of the same deterministic movie catalog; each non-admin account has a grant to just one library and can see half the rows. Seeding reports work upserts with live FTS maintenance (256 works per storage transaction) separately from individual embedding upserts. Both rates include synthetic data generation; neither measures scanning or model inference. `--bulk` instead loads work/embedding pairs in 2,048-pair SQL transactions with the two work FTS indexes dropped, then rebuilds them from the original migrated schema. It reports pairs loaded per second and each FTS build separately. These aren't comparable to online upsert rates. All search calls still go through the same public storage API.
- A request trace mixes exact and partial titles, synopsis-only terms, and lexical misses. Vector queries use synthetic, dense 384-dimensional topic vectors with per-work noise. The vector for each query is taken from the ungranted copy so access filtering matters even for the nearest hit. The probe checks for unexpected empty/nonempty results and for any hit outside the caller's library, not ranking quality or recall.
- Retrieval calls `Storage::search_lexical`, `Storage::search_vector`, and `Storage::search_hybrid` with a 20-hit limit. It runs the same trace serially and with eight concurrent clients on the default reader pool, each issuing a new request only after its last one completes. Initial serial warm-ups are excluded. Request latency includes pool waits and can include first use of additional connections; QPS uses the whole measured scenario, including result checks. The nearest-rank percentiles pool all query types in each mode. With 24 requests in each completed bulk scenario, p99 is the maximum observed. Neither p95 nor p99 at these sample sizes is a production SLO estimate.
- The optional comparison runs two additional serial hybrid traces on the same seeded database: a limit of 20 and the supplied limit (100 here). Each hybrid arm can return up to twice that limit to the fusion step (40 vs 200); this does not bound the number of rows considered by the engine.
- GNU `time` wraps `timeout` and the probe, not the build. CPU is user plus system time as a percentage of wall time, and peak RSS is the run's maximum resident set, not query-only memory. Both include setup, seeding, and any warm-ups and reads the run reaches. `TOKIO_WORKER_THREADS=8` sets the runtime worker count, not a CPU quota.
- This is storage retrieval, not GraphQL, work hydration, network or embedding provider latency. Text vectors traverse the media cosine-distance path; Photos semantic search instead uses a library-scoped in-memory int8 candidate index and exact reranking. Photos, playback, scanning, and contention with those jobs in the same server are not benchmarked. Template text, library grants without parental ratings, no credits or episode hierarchies, and synthetic vectors do not reproduce a real catalog or query distribution.

## Measurements

Linux, Ryzen Threadripper PRO 5955WX (16 cores, 32 logical CPUs), 125 GiB RAM, Btrfs on NVMe. Cargo `--release` with workspace defaults (thin LTO), Nix `no-flutter`, Rust 1.100.0 and the pinned Turso fork `6ecaf3f2`. These were single runs on a shared developer host with other builds and activity, not on an idle or dedicated production system. The 10k online run used `36a35d7e` with in-progress relevance changes (`repo/search.rs` git blob `f13241cf`, storage `search.rs` blob `48c887fb`); its executable preceded the bulk-only fixture option and optional result-limit comparison. The bulk runs built from the later relevance state (`repo/search.rs` blob `6fa986ab`, storage `search.rs` blob `f4851888`), so size-to-size comparisons are not controlled for ranking code or FTS layout.

| Corpus and fixture | Work/embedding seed and index | Process wall | CPU user / sys | Peak RSS |
| --- | --- | ---: | ---: | ---: |
| 10k, online | Works + live FTS: 45.56 s (219.5/s); embeddings: 6.03 s (1,659.4/s) | 105.74 s | 139.77 / 6.27 s (138%) | 184,776 KiB |
| 10k, bulk + limit comparison | Load: 1.80 s (5,563.3 pairs/s); title FTS: 0.15 s (66,838/s); synopsis FTS: 0.05 s (185,167/s) | 22.78 s | 28.99 / 0.84 s (130%) | 153,032 KiB |
| 100k, bulk | Load: 19.61 s (5,099.2 pairs/s); title FTS: 1.64 s (61,145/s); synopsis FTS: 0.70 s (141,945/s) | 145.26 s | 219.43 / 8.67 s (157%) | 262,312 KiB |
| 1M, bulk; timed out | All 1,000,000 pairs committed in 221.47 s (4,515.3 pairs/s); title FTS started but did not finish; synopsis FTS not started | 240.02 s | 206.83 / 19.11 s (94%) | 758,940 KiB |

Retrieval latency is **p50 / p95 / p99 in ms**. Samples are per client-count scenario, not per worker.

| Corpus | Mode | Samples | 1 client (ms) | 8 clients (ms) | QPS, 1 / 8 |
| --- | --- | ---: | ---: | ---: | ---: |
| 10k online | Lexical | 128 | 14.86 / 33.43 / 36.36 | 14.38 / 28.92 / 31.37 | 60.35 / 266.85 |
| 10k online | Vector | 128 | 123.16 / 170.22 / 178.53 | 253.74 / 353.20 / 384.40 | 7.87 / 19.30 |
| 10k online | Hybrid | 128 | 156.50 / 197.01 / 224.03 | 203.97 / 346.48 / 361.24 | 6.42 / 20.80 |
| 10k bulk | Lexical | 24 | 15.52 / 22.45 / 26.80 | 21.90 / 27.20 / 27.53 | 67.76 / 227.02 |
| 10k bulk | Vector | 24 | 161.67 / 189.77 / 197.28 | 184.04 / 249.75 / 291.62 | 6.45 / 23.30 |
| 10k bulk | Hybrid | 24 | 132.59 / 185.72 / 190.96 | 174.08 / 260.87 / 312.43 | 6.95 / 22.67 |
| 100k bulk | Lexical | 24 | 15.16 / 107.97 / 124.10 | 22.92 / 201.89 / 206.66 | 27.85 / 87.56 |
| 100k bulk | Vector | 24 | 1615.11 / 2611.58 / 2932.39 | 2559.41 / 3159.94 / 3209.38 | 0.59 / 2.03 |
| 100k bulk | Hybrid | 24 | 1371.50 / 1689.44 / 1894.62 | 2252.79 / 2845.36 / 3066.99 | 0.72 / 2.20 |

The 1M process hit the 240 s deadline during title FTS creation (exit 124). No 1M retrieval scenario started; the planned 16 samples per scenario are not measurements.

The 10k bulk fixture also ran two extra serial hybrid traces against the same populated DB, in this order. This measures the storage limit change, not API pagination correctness or client-visible latency.

| Storage limit | Candidate limit per arm | Samples | p50 / p95 / p99 (ms) | QPS |
| ---: | ---: | ---: | ---: | ---: |
| 20 | 40 | 24 | 135.86 / 157.56 / 158.30 | 7.24 |
| 100 | 200 | 24 | 179.05 / 230.49 / 240.51 | 5.46 |
