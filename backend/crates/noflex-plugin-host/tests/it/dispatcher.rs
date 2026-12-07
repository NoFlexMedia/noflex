// SPDX-License-Identifier: AGPL-3.0-only

use std::{collections::HashMap, future::Future, sync::Arc, time::Duration};

use noflex_core::{
    LibraryId, MediaFileId, UserId, WorkId,
    events::{DomainEvent, DomainEventBus},
};
use noflex_plugin_host::{
    EngineConfig, EventUserGrants, LoadedPlugin, PluginId, PluginRegistry, TaskOutcome,
    build_engine,
};

const NOTIFIER: &str = "fixture-notifier";
const FAVORITES: &str = "fixture-notifier-events";

pub(super) async fn poll_until<T, F, Fut>(what: &str, mut f: F) -> T
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Option<T>>,
{
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Some(v) = f().await {
                return v;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for {what}"))
}

async fn received(plugin: &LoadedPlugin) -> Vec<String> {
    let outcome = plugin
        .call_run_task("report".into(), None, None)
        .await
        .expect("report dispatch succeeds")
        .expect("report succeeds");
    let TaskOutcome::More(log) = outcome else {
        panic!("report always answers `more`");
    };
    log.lines().map(str::to_owned).collect()
}

fn setup(fixtures: &[&str], grants: EventUserGrants) -> Option<(DomainEventBus, PluginRegistry)> {
    let wasm: Option<Vec<_>> = fixtures
        .iter()
        .map(|name| crate::fixtures::wasm(name))
        .collect();
    let bus = DomainEventBus::new(256);
    let engine = build_engine(&EngineConfig::default()).expect("engine builds");
    let registry = PluginRegistry::new(engine)
        .expect("registry")
        .with_event_user_grants(grants)
        .with_event_bus(bus.clone());
    for path in wasm? {
        registry.load_from(&path).expect("load event fixture");
    }
    Some((bus, registry))
}

fn get(registry: &PluginRegistry, id: &str) -> Arc<LoadedPlugin> {
    registry
        .get_plugin(&PluginId(id.into()))
        .expect("fixture registered")
}

fn allow_all(topics: &[&str]) -> HashMap<String, Vec<String>> {
    topics
        .iter()
        .map(|topic| ((*topic).into(), vec!["*".into()]))
        .collect()
}

#[tokio::test]
async fn dispatcher_delivers_legacy_topics_in_order_without_import_echo() {
    let grants = HashMap::from([(
        NOTIFIER.into(),
        allow_all(&[
            "work-played",
            "progress-at-stop",
            "favorite",
            "playback-started",
            "playback-stopped",
        ]),
    )]);
    let Some((bus, registry)) = setup(&["notifier"], grants) else {
        return;
    };
    let library = LibraryId::new();
    let user = UserId::new();
    let work = WorkId::new();
    let media_file = MediaFileId::new();
    let title = "Alien";
    for event in [
        DomainEvent::ScanStarted {
            library,
            library_name: "Movies".into(),
        },
        DomainEvent::UserStateImported {
            user,
            plugin: "other".into(),
            works: vec![work],
        },
        DomainEvent::WorkAdded {
            work,
            library,
            title: title.into(),
        },
        DomainEvent::WorkPlayed {
            user,
            work,
            title: title.into(),
        },
        DomainEvent::ProgressAtStop {
            user,
            work,
            title: title.into(),
            position_ms: 42_000,
        },
        DomainEvent::Favorite {
            user,
            work,
            title: title.into(),
            favorite: true,
        },
        DomainEvent::PlaybackStarted {
            user,
            work,
            title: title.into(),
            media_file,
        },
        DomainEvent::PlaybackStopped {
            user,
            work,
            title: title.into(),
            media_file,
        },
    ] {
        bus.emit(event);
    }
    let expected = [
        format!("work-added:{work}:{title}:{library}"),
        format!("work-played:{user}:{work}:{title}"),
        format!("progress-at-stop:{user}:{work}:{title}:42000"),
        format!("favorite:{user}:{work}:{title}:true"),
        format!("playback-started:{user}:{work}:{title}:{media_file}"),
        format!("playback-stopped:{user}:{work}:{title}:{media_file}"),
    ];
    let plugin = get(&registry, NOTIFIER);
    let log = poll_until("all six subscribed topics", || async {
        let log = received(&plugin).await;
        (log.len() >= expected.len()).then_some(log)
    })
    .await;
    let payloads: Vec<_> = log
        .iter()
        .map(|line| line.splitn(3, '|').nth(2).expect("envelope log"))
        .collect();
    assert_eq!(payloads, expected);
}

#[tokio::test]
async fn dispatcher_survives_trapping_consumer() {
    let Some((bus, registry)) = setup(&["notifier"], Default::default()) else {
        return;
    };
    let library = LibraryId::new();
    bus.emit(DomainEvent::WorkAdded {
        work: WorkId::new(),
        library,
        title: "boom".into(),
    });
    poll_until("trapping instance recycled", || async {
        registry
            .snapshot()
            .into_iter()
            .find(|p| p.id == NOTIFIER && p.instance_restarts >= 1)
    })
    .await;

    let work = WorkId::new();
    bus.emit(DomainEvent::WorkAdded {
        work,
        library,
        title: "Aftermath".into(),
    });
    let plugin = get(&registry, NOTIFIER);
    let expected = format!("|1|work-added:{work}:Aftermath:{library}");
    poll_until("event delivered after the trap", || async {
        received(&plugin)
            .await
            .iter()
            .any(|line| line.ends_with(&expected))
            .then_some(())
    })
    .await;
}

#[tokio::test]
async fn dispatcher_filters_topics_and_shares_occurrence_ids() {
    let grants = [NOTIFIER, FAVORITES]
        .into_iter()
        .map(|id| (id.into(), allow_all(&["favorite", "work-played"])))
        .collect();
    let Some((bus, registry)) = setup(&["notifier", "notifier-events"], grants) else {
        return;
    };
    let user = UserId::new();
    let work = WorkId::new();
    bus.emit(DomainEvent::WorkPlayed {
        user,
        work,
        title: "Alien".into(),
    });
    let favorite = DomainEvent::Favorite {
        user,
        work,
        title: "Alien".into(),
        favorite: true,
    };
    bus.emit(favorite.clone());
    bus.emit(favorite);

    let all = get(&registry, NOTIFIER);
    let filtered = get(&registry, FAVORITES);
    let (all, filtered) = poll_until("both deliveries to both consumers", || async {
        let all = received(&all).await;
        let filtered = received(&filtered).await;
        (all.len() >= 3 && filtered.len() >= 2).then_some((all, filtered))
    })
    .await;
    assert_eq!(
        filtered,
        all[1..],
        "only matching topics, same envelope for both subscribers"
    );
    let id = |index: usize| {
        let (id, payload) = filtered[index].split_once('|').expect("envelope log");
        assert_eq!(payload, format!("1|favorite:{user}:{work}:Alien:true"));
        uuid::Uuid::parse_str(id).expect("host-generated ID")
    };
    assert_ne!(id(0), id(1), "equal payloads are separate occurrences");
}

#[tokio::test]
async fn opting_in_batches_only_compatible_authorized_occurrences() {
    let one = UserId::new();
    let two = UserId::new();
    let denied = UserId::new();
    let grants = [NOTIFIER, FAVORITES]
        .into_iter()
        .map(|id| {
            (
                id.into(),
                HashMap::from([("favorite".into(), vec![one.to_string(), two.to_string()])]),
            )
        })
        .collect();
    let Some((bus, registry)) = setup(&["notifier", "notifier-events"], grants) else {
        return;
    };
    let work = WorkId::new();
    for (user, title) in [
        (one, "first"),
        (denied, "private"),
        (one, "second"),
        (two, "third"),
        (one, "fourth"),
    ] {
        bus.emit(DomainEvent::Favorite {
            user,
            work,
            title: title.into(),
            favorite: true,
        });
    }
    let single = get(&registry, NOTIFIER);
    let batched = get(&registry, FAVORITES);
    let log = poll_until("both consumers finish", || async {
        let one = received(&single).await;
        let many = received(&batched).await;
        (one.len() >= 4 && many.len() >= 4).then_some((one, many))
    })
    .await;
    assert_eq!(
        log.0, log.1,
        "batching preserves envelope contents and occurrence IDs"
    );
    let payloads: Vec<_> = log
        .1
        .iter()
        .map(|line| line.splitn(3, '|').nth(2).unwrap())
        .collect();
    assert_eq!(
        payloads,
        [
            format!("favorite:{one}:{work}:first:true"),
            format!("favorite:{one}:{work}:second:true"),
            format!("favorite:{two}:{work}:third:true"),
            format!("favorite:{one}:{work}:fourth:true"),
        ]
    );
    let batches = batched
        .call_run_task("batch-sizes".into(), None, None)
        .await
        .unwrap()
        .unwrap();
    let TaskOutcome::More(sizes) = batches else {
        panic!("expected batch sizes");
    };
    assert!(
        matches!(sizes.as_str(), "2,1,1" | "1,1,1,1"),
        "incompatible occurrences shared a batch: {sizes}"
    );
}

#[tokio::test]
async fn unconfigured_user_events_are_denied_without_affecting_library_events() {
    let Some((bus, registry)) = setup(&["notifier"], Default::default()) else {
        return;
    };
    let plugin = get(&registry, NOTIFIER);
    let work = WorkId::new();
    let library = LibraryId::new();
    bus.emit(DomainEvent::WorkPlayed {
        user: UserId::new(),
        work,
        title: "Private".into(),
    });
    bus.emit(DomainEvent::WorkAdded {
        work,
        library,
        title: "Public".into(),
    });
    let log = poll_until("library event delivered with default config", || async {
        let log = received(&plugin).await;
        log.iter()
            .any(|line| line.ends_with(&format!("work-added:{work}:Public:{library}")))
            .then_some(log)
    })
    .await;
    assert_eq!(
        log.len(),
        1,
        "the user event must not reach the guest: {log:?}"
    );
}

#[tokio::test]
async fn user_events_require_grants_for_the_plugin_topic_and_user() {
    let allowed = UserId::new();
    let denied = UserId::new();
    let grants = HashMap::from([
        (
            NOTIFIER.into(),
            HashMap::from([("favorite".into(), vec![allowed.to_string()])]),
        ),
        (FAVORITES.into(), allow_all(&["work-played"])),
    ]);
    let Some((bus, registry)) = setup(&["notifier"], grants) else {
        return;
    };
    let plugin = get(&registry, NOTIFIER);
    let work = WorkId::new();
    bus.emit(DomainEvent::Favorite {
        user: denied,
        work,
        title: "Denied user".into(),
        favorite: true,
    });
    bus.emit(DomainEvent::WorkPlayed {
        user: allowed,
        work,
        title: "Denied topic".into(),
    });
    bus.emit(DomainEvent::Favorite {
        user: allowed,
        work,
        title: "Allowed".into(),
        favorite: true,
    });
    let log = poll_until("explicitly granted event", || async {
        let log = received(&plugin).await;
        log.iter()
            .any(|line| line.ends_with(":Allowed:true"))
            .then_some(log)
    })
    .await;
    assert_eq!(
        log.len(),
        1,
        "a manifest subscription cannot stand in for a grant: {log:?}"
    );
}

#[tokio::test]
async fn custom_publication_is_bounded_and_cannot_restart_in_a_guest_hop() {
    use noflex_storage::Storage;
    use noflex_storage_turso::TursoStore;

    let (Some(wasm), Some(unapproved)) = (
        crate::fixtures::wasm("notifier-events"),
        crate::fixtures::wasm("notifier"),
    ) else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let storage = TursoStore::open(dir.path().join("custom-events.db"))
        .await
        .unwrap();
    storage.migrate().await.unwrap();
    let bus = DomainEventBus::default();
    let mut native_subscriber = bus.subscribe();
    let registry = PluginRegistry::new(build_engine(&EngineConfig::default()).unwrap())
        .unwrap()
        .with_storage(Arc::new(storage))
        .with_event_bus(bus.clone());
    registry.load_from(&unapproved).unwrap();
    registry
        .load_from_with_config(&wasm, "test_publish = true".into())
        .unwrap();
    let plugin = get(&registry, FAVORITES);
    poll_until("timer publication and inherited call denials", || async {
        let log = received(&plugin).await;
        (log.iter()
            .any(|line| line.ends_with("|2|custom:handler-denied"))
            && log.iter().any(|line| line == "queued-denied")
            && log.iter().any(|line| line == "continuation-denied"))
        .then_some(())
    })
    .await;
    let mut custom = Vec::new();
    while let Ok(event) = native_subscriber.try_recv() {
        if let DomainEvent::Custom(event) = event {
            custom.push(event);
        }
    }
    assert_eq!(custom.len(), 1);
    assert_eq!(custom[0].version, 2);
    assert_eq!(custom[0].payload.as_ref(), b"publication");

    let unapproved = get(&registry, NOTIFIER);
    let library = LibraryId::new();
    let work = WorkId::new();
    bus.emit(DomainEvent::WorkAdded {
        library,
        work,
        title: "barrier".into(),
    });
    let barrier = format!("|1|work-added:{work}:barrier:{library}");
    let log = poll_until("ordinary delivery after private publication", || async {
        let lines = received(&unapproved).await;
        lines
            .iter()
            .any(|line| line.ends_with(&barrier))
            .then_some(lines)
    })
    .await;
    assert_eq!(
        log.len(),
        1,
        "self-declaring the topic cannot bypass its publisher's audience"
    );
}

#[tokio::test]
async fn saturated_consumer_does_not_block_others_or_drain_when_retired() {
    let grants = HashMap::from([(FAVORITES.into(), allow_all(&["favorite"]))]);
    let Some((bus, registry)) = setup(&["notifier", "notifier-events"], grants) else {
        return;
    };
    let slow = get(&registry, NOTIFIER);
    let fast = get(&registry, FAVORITES);
    let library = LibraryId::new();
    let work = WorkId::new();
    bus.emit(DomainEvent::WorkAdded {
        work,
        library,
        title: "hold".into(),
    });
    poll_until("the slow consumer is inside its guest call", || async {
        (received(&slow).await == ["holding"]).then_some(())
    })
    .await;
    for _ in 0..128 {
        bus.emit(DomainEvent::WorkAdded {
            work,
            library,
            title: "queued".into(),
        });
    }
    bus.emit(DomainEvent::Favorite {
        user: UserId::new(),
        work,
        title: "Alien".into(),
        favorite: true,
    });
    poll_until(
        "unrelated delivery while slow consumer remains parked",
        || async { (!received(&fast).await.is_empty()).then_some(()) },
    )
    .await;
    assert_eq!(received(&slow).await, ["holding"]);
    assert!(registry.unload(&PluginId(NOTIFIER.into())));
    slow.call_run_task("release".into(), None, None)
        .await
        .expect("release dispatch")
        .expect("release slow guest");
    let log = poll_until(
        "outstanding call finished without draining retired events",
        || async {
            let log = received(&slow).await;
            log.iter()
                .any(|line| line.ends_with("|released"))
                .then_some(log)
        },
    )
    .await;
    assert_eq!(log.len(), 2, "only the original call can finish: {log:?}");
}
