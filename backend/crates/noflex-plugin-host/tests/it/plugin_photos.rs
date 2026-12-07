// SPDX-License-Identifier: AGPL-3.0-only

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use noflex_core::{MediaFileId, UserId, UserRole, WorkId};
use noflex_plugin_host::{
    EngineConfig, PluginId, PluginRegistry, build_engine,
    http_routes::{AdmittedHttpRoute, RouteBody, RouteError, RouteInput, RouteRequestBody},
    media::{
        ImageDetails, MediaError, MediaInfo, MediaReader, MediaRevision, MediaService,
        PhotoPreviewRequest, Transform,
    },
};
use tokio::sync::Notify;

struct PhotoService {
    owner: UserId,
    work: WorkId,
    pause: AtomicBool,
    started: Notify,
    resume: Notify,
}

#[async_trait::async_trait]
impl MediaService for PhotoService {
    async fn photo_preview(
        &self,
        plugin: &PluginId,
        user: UserId,
        work: WorkId,
        request: PhotoPreviewRequest,
    ) -> Result<Vec<u8>, MediaError> {
        if plugin.0 != "fixture-http" || user != self.owner || work != self.work {
            return Err(MediaError::Denied);
        }
        assert_eq!(request.output_len(), Ok(6));
        if self.pause.load(Ordering::Acquire) {
            self.started.notify_one();
            self.resume.notified().await;
        }
        Ok(vec![255, 0, 0, 0, 0, 255])
    }

    async fn info(&self, _: &PluginId, _: UserId, _: MediaFileId) -> Result<MediaInfo, MediaError> {
        panic!("photos.preview must not enable ordinary media")
    }

    async fn read_at(
        &self,
        _: &PluginId,
        _: UserId,
        _: MediaFileId,
        _: MediaRevision,
        _: u64,
        _: u32,
    ) -> Result<Vec<u8>, MediaError> {
        panic!("unexpected read")
    }

    async fn open_range(
        &self,
        _: &PluginId,
        _: UserId,
        _: MediaFileId,
        _: MediaRevision,
        _: u64,
        _: Option<u64>,
    ) -> Result<Arc<dyn MediaReader>, MediaError> {
        panic!("unexpected open")
    }

    async fn transform(
        &self,
        _: &PluginId,
        _: UserId,
        _: MediaFileId,
        _: MediaRevision,
        _: Transform,
    ) -> Result<Vec<u8>, MediaError> {
        panic!("unexpected decode")
    }

    async fn image_metadata(
        &self,
        _: &PluginId,
        _: UserId,
        _: MediaFileId,
        _: MediaRevision,
    ) -> Result<ImageDetails, MediaError> {
        panic!("unexpected metadata read")
    }
}

async fn invoke(
    route: AdmittedHttpRoute,
    user: UserId,
    role: UserRole,
) -> Result<bytes::Bytes, RouteError> {
    let result = route
        .invoke(
            RouteInput {
                query: Vec::new(),
                headers: Vec::new(),
                body: RouteRequestBody::Buffered(Vec::new()),
            },
            Some((user, role)),
            Instant::now() + Duration::from_secs(5),
        )
        .await?;
    let RouteBody::Buffered(bytes) = result.body else {
        panic!("expected a buffered route")
    };
    Ok(bytes)
}

#[tokio::test]
async fn photo_pixels_in_wasm_use_only_the_authenticated_route_principal() {
    let Some(wasm) = super::fixtures::wasm("http-routes") else {
        eprintln!("skipping: could not build HTTP route fixture");
        return;
    };
    let owner = UserId::new();
    let work = WorkId::new();
    let engine = build_engine(&EngineConfig::default()).unwrap();
    let service = Arc::new(PhotoService {
        owner,
        work,
        pause: AtomicBool::new(false),
        started: Notify::new(),
        resume: Notify::new(),
    });
    let registry = PluginRegistry::new(engine)
        .unwrap()
        .with_media_service(service.clone());
    let plugin = registry.load_from(&wasm).unwrap();
    registry
        .set_grant(
            &noflex_plugin_host::PluginId(plugin.id.clone()),
            noflex_plugin_host::PluginGrant::PublicRoutes {
                routes: vec!["public-photo".into()],
            },
        )
        .await
        .unwrap();
    let route = |key| {
        registry
            .http_route(&plugin.id, "GET", &format!("{key}/{work}"))
            .unwrap()
            .admit()
            .unwrap()
    };
    assert_eq!(
        invoke(route("photo"), owner, UserRole::User).await.unwrap(),
        &[255, 0, 0, 0, 0, 255][..]
    );
    assert_eq!(
        invoke(route("photo"), UserId::new(), UserRole::Admin)
            .await
            .unwrap(),
        "denied"
    );
    assert_eq!(
        invoke(route("public-photo"), owner, UserRole::User)
            .await
            .unwrap(),
        "denied"
    );

    service.pause.store(true, Ordering::Release);
    let in_flight = invoke(route("photo"), owner, UserRole::User);
    tokio::pin!(in_flight);
    tokio::select! {
        _ = service.started.notified() => (),
        result = &mut in_flight => panic!("preview did not reach the service: {result:?}"),
    }
    assert!(registry.unload(&PluginId(plugin.id)));
    service.resume.notify_one();
    match in_flight.await {
        Ok(bytes) => assert_eq!(bytes, "denied"),
        Err(RouteError::NotFound | RouteError::BadGuest) => (),
        Err(error) => panic!("unexpected retirement result: {error:?}"),
    }
}
