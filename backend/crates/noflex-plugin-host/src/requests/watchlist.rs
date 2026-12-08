// SPDX-License-Identifier: AGPL-3.0-only
//
// Requests a watchlist makes: a viewer allowed to, who opted in, has what
// they add requested for them through the ordinary path, and what it
// requested withdrawn when they take the title off again, while nobody
// else depends on it.

use noflex_core::{ExternalId, NotificationId, UserId, WorkKind};
use noflex_storage::{
    StorageError,
    domain::{User, UserPreference},
    requests::{Notification, NotificationKind, RequestOrigin, RequestStatus, WatchlistItem},
};
use serde::{Deserialize, Serialize};

use super::{NewRequest, RequestChange, RequestError, RequestService, lifecycle::identity, now};
use crate::catalog::ImageRef;

/// A title to put on a watchlist.
#[derive(Debug, Clone)]
pub struct NewWatchlistItem {
    pub kind: WorkKind,
    pub external_ids: Vec<ExternalId>,
    pub title: String,
    pub year: Option<i32>,
    /// The poster discovery offered for it, kept in the image cache.
    pub poster: Option<ImageRef>,
}

/// The user preference the viewer's own request choices are kept under.
pub const PREFERENCES_KEY: &str = "requests";

/// What a viewer chooses for their own requests.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct RequestPreferences {
    /// Request what they add to their watchlist, where their policy allows.
    pub watchlist: bool,
}

impl RequestService {
    /// Put a title on `user`'s watchlist, or update the item already there
    /// for it: one of the same kind sharing any id the title is identified
    /// by, whose ids it takes in. Its poster is kept in the image cache.
    ///
    /// # Errors
    /// [`RequestError::NoIdentity`] when nothing identifies the title;
    /// storage failing.
    pub async fn add_to_watchlist(
        &self,
        user: UserId,
        input: NewWatchlistItem,
    ) -> Result<WatchlistItem, RequestError> {
        let mut external_ids = ExternalId::normalize_all(input.external_ids);
        let ids = identity(Some(self.vocabulary()), &external_ids);
        if ids.is_empty() {
            return Err(RequestError::NoIdentity);
        }
        let existing = self
            .storage
            .watchlist_item_matching(user, input.kind, &ids)
            .await?;
        if let Some(existing) = &existing {
            for id in &existing.external_ids {
                if !external_ids.contains(id) {
                    external_ids.push(id.clone());
                }
            }
        }
        let (title, offered) = self.title_for(input.kind, &ids, &input.title).await;
        let poster = match input.poster.as_ref().or(offered.as_ref()) {
            Some(image) => self.keep_poster(image).await,
            None => None,
        };
        let item = WatchlistItem {
            user_id: user,
            key: existing
                .as_ref()
                .map_or_else(|| uuid::Uuid::now_v7().to_string(), |e| e.key.clone()),
            kind: input.kind,
            title,
            year: input.year.or(existing.as_ref().and_then(|e| e.year)),
            external_ids,
            poster: poster.or(existing.as_ref().and_then(|e| e.poster.clone())),
            added_at: existing.as_ref().map_or_else(now, |e| e.added_at),
        };
        self.storage.upsert_watchlist_item(&item).await?;
        Ok(item)
    }

    /// `user`'s own request choices; the defaults when unset or unreadable.
    pub async fn preferences(&self, user: UserId) -> RequestPreferences {
        match self.storage.list_user_preferences(user).await {
            Ok(list) => list
                .into_iter()
                .find(|p| p.key == PREFERENCES_KEY)
                .and_then(|p| serde_json::from_value(p.value.0).ok())
                .unwrap_or_default(),
            Err(error) => {
                tracing::warn!(%user, %error, "requests: preferences unreadable");
                RequestPreferences::default()
            }
        }
    }

    /// # Errors
    /// Storage failing.
    pub async fn set_preferences(
        &self,
        user: UserId,
        preferences: RequestPreferences,
    ) -> Result<(), StorageError> {
        let value =
            serde_json::to_value(preferences).map_err(|e| StorageError::Backend(Box::new(e)))?;
        self.storage
            .set_user_preference(&UserPreference {
                user_id: user,
                key: PREFERENCES_KEY.to_string(),
                value: async_graphql::Json(value),
                updated_at: now(),
            })
            .await
    }

    /// Request `item`, just put on `user`'s watchlist, when their policy
    /// allows it and they opted in, unless the library has it or they've
    /// already asked for it. It goes the way a request they made would:
    /// policy, quota, approval, and joining the open request for it. A
    /// refusal never fails the add: they're told why in a notification.
    pub async fn watchlist_added(&self, user: &User, item: &WatchlistItem) {
        if !matches!(item.kind, WorkKind::Movie | WorkKind::Series) {
            return;
        }
        let allowed = match self.policy_for(user).await {
            Ok(policy) => policy.auto_request_watchlist,
            Err(error) => {
                tracing::warn!(user = %user.id, %error, "requests: policy unreadable");
                return;
            }
        };
        if !allowed || !self.preferences(user.id).await.watchlist {
            return;
        }
        match self.asked_for(user.id, item.kind, &item.external_ids).await {
            Ok(false) => {}
            Ok(true) => return,
            Err(error) => {
                tracing::warn!(user = %user.id, %error, "requests: open requests unreadable");
                return;
            }
        }
        let input = NewRequest {
            kind: Some(item.kind),
            external_ids: item.external_ids.clone(),
            title: item.title.clone(),
            year: item.year,
            // A whole series, as the request sheet starts: seasons to come too.
            monitor_future: item.kind == WorkKind::Series,
            kept_poster: item.poster.clone(),
            origin: RequestOrigin::Watchlist,
            ..Default::default()
        };
        match self.create(user, input).await {
            Ok(_) | Err(RequestError::AlreadyAvailable | RequestError::NoIdentity) => {}
            Err(RequestError::Storage(error)) => {
                tracing::warn!(user = %user.id, %error, "requests: watchlist request failed");
            }
            Err(refused) => self.tell_not_requested(user.id, item, &refused).await,
        }
    }

    /// Withdraw what `user`'s watchlist requested for `item`, which they
    /// took off it: only a request it made, still waiting for approval, that
    /// nobody else has joined. Anything else is someone's to keep.
    pub async fn watchlist_removed(&self, user: &User, item: &WatchlistItem) {
        let ids = identity(Some(self.vocabulary()), &item.external_ids);
        let open = match self.storage.open_media_requests(item.kind, &ids).await {
            Ok(open) => open,
            Err(error) => {
                tracing::warn!(user = %user.id, %error, "requests: open requests unreadable");
                return;
            }
        };
        for r in open {
            if r.origin != RequestOrigin::Watchlist
                || r.requested_by != Some(user.id)
                || r.status != RequestStatus::Pending
            {
                continue;
            }
            match self.storage.request_watchers(r.id).await {
                Ok(watchers) if watchers.is_empty() => {}
                _ => continue,
            }
            if let Err(error) = self.cancel(user, r.id).await {
                tracing::debug!(request = %r.id, %error, "requests: watchlist withdrawal failed");
            }
        }
    }

    /// Whether `user` made or joined an open request for the `kind` title
    /// `ids` name.
    async fn asked_for(
        &self,
        user: UserId,
        kind: WorkKind,
        ids: &[ExternalId],
    ) -> Result<bool, StorageError> {
        let ids = identity(Some(self.vocabulary()), ids);
        for r in self.storage.open_media_requests(kind, &ids).await? {
            if r.requested_by == Some(user)
                || self.storage.request_watchers(r.id).await?.contains(&user)
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// A quiet word that a watchlist title wasn't requested, and why.
    async fn tell_not_requested(&self, user: UserId, item: &WatchlistItem, why: &RequestError) {
        let what = match item.year {
            Some(year) => format!("{} ({year})", item.title),
            None => item.title.clone(),
        };
        let notification = Notification {
            id: NotificationId::new(),
            user_id: user,
            kind: NotificationKind::WatchlistNotRequested,
            title: format!("{what} wasn’t requested"),
            body: Some(why.to_string()),
            request_id: None,
            report_id: None,
            work_id: None,
            created_at: now(),
            read_at: None,
        };
        match self.storage.insert_notification(&notification).await {
            Ok(()) => {
                let _ = self.changes.send(RequestChange::Notification(user));
            }
            Err(error) => tracing::warn!(%user, %error, "requests: notifying failed"),
        }
    }
}
