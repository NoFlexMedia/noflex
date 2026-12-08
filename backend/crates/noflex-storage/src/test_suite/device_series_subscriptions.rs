// SPDX-License-Identifier: AGPL-3.0-only

use noflex_core::{DeviceId, WorkId, WorkKind};
use time::OffsetDateTime;

use super::{make_device, make_user, make_work_of_kind, test_library};
use crate::{Storage, domain::DeviceSeriesSubscription, error::StorageError};

pub(super) async fn run<S: Storage + ?Sized>(store: &S) {
    ownership_and_pause(store).await;
    limits(store).await;
}

async fn wants_versions<S: Storage + ?Sized>(store: &S, device: DeviceId) -> bool {
    store
        .devices_wanting_versions()
        .await
        .expect("devices wanting versions")
        .iter()
        .any(|entry| entry.id == device)
}

async fn ownership_and_pause<S: Storage + ?Sized>(store: &S) {
    let owner = make_user("series-subscription-owner", false);
    let other = make_user("series-subscription-other", false);
    store.upsert_user(&owner).await.expect("owner");
    store.upsert_user(&other).await.expect("other");
    let mut device = make_device(owner.id, "Phone");
    store.upsert_device(&device).await.expect("register");
    let library = test_library("series-subscriptions");
    store.upsert_library(&library).await.expect("library");
    let at = OffsetDateTime::now_utc();
    let series = make_work_of_kind(library.id, WorkKind::Series, "Series", at);
    let movie = make_work_of_kind(library.id, WorkKind::Movie, "Movie", at);
    store.upsert_work(&series).await.expect("series");
    store.upsert_work(&movie).await.expect("movie");

    let mut subscription = DeviceSeriesSubscription {
        device_id: device.id,
        series_id: series.id,
        episode_count: 3,
        paused: false,
    };
    for (user, device_id, series_id) in [
        (other.id, device.id, series.id),
        (owner.id, DeviceId::new(), series.id),
        (owner.id, device.id, WorkId::new()),
        (owner.id, device.id, movie.id),
    ] {
        assert!(matches!(
            store
                .set_device_series_subscription(
                    user,
                    &DeviceSeriesSubscription {
                        device_id,
                        series_id,
                        ..subscription.clone()
                    }
                )
                .await,
            Err(StorageError::NotFound)
        ));
    }
    assert!(!wants_versions(store, device.id).await);
    store
        .set_device_series_subscription(owner.id, &subscription)
        .await
        .expect("subscribe");
    assert!(wants_versions(store, device.id).await);
    assert!(
        !store
            .remove_device_series_subscription(other.id, device.id, series.id)
            .await
            .expect("foreign device")
    );
    assert_eq!(
        store
            .device_series_subscriptions(device.id)
            .await
            .expect("unchanged"),
        [subscription.clone()]
    );

    subscription.paused = true;
    subscription.episode_count = 5;
    store
        .set_device_series_subscription(owner.id, &subscription)
        .await
        .expect("pause");
    assert!(!wants_versions(store, device.id).await);
    device.smart_downloads = true;
    store.upsert_device(&device).await.expect("refresh device");
    assert!(
        wants_versions(store, device.id).await,
        "smart downloads still qualify"
    );
    assert_eq!(
        store
            .device_series_subscriptions(device.id)
            .await
            .expect("paused subscription"),
        [subscription.clone()]
    );

    assert!(
        store
            .remove_device_series_subscription(owner.id, device.id, series.id)
            .await
            .expect("remove")
    );
    assert!(
        !store
            .remove_device_series_subscription(owner.id, device.id, series.id)
            .await
            .expect("remove again")
    );
    store
        .set_device_series_subscription(owner.id, &subscription)
        .await
        .expect("restore");
    assert!(
        store
            .delete_device(owner.id, device.id)
            .await
            .expect("delete device")
    );
    assert!(
        store
            .device_series_subscriptions(device.id)
            .await
            .expect("after device deletion")
            .is_empty()
    );

    store.upsert_device(&device).await.expect("register again");
    store
        .set_device_series_subscription(owner.id, &subscription)
        .await
        .expect("subscribe again");
    store.delete_work(series.id).await.expect("delete series");
    assert!(
        store
            .device_series_subscriptions(device.id)
            .await
            .expect("after series deletion")
            .is_empty()
    );

    store
        .delete_library(library.id)
        .await
        .expect("delete library");
    store.delete_user(owner.id).await.expect("delete owner");
    store
        .delete_user(other.id)
        .await
        .expect("delete other user");
}

async fn limits<S: Storage + ?Sized>(store: &S) {
    let owner = make_user("series-subscription-limits", false);
    store.upsert_user(&owner).await.expect("owner");
    let device = make_device(owner.id, "Tablet");
    store.upsert_device(&device).await.expect("device");
    let library = test_library("series-subscription-limits");
    store.upsert_library(&library).await.expect("library");
    let mut subscriptions = Vec::new();
    let at = OffsetDateTime::now_utc();
    for n in 1..=21 {
        let series = make_work_of_kind(library.id, WorkKind::Series, &format!("Series {n}"), at);
        store.upsert_work(&series).await.expect("series");
        subscriptions.push(DeviceSeriesSubscription {
            device_id: device.id,
            series_id: series.id,
            episode_count: 1,
            paused: true,
        });
    }
    for episode_count in [0, 21] {
        assert!(matches!(
            store
                .set_device_series_subscription(
                    owner.id,
                    &DeviceSeriesSubscription {
                        episode_count,
                        ..subscriptions[0].clone()
                    }
                )
                .await,
            Err(StorageError::InvalidInput(_))
        ));
    }
    for subscription in &subscriptions[..19] {
        store
            .set_device_series_subscription(owner.id, subscription)
            .await
            .expect("subscribe");
    }
    let (left, right) = tokio::join!(
        store.set_device_series_subscription(owner.id, &subscriptions[19]),
        store.set_device_series_subscription(owner.id, &subscriptions[20]),
    );
    assert!(matches!(
        (left, right),
        (Ok(()), Err(StorageError::InvalidInput(_))) | (Err(StorageError::InvalidInput(_)), Ok(()))
    ));
    subscriptions[0].episode_count = 20;
    store
        .set_device_series_subscription(owner.id, &subscriptions[0])
        .await
        .expect("update at capacity");
    let listed = store
        .device_series_subscriptions(device.id)
        .await
        .expect("list");
    assert_eq!(listed.len(), 20);
    assert!(listed.contains(&subscriptions[0]));

    store
        .delete_library(library.id)
        .await
        .expect("delete library");
    store.delete_user(owner.id).await.expect("delete owner");
}
