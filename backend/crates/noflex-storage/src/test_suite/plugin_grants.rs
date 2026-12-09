// SPDX-License-Identifier: AGPL-3.0-only

use noflex_core::{LibraryId, UserId};

use crate::{EventAudience, PluginGrant, Storage, StorageError, domain::DurableTopic};

/// Checks grant slots replace whole, keep provider order, and go with the
/// users and libraries they name.
pub(super) async fn run<S: Storage + ?Sized>(store: &S) {
    slots_replace_and_revoke(store).await;
    targets_take_their_grants_with_them(store).await;
    unknown_targets_change_nothing(store).await;
}

async fn grants_of<S: Storage + ?Sized>(store: &S, plugin: &str) -> Vec<PluginGrant> {
    let mut grants: Vec<_> = store
        .plugin_grants()
        .await
        .expect("list grants")
        .into_iter()
        .filter(|(id, _)| id == plugin)
        .map(|(_, grant)| grant)
        .collect();
    grants.sort_by_key(|grant| format!("{grant:?}"));
    grants
}

async fn set<S: Storage + ?Sized>(store: &S, plugin: &str, grant: PluginGrant) {
    store
        .set_plugin_grant(plugin, &grant)
        .await
        .expect("set grant");
}

async fn slots_replace_and_revoke<S: Storage + ?Sized>(store: &S) {
    let plugin = "grants-slots";
    let library = super::test_library("Grant slots");
    store.upsert_library(&library).await.expect("library");
    let alice = super::make_user("grants-alice", false);
    store.upsert_user(&alice).await.expect("alice");

    set(
        store,
        plugin,
        PluginGrant::MediaRead {
            libraries: vec![library.id, library.id],
        },
    )
    .await;
    set(
        store,
        plugin,
        PluginGrant::UserEvents {
            topic: "work-played".into(),
            users: EventAudience::Users(vec![alice.id]),
        },
    )
    .await;
    set(
        store,
        plugin,
        PluginGrant::UserEvents {
            topic: "favorite".into(),
            users: EventAudience::Everyone,
        },
    )
    .await;
    set(
        store,
        plugin,
        PluginGrant::ProviderRoute {
            contract: "example/b".into(),
            providers: vec!["zeta".into(), "alpha".into(), "zeta".into(), "mid".into()],
        },
    )
    .await;
    set(
        store,
        plugin,
        PluginGrant::ProviderRoute {
            contract: "example/a".into(),
            providers: vec!["one".into()],
        },
    )
    .await;
    set(
        store,
        plugin,
        PluginGrant::PublicRoutes {
            routes: vec!["callback".into()],
        },
    )
    .await;
    set(
        store,
        plugin,
        PluginGrant::DurableEvents {
            topics: vec![DurableTopic::ScanCompleted],
        },
    )
    .await;
    set(
        store,
        plugin,
        PluginGrant::ApiMounts {
            prefixes: vec!["rest".into(), "rest".into()],
        },
    )
    .await;
    set(
        store,
        plugin,
        PluginGrant::PhotoPreviews {
            owners: vec![alice.id],
        },
    )
    .await;
    set(
        store,
        "grants-other",
        PluginGrant::Analysis {
            libraries: vec![library.id],
        },
    )
    .await;

    let mut expected = vec![
        PluginGrant::MediaRead {
            libraries: vec![library.id],
        },
        PluginGrant::UserEvents {
            topic: "work-played".into(),
            users: EventAudience::Users(vec![alice.id]),
        },
        PluginGrant::UserEvents {
            topic: "favorite".into(),
            users: EventAudience::Everyone,
        },
        PluginGrant::ProviderRoute {
            contract: "example/b".into(),
            providers: vec!["zeta".into(), "alpha".into(), "mid".into()],
        },
        PluginGrant::ProviderRoute {
            contract: "example/a".into(),
            providers: vec!["one".into()],
        },
        PluginGrant::PublicRoutes {
            routes: vec!["callback".into()],
        },
        PluginGrant::DurableEvents {
            topics: vec![DurableTopic::ScanCompleted],
        },
        PluginGrant::ApiMounts {
            prefixes: vec!["rest".into()],
        },
        PluginGrant::PhotoPreviews {
            owners: vec![alice.id],
        },
    ];
    expected.sort_by_key(|grant| format!("{grant:?}"));
    assert_eq!(grants_of(store, plugin).await, expected);

    // Setting a slot replaces only it: another topic, contract or kind stays.
    set(
        store,
        plugin,
        PluginGrant::UserEvents {
            topic: "favorite".into(),
            users: EventAudience::Users(vec![alice.id]),
        },
    )
    .await;
    set(
        store,
        plugin,
        PluginGrant::ProviderRoute {
            contract: "example/b".into(),
            providers: vec!["mid".into(), "zeta".into()],
        },
    )
    .await;
    set(store, plugin, PluginGrant::MediaRead { libraries: vec![] }).await;
    set(
        store,
        plugin,
        PluginGrant::UserEvents {
            topic: "work-played".into(),
            users: EventAudience::Users(vec![]),
        },
    )
    .await;
    let grants = grants_of(store, plugin).await;
    assert!(
        grants.contains(&PluginGrant::UserEvents {
            topic: "favorite".into(),
            users: EventAudience::Users(vec![alice.id]),
        }),
        "a user list replaces everyone"
    );
    assert!(grants.contains(&PluginGrant::ProviderRoute {
        contract: "example/b".into(),
        providers: vec!["mid".into(), "zeta".into()],
    }));
    assert!(grants.contains(&PluginGrant::ProviderRoute {
        contract: "example/a".into(),
        providers: vec!["one".into()],
    }));
    assert!(
        !grants
            .iter()
            .any(|grant| matches!(grant, PluginGrant::MediaRead { .. })),
        "an empty grant revokes its kind"
    );
    assert!(
        !grants.iter().any(
            |grant| matches!(grant, PluginGrant::UserEvents { topic, .. } if topic == "work-played")
        ),
        "an empty audience revokes its topic"
    );
    assert_eq!(
        grants_of(store, "grants-other").await,
        [PluginGrant::Analysis {
            libraries: vec![library.id],
        }],
        "another plugin's grants are its own"
    );

    for plugin in [plugin, "grants-other"] {
        for (_, grant) in store
            .plugin_grants()
            .await
            .expect("list")
            .into_iter()
            .filter(|(id, _)| id == plugin)
        {
            set(store, plugin, emptied(grant)).await;
        }
        assert!(grants_of(store, plugin).await.is_empty());
    }
    store.delete_user(alice.id).await.expect("delete alice");
    store
        .delete_library(library.id)
        .await
        .expect("delete library");
}

/// The same slot with nothing in it.
fn emptied(grant: PluginGrant) -> PluginGrant {
    match grant {
        PluginGrant::UserEvents { topic, .. } => PluginGrant::UserEvents {
            topic,
            users: EventAudience::Users(vec![]),
        },
        PluginGrant::PhotoPreviews { .. } => PluginGrant::PhotoPreviews { owners: vec![] },
        PluginGrant::MediaRead { .. } => PluginGrant::MediaRead { libraries: vec![] },
        PluginGrant::Analysis { .. } => PluginGrant::Analysis { libraries: vec![] },
        PluginGrant::ProviderRoute { contract, .. } => PluginGrant::ProviderRoute {
            contract,
            providers: vec![],
        },
        PluginGrant::PublicRoutes { .. } => PluginGrant::PublicRoutes { routes: vec![] },
        PluginGrant::DurableEvents { .. } => PluginGrant::DurableEvents { topics: vec![] },
        PluginGrant::ApiMounts { .. } => PluginGrant::ApiMounts { prefixes: vec![] },
    }
}

async fn targets_take_their_grants_with_them<S: Storage + ?Sized>(store: &S) {
    let plugin = "grants-cascade";
    let kept = super::test_library("Grant kept");
    let gone = super::test_library("Grant gone");
    store.upsert_library(&kept).await.expect("kept");
    store.upsert_library(&gone).await.expect("gone");
    let stays = super::make_user("grants-stays", false);
    let leaves = super::make_user("grants-leaves", false);
    store.upsert_user(&stays).await.expect("stays");
    store.upsert_user(&leaves).await.expect("leaves");

    set(
        store,
        plugin,
        PluginGrant::Analysis {
            libraries: vec![kept.id, gone.id],
        },
    )
    .await;
    set(
        store,
        plugin,
        PluginGrant::UserEvents {
            topic: "work-played".into(),
            users: EventAudience::Users(vec![stays.id, leaves.id]),
        },
    )
    .await;
    set(
        store,
        plugin,
        PluginGrant::PhotoPreviews {
            owners: vec![leaves.id],
        },
    )
    .await;

    store.delete_library(gone.id).await.expect("delete library");
    store.delete_user(leaves.id).await.expect("delete user");
    let mut expected = vec![
        PluginGrant::Analysis {
            libraries: vec![kept.id],
        },
        PluginGrant::UserEvents {
            topic: "work-played".into(),
            users: EventAudience::Users(vec![stays.id]),
        },
    ];
    expected.sort_by_key(|grant| format!("{grant:?}"));
    assert_eq!(
        grants_of(store, plugin).await,
        expected,
        "a deleted user or library leaves every grant naming it"
    );

    for grant in expected {
        set(store, plugin, emptied(grant)).await;
    }
    store.delete_user(stays.id).await.expect("delete user");
    store.delete_library(kept.id).await.expect("delete library");
}

async fn unknown_targets_change_nothing<S: Storage + ?Sized>(store: &S) {
    let plugin = "grants-unknown";
    let library = super::test_library("Grant unknown");
    store.upsert_library(&library).await.expect("library");
    set(
        store,
        plugin,
        PluginGrant::MediaRead {
            libraries: vec![library.id],
        },
    )
    .await;

    let missing = store
        .set_plugin_grant(
            plugin,
            &PluginGrant::MediaRead {
                libraries: vec![library.id, LibraryId::new()],
            },
        )
        .await;
    assert!(
        matches!(missing, Err(StorageError::Constraint(_))),
        "{missing:?}"
    );
    let missing = store
        .set_plugin_grant(
            plugin,
            &PluginGrant::PhotoPreviews {
                owners: vec![UserId::new()],
            },
        )
        .await;
    assert!(
        matches!(missing, Err(StorageError::Constraint(_))),
        "{missing:?}"
    );
    assert_eq!(
        grants_of(store, plugin).await,
        [PluginGrant::MediaRead {
            libraries: vec![library.id],
        }],
        "a refused change leaves the grant as it was"
    );

    set(store, plugin, PluginGrant::MediaRead { libraries: vec![] }).await;
    store
        .delete_library(library.id)
        .await
        .expect("delete library");
}
