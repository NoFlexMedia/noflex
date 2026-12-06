// SPDX-License-Identifier: AGPL-3.0-only
//
// Downloading an embedding model from a stand-in for the Hugging Face Hub: the
// repository listing, the graph, the weights only the graph names, checksums,
// and that nothing half-downloaded is left behind.

use std::{
    collections::HashMap,
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

use axum::{
    Json, Router,
    extract::{Path as UrlPath, State},
    http::StatusCode,
    routing::get,
};
use noflex_plugin_host::model_store::{ModelDownload, ModelDownloadPhase, ModelStore};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const SHA: &str = "0123456789abcdef0123456789abcdef01234567";

/// A graph whose weights live in `weights.bin`, as an ONNX graph names them.
fn graph() -> Vec<u8> {
    let mut bytes = b"onnx-graph-header".to_vec();
    bytes.extend_from_slice(b"\x0a\x08location\x12");
    bytes.push(11);
    bytes.extend_from_slice(b"weights.bin");
    bytes.extend_from_slice(b"rest-of-graph");
    bytes
}

struct Repo {
    files: HashMap<String, Vec<u8>>,
    /// Files whose advertised checksum is wrong.
    corrupt: Vec<String>,
}

async fn info(State(repo): State<Arc<Repo>>) -> Json<Value> {
    let siblings: Vec<Value> = repo
        .files
        .iter()
        .map(|(path, bytes)| {
            let mut sha = hex::encode(Sha256::digest(bytes));
            if repo.corrupt.contains(path) {
                sha = "0".repeat(64);
            }
            json!({"rfilename": path, "size": bytes.len(), "lfs": {"sha256": sha, "size": bytes.len()}})
        })
        .collect();
    Json(json!({"sha": SHA, "siblings": siblings}))
}

async fn file(
    State(repo): State<Arc<Repo>>,
    UrlPath((_owner, _name, revision, path)): UrlPath<(String, String, String, String)>,
) -> Result<Vec<u8>, StatusCode> {
    if revision != SHA {
        return Err(StatusCode::NOT_FOUND);
    }
    repo.files.get(&path).cloned().ok_or(StatusCode::NOT_FOUND)
}

async fn hub(files: &[(&str, Vec<u8>)], corrupt: &[&str]) -> String {
    let repo = Arc::new(Repo {
        files: files
            .iter()
            .map(|(path, bytes)| (path.to_string(), bytes.clone()))
            .collect(),
        corrupt: corrupt.iter().map(|path| path.to_string()).collect(),
    });
    let app = Router::new()
        .route("/api/models/{owner}/{name}/revision/{revision}", get(info))
        .route("/{owner}/{name}/resolve/{revision}/{*path}", get(file))
        .with_state(repo);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let address = listener.local_addr().expect("address");
    tokio::spawn(async move { axum::serve(listener, app).await });
    format!("http://{address}")
}

async fn finished(store: &ModelStore) -> ModelDownload {
    let started = Instant::now();
    loop {
        let download = store.download().expect("a download");
        if download.phase != ModelDownloadPhase::Downloading {
            return download;
        }
        assert!(started.elapsed() < Duration::from_secs(10), "download hung");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn leftovers(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .filter_map(|e| e.ok()?.file_name().into_string().ok())
                .collect()
        })
        .unwrap_or_default()
}

#[tokio::test]
async fn downloads_the_graph_its_weights_and_tokenizer() {
    let url = hub(
        &[
            ("onnx/model.onnx", graph()),
            ("onnx/weights.bin", vec![7; 4096]),
            ("onnx/model_fp16.onnx", b"another graph".to_vec()),
            ("onnx/unrelated.bin", vec![1; 64]),
            ("tokenizer.json", b"{}".to_vec()),
        ],
        &[],
    )
    .await;
    let dir = tempfile::tempdir().expect("tempdir");
    let store = Arc::new(ModelStore::new(Some(dir.path().to_path_buf())).with_hub_url(url));

    let repo = store.inspect("acme/embedder", "").await.expect("inspect");
    assert_eq!(repo.revision, SHA);
    assert_eq!(repo.folder, "acme--embedder--0123456");
    assert!(repo.has_tokenizer);
    let mut graphs: Vec<_> = repo.model_files.iter().map(|f| f.path.as_str()).collect();
    graphs.sort();
    assert_eq!(graphs, ["onnx/model.onnx", "onnx/model_fp16.onnx"]);

    store
        .start_download("acme/embedder", "main", "onnx/model.onnx")
        .await
        .expect("start");
    let download = finished(&store).await;
    assert_eq!(download.phase, ModelDownloadPhase::Done, "{download:?}");
    assert_eq!(download.bytes_done, download.bytes_total);

    let folder = dir.path().join("acme--embedder--0123456");
    assert_eq!(
        std::fs::read(folder.join("onnx/model.onnx")).unwrap(),
        graph()
    );
    assert_eq!(
        std::fs::read(folder.join("onnx/weights.bin"))
            .unwrap()
            .len(),
        4096
    );
    assert!(folder.join("tokenizer.json").is_file());
    // Only what the chosen graph needs.
    assert!(!folder.join("onnx/model_fp16.onnx").exists());
    assert!(!folder.join("onnx/unrelated.bin").exists());
    assert_eq!(leftovers(dir.path()), ["acme--embedder--0123456"]);

    let folders = store.folders().await.expect("folders");
    assert_eq!(folders.len(), 1);
    assert_eq!(folders[0].repo.as_deref(), Some("acme/embedder"));
    assert_eq!(folders[0].revision.as_deref(), Some(SHA));
    assert_eq!(folders[0].model_files, ["onnx/model.onnx"]);
    assert_eq!(folders[0].tokenizer_file.as_deref(), Some("tokenizer.json"));
}

#[tokio::test]
async fn a_corrupt_file_fails_the_download_and_leaves_nothing() {
    let url = hub(
        &[
            ("onnx/model.onnx", graph()),
            ("onnx/weights.bin", vec![7; 4096]),
            ("tokenizer.json", b"{}".to_vec()),
        ],
        &["onnx/weights.bin"],
    )
    .await;
    let dir = tempfile::tempdir().expect("tempdir");
    let store = Arc::new(ModelStore::new(Some(dir.path().to_path_buf())).with_hub_url(url));
    store
        .start_download("acme/embedder", "main", "onnx/model.onnx")
        .await
        .expect("start");
    let download = finished(&store).await;
    assert_eq!(download.phase, ModelDownloadPhase::Failed);
    assert!(download.error.unwrap().contains("weights.bin"));
    assert!(
        leftovers(dir.path()).is_empty(),
        "{:?}",
        leftovers(dir.path())
    );
}

#[tokio::test]
async fn refuses_what_it_cannot_use() {
    let url = hub(
        &[
            ("onnx/model.onnx", graph()),
            ("onnx/weights.bin", vec![7; 16]),
        ],
        &[],
    )
    .await;
    let dir = tempfile::tempdir().expect("tempdir");
    let store = Arc::new(ModelStore::new(Some(dir.path().to_path_buf())).with_hub_url(url));
    let no_tokenizer = store
        .start_download("acme/embedder", "main", "onnx/model.onnx")
        .await
        .expect_err("no tokenizer");
    assert!(no_tokenizer.to_string().contains("tokenizer.json"));
    let not_a_graph = store
        .start_download("acme/embedder", "main", "onnx/weights.bin")
        .await
        .expect_err("not a graph");
    assert!(not_a_graph.to_string().contains("no ONNX graph"));
    let bad_name = store
        .start_download("../etc", "main", "onnx/model.onnx")
        .await
        .expect_err("bad repo");
    assert!(bad_name.to_string().contains("owner/name"));
    assert!(store.download().is_none());
}
