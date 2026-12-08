// SPDX-License-Identifier: AGPL-3.0-only

use std::sync::Arc;

use async_graphql::{Context, Enum, Object, SimpleObject};
use noflex_core::{EditionId, MediaFileId, WatchRoomId};
use noflex_storage::{
    Storage,
    domain::{WatchRoom, WatchRoomMember, WatchRoomState},
};
use time::OffsetDateTime;
use tokio::sync::broadcast;

use crate::{access, error::gql_err};

#[derive(Clone)]
pub struct WatchRoomBus {
    sender: broadcast::Sender<WatchRoomEvent>,
}
impl Default for WatchRoomBus {
    fn default() -> Self {
        let (sender, _) = broadcast::channel(128);
        Self { sender }
    }
}
impl WatchRoomBus {
    fn send(&self, event: WatchRoomEvent) {
        let _ = self.sender.send(event);
    }
    pub(crate) fn subscribe(&self) -> broadcast::Receiver<WatchRoomEvent> {
        self.sender.subscribe()
    }
}

#[derive(Enum, Clone, Copy, Eq, PartialEq)]
pub enum WatchRoomAction {
    Play,
    Pause,
    Seek,
    Stop,
    SetMediaFile,
}
#[derive(Clone, SimpleObject)]
pub struct WatchRoomEvent {
    pub room: WatchRoom,
    pub action: WatchRoomAction,
    pub sequence: u64,
    pub server_timestamp: OffsetDateTime,
}

/// Whether `user` currently belongs to `room`.
pub(crate) async fn is_member(
    storage: &Arc<dyn Storage>,
    room: WatchRoomId,
    user: noflex_core::UserId,
) -> async_graphql::Result<bool> {
    Ok(storage
        .list_watch_room_members(room)
        .await
        .map_err(gql_err)?
        .iter()
        .any(|m| m.user_id == user))
}

#[derive(Default)]
pub struct WatchQuery;
#[Object]
impl WatchQuery {
    async fn watch_rooms(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<WatchRoom>> {
        let user = access::user(ctx)?;
        let s = ctx
            .data::<Arc<dyn Storage>>()
            .map_err(|_| async_graphql::Error::new("storage not configured"))?;
        s.list_watch_rooms(user).await.map_err(gql_err)
    }
    async fn watch_room(
        &self,
        ctx: &Context<'_>,
        id: WatchRoomId,
    ) -> async_graphql::Result<Option<WatchRoom>> {
        let user = access::user(ctx)?;
        let s = ctx
            .data::<Arc<dyn Storage>>()
            .map_err(|_| async_graphql::Error::new("storage not configured"))?;
        if !is_member(s, id, user).await? {
            return Ok(None);
        }
        s.get_watch_room(id).await.map_err(gql_err)
    }
}

#[derive(Default)]
pub struct WatchMutation;
#[Object]
impl WatchMutation {
    async fn create_watch_room(
        &self,
        ctx: &Context<'_>,
        edition_id: EditionId,
        media_file_id: Option<MediaFileId>,
    ) -> async_graphql::Result<WatchRoom> {
        let p = access::request_user(ctx)?;
        let s = ctx
            .data::<Arc<dyn Storage>>()
            .map_err(|_| async_graphql::Error::new("storage not configured"))?;
        if !access::can_edition(s, p, edition_id).await? {
            return Err(async_graphql::Error::new("edition not found"));
        }
        if let Some(media) = media_file_id {
            let file = s
                .media_file_by_id(media)
                .await
                .map_err(gql_err)?
                .filter(|f| f.edition_id == edition_id);
            if file.is_none() || !access::can_media(s, p, media).await? {
                return Err(async_graphql::Error::new("media file not found"));
            }
        }
        let now = OffsetDateTime::now_utc();
        let room = WatchRoom {
            id: WatchRoomId::new(),
            host_user_id: p.user_id,
            edition_id,
            media_file_id,
            state: WatchRoomState::Waiting,
            position_ms: 0,
            sequence: 0,
            created_at: now,
            updated_at: now,
        };
        s.create_watch_room(&room).await.map_err(gql_err)?;
        Ok(room)
    }

    /// Lock a room to a specific file of its edition (`mediaFileId` set) or
    /// unlock it (`mediaFileId` null) so each participant picks their own best
    /// copy of the edition. Host only.
    async fn set_watch_room_media_file(
        &self,
        ctx: &Context<'_>,
        room_id: WatchRoomId,
        media_file_id: Option<MediaFileId>,
    ) -> async_graphql::Result<WatchRoom> {
        let p = access::request_user(ctx)?;
        let s = ctx
            .data::<Arc<dyn Storage>>()
            .map_err(|_| async_graphql::Error::new("storage not configured"))?;
        if let Some(media) = media_file_id
            && !access::can_media(s, p, media).await?
        {
            return Err(async_graphql::Error::new("media file not found"));
        }
        let room = s
            .set_watch_room_media_file(room_id, p.user_id, media_file_id, OffsetDateTime::now_utc())
            .await
            .map_err(gql_err)?
            .ok_or_else(|| async_graphql::Error::new("watch room not found"))?;
        emit(ctx, room.clone(), WatchRoomAction::SetMediaFile)?;
        Ok(room)
    }
    async fn join_watch_room(
        &self,
        ctx: &Context<'_>,
        room_id: WatchRoomId,
    ) -> async_graphql::Result<WatchRoom> {
        let p = access::request_user(ctx)?;
        let s = ctx
            .data::<Arc<dyn Storage>>()
            .map_err(|_| async_graphql::Error::new("storage not configured"))?;
        let id = room_id;
        s.join_watch_room(&WatchRoomMember {
            room_id: id,
            user_id: p.user_id,
            joined_at: OffsetDateTime::now_utc(),
        })
        .await
        .map_err(gql_err)?
        .ok_or_else(|| async_graphql::Error::new("watch room not found"))
    }
    async fn leave_watch_room(
        &self,
        ctx: &Context<'_>,
        room_id: WatchRoomId,
    ) -> async_graphql::Result<bool> {
        let user = access::user(ctx)?;
        let s = ctx
            .data::<Arc<dyn Storage>>()
            .map_err(|_| async_graphql::Error::new("storage not configured"))?;
        let id = room_id;
        if !is_member(s, id, user).await? {
            return Err(async_graphql::Error::new("watch room not found"));
        }
        let ended = s.leave_watch_room(id, user).await.map_err(gql_err)?;
        if let Some(room) = ended {
            emit(ctx, room, WatchRoomAction::Stop)?;
        }
        Ok(true)
    }
    async fn control_watch_room(
        &self,
        ctx: &Context<'_>,
        room_id: WatchRoomId,
        action: WatchRoomAction,
        position_ms: Option<u64>,
    ) -> async_graphql::Result<WatchRoom> {
        let user = access::user(ctx)?;
        let s = ctx
            .data::<Arc<dyn Storage>>()
            .map_err(|_| async_graphql::Error::new("storage not configured"))?;
        let id = room_id;
        let state = match action {
            WatchRoomAction::Play => Some(WatchRoomState::Playing),
            WatchRoomAction::Pause => Some(WatchRoomState::Paused),
            WatchRoomAction::Seek | WatchRoomAction::SetMediaFile => None,
            WatchRoomAction::Stop => Some(WatchRoomState::Ended),
        };
        let room = s
            .control_watch_room(id, user, state, position_ms, OffsetDateTime::now_utc())
            .await
            .map_err(gql_err)?
            .ok_or_else(|| async_graphql::Error::new("watch room not found"))?;
        emit(ctx, room.clone(), action)?;
        Ok(room)
    }
}

fn emit(ctx: &Context<'_>, room: WatchRoom, action: WatchRoomAction) -> async_graphql::Result<()> {
    let sequence = room.sequence;
    ctx.data::<Arc<WatchRoomBus>>()
        .map_err(|_| async_graphql::Error::new("watch room bus not configured"))?
        .send(WatchRoomEvent {
            room,
            action,
            sequence,
            server_timestamp: OffsetDateTime::now_utc(),
        });
    Ok(())
}
