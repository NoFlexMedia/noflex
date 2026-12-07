// SPDX-License-Identifier: AGPL-3.0-only

use time::{Duration, OffsetDateTime};

use crate::{PluginGrant, Storage, StorageError, domain::PluginWebhook};

/// Checks a webhook is one per user and route, found by its selector, and
/// goes with its user and with its route's public grant.
pub(super) async fn run<S: Storage + ?Sized>(store: &S) {
    replacing_retires_the_old_selector(store).await;
    revoking_the_grant_takes_its_routes_webhooks(store).await;
    deleting_the_user_takes_theirs(store).await;
}

fn webhook(plugin: &str, route: &str, user: &crate::domain::User, selector: &str) -> PluginWebhook {
    PluginWebhook {
        plugin_id: plugin.into(),
        route_key: route.into(),
        user_id: user.id,
        selector: selector.into(),
        token_hash: format!("hash-of-{selector}"),
        // Whole seconds, as backends may keep no finer.
        created_at: OffsetDateTime::from_unix_timestamp(OffsetDateTime::now_utc().unix_timestamp())
            .expect("now"),
    }
}

async fn put<S: Storage + ?Sized>(store: &S, webhook: &PluginWebhook) {
    store
        .put_plugin_webhook(webhook)
        .await
        .expect("put webhook");
}

async fn replacing_retires_the_old_selector<S: Storage + ?Sized>(store: &S) {
    let alice = super::make_user("webhooks-alice", false);
    let bob = super::make_user("webhooks-bob", false);
    store.upsert_user(&alice).await.expect("alice");
    store.upsert_user(&bob).await.expect("bob");

    let first = webhook("webhooks", "plays", &alice, "webhooks-sel-1");
    put(store, &first).await;
    assert_eq!(
        store.plugin_webhook(&first.selector).await.expect("get"),
        Some(first.clone())
    );

    let mut second = webhook("webhooks", "plays", &alice, "webhooks-sel-2");
    second.created_at += Duration::seconds(1);
    put(store, &second).await;
    assert_eq!(
        store.plugin_webhook(&first.selector).await.expect("get"),
        None,
        "a rotated URL finds nothing"
    );
    assert_eq!(
        store.user_plugin_webhooks(alice.id).await.expect("list"),
        [second.clone()]
    );

    let taken = webhook("webhooks", "plays", &bob, &second.selector);
    assert!(
        matches!(
            store.put_plugin_webhook(&taken).await,
            Err(StorageError::Constraint(_))
        ),
        "a selector belongs to one webhook"
    );
    assert!(
        store
            .user_plugin_webhooks(bob.id)
            .await
            .expect("list")
            .is_empty()
    );

    let bobs = webhook("webhooks", "plays", &bob, "webhooks-sel-3");
    put(store, &bobs).await;
    assert_eq!(
        store
            .delete_plugin_webhook(alice.id, "webhooks", "plays")
            .await
            .expect("delete"),
        Some(second.clone())
    );
    assert_eq!(
        store
            .delete_plugin_webhook(alice.id, "webhooks", "plays")
            .await
            .expect("delete again"),
        None
    );
    assert_eq!(
        store.plugin_webhook(&second.selector).await.expect("get"),
        None
    );
    assert_eq!(
        store.plugin_webhook(&bobs.selector).await.expect("get"),
        Some(bobs),
        "another user's webhook is their own"
    );

    let ghost = super::make_user("webhooks-ghost", false);
    assert!(matches!(
        store
            .put_plugin_webhook(&webhook("webhooks", "plays", &ghost, "webhooks-sel-4"))
            .await,
        Err(StorageError::Constraint(_))
    ));

    store.delete_user(alice.id).await.expect("delete alice");
    store.delete_user(bob.id).await.expect("delete bob");
}

async fn revoking_the_grant_takes_its_routes_webhooks<S: Storage + ?Sized>(store: &S) {
    let plugin = "webhooks-granted";
    let carol = super::make_user("webhooks-carol", false);
    store.upsert_user(&carol).await.expect("carol");
    let grant = |routes: &[&str]| PluginGrant::PublicRoutes {
        routes: routes.iter().map(|route| (*route).into()).collect(),
    };
    store
        .set_plugin_grant(plugin, &grant(&["plays", "requests"]))
        .await
        .expect("grant");
    let plays = webhook(plugin, "plays", &carol, "webhooks-sel-5");
    let requests = webhook(plugin, "requests", &carol, "webhooks-sel-6");
    let elsewhere = webhook("webhooks-other", "plays", &carol, "webhooks-sel-7");
    for webhook in [&plays, &requests, &elsewhere] {
        put(store, webhook).await;
    }

    store
        .set_plugin_grant(plugin, &grant(&["requests"]))
        .await
        .expect("narrow");
    assert_eq!(
        store.plugin_webhook(&plays.selector).await.expect("get"),
        None
    );
    assert_eq!(
        store.plugin_webhook(&requests.selector).await.expect("get"),
        Some(requests.clone()),
        "a route still granted keeps its URLs"
    );

    store
        .set_plugin_grant(plugin, &grant(&[]))
        .await
        .expect("revoke");
    assert_eq!(
        store.user_plugin_webhooks(carol.id).await.expect("list"),
        [elsewhere],
        "another plugin's are untouched"
    );
    store.delete_user(carol.id).await.expect("delete carol");
}

async fn deleting_the_user_takes_theirs<S: Storage + ?Sized>(store: &S) {
    let dave = super::make_user("webhooks-dave", false);
    store.upsert_user(&dave).await.expect("dave");
    let hook = webhook("webhooks", "plays", &dave, "webhooks-sel-8");
    put(store, &hook).await;
    store
        .delete_account(dave.id, OffsetDateTime::now_utc())
        .await
        .expect("delete account");
    assert_eq!(
        store.plugin_webhook(&hook.selector).await.expect("get"),
        None
    );
}
