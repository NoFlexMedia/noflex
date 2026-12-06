// SPDX-License-Identifier: AGPL-3.0-only
//
// Downloading an accelerator pack from a stand-in for PyPI: only the pinned
// wheel, verified, with its package directory kept and the rest left out.

use std::{
    io::Write,
    sync::Arc,
    time::{Duration, Instant},
};

use axum::{Router, routing::get};
use noflex_inference::{
    DeviceKind, InstallPhase, PackSource, PackStore, Vendor,
    packs::{Pack, catalog_for},
};
use sha2::{Digest, Sha256};

/// A wheel holding the provider library, a helper it loads, its Python and its
/// metadata.
fn wheel() -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (name, body) in [
        ("fake_ep/libprovider.so", &b"provider"[..]),
        ("fake_ep/libhelper.so.1", b"helper"),
        ("fake_ep/__init__.py", b"import ctypes"),
        ("fake_ep-1.0.dist-info/METADATA", b"Name: fake-ep"),
    ] {
        zip.start_file(name, options).unwrap();
        zip.write_all(body).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn pins(url: &str, sha256: &str, size: usize) -> String {
    format!(
        r#"
[[pack]]
id = "fake"
name = "Fake"
summary = "For tests."
vendors = ["nvidia"]
kinds = ["gpu"]
rank = 10
license = "MIT"
dir = "fake_ep"

[[pack.build]]
target = "test"
url = "{url}"
sha256 = "{sha256}"
size = {size}
unpacked = 14
library = "libprovider.so"
"#
    )
}

async fn serve(body: Vec<u8>) -> String {
    let app = Router::new().route("/fake.whl", get(move || async move { body.clone() }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await });
    format!("http://{address}/fake.whl")
}

fn store(pack: Pack, dir: &std::path::Path) -> Arc<PackStore> {
    Arc::new(PackStore::with_catalog(
        vec![pack],
        None,
        None,
        Some(dir.to_path_buf()),
    ))
}

async fn settle(store: &PackStore) {
    let started = Instant::now();
    while store
        .install("fake")
        .is_some_and(|i| i.phase != InstallPhase::Failed)
    {
        assert!(started.elapsed() < Duration::from_secs(10), "download hung");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn installs_the_package_directory_and_removes_it() {
    let body = wheel();
    let sha = hex::encode(Sha256::digest(&body));
    let url = serve(body.clone()).await;
    let pack = catalog_for(&pins(&url, &sha, body.len()), "test").remove(0);
    assert_eq!(pack.vendors, [Vendor::Nvidia]);
    assert_eq!(pack.kinds, [DeviceKind::Gpu]);
    let dir = tempfile::tempdir().unwrap();
    let store = store(pack.clone(), dir.path());
    assert!(store.locate(&pack).is_none());

    let done = Arc::new(std::sync::Mutex::new(false));
    let flag = Arc::clone(&done);
    store
        .start_install("fake", move || *flag.lock().unwrap() = true)
        .unwrap();
    assert!(store.start_install("fake", || {}).is_err(), "one at a time");
    settle(&store).await;
    assert!(*done.lock().unwrap(), "loads once installed");
    assert!(store.install("fake").is_none());

    let (folder, source) = store.locate(&pack).expect("installed");
    assert_eq!(source, PackSource::Downloaded);
    assert_eq!(
        std::fs::read(folder.join("libprovider.so")).unwrap(),
        b"provider"
    );
    assert!(folder.join("libhelper.so.1").is_file());
    assert!(!folder.join("__init__.py").exists());
    let mut left: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    left.sort();
    assert_eq!(left, ["fake"], "no staging left behind");

    store.remove("fake").await.unwrap();
    assert!(store.locate(&pack).is_none());
    assert!(store.remove("fake").await.is_err());
}

#[tokio::test]
async fn a_corrupt_wheel_fails_and_leaves_nothing() {
    let body = wheel();
    let url = serve(body.clone()).await;
    let pack = catalog_for(&pins(&url, &"0".repeat(64), body.len()), "test").remove(0);
    let dir = tempfile::tempdir().unwrap();
    let store = store(pack.clone(), dir.path());
    store
        .start_install("fake", || panic!("not installed"))
        .unwrap();
    settle(&store).await;
    let install = store.install("fake").expect("failed download kept");
    assert_eq!(install.phase, InstallPhase::Failed);
    assert!(install.error.unwrap().contains("checksum"));
    assert!(store.locate(&pack).is_none());
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    // A failed download can be tried again.
    store.start_install("fake", || {}).unwrap();
    store.cancel_install("fake").await;
}

#[tokio::test]
async fn an_old_download_is_offered_for_replacement() {
    let body = wheel();
    let sha = hex::encode(Sha256::digest(&body));
    let pack = catalog_for(&pins("http://unused", &sha, body.len()), "test").remove(0);
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("fake");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("libprovider.so"), b"old").unwrap();
    std::fs::write(folder.join(".pack-sha256"), "1".repeat(64)).unwrap();
    let store = store(pack.clone(), dir.path());
    assert!(store.locate(&pack).is_none());
    std::fs::write(folder.join(".pack-sha256"), &sha).unwrap();
    assert!(store.locate(&pack).is_some());
}
