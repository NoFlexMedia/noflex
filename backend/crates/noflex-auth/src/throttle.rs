// SPDX-License-Identifier: AGPL-3.0-only

use std::{
    collections::HashMap,
    net::IpAddr,
    sync::Mutex,
    time::{Duration, Instant},
};

/// Remote address of the HTTP client, published into request data by
/// the transport so credential checks can be throttled per client as
/// well as per account. Absent → throttling is per account only.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ClientAddr(pub IpAddr);

/// Failures tolerated inside one [`WINDOW`] before lockouts start.
const FREE_FAILURES: u32 = 5;
/// A key's failure count resets once this long passes without a failure.
const WINDOW: Duration = Duration::from_secs(15 * 60);
/// Ceiling on a single lockout; doubles from one second up to this.
const MAX_LOCKOUT: Duration = Duration::from_secs(15 * 60);
/// Bound on tracked keys, so a spray of distinct usernames or addresses
/// can't grow the map without limit.
const MAX_ENTRIES: usize = 10_000;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Key {
    Account(String),
    Client(IpAddr),
}

#[derive(Debug, Clone, Copy)]
struct Entry {
    failures: u32,
    last_failure: Instant,
    locked_until: Option<Instant>,
}

impl Entry {
    fn expired(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.last_failure) >= WINDOW
            && self.locked_until.is_none_or(|until| until <= now)
    }
}

/// In-process brute-force guard for password checks, keyed by account
/// name (case-insensitive) and, when known, client address.
///
/// The first five failures per key inside a 15-minute window are free;
/// each further failure locks the key for an exponentially growing
/// interval (1 s, 2 s, 4 s, … capped at 15 min). A success clears the
/// account key but not the client key, so one valid login can't reset
/// a spraying client. State is per process and lost on restart.
///
/// An attempt counts as a failure from the moment it [`begin`]s, so
/// checks running at once (aliases in one query, or parallel requests)
/// can't all pass the lockout before any of them fails.
///
/// [`begin`]: Self::begin
#[derive(Debug, Default)]
pub struct LoginThrottle {
    entries: Mutex<HashMap<Key, Entry>>,
}

/// An attempt [`LoginThrottle::begin`] let through, counted as a failure
/// until it [`succeeded`](Self::succeeded). Dropped without either, as on
/// an error unrelated to the credential, it isn't counted at all.
#[derive(Debug)]
#[must_use = "an attempt is settled with `failed` or `succeeded`"]
pub struct LoginAttempt<'a> {
    throttle: &'a LoginThrottle,
    account: String,
    client: Option<ClientAddr>,
    settled: bool,
}

impl LoginAttempt<'_> {
    /// The credential was wrong: the attempt stays counted.
    pub fn failed(mut self) {
        self.settled = true;
    }

    /// The credential was right: `account`'s failure history is cleared,
    /// and the client is charged nothing for this attempt.
    pub fn succeeded(mut self) {
        self.settled = true;
        let mut entries = self.throttle.lock();
        entries.remove(&Key::Account(normalize(&self.account)));
        if let Some(ClientAddr(ip)) = self.client {
            refund(&mut entries, &Key::Client(ip));
        }
    }
}

impl Drop for LoginAttempt<'_> {
    fn drop(&mut self) {
        if !self.settled {
            let mut entries = self.throttle.lock();
            for key in keys(&self.account, self.client) {
                refund(&mut entries, &key);
            }
        }
    }
}

impl LoginThrottle {
    /// Let an attempt on `account` from `client` go ahead, counting it as
    /// a failure until it's settled; `Err(retry_after)` when either is
    /// locked out, and the caller must refuse it without checking the
    /// credential.
    pub fn begin(
        &self,
        account: &str,
        client: Option<ClientAddr>,
    ) -> Result<LoginAttempt<'_>, Duration> {
        self.begin_at(account, client, Instant::now())
    }

    fn begin_at(
        &self,
        account: &str,
        client: Option<ClientAddr>,
        now: Instant,
    ) -> Result<LoginAttempt<'_>, Duration> {
        let mut entries = self.lock();
        locked_out(&entries, account, client, now).map_or(Ok(()), Err)?;
        count_failure(&mut entries, account, client, now);
        Ok(LoginAttempt {
            throttle: self,
            account: account.to_string(),
            client,
            settled: false,
        })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<Key, Entry>> {
        // The map holds plain counters; a panic mid-update can't leave
        // it in a state worse than "one failure miscounted".
        self.entries
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// How long `account` or `client` is locked out for, if either is.
fn locked_out(
    entries: &HashMap<Key, Entry>,
    account: &str,
    client: Option<ClientAddr>,
    now: Instant,
) -> Option<Duration> {
    keys(account, client)
        .filter_map(|key| entries.get(&key)?.locked_until)
        .filter(|until| *until > now)
        .map(|until| until - now)
        .max()
}

fn count_failure(
    entries: &mut HashMap<Key, Entry>,
    account: &str,
    client: Option<ClientAddr>,
    now: Instant,
) {
    for key in keys(account, client) {
        if !entries.contains_key(&key) && entries.len() >= MAX_ENTRIES {
            make_room(entries, now);
        }
        let entry = entries.entry(key).or_insert(Entry {
            failures: 0,
            last_failure: now,
            locked_until: None,
        });
        if entry.expired(now) {
            entry.failures = 0;
            entry.locked_until = None;
        }
        entry.failures = entry.failures.saturating_add(1);
        entry.last_failure = now;
        if entry.failures > FREE_FAILURES {
            let exponent = (entry.failures - FREE_FAILURES - 1).min(20);
            let lockout = Duration::from_secs(1u64 << exponent).min(MAX_LOCKOUT);
            entry.locked_until = Some(now + lockout);
        }
    }
}

/// Take back one failure counted against `key` for an attempt that turned
/// out not to be one, and the lockout it brought if it was the one past
/// the free failures.
fn refund(entries: &mut HashMap<Key, Entry>, key: &Key) {
    if let Some(entry) = entries.get_mut(key) {
        entry.failures = entry.failures.saturating_sub(1);
        if entry.failures <= FREE_FAILURES {
            entry.locked_until = None;
        }
    }
}

fn normalize(account: &str) -> String {
    account.to_lowercase()
}

fn keys(account: &str, client: Option<ClientAddr>) -> impl Iterator<Item = Key> {
    std::iter::once(Key::Account(normalize(account)))
        .chain(client.map(|ClientAddr(ip)| Key::Client(ip)))
}

/// Drop expired entries; if the map is still full, evict the entry with
/// the oldest failure.
fn make_room(entries: &mut HashMap<Key, Entry>, now: Instant) {
    entries.retain(|_, entry| !entry.expired(now));
    if entries.len() < MAX_ENTRIES {
        return;
    }
    if let Some(oldest) = entries
        .iter()
        .min_by_key(|(_, entry)| entry.last_failure)
        .map(|(key, _)| key.clone())
    {
        entries.remove(&oldest);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const IP: ClientAddr = ClientAddr(IpAddr::V4(std::net::Ipv4Addr::LOCALHOST));

    fn fail(throttle: &LoginThrottle, account: &str, client: Option<ClientAddr>, now: Instant) {
        throttle
            .begin_at(account, client, now)
            .expect("let through")
            .failed();
    }

    #[test]
    fn locks_after_free_failures_with_exponential_backoff() {
        let throttle = LoginThrottle::default();
        let start = Instant::now();
        for _ in 0..=FREE_FAILURES {
            fail(&throttle, "alice", None, start);
        }
        assert_eq!(
            throttle.begin_at("ALICE", None, start).map(|_| ()),
            Err(Duration::from_secs(1))
        );
        let later = start + Duration::from_secs(1);
        fail(&throttle, "alice", None, later);
        assert_eq!(
            throttle.begin_at("alice", None, later).map(|_| ()),
            Err(Duration::from_secs(2))
        );
    }

    #[test]
    fn success_clears_account_but_not_client() {
        let throttle = LoginThrottle::default();
        let now = Instant::now();
        for _ in 0..=FREE_FAILURES {
            fail(&throttle, "bob", Some(IP), now);
        }
        assert!(throttle.begin_at("bob", None, now).is_err());
        let later = now + Duration::from_secs(1);
        throttle
            .begin_at("bob", None, later)
            .expect("let through")
            .succeeded();
        assert!(throttle.begin_at("bob", None, now).is_ok());
        assert!(throttle.begin_at("carol", Some(IP), now).is_err());
    }

    #[test]
    fn attempts_at_once_count_before_they_fail() {
        let throttle = LoginThrottle::default();
        let now = Instant::now();
        let running: Vec<_> = (0..=FREE_FAILURES)
            .map(|_| {
                throttle
                    .begin_at("erin", Some(IP), now)
                    .expect("let through")
            })
            .collect();
        assert!(
            throttle.begin_at("erin", None, now).is_err(),
            "the account is locked out while its attempts run"
        );
        assert!(throttle.begin_at("frank", Some(IP), now).is_err());
        drop(running);
    }

    #[test]
    fn a_right_or_abandoned_attempt_costs_nothing() {
        let throttle = LoginThrottle::default();
        let now = Instant::now();
        for _ in 0..(FREE_FAILURES * 3) {
            throttle
                .begin_at("gina", Some(IP), now)
                .expect("let through")
                .succeeded();
            drop(
                throttle
                    .begin_at("hal", Some(IP), now)
                    .expect("let through"),
            );
        }
        assert!(throttle.begin_at("ivan", Some(IP), now).is_ok());
    }

    #[test]
    fn window_expiry_resets_failures() {
        let throttle = LoginThrottle::default();
        let start = Instant::now();
        for _ in 0..FREE_FAILURES {
            fail(&throttle, "dave", None, start);
        }
        let later = start + WINDOW;
        fail(&throttle, "dave", None, later);
        assert!(throttle.begin_at("dave", None, later).is_ok());
    }

    #[test]
    fn map_stays_bounded() {
        let throttle = LoginThrottle::default();
        let now = Instant::now();
        for i in 0..(MAX_ENTRIES + 10) {
            fail(&throttle, &format!("user{i}"), None, now);
        }
        assert!(throttle.lock().len() <= MAX_ENTRIES);
    }
}
