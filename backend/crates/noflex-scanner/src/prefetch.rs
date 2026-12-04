// SPDX-License-Identifier: AGPL-3.0-only
//
// Probes a scan's new and changed files ahead of the loop that writes them.
//
// An ffprobe run costs about 0.1 s, nearly all of it process start-up, so
// probing one file at a time leaves a scan on a single core. The writes stay
// in walk order on the scan loop; only the probes run ahead, as many at once
// as the machine keeps up with. While a probe takes no longer than
// [`TOLERANCE`] times the quickest seen, there's room for more. Once probes
// slow past that, the cores, the disk, or the network share are saturated,
// whether by the scan or by something else such as a transcode, and the
// limit falls back. Never more than one per core.

use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use noflex_transcoder::probe::{ProbeError, ProbeReport};
use tokio::{sync::Semaphore, task::JoinHandle};

pub(crate) type ProbeResult = Result<ProbeReport, ProbeError>;

/// Probes in flight before any have been timed.
const START: usize = 4;
/// How much slower than the quickest a typical probe may get before the
/// limit falls.
const TOLERANCE: f64 = 1.5;
/// Fewest probes timed before the limit moves, so one odd file doesn't.
const MIN_WINDOW: usize = 4;
/// Probes queued per slot, so a slow file at the head of the line doesn't
/// leave the others idle while the scan loop waits on it.
const QUEUED_PER_SLOT: usize = 4;

/// Probes for `paths`, started in order and taken in the same order.
pub(crate) struct Prefetch {
    pending: std::vec::IntoIter<PathBuf>,
    queued: VecDeque<(PathBuf, JoinHandle<ProbeResult>)>,
    gate: Arc<Gate>,
    depth: usize,
}

impl Prefetch {
    pub(crate) fn new(paths: Vec<PathBuf>) -> Self {
        let cores = std::thread::available_parallelism().map_or(START, usize::from);
        let mut prefetch = Self {
            pending: paths.into_iter(),
            queued: VecDeque::new(),
            gate: Arc::new(Gate::new(Control::new(cores))),
            depth: cores * QUEUED_PER_SLOT,
        };
        prefetch.fill();
        prefetch
    }

    /// The probe of `path` when it's next in line, or `None` when `path`
    /// wasn't given to probe.
    pub(crate) async fn take(&mut self, path: &Path) -> Option<ProbeResult> {
        if self.queued.front().is_none_or(|(next, _)| next != path) {
            return None;
        }
        let (_, probe) = self.queued.pop_front()?;
        self.fill();
        Some(probe.await.unwrap_or_else(|err| {
            Err(ProbeError::Io(std::io::Error::other(format!(
                "probe task failed: {err}"
            ))))
        }))
    }

    fn fill(&mut self) {
        while self.queued.len() < self.depth
            && let Some(path) = self.pending.next()
        {
            let gate = self.gate.clone();
            let probe = tokio::spawn({
                let path = path.clone();
                async move { gate.probe(&path).await }
            });
            self.queued.push_back((path, probe));
        }
    }
}

impl Drop for Prefetch {
    /// A scan that stops early kills the probes it no longer needs.
    fn drop(&mut self) {
        for (_, probe) in &self.queued {
            probe.abort();
        }
    }
}

/// The slots probes run in, as many as [`Control`] allows.
struct Gate {
    slots: Semaphore,
    control: Mutex<(Control, usize)>,
}

impl Gate {
    fn new(control: Control) -> Self {
        let limit = control.limit;
        Self {
            slots: Semaphore::new(limit),
            control: Mutex::new((control, limit)),
        }
    }

    async fn probe(&self, path: &Path) -> ProbeResult {
        let slot = self.slots.acquire().await.expect("never closed");
        let started = Instant::now();
        let result = crate::ffprobe::probe_media_file(path, None).await;
        let mut guard = self.control.lock().expect("probe control");
        let (control, slots) = &mut *guard;
        control.observe(started.elapsed());
        // A lowered limit is met as probes finish rather than by waiting for
        // free slots to take back.
        if *slots > control.limit {
            slot.forget();
            *slots -= 1;
        } else if *slots < control.limit {
            self.slots.add_permits(control.limit - *slots);
            *slots = control.limit;
        }
        result
    }
}

/// How many probes may run at once, from how long they take.
#[derive(Debug)]
struct Control {
    limit: usize,
    cap: usize,
    /// The quickest a typical probe has taken: as fast as probing gets here
    /// without contention.
    quickest: Option<Duration>,
    window: Vec<Duration>,
}

impl Control {
    fn new(cap: usize) -> Self {
        Self {
            limit: START.min(cap),
            cap,
            quickest: None,
            window: Vec::new(),
        }
    }

    fn observe(&mut self, took: Duration) {
        self.window.push(took);
        if self.window.len() < self.limit.max(MIN_WINDOW) {
            return;
        }
        self.window.sort_unstable();
        let typical = self.window[self.window.len() / 2];
        self.window.clear();
        // A probe on its own contends with no other: when the files or the
        // load around it have changed, that's how long one takes now.
        let quickest = match self.quickest {
            Some(quickest) if self.limit > 1 => quickest.min(typical),
            _ => typical,
        };
        self.quickest = Some(quickest);
        let allowed = quickest.mul_f64(TOLERANCE);
        self.limit = if typical <= allowed {
            self.limit + (self.limit / 4).max(1)
        } else {
            let fits = self.limit as f64 * allowed.as_secs_f64() / typical.as_secs_f64();
            (fits as usize).max(self.limit / 2)
        }
        .clamp(1, self.cap);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Feed `control` one window of probes that each take `took`.
    fn window(control: &mut Control, took: Duration) {
        for _ in 0..control.limit.max(MIN_WINDOW) {
            control.observe(took);
        }
    }

    #[test]
    fn climbs_to_one_per_core_while_probes_stay_quick() {
        let mut control = Control::new(32);
        for _ in 0..20 {
            window(&mut control, Duration::from_millis(110));
        }
        assert_eq!(control.limit, 32);
    }

    #[test]
    fn falls_back_once_probes_slow_down() {
        let mut control = Control::new(32);
        for _ in 0..20 {
            window(&mut control, Duration::from_millis(110));
        }
        // Three times slower: something is saturated.
        window(&mut control, Duration::from_millis(330));
        assert_eq!(control.limit, 16, "never more than halves at once");
        window(&mut control, Duration::from_millis(220));
        assert_eq!(control.limit, 12, "settles where probes fit the tolerance");
    }

    #[test]
    fn a_slower_disk_alone_doesnt_hold_it_down() {
        let mut control = Control::new(32);
        window(&mut control, Duration::from_millis(110));
        // The rest of the library sits on a network share: every probe is
        // slower, however few run.
        for _ in 0..20 {
            window(&mut control, Duration::from_millis(600));
        }
        assert_eq!(control.limit, 32);
    }
}
