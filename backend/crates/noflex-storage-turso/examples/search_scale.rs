// SPDX-License-Identifier: AGPL-3.0-only

//! Opt-in on-disk media search probe. See `docs/SEARCH_SCALE.md` for invocation.

use std::{
    env,
    error::Error,
    io,
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

use noflex_core::{
    EmbeddingTarget, LibraryId, MetadataStatus, UserId, UserRole, WorkId, WorkKind,
    text::title_sort_key,
};
use noflex_storage::{
    Storage,
    canonical::canonical_timestamp,
    domain::{Library, LibraryKind, User, Work},
    query::{HybridQuery, SearchFilters, SearchMode},
};
use noflex_storage_turso::TursoStore;
use time::OffsetDateTime;
use tokio::{sync::Barrier, task::JoinSet};
use turso::{Builder, params};
use uuid::Uuid;

const DIMENSIONS: usize = 384;
const NAMESPACE: &str = "work_text";
const MODEL: &str = "synthetic-384";
const LIMIT: u32 = 20;
const ONLINE_BATCH: usize = 256;
const BULK_BATCH: usize = 2048;
const ID_PREFIX: u128 = 0x018b_cfe5_6800_7000_8000_0000_0000_0000;
const TITLES: [&str; 16] = [
    "Amber", "Black", "Broken", "Crimson", "Empty", "Fading", "Hidden", "Last", "Lost", "Northern",
    "Paper", "Quiet", "Silver", "Still", "Summer", "Winter",
];
const PLACES: [&str; 16] = [
    "Bridge", "Cabin", "City", "Coast", "Crossing", "Fields", "Gate", "Harbor", "House", "Island",
    "Road", "Sky", "Station", "Tower", "Valley", "Waters",
];
const THEMES: [&str; 16] = [
    "archaeologist",
    "blacksmith",
    "cartographer",
    "detective",
    "engineer",
    "fisherman",
    "geologist",
    "historian",
    "illusionist",
    "journalist",
    "linguist",
    "musician",
    "navigator",
    "projectionist",
    "scientist",
    "translator",
];
const SETTINGS: [&str; 8] = [
    "a mining town",
    "a remote village",
    "an abandoned observatory",
    "an isolated farm",
    "an old theater",
    "a mountain pass",
    "a border outpost",
    "a desert settlement",
];
const PLOTS: [&str; 4] = [
    "decipher a letter that was never meant to arrive",
    "follow the trail of a missing friend",
    "recover a collection thought lost in a fire",
    "uncover who has been leaving messages after dark",
];

type Result<T> = std::result::Result<T, Box<dyn Error + Send + Sync>>;

fn mix(mut x: u64) -> u64 {
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

fn title_parts(pair: usize) -> (&'static str, &'static str) {
    let hash = mix(pair as u64) as usize;
    (
        TITLES[hash % TITLES.len()],
        PLACES[(hash >> 4) % PLACES.len()],
    )
}

fn theme(pair: usize) -> usize {
    (mix(pair as u64) >> 8) as usize % THEMES.len()
}

fn work_id(row: usize) -> WorkId {
    WorkId::from_uuid(Uuid::from_u128(ID_PREFIX | row as u128))
}

/// Each title has a copy on either side of the library grants, so unfiltered
/// retrieval competes for the same hits rather than just unrelated rows.
fn work(row: usize, libraries: &[LibraryId; 2]) -> Work {
    let pair = row / 2;
    let (first, second) = title_parts(pair);
    let title = format!("{first} {second} {pair:07}");
    let hash = mix(pair as u64) as usize;
    let at = OffsetDateTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000 + pair as u64);
    Work {
        id: work_id(row),
        kind: WorkKind::Movie,
        parent_id: None,
        library_id: libraries[row % 2],
        sort_title: title.to_lowercase(),
        title,
        year: Some(1950 + (hash % 75) as i32),
        release_date: None,
        overview: Some(format!(
            "A {} travels to {} to {}. As rumors spread, a former ally offers help at a price.",
            THEMES[theme(pair)],
            SETTINGS[(hash >> 12) % SETTINGS.len()],
            PLOTS[(hash >> 15) % PLOTS.len()]
        )),
        tagline: None,
        original_title: None,
        community_rating: None,
        external_ids: vec![],
        index_number: None,
        index_end: None,
        parent_index: None,
        metadata_status: MetadataStatus::Unconfirmed,
        locked_fields: vec![],
        metadata_provider: None,
        scan_key: None,
        added_at: at,
        updated_at: at,
    }
}

/// Dense topic centroids plus per-work noise; neither a model nor a relevance corpus.
fn vector(row: usize) -> [f32; DIMENSIONS] {
    let topic = theme(row / 2) as u64;
    let sample = |seed: u64| ((mix(seed) >> 48) as f32 / 32768.0) - 1.0;
    std::array::from_fn(|dim| {
        sample(topic * DIMENSIONS as u64 + dim as u64)
            + 0.25 * sample(((row as u64 + 1) << 32) | dim as u64)
    })
}

async fn create_viewers(
    store: &dyn Storage,
    clients: usize,
) -> Result<([LibraryId; 2], Vec<UserId>)> {
    let mut libraries = [LibraryId::from_uuid(Uuid::nil()); 2];
    for (i, id) in libraries.iter_mut().enumerate() {
        *id = LibraryId::from_uuid(Uuid::from_u128(ID_PREFIX | (1 << 32) | i as u128));
        store
            .upsert_library(&Library {
                id: *id,
                name: format!("Films {i}"),
                kind: LibraryKind::Movies,
                ..Default::default()
            })
            .await?;
    }
    let mut users = Vec::new();
    for i in 0..clients {
        let id = UserId::from_uuid(Uuid::from_u128(ID_PREFIX | (2 << 32) | i as u128));
        store
            .upsert_user(&User {
                id,
                username: format!("viewer-{i}"),
                display_name: None,
                password_hash: String::new(),
                is_admin: false,
                role: UserRole::User,
                created_at: OffsetDateTime::UNIX_EPOCH,
                avatar_updated_at: None,
                has_pin: false,
                browses_people: false,
            })
            .await?;
        store.grant_library_access(id, libraries[i % 2]).await?;
        users.push(id);
    }
    Ok((libraries, users))
}

async fn seed_online(store: &dyn Storage, works: usize, libraries: &[LibraryId; 2]) -> Result<()> {
    let mut phase = Progress::new("works+fts", works);
    for start in (0..works).step_by(ONLINE_BATCH) {
        let end = (start + ONLINE_BATCH).min(works);
        let mut tx = store.begin().await?;
        for row in start..end {
            tx.upsert_work(&work(row, libraries)).await?;
        }
        tx.commit().await?;
        phase.report(end);
    }

    let mut phase = Progress::new("embeddings", works);
    for row in 0..works {
        store
            .upsert_embedding(
                EmbeddingTarget::Work(work_id(row)),
                NAMESPACE,
                MODEL,
                &vector(row),
            )
            .await?;
        phase.report(row + 1);
    }
    Ok(())
}

/// Bulk-load a fresh migrated fixture without maintaining Tantivy segments on
/// each commit. Recreate the two indexes from the schema, not copies of the DDL.
async fn seed_bulk(path: &Path, works: usize, libraries: &[LibraryId; 2]) -> Result<()> {
    let path = path
        .to_str()
        .ok_or_else(|| io::Error::other("database path isn't UTF-8"))?;
    let db = Builder::new_local(path)
        .experimental_index_method(true)
        .build()
        .await?;
    let conn = db.connect()?;
    conn.execute("PRAGMA foreign_keys = ON", ()).await?;
    let mut indexes = Vec::new();
    let mut schema = conn
        .prepare("SELECT sql FROM sqlite_schema WHERE name = ?1 AND type = 'index'")
        .await?;
    for name in ["works_title_fts", "works_overview_fts"] {
        let sql = schema.query_row([name]).await?.get::<String>(0)?;
        indexes.push((name, sql));
    }
    drop(schema);
    for (name, _) in &indexes {
        conn.execute(format!("DROP INDEX {name}"), ()).await?;
    }
    let mut insert_work = conn.prepare(
        "INSERT INTO works (id, kind, library_id, title, sort_title, overview, year, added_at, updated_at, root_id, title_key) \
         VALUES (?1, 'movie', ?2, ?3, ?4, ?5, ?6, ?7, ?7, ?1, ?8)",
    ).await?;
    let mut insert_vector = conn.prepare(
        "INSERT INTO embeddings (target_kind, target_id, namespace, model_id, dimensions, vector_blob, updated_at) \
         VALUES ('work', ?1, ?2, ?3, ?4, ?5, ?6)",
    ).await?;
    let mut phase = Progress::new("bulk-works+embeddings", works);
    for start in (0..works).step_by(BULK_BATCH) {
        let end = (start + BULK_BATCH).min(works);
        conn.execute("BEGIN IMMEDIATE", ()).await?;
        for row in start..end {
            let work = work(row, libraries);
            let id = work.id.into_uuid().as_bytes().to_vec();
            let library = work.library_id.into_uuid().as_bytes().to_vec();
            let at = canonical_timestamp(work.added_at);
            let key = title_sort_key(&work.title);
            insert_work
                .execute(params![
                    id.clone(),
                    library,
                    work.title,
                    work.sort_title,
                    work.overview,
                    work.year,
                    at.clone(),
                    key
                ])
                .await?;
            let bytes: Vec<u8> = vector(row).into_iter().flat_map(f32::to_le_bytes).collect();
            insert_vector
                .execute(params![id, NAMESPACE, MODEL, DIMENSIONS as i64, bytes, at])
                .await?;
        }
        conn.execute("COMMIT", ()).await?;
        phase.report(end);
    }
    for (name, sql) in indexes {
        let mut phase = Progress::new(name, works);
        conn.execute(sql, ()).await?;
        phase.report(works);
    }
    Ok(())
}

struct Progress {
    name: &'static str,
    total: usize,
    start: Instant,
    last: Instant,
}

impl Progress {
    fn new(name: &'static str, total: usize) -> Self {
        println!("seeding phase={name} target={total}");
        let start = Instant::now();
        Self {
            name,
            total,
            start,
            last: start,
        }
    }

    fn report(&mut self, count: usize) {
        if count == self.total || self.last.elapsed() >= Duration::from_secs(5) {
            let seconds = self.start.elapsed().as_secs_f64();
            println!(
                "seed phase={} rows={count}/{} wall_s={seconds:.2} rows_s={:.1}",
                self.name,
                self.total,
                count as f64 / seconds,
            );
            self.last = Instant::now();
        }
    }
}

struct Request {
    query: HybridQuery,
    cohort: usize,
    miss: bool,
}

impl Request {
    fn new(sample: usize, works: usize, users: &[UserId], limit: u32) -> Self {
        let user = sample % users.len();
        let cohort = user % 2;
        let pair = mix(sample as u64 + 1) as usize % (works / 2);
        let (first, second) = title_parts(pair);
        let case = (sample / users.len() + user) % 4;
        let text = match case {
            0 => format!("{first} {second} {pair:07}"),
            1 => format!("{first} {}", &second[..3]),
            2 => THEMES[theme(pair)].to_string(),
            _ => "xylophonic zeppelin".to_string(),
        };
        Self {
            query: HybridQuery {
                access_user_id: Some(users[user]),
                text,
                // Give the ungranted copy the closest vector on purpose.
                query_vector: Some(vector(2 * pair + 1 - cohort).to_vec()),
                vector_namespace: NAMESPACE.to_string(),
                filters: SearchFilters::default(),
                limit,
                mode: SearchMode::Hybrid,
            },
            cohort,
            miss: case == 3,
        }
    }

    async fn run(&self, store: &dyn Storage, mode: SearchMode, works: usize) -> Result<Duration> {
        let q = &self.query;
        let vector = q
            .query_vector
            .as_deref()
            .ok_or_else(|| io::Error::other("missing query vector"))?;
        let started = Instant::now();
        let elapsed = match mode {
            SearchMode::Lexical => {
                let hits = store
                    .search_lexical(&q.text, &q.filters, q.access_user_id, q.limit)
                    .await?;
                let elapsed = started.elapsed();
                self.check(hits.iter().map(|hit| hit.work), works, self.miss)?;
                elapsed
            }
            SearchMode::Vector => {
                let hits = store
                    .search_vector(
                        &q.vector_namespace,
                        vector,
                        &q.filters,
                        q.access_user_id,
                        q.limit,
                    )
                    .await?;
                let elapsed = started.elapsed();
                self.check(hits.iter().map(|hit| hit.work), works, false)?;
                elapsed
            }
            SearchMode::Hybrid => {
                let hits = store.search_hybrid(q).await?;
                let elapsed = started.elapsed();
                self.check(hits.iter().map(|hit| hit.work), works, false)?;
                elapsed
            }
        };
        Ok(elapsed)
    }

    fn check(
        &self,
        mut hits: impl ExactSizeIterator<Item = WorkId>,
        works: usize,
        miss: bool,
    ) -> Result<()> {
        if hits.len() > self.query.limit as usize || (hits.len() == 0) != miss {
            return Err(io::Error::other(format!(
                "unexpected hit count {} for {:?}",
                hits.len(),
                self.query.text
            ))
            .into());
        }
        if hits.any(|id| {
            let row = id.into_uuid().as_u128() ^ ID_PREFIX;
            row >= works as u128 || row % 2 != self.cohort as u128
        }) {
            return Err(
                io::Error::other("search returned a work outside the caller's library").into(),
            );
        }
        Ok(())
    }
}

/// Each worker issues one request at a time. Compare identical traces at one
/// and many clients, not an open-loop arrival rate.
async fn measure(
    store: &Arc<dyn Storage>,
    requests: &Arc<[Request]>,
    mode: SearchMode,
    clients: usize,
    works: usize,
) -> Result<()> {
    let limit = requests[0].query.limit;
    println!(
        "querying mode={mode:?} clients={clients} limit={limit} requests={}",
        requests.len()
    );
    for request in requests.iter().take(clients) {
        request.run(store.as_ref(), mode, works).await?;
    }
    let start = Arc::new(Barrier::new(clients + 1));
    let mut tasks = JoinSet::new();
    for client in 0..clients {
        let (store, requests, start) = (store.clone(), requests.clone(), start.clone());
        tasks.spawn(async move {
            start.wait().await;
            let mut times = Vec::new();
            for request in requests.iter().skip(client).step_by(clients) {
                times.push(request.run(store.as_ref(), mode, works).await?);
            }
            Ok::<_, Box<dyn Error + Send + Sync>>(times)
        });
    }
    let wall = Instant::now();
    start.wait().await;
    let mut times = Vec::with_capacity(requests.len());
    while let Some(task) = tasks.join_next().await {
        times.extend(task??);
    }
    let seconds = wall.elapsed().as_secs_f64();
    times.sort_unstable();
    let percentile = |p: usize| times[(p * times.len()).div_ceil(100) - 1].as_secs_f64() * 1000.0;
    println!(
        "query mode={mode:?} clients={clients} limit={limit} n={} wall_s={seconds:.2} qps={:.2} p50_ms={:.2} p95_ms={:.2} p99_ms={:.2}",
        times.len(),
        times.len() as f64 / seconds,
        percentile(50),
        percentile(95),
        percentile(99),
    );
    Ok(())
}

#[tokio::main]
async fn main() -> Result<()> {
    let mut args = env::args().skip(1).peekable();
    let bulk = args.peek().is_some_and(|arg| arg == "--bulk");
    if bulk {
        args.next();
    }
    let args: Vec<usize> = args
        .map(|arg| arg.parse())
        .collect::<std::result::Result<_, _>>()?;
    let [works, rest @ ..] = args.as_slice() else {
        return Err(io::Error::other(
            "usage: search_scale [--bulk] WORKS [CLIENTS=8 [REQUESTS=96 [COMPARE_LIMIT]]]",
        )
        .into());
    };
    let works = *works;
    let clients = rest.first().copied().unwrap_or(8);
    let samples = rest.get(1).copied().unwrap_or(96);
    let comparison = rest.get(2).copied();
    if !(100..=1_000_000).contains(&works)
        || !works.is_multiple_of(2)
        || !(2..=64).contains(&clients)
        || samples < clients
        || !samples.is_multiple_of(4)
        || comparison.is_some_and(|limit| !(1..=100).contains(&limit))
        || rest.len() > 3
    {
        return Err(io::Error::other("use 100..=1000000 even works, 2..=64 clients, requests divisible by four and at least clients, and an optional comparison limit in 1..=100").into());
    }

    let temp = tempfile::Builder::new().prefix("search-scale-").tempdir()?;
    let path = temp.path().join("medialib.db");
    println!(
        "works={works} bulk={bulk} dimensions={DIMENSIONS} limit={LIMIT} database={}",
        path.display()
    );
    let mut store: Arc<dyn Storage> = Arc::new(TursoStore::open(&path).await?);
    store.migrate().await?;
    let (libraries, users) = create_viewers(store.as_ref(), clients).await?;
    if bulk {
        drop(store);
        seed_bulk(&path, works, &libraries).await?;
        store = Arc::new(TursoStore::open(&path).await?);
    } else {
        seed_online(store.as_ref(), works, &libraries).await?;
    }
    let trace = |limit| {
        (0..samples)
            .map(|i| Request::new(i, works, &users, limit))
            .collect::<Arc<[_]>>()
    };
    let requests = trace(LIMIT);
    for mode in [SearchMode::Lexical, SearchMode::Vector, SearchMode::Hybrid] {
        for count in [1, clients] {
            measure(&store, &requests, mode, count, works).await?;
        }
    }
    if let Some(limit) = comparison {
        println!("comparing serial hybrid limit={LIMIT} vs {limit}");
        measure(&store, &requests, SearchMode::Hybrid, 1, works).await?;
        measure(&store, &trace(limit as u32), SearchMode::Hybrid, 1, works).await?;
    }
    Ok(())
}
