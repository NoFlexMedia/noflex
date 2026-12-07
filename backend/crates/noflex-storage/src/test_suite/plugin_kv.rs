// SPDX-License-Identifier: AGPL-3.0-only

use time::{Duration, OffsetDateTime, macros::offset};

use crate::{
    PLUGIN_KV_MAX_BYTES, PLUGIN_KV_MAX_RECORDS, PluginKvApply, PluginKvEntry, PluginKvOp,
    PluginKvScope::{self, Plugin, User},
    PluginKvUsage, Storage,
};

/// Checks plugin KV isolation, atomic batches, expiration and shared quotas.
pub(super) async fn run<S: Storage + ?Sized>(store: &S) {
    isolation_and_pages(store).await;
    checks_and_expiry(store).await;
    record_quota(store).await;
    byte_quota(store).await;
}

fn put(key: &str, value: &[u8]) -> PluginKvOp {
    PluginKvOp::Put {
        key: key.into(),
        value: value.to_vec(),
        expires_at: None,
    }
}

fn delete(key: &str) -> PluginKvOp {
    PluginKvOp::Delete { key: key.into() }
}

fn check(key: &str, revision: Option<String>) -> PluginKvOp {
    PluginKvOp::Check {
        key: key.into(),
        revision,
    }
}

async fn apply<S: Storage + ?Sized>(
    store: &S,
    plugin: &str,
    scope: PluginKvScope,
    ops: &[PluginKvOp],
) -> PluginKvApply {
    store
        .plugin_kv_apply(plugin, scope, ops)
        .await
        .expect("KV batch")
}

async fn get<S: Storage + ?Sized>(
    store: &S,
    plugin: &str,
    scope: PluginKvScope,
    key: &str,
) -> Option<PluginKvEntry> {
    store
        .plugin_kv_get(plugin, scope, key)
        .await
        .expect("KV get")
}

async fn usage<S: Storage + ?Sized>(store: &S, plugin: &str) -> PluginKvUsage {
    store.plugin_kv_usage(plugin).await.expect("KV usage")
}

async fn isolation_and_pages<S: Storage + ?Sized>(store: &S) {
    let plugin = "kv-owned";
    let other = "kv-other";
    let alice = super::make_user("kv-alice", false);
    let bob = super::make_user("kv-bob", false);
    store.upsert_user(&alice).await.expect("alice");
    store.upsert_user(&bob).await.expect("bob");

    let prefix = "é%_\0";
    let x = format!("{prefix}a");
    let y = format!("{prefix}b");
    let z = format!("{prefix}é");
    let writes = [
        (plugin, Plugin, &[0, 255][..]),
        (plugin, User(alice.id), b"alice"),
        (plugin, User(bob.id), b"bob"),
        (other, User(alice.id), b"other"),
    ];
    for (plugin, scope, value) in writes {
        assert_eq!(
            apply(store, plugin, scope, &[put(&x, value)]).await,
            PluginKvApply::Applied
        );
    }
    for (plugin, scope, value) in writes {
        assert_eq!(
            get(store, plugin, scope, &x).await.expect("record").value,
            value
        );
    }
    assert_eq!(get(store, other, Plugin, &x).await, None);
    assert_eq!(get(store, other, User(bob.id), &x).await, None);
    assert_eq!(
        apply(
            store,
            plugin,
            Plugin,
            &[put(&z, b""), put("é-ab", b""), put(&y, b"")]
        )
        .await,
        PluginKvApply::Applied
    );

    let page = store
        .plugin_kv_list(plugin, Plugin, prefix, None, 2)
        .await
        .expect("first page");
    assert_eq!(
        page.iter().map(|e| e.key.as_str()).collect::<Vec<_>>(),
        [x.as_str(), y.as_str()]
    );
    let cursor = &page.last().expect("last key").key;
    assert_eq!(
        apply(store, plugin, Plugin, &[delete(cursor)]).await,
        PluginKvApply::Applied
    );
    let page = store
        .plugin_kv_list(plugin, Plugin, prefix, Some(cursor), 2)
        .await
        .expect("resume after deleted key");
    assert_eq!(
        page.iter().map(|e| e.key.as_str()).collect::<Vec<_>>(),
        [z.as_str()]
    );
    assert_eq!(
        store
            .plugin_kv_list(plugin, User(alice.id), prefix, None, 10)
            .await
            .expect("alice's keys")
            .len(),
        1
    );
    assert_eq!(
        usage(store, plugin).await,
        PluginKvUsage {
            records: 5,
            bytes: (x.len() * 3 + z.len() + "é-ab".len() + 2 + 5 + 3) as u64
        }
    );

    store.delete_user(alice.id).await.expect("delete alice");
    assert_eq!(get(store, plugin, User(alice.id), &x).await, None);
    assert_eq!(usage(store, other).await, PluginKvUsage::default());
    assert!(
        store
            .plugin_kv_apply(plugin, User(alice.id), &[put(&x, b"orphan")])
            .await
            .is_err()
    );
    assert_eq!(usage(store, plugin).await.records, 4);

    assert_eq!(
        apply(store, other, Plugin, &[put(&x, b"other")]).await,
        PluginKvApply::Applied
    );
    let before = usage(store, plugin).await;
    assert_eq!(
        store.clear_plugin_kv(plugin).await.expect("clear plugin"),
        before
    );
    assert_eq!(
        store.clear_plugin_kv(plugin).await.expect("already clear"),
        PluginKvUsage::default()
    );
    assert_eq!(usage(store, plugin).await, PluginKvUsage::default());
    assert_eq!(usage(store, other).await.records, 1);
    assert_eq!(get(store, plugin, User(bob.id), &x).await, None);
    store.clear_plugin_kv(other).await.expect("clear other");
    store.delete_user(bob.id).await.expect("delete bob");
}

async fn checks_and_expiry<S: Storage + ?Sized>(store: &S) {
    let plugin = "kv-checks";
    let expires_at = (OffsetDateTime::now_utc() + Duration::seconds(1)).to_offset(offset!(+05:30));
    assert_eq!(
        apply(
            store,
            plugin,
            Plugin,
            &[
                PluginKvOp::Put {
                    key: "a".into(),
                    value: vec![42],
                    expires_at: Some(expires_at)
                },
                put("b", b"fixed"),
            ]
        )
        .await,
        PluginKvApply::Applied
    );
    let first = get(store, plugin, Plugin, "b").await.expect("b");
    let stale = get(store, plugin, Plugin, "a")
        .await
        .expect("before expiration");
    assert_eq!(stale.expires_at, Some(expires_at));

    tokio::time::sleep(
        (expires_at - OffsetDateTime::now_utc())
            .max(Duration::ZERO)
            .unsigned_abs()
            + std::time::Duration::from_millis(10),
    )
    .await;
    assert_eq!(get(store, plugin, Plugin, "a").await, None);
    let page = store
        .plugin_kv_list(plugin, Plugin, "", None, 1)
        .await
        .expect("live first page");
    assert_eq!(page.as_slice(), std::slice::from_ref(&first));
    assert_eq!(
        usage(store, plugin).await,
        PluginKvUsage {
            records: 1,
            bytes: 6
        }
    );

    assert_eq!(
        apply(
            store,
            plugin,
            Plugin,
            &[
                put("extra", b"must roll back"),
                delete("b"),
                check("a", Some(stale.revision.clone())),
            ]
        )
        .await,
        PluginKvApply::Conflict
    );
    assert_eq!(get(store, plugin, Plugin, "extra").await, None);
    assert_eq!(get(store, plugin, Plugin, "b").await, Some(first));
    assert_eq!(
        apply(store, plugin, Plugin, &[put("a", b"*"), check("a", None)]).await,
        PluginKvApply::Applied
    );
    let recreated = get(store, plugin, Plugin, "a").await.expect("recreated");
    assert_ne!(recreated.revision, stale.revision);
    assert_eq!(
        apply(
            store,
            plugin,
            Plugin,
            &[
                delete("a"),
                put("a", b"*"),
                check("a", Some(recreated.revision.clone())),
            ]
        )
        .await,
        PluginKvApply::Applied
    );
    assert_ne!(
        get(store, plugin, Plugin, "a")
            .await
            .expect("latest")
            .revision,
        recreated.revision
    );
    assert_eq!(
        apply(
            store,
            plugin,
            Plugin,
            &[check("a", Some(recreated.revision)), delete("a")]
        )
        .await,
        PluginKvApply::Conflict
    );
    store.clear_plugin_kv(plugin).await.expect("clear");
}

async fn record_quota<S: Storage + ?Sized>(store: &S) {
    let plugin = "kv-record-quota";
    let user = super::make_user("kv-quota-user", false);
    store.upsert_user(&user).await.expect("user");
    let records: Vec<_> = (0..PLUGIN_KV_MAX_RECORDS - 1)
        .map(|n| put(&format!("{n:04}"), b""))
        .collect();
    assert_eq!(
        apply(store, plugin, Plugin, &records).await,
        PluginKvApply::Applied
    );

    let global = [put("global", b"")];
    let private = [put("private", b"")];
    let (global, private) = tokio::join!(
        apply(store, plugin, Plugin, &global),
        apply(store, plugin, User(user.id), &private),
    );
    assert!(matches!(
        (global, private),
        (PluginKvApply::Applied, PluginKvApply::Quota)
            | (PluginKvApply::Quota, PluginKvApply::Applied)
    ));
    assert_eq!(usage(store, plugin).await.records, PLUGIN_KV_MAX_RECORDS);
    assert_eq!(
        get(store, plugin, Plugin, "global").await.is_some(),
        global == PluginKvApply::Applied
    );
    assert_eq!(
        get(store, plugin, User(user.id), "private").await.is_some(),
        private == PluginKvApply::Applied
    );

    assert_eq!(
        apply(store, plugin, Plugin, &[put("new", b""), delete("0000")]).await,
        PluginKvApply::Applied
    );
    assert_eq!(usage(store, plugin).await.records, PLUGIN_KV_MAX_RECORDS);
    store.clear_plugin_kv(plugin).await.expect("clear");
    store.delete_user(user.id).await.expect("delete user");
}

async fn byte_quota<S: Storage + ?Sized>(store: &S) {
    let plugin = "kv-byte-quota";
    let user = super::make_user("kv-byte-user", false);
    store.upsert_user(&user).await.expect("user");
    let scope = User(user.id);
    assert_eq!(
        apply(store, plugin, Plugin, &[put("global", b"old")]).await,
        PluginKvApply::Applied
    );
    assert_eq!(
        apply(store, plugin, scope, &[put("one", b"1"), put("two", b"2")]).await,
        PluginKvApply::Applied
    );
    let bytes_left = PLUGIN_KV_MAX_BYTES - usage(store, plugin).await.bytes;
    let bytes = vec![7; 64 * 1024];
    let mut size = bytes_left as usize;
    let mut fills = Vec::new();
    while size > 0 {
        let key = format!("k{:04}", fills.len());
        let take = size.min(bytes.len());
        fills.push(put(&key, &bytes[..take - key.len()]));
        size -= take;
    }
    assert_eq!(
        apply(store, plugin, scope, &fills).await,
        PluginKvApply::Applied
    );
    let before = usage(store, plugin).await;
    let one = get(store, plugin, scope, "one").await;
    let two = get(store, plugin, scope, "two").await;
    assert_eq!(before.bytes, PLUGIN_KV_MAX_BYTES);
    assert_eq!(
        apply(
            store,
            plugin,
            scope,
            &[delete("one"), put("two", b"12345"), put("", b"6")]
        )
        .await,
        PluginKvApply::Quota
    );
    assert_eq!(usage(store, plugin).await, before);
    assert_eq!(get(store, plugin, scope, "one").await, one);
    assert_eq!(get(store, plugin, scope, "two").await, two);
    assert_eq!(get(store, plugin, scope, "").await, None);

    store
        .delete_account(user.id, OffsetDateTime::now_utc())
        .await
        .expect("delete account")
        .expect("purge queued");
    assert_eq!(
        usage(store, plugin).await,
        PluginKvUsage {
            records: 1,
            bytes: 9
        }
    );
    store
        .finish_account_purge(user.id)
        .await
        .expect("finish purge");
    store.clear_plugin_kv(plugin).await.expect("clear");
}
