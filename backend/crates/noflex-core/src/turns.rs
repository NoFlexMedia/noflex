// SPDX-License-Identifier: AGPL-3.0-only
//
// Turns at reading media end to end. Thumbnails, trickplay, intro detection
// and transcodes each read whole files, and on a spinning disk two readers at
// once make the head seek between them: both run slower than they would in
// turn, and a scan alongside them slows too. So that work goes one item at a
// time, the most wanted first, and none starts while a library is scanned:
// a new library's titles appear first, then their pictures, then the rest.

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use tokio::{sync::oneshot, time::Instant};

/// How long a turn just given up is kept for its rank or better, when only
/// worse work waits. A sweep takes its next item well within this, so
/// thumbnails go one after another rather than one per trickplay item;
/// it's nothing against an item's seconds or minutes.
const KEEP: Duration = Duration::from_millis(500);

/// The one turn at reading media. Cheap to clone; every clone shares it.
#[derive(Debug, Clone, Default)]
pub struct Turns {
    state: Arc<Mutex<State>>,
}

#[derive(Debug, Default)]
struct State {
    /// Scans running now; no turn starts while there are any.
    scans: usize,
    /// Whether a [`Turn`] is out.
    held: bool,
    /// Who's waiting, soonest first: by rank, then by arrival.
    waiting: BTreeMap<(u8, u64), oneshot::Sender<Turn>>,
    arrivals: u64,
    /// A turn just given up, kept for that rank or better until then.
    kept: Option<(u8, Instant)>,
}

/// What a [`Turns::take`] is waiting for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wait {
    /// A library scan to finish.
    Scan,
    /// Other work's turn to end.
    Turn,
}

impl Turns {
    pub fn new() -> Self {
        Self::default()
    }

    /// Waits for the turn, which ends when the returned [`Turn`] drops.
    /// The lowest `rank` waiting goes next, and among equals the first to
    /// ask. Dropping the future gives up its place.
    pub async fn take(&self, rank: u8) -> Turn {
        let rx = {
            let mut state = self.lock();
            if state.free() && state.may_start(rank) {
                state.held = true;
                state.kept = None;
                return Turn::new(self, rank);
            }
            let (tx, rx) = oneshot::channel();
            state.arrivals += 1;
            let key = (rank, state.arrivals);
            state.waiting.insert(key, tx);
            Place {
                turns: self,
                key,
                rx,
            }
        };
        rx.await
    }

    /// What a [`Self::take`] asked for now would wait for, if anything.
    pub fn wait(&self) -> Option<Wait> {
        let state = self.lock();
        if state.scans > 0 {
            Some(Wait::Scan)
        } else if state.held || !state.waiting.is_empty() {
            Some(Wait::Turn)
        } else {
            None
        }
    }

    /// Mark a scan as running until the returned claim drops. A turn already
    /// out runs to its end; no other starts meanwhile.
    pub fn scanning(&self) -> ScanClaim {
        self.lock().scans += 1;
        ScanClaim {
            turns: self.clone(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Hands the turn to whoever's next, if it's free.
    fn pass(&self) {
        let mut state = self.lock();
        while state.free() {
            let Some(&(rank, _)) = state.waiting.keys().next() else {
                return;
            };
            if state.kept_from(rank) {
                return;
            }
            let Some((_, tx)) = state.waiting.pop_first() else {
                return;
            };
            state.held = true;
            state.kept = None;
            if let Err(mut turn) = tx.send(Turn::new(self, rank)) {
                // They gave up their place as it came. Their turn must not
                // pass it on from here: this lock is held.
                turn.armed = false;
                state.held = false;
            }
        }
    }
}

impl State {
    fn free(&self) -> bool {
        !self.held && self.scans == 0
    }

    /// Whether a turn kept for better work bars `rank` for now.
    fn kept_from(&self, rank: u8) -> bool {
        self.kept
            .is_some_and(|(kept, until)| rank > kept && Instant::now() < until)
    }

    /// Whether `rank` may take a free turn without joining the line: it's
    /// kept for it, or nothing as wanted is waiting.
    fn may_start(&self, rank: u8) -> bool {
        match self.kept {
            Some((kept, until)) if Instant::now() < until => rank <= kept,
            _ => self
                .waiting
                .keys()
                .next()
                .is_none_or(|&(first, _)| rank < first),
        }
    }
}

/// A place in line, given up when dropped.
struct Place<'a> {
    turns: &'a Turns,
    key: (u8, u64),
    rx: oneshot::Receiver<Turn>,
}

impl Future for Place<'_> {
    type Output = Turn;

    fn poll(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Turn> {
        std::pin::Pin::new(&mut self.rx).poll(cx).map(|turn| {
            // A sender leaves the line only by sending, so this can't fail;
            // if it did, the work would go ahead holding nothing rather
            // than wait forever.
            turn.unwrap_or_else(|_| Turn {
                turns: self.turns.clone(),
                rank: self.key.0,
                armed: false,
            })
        })
    }
}

impl Drop for Place<'_> {
    fn drop(&mut self) {
        // A turn sent but never taken drops with `rx` after this, and
        // passes itself on.
        self.turns.lock().waiting.remove(&self.key);
    }
}

/// The turn at reading media; dropping it passes it on.
#[derive(Debug)]
pub struct Turn {
    turns: Turns,
    rank: u8,
    armed: bool,
}

impl Turn {
    fn new(turns: &Turns, rank: u8) -> Self {
        Self {
            turns: turns.clone(),
            rank,
            armed: true,
        }
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let mut state = self.turns.lock();
        state.held = false;
        let only_worse_wait = state
            .waiting
            .keys()
            .next()
            .is_some_and(|&(first, _)| first > self.rank);
        if only_worse_wait && let Ok(runtime) = tokio::runtime::Handle::try_current() {
            state.kept = Some((self.rank, Instant::now() + KEEP));
            drop(state);
            let turns = self.turns.clone();
            runtime.spawn(async move {
                tokio::time::sleep(KEEP).await;
                turns.pass();
            });
            return;
        }
        drop(state);
        self.turns.pass();
    }
}

/// A scan in progress, from [`Turns::scanning`].
#[derive(Debug)]
pub struct ScanClaim {
    turns: Turns,
}

impl Drop for ScanClaim {
    fn drop(&mut self) {
        let mut state = self.turns.lock();
        state.scans = state.scans.saturating_sub(1);
        drop(state);
        self.turns.pass();
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use tokio::{sync::mpsc, time::sleep};

    use super::*;

    /// Takes a turn at `rank` once `after` has passed, and reports `name`
    /// once it has it, holding it a second.
    fn worker(
        turns: &Turns,
        rank: u8,
        after: u64,
        name: &'static str,
        done: mpsc::UnboundedSender<&'static str>,
    ) {
        let turns = turns.clone();
        tokio::spawn(async move {
            sleep(Duration::from_millis(after)).await;
            let _turn = turns.take(rank).await;
            done.send(name).unwrap();
            sleep(Duration::from_secs(1)).await;
        });
    }

    async fn order(mut rx: mpsc::UnboundedReceiver<&'static str>, n: usize) -> Vec<&'static str> {
        let mut seen = Vec::new();
        for _ in 0..n {
            seen.push(rx.recv().await.unwrap());
        }
        seen
    }

    #[tokio::test(start_paused = true)]
    async fn one_at_a_time_most_wanted_first() {
        let turns = Turns::new();
        let (tx, rx) = mpsc::unbounded_channel();
        worker(&turns, 3, 0, "trickplay", tx.clone());
        worker(&turns, 3, 10, "trickplay again", tx.clone());
        worker(&turns, 2, 20, "segments", tx.clone());
        worker(&turns, 0, 30, "thumbnails", tx.clone());
        let started = tokio::time::Instant::now();
        assert_eq!(
            order(rx, 4).await,
            ["trickplay", "thumbnails", "segments", "trickplay again"]
        );
        // Never two at once. Going down a rank waits out what's kept for the
        // rank above, twice here.
        assert_eq!(started.elapsed(), Duration::from_secs(3) + KEEP * 2);
    }

    #[tokio::test(start_paused = true)]
    async fn work_coming_back_for_more_keeps_its_place() {
        let turns = Turns::new();
        let (tx, rx) = mpsc::unbounded_channel();
        let thumbnails = {
            let turns = turns.clone();
            let tx = tx.clone();
            tokio::spawn(async move {
                for name in ["thumbnail 1", "thumbnail 2", "thumbnail 3"] {
                    let _turn = turns.take(0).await;
                    tx.send(name).unwrap();
                    sleep(Duration::from_secs(1)).await;
                    drop(_turn);
                    // Finding the next one.
                    sleep(Duration::from_millis(50)).await;
                }
            })
        };
        worker(&turns, 1, 10, "trickplay", tx);
        assert_eq!(
            order(rx, 4).await,
            ["thumbnail 1", "thumbnail 2", "thumbnail 3", "trickplay"]
        );
        thumbnails.await.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn nothing_starts_while_a_library_scans() {
        let turns = Turns::new();
        let scan = turns.scanning();
        assert_eq!(turns.wait(), Some(Wait::Scan));
        let (tx, mut rx) = mpsc::unbounded_channel();
        worker(&turns, 0, 0, "thumbnails", tx);
        sleep(Duration::from_secs(60)).await;
        assert!(rx.try_recv().is_err());
        drop(scan);
        assert_eq!(rx.recv().await, Some("thumbnails"));
    }

    #[tokio::test(start_paused = true)]
    async fn a_place_given_up_passes_the_turn_on() {
        let turns = Turns::new();
        let first = turns.take(0).await;
        let gave_up = tokio::spawn({
            let turns = turns.clone();
            async move { turns.take(0).await }
        });
        let (tx, rx) = mpsc::unbounded_channel();
        worker(&turns, 1, 10, "later", tx);
        sleep(Duration::from_millis(20)).await;
        gave_up.abort();
        drop(first);
        assert_eq!(order(rx, 1).await, ["later"]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_turn_sent_but_never_taken_passes_on() {
        let turns = Turns::new();
        let first = turns.take(0).await;
        let mut place = Box::pin(turns.take(0));
        // Join the line, then stop polling.
        assert!(futures_poll(&mut place).is_none());
        let (tx, rx) = mpsc::unbounded_channel();
        worker(&turns, 1, 0, "later", tx);
        sleep(Duration::from_millis(1)).await;
        drop(first);
        drop(place);
        assert_eq!(order(rx, 1).await, ["later"]);
    }

    fn futures_poll<F: Future + Unpin>(f: &mut F) -> Option<F::Output> {
        let waker = std::task::Waker::noop();
        let mut cx = std::task::Context::from_waker(waker);
        match std::pin::Pin::new(f).poll(&mut cx) {
            std::task::Poll::Ready(out) => Some(out),
            std::task::Poll::Pending => None,
        }
    }
}
