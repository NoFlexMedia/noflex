// SPDX-License-Identifier: AGPL-3.0-only

//! Locked Folders open right now: each one's key, held in memory for the
//! session that unlocked it and for a few minutes at most. Nothing here is
//! ever written anywhere, so a restart locks every folder.

use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};

use noflex_core::{LibraryId, SessionId, UserId};
use noflex_crypto::SecretKey;
use time::OffsetDateTime;

/// How long an unlock lasts.
pub const UNLOCK_TTL: Duration = Duration::from_secs(10 * 60);

struct Unlock {
    user: UserId,
    library: LibraryId,
    key: SecretKey,
    until: Instant,
    until_utc: OffsetDateTime,
}

/// Unlocked Locked Folders, by the session that unlocked each.
#[derive(Default)]
pub struct Unlocks {
    open: Mutex<HashMap<SessionId, Unlock>>,
}

impl std::fmt::Debug for Unlocks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Unlocks").finish_non_exhaustive()
    }
}

impl Unlocks {
    fn with_open<T>(&self, read: impl FnOnce(&mut HashMap<SessionId, Unlock>) -> T) -> T {
        let mut open = self.open.lock().unwrap_or_else(|p| p.into_inner());
        let now = Instant::now();
        // Dropping an unlock wipes its key.
        open.retain(|_, unlock| unlock.until > now);
        read(&mut open)
    }

    /// Hold `library`'s Locked Folder key open for `session` until
    /// [`UNLOCK_TTL`] from now, replacing any it held. Returns when it ends.
    pub fn insert(
        &self,
        user: UserId,
        session: SessionId,
        library: LibraryId,
        key: SecretKey,
    ) -> OffsetDateTime {
        let until_utc = OffsetDateTime::now_utc() + UNLOCK_TTL;
        self.with_open(|open| {
            open.insert(
                session,
                Unlock {
                    user,
                    library,
                    key,
                    until: Instant::now() + UNLOCK_TTL,
                    until_utc,
                },
            );
        });
        until_utc
    }

    /// The key `session` holds open for `library`, if it's `user`'s and
    /// hasn't run out.
    pub fn key(
        &self,
        user: UserId,
        session: Option<SessionId>,
        library: LibraryId,
    ) -> Option<SecretKey> {
        let session = session?;
        self.with_open(|open| {
            open.get(&session)
                .filter(|unlock| unlock.user == user && unlock.library == library)
                .map(|unlock| unlock.key.clone())
        })
    }

    /// When `session`'s unlock of `library` ends, if it holds one.
    pub fn until(
        &self,
        user: UserId,
        session: Option<SessionId>,
        library: LibraryId,
    ) -> Option<OffsetDateTime> {
        let session = session?;
        self.with_open(|open| {
            open.get(&session)
                .filter(|unlock| unlock.user == user && unlock.library == library)
                .map(|unlock| unlock.until_utc)
        })
    }

    /// Lock what `session` holds open.
    pub fn remove(&self, session: SessionId) {
        self.with_open(|open| open.remove(&session));
    }

    /// Lock `library`'s folder for every session.
    pub fn forget_library(&self, library: LibraryId) {
        self.with_open(|open| open.retain(|_, unlock| unlock.library != library));
    }

    /// Some open key for `library`, for work done in the background while
    /// its owner has it unlocked.
    pub fn any_key(&self, library: LibraryId) -> Option<SecretKey> {
        self.with_open(|open| {
            open.values()
                .find(|unlock| unlock.library == library)
                .map(|unlock| unlock.key.clone())
        })
    }

    /// Libraries with a Locked Folder open now.
    pub fn libraries(&self) -> Vec<LibraryId> {
        self.with_open(|open| {
            let mut libraries: Vec<LibraryId> = open.values().map(|u| u.library).collect();
            libraries.sort_by_key(|library| library.into_uuid());
            libraries.dedup();
            libraries
        })
    }

    /// Drop every unlock that has run out.
    pub fn sweep(&self) {
        self.with_open(|_| ());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unlock_is_its_sessions_alone() {
        let unlocks = Unlocks::default();
        let (user, other) = (UserId::new(), UserId::new());
        let (session, elsewhere) = (SessionId::new(), SessionId::new());
        let library = LibraryId::new();
        let key = SecretKey::generate().unwrap();
        unlocks.insert(user, session, library, key.clone());
        assert_eq!(unlocks.key(user, Some(session), library), Some(key));
        assert!(unlocks.key(user, Some(elsewhere), library).is_none());
        assert!(unlocks.key(user, None, library).is_none());
        assert!(unlocks.key(other, Some(session), library).is_none());
        assert!(unlocks.key(user, Some(session), LibraryId::new()).is_none());
        assert_eq!(unlocks.libraries(), vec![library]);
        unlocks.remove(session);
        assert!(unlocks.key(user, Some(session), library).is_none());
        assert!(unlocks.any_key(library).is_none());
    }
}
