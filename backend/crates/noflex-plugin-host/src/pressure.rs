// SPDX-License-Identifier: AGPL-3.0-only
//
// Host pressure: one judgement of how hard the machine is working, shared by
// everything that runs work nobody is waiting on. The server samples the host
// and feeds `PressureMonitor`; background workers, the plugin scheduler, the
// memory reclaimer and the `host-load` import read it through a
// `PressureHandle`.
//
// Pressure is how background work yields to the foreground: other programs,
// and NoFlex's own playback and scans. It never counts NoFlex's background
// tools, so sweeps don't hold each other back through it; they take turns
// instead (`noflex_core::turns`).
//
// The host enforces it: background work waits through a `BackgroundGate`
// whatever plugins do, and only on the resources it says it uses. Plugins see
// the same levels, never raw figures, so thresholds stay the host's to tune and
// third-party code learns nothing about the machine beyond "busy".
//
// Levels are coarse and smoothed. CPU, disk and network need two samples in a
// row over a threshold to climb, so a page load or a thumbnail doesn't defer
// anything; memory climbs at once, as running out of it is what does damage.
// Every resource steps down only after `COOL_DOWN` below its threshold.

use std::{fmt, sync::Arc, time::Duration};

use async_graphql::{Enum, SimpleObject};
use time::OffsetDateTime;
use tokio::{
    sync::watch,
    time::{Instant, sleep},
};

/// How long a resource must stay under a level's threshold to leave it.
const COOL_DOWN: Duration = Duration::from_secs(30);

/// Consecutive samples over a threshold before CPU, disk or network climb.
const SAMPLES_TO_CLIMB: u8 = 2;

/// Share of CPU other work may use before background work waits.
const CPU_ELEVATED: f32 = 50.0;
/// The same while someone is watching, so a stream keeps its headroom.
const CPU_ELEVATED_PLAYING: f32 = 30.0;
const CPU_CRITICAL: f32 = 85.0;

/// Share of the memory limit still available.
const MEM_ELEVATED_AVAILABLE: f64 = 0.15;
const MEM_CRITICAL_AVAILABLE: f64 = 0.07;
/// Memory PSI: share of the last 10 s some task stalled on memory.
const MEM_ELEVATED_PSI_SOME: f32 = 10.0;
/// Memory PSI: share of the last 10 s every task stalled on memory.
const MEM_CRITICAL_PSI_FULL: f32 = 5.0;

/// Busiest NoFlex disk's utilization.
const DISK_ELEVATED: f32 = 70.0;
const DISK_ELEVATED_PLAYING: f32 = 50.0;
const DISK_CRITICAL: f32 = 95.0;
/// IO PSI, as for memory.
const IO_ELEVATED_PSI_SOME: f32 = 25.0;
const IO_CRITICAL_PSI_FULL: f32 = 25.0;

/// Share of TCP segments sent that were retransmissions. There is no reliable
/// way to know a link's capacity passively, so congestion stands in for it;
/// being indirect and noisy, it never makes network critical.
const NET_ELEVATED_RETRANS: f64 = 0.03;
const NET_ELEVATED_RETRANS_PLAYING: f64 = 0.02;
/// Fewest TCP segments sent in a sample for its resends to mean anything:
/// about 3 Mbit/s over a 2 s sample. Interface bytes can't stand in for this,
/// as UDP (QUIC, WireGuard) moves them without TCP: a server sending 200 KB/s
/// that way sent 4 TCP segments a sample, so one resend read as 25%.
const NET_MIN_SEGMENTS: u64 = 500;

/// How much other work the host is doing, from least to most. Ordered, so
/// the overall level is the highest of the resources'.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Enum)]
#[graphql(name = "PressureLevel")]
pub enum Level {
    /// Background work runs.
    #[default]
    Normal,
    /// Background work waits, up to `backgroundPriority.maxDeferSecs`.
    Elevated,
    /// Background work waits longer, plugins run fewer calls at once, and
    /// idle memory is reclaimed when memory is the cause.
    Critical,
}

impl fmt::Display for Level {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Level::Normal => "normal",
            Level::Elevated => "elevated",
            Level::Critical => "critical",
        })
    }
}

/// What a level is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Enum)]
#[graphql(name = "PressureResource")]
pub enum Resource {
    Cpu,
    Memory,
    Disk,
    Network,
}

impl Resource {
    /// Every resource, for work that may lean on any of them.
    pub const ALL: [Resource; 4] = [
        Resource::Cpu,
        Resource::Memory,
        Resource::Disk,
        Resource::Network,
    ];

    fn index(self) -> usize {
        self as usize
    }
}

/// Linux pressure stall information for one resource, as percentages of the
/// last 10 seconds.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Psi {
    /// Time at least one task stalled.
    pub some_avg10: f32,
    /// Time every non-idle task stalled at once.
    pub full_avg10: f32,
}

/// One sample of the host, as the server measures it. A figure the platform
/// can't provide is `None` and judges nothing.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Readings {
    /// CPU used by everything but NoFlex's own process and its background
    /// tools, in percent of the host. Playback's ffmpeg counts as other work,
    /// as background work makes way for it; the background tools' ffmpeg
    /// doesn't, so sweeps never hold each other back.
    pub cpu_others_percent: Option<f32>,
    /// Memory still available to NoFlex: the host's, or its cgroup's when
    /// that is lower.
    pub mem_available_bytes: Option<u64>,
    /// What `mem_available_bytes` is a share of: the cgroup limit, or the
    /// host's total.
    pub mem_limit_bytes: Option<u64>,
    pub mem_psi: Option<Psi>,
    /// Utilization of the busiest disk holding NoFlex folders, in percent.
    pub disk_busy_percent: Option<f32>,
    pub io_psi: Option<Psi>,
    /// The share of that disk's traffic NoFlex's background tools moved,
    /// from 0 to 1. Disk judgements discount it, so a sweep's own reads
    /// don't hold back the sweeps after it. `None` counts all of it.
    pub disk_background_share: Option<f32>,
    /// TCP segments sent since the last sample, and how many of those were
    /// retransmissions, host-wide.
    pub tcp_segments: Option<TcpSegments>,
    /// Streams playing right now, paused ones not counted.
    pub playing: u32,
}

impl Readings {
    /// Whether `bytes` more could be in use without raising memory's level. Not
    /// before memory is first measured.
    pub fn can_spare(&self, bytes: u64) -> bool {
        match (self.mem_available_bytes, self.mem_limit_bytes) {
            (Some(available), Some(limit)) => {
                available.saturating_sub(bytes) as f64 >= limit as f64 * MEM_ELEVATED_AVAILABLE
            }
            _ => false,
        }
    }
}

/// TCP segment counts over one sample interval.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct TcpSegments {
    pub sent: u64,
    pub retransmitted: u64,
}

/// Why a resource is above normal.
#[derive(Debug, Clone, PartialEq, SimpleObject)]
#[graphql(name = "PressureReason")]
pub struct Reason {
    pub resource: Resource,
    pub level: Level,
    /// A short account of the reading, such as "6% of memory available".
    pub detail: String,
}

/// The host's pressure as of the latest sample.
#[derive(Debug, Clone, PartialEq, SimpleObject)]
#[graphql(name = "HostPressure")]
pub struct Pressure {
    /// The highest of the resources' levels.
    pub overall: Level,
    pub cpu: Level,
    pub memory: Level,
    pub disk: Level,
    pub network: Level,
    /// One for each resource above normal, highest first.
    pub reasons: Vec<Reason>,
    /// When `overall` last changed.
    pub since: OffsetDateTime,
    /// The sample the levels were judged from.
    #[graphql(skip)]
    pub readings: Readings,
}

impl Default for Pressure {
    fn default() -> Self {
        Self {
            overall: Level::Normal,
            cpu: Level::Normal,
            memory: Level::Normal,
            disk: Level::Normal,
            network: Level::Normal,
            reasons: Vec::new(),
            since: OffsetDateTime::UNIX_EPOCH,
            readings: Readings::default(),
        }
    }
}

impl Pressure {
    /// The level of one resource.
    pub fn level(&self, resource: Resource) -> Level {
        match resource {
            Resource::Cpu => self.cpu,
            Resource::Memory => self.memory,
            Resource::Disk => self.disk,
            Resource::Network => self.network,
        }
    }

    fn same_levels(&self, other: &Pressure) -> bool {
        self.overall == other.overall
            && Resource::ALL
                .iter()
                .all(|&r| self.level(r) == other.level(r))
    }
}

/// How background work yields to pressure, as a monitor starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PressureSettings {
    /// Longest a [`BackgroundGate`] holds work back while the host is
    /// elevated; six times this while critical. A host that never quiets
    /// still makes progress, slowly. [`PressureHandle::set_max_defer`]
    /// changes it later.
    pub max_defer: Duration,
}

impl Default for PressureSettings {
    fn default() -> Self {
        Self {
            max_defer: Duration::from_secs(10 * 60),
        }
    }
}

/// Read side of the host's pressure, and how long background work waits
/// it out. Cheap to clone; every clone sees the same monitor and the same
/// wait.
#[derive(Debug, Clone)]
pub struct PressureHandle {
    rx: watch::Receiver<Pressure>,
    max_defer: Arc<watch::Sender<Duration>>,
}

impl Default for PressureHandle {
    fn default() -> Self {
        Self::unmonitored()
    }
}

impl PressureHandle {
    /// A handle no monitor feeds: always [`Level::Normal`], so nothing
    /// waits. For tests and embeds that don't sample the host.
    pub fn unmonitored() -> Self {
        let (_, rx) = watch::channel(Pressure::default());
        Self {
            rx,
            max_defer: Arc::new(watch::channel(PressureSettings::default().max_defer).0),
        }
    }

    /// Longest a gate holds work back while what it uses is elevated; six
    /// times this while critical.
    pub fn max_defer(&self) -> Duration {
        *self.max_defer.borrow()
    }

    /// Changes [`Self::max_defer`] for every handle of this monitor. Gates
    /// take it from their next check, and one already waiting checks again
    /// at once, counting the time it has waited so far.
    pub fn set_max_defer(&self, max_defer: Duration) {
        self.max_defer.send_if_modified(|current| {
            let changed = *current != max_defer;
            *current = max_defer;
            changed
        });
    }

    /// The latest judgement.
    pub fn current(&self) -> Pressure {
        self.rx.borrow().clone()
    }

    /// The latest overall level.
    pub fn overall(&self) -> Level {
        self.rx.borrow().overall
    }

    /// The latest level of one resource.
    pub fn level(&self, resource: Resource) -> Level {
        self.rx.borrow().level(resource)
    }

    /// A receiver woken whenever a level changes (not on every sample).
    pub fn subscribe(&self) -> watch::Receiver<Pressure> {
        self.rx.clone()
    }

    /// A gate for one stream of background work, which leans on `uses`.
    /// It waits only while one of those, or memory, is above normal: a
    /// sweep that only calls providers needn't wait out a busy disk.
    pub fn gate(&self, uses: &'static [Resource]) -> BackgroundGate {
        BackgroundGate {
            handle: self.clone(),
            uses,
            blocked_since: None,
        }
    }

    /// The highest level among `uses` and memory, which everything uses.
    pub fn level_of(&self, uses: &[Resource]) -> Level {
        let pressure = self.rx.borrow();
        uses.iter()
            .map(|&resource| pressure.level(resource))
            .fold(pressure.memory, Level::max)
    }
}

/// Holds one stream of background work back while the host is under
/// pressure. Remembers how long the work has been waiting across calls, so a
/// loop that polls [`Self::try_admit`] gets the same starvation guard as one
/// that awaits [`Self::admit`].
#[derive(Debug, Clone)]
pub struct BackgroundGate {
    handle: PressureHandle,
    uses: &'static [Resource],
    blocked_since: Option<Instant>,
}

impl BackgroundGate {
    /// Whether the work may run now: with the resources it uses at
    /// [`Level::Normal`], or once it has
    /// waited [`PressureHandle::max_defer`] (six times that while critical)
    /// since it was first refused, so work on a host that never quiets still
    /// runs, one turn per wait. An admission restarts the wait.
    pub fn try_admit(&mut self) -> bool {
        let level = self.handle.level_of(self.uses);
        let Some(limit) = self.limit(level) else {
            self.blocked_since = None;
            return true;
        };
        let since = *self.blocked_since.get_or_insert_with(|| {
            tracing::debug!(%level, "background work waiting for the host to quiet");
            Instant::now()
        });
        if since.elapsed() >= limit {
            tracing::debug!(%level, "host never quieted; running background work anyway");
            self.blocked_since = None;
            return true;
        }
        false
    }

    /// Waits until [`Self::try_admit`] would admit. Returns at once on a
    /// handle whose monitor is gone.
    pub async fn admit(&mut self) {
        let mut rx = self.handle.subscribe();
        let mut max_defer = self.handle.max_defer.subscribe();
        loop {
            rx.borrow_and_update();
            max_defer.borrow_and_update();
            if self.try_admit() {
                return;
            }
            let limit = self
                .limit(self.handle.level_of(self.uses))
                .unwrap_or_default();
            let waited = self.blocked_since.map_or(Duration::ZERO, |s| s.elapsed());
            tokio::select! {
                changed = rx.changed() => if changed.is_err() {
                    return;
                },
                // Never an error: this gate's handle holds the sender.
                _ = max_defer.changed() => {}
                () = sleep(limit.saturating_sub(waited)) => {}
            }
        }
    }

    fn limit(&self, level: Level) -> Option<Duration> {
        let max_defer = self.handle.max_defer();
        match level {
            Level::Normal => None,
            Level::Elevated => Some(max_defer),
            Level::Critical => Some(max_defer * 6),
        }
    }
}

/// Judges each sample and publishes the result to every [`PressureHandle`].
#[derive(Debug)]
pub struct PressureMonitor {
    tx: watch::Sender<Pressure>,
    max_defer: Arc<watch::Sender<Duration>>,
    states: [Smoothed; 4],
}

impl PressureMonitor {
    pub fn new(settings: PressureSettings) -> Self {
        let (tx, _) = watch::channel(Pressure::default());
        Self {
            tx,
            max_defer: Arc::new(watch::channel(settings.max_defer).0),
            states: Default::default(),
        }
    }

    /// A handle onto this monitor's judgements.
    pub fn handle(&self) -> PressureHandle {
        PressureHandle {
            rx: self.tx.subscribe(),
            max_defer: self.max_defer.clone(),
        }
    }

    /// Judge one sample taken at `now`. Handles are woken only when a level
    /// changes; the readings and reasons update silently in between.
    pub fn observe(&mut self, readings: Readings, now: Instant) {
        let mut reasons = Vec::new();
        let mut levels = [Level::Normal; 4];
        for resource in Resource::ALL {
            let (target, detail) = judge(resource, &readings);
            let state = &mut self.states[resource.index()];
            let level = state.step(target, resource == Resource::Memory, now);
            levels[resource.index()] = level;
            if target >= level {
                state.detail = detail.clone();
            }
            if level > Level::Normal {
                // Cooling down, the reading no longer calls for the level:
                // say what raised it.
                let detail = if target < level {
                    state.detail.as_ref().map(|d| format!("{d}, easing"))
                } else {
                    detail
                };
                reasons.push(Reason {
                    resource,
                    level,
                    detail: detail.unwrap_or_else(|| "easing".to_owned()),
                });
            }
        }
        reasons.sort_by_key(|r| std::cmp::Reverse(r.level));
        let overall = levels.iter().copied().max().unwrap_or_default();
        self.tx.send_if_modified(|current| {
            let next = Pressure {
                overall,
                cpu: levels[Resource::Cpu.index()],
                memory: levels[Resource::Memory.index()],
                disk: levels[Resource::Disk.index()],
                network: levels[Resource::Network.index()],
                reasons,
                since: if overall == current.overall {
                    current.since
                } else {
                    OffsetDateTime::now_utc()
                },
                readings,
            };
            let changed = !next.same_levels(current);
            if next.overall != current.overall {
                let why: Vec<&str> = next.reasons.iter().map(|r| r.detail.as_str()).collect();
                tracing::info!(
                    from = %current.overall,
                    to = %next.overall,
                    reasons = ?why,
                    "host pressure changed"
                );
            }
            *current = next;
            changed
        });
    }
}

/// One resource's level with its smoothing state.
#[derive(Debug, Default)]
struct Smoothed {
    level: Level,
    /// Consecutive samples judged above `level`.
    rising: u8,
    /// Since when samples have been judged below `level`.
    below_since: Option<Instant>,
    /// What the last sample judged at `level` or above said.
    detail: Option<String>,
}

impl Smoothed {
    fn step(&mut self, target: Level, climb_at_once: bool, now: Instant) -> Level {
        match target.cmp(&self.level) {
            std::cmp::Ordering::Greater => {
                self.below_since = None;
                self.rising = self.rising.saturating_add(1);
                if climb_at_once || self.rising >= SAMPLES_TO_CLIMB {
                    self.level = target;
                    self.rising = 0;
                }
            }
            std::cmp::Ordering::Equal => {
                self.rising = 0;
                self.below_since = None;
            }
            std::cmp::Ordering::Less => {
                self.rising = 0;
                let since = *self.below_since.get_or_insert(now);
                if now.duration_since(since) >= COOL_DOWN {
                    self.level = target;
                    self.below_since = None;
                }
            }
        }
        self.level
    }
}

/// The level one sample calls for, with what drove it when above normal.
fn judge(resource: Resource, r: &Readings) -> (Level, Option<String>) {
    let playing = r.playing > 0;
    let during = if playing { " during playback" } else { "" };
    match resource {
        Resource::Cpu => {
            let Some(cpu) = r.cpu_others_percent else {
                return (Level::Normal, None);
            };
            let elevated = if playing {
                CPU_ELEVATED_PLAYING
            } else {
                CPU_ELEVATED
            };
            let level = if cpu >= CPU_CRITICAL {
                Level::Critical
            } else if cpu >= elevated {
                Level::Elevated
            } else {
                Level::Normal
            };
            let detail = format!("CPU {cpu:.0}% busy with other work{during}");
            (level, (level > Level::Normal).then_some(detail))
        }
        Resource::Memory => {
            let available = match (r.mem_available_bytes, r.mem_limit_bytes) {
                (Some(available), Some(limit)) if limit > 0 => {
                    Some(available as f64 / limit as f64)
                }
                _ => None,
            };
            let psi = r.mem_psi.unwrap_or_default();
            let low = |share: f64| available.is_some_and(|a| a < share);
            let (level, detail) = if low(MEM_CRITICAL_AVAILABLE) {
                (Level::Critical, None)
            } else if psi.full_avg10 > MEM_CRITICAL_PSI_FULL {
                (
                    Level::Critical,
                    Some(format!(
                        "all tasks stalled on memory {:.0}% of the time",
                        psi.full_avg10
                    )),
                )
            } else if low(MEM_ELEVATED_AVAILABLE) {
                (Level::Elevated, None)
            } else if psi.some_avg10 > MEM_ELEVATED_PSI_SOME {
                (
                    Level::Elevated,
                    Some(format!(
                        "tasks stalled on memory {:.0}% of the time",
                        psi.some_avg10
                    )),
                )
            } else {
                (Level::Normal, None)
            };
            let detail = detail
                .or_else(|| available.map(|a| format!("{:.0}% of memory available", a * 100.0)));
            (level, detail.filter(|_| level > Level::Normal))
        }
        Resource::Disk => {
            // What's left once NoFlex's background tools are taken out. A
            // stall doesn't split by bytes moved, but nothing better tells
            // whose it was, and a sweep must not wait out its own reads.
            let others = 1.0 - r.disk_background_share.unwrap_or(0.0).clamp(0.0, 1.0);
            let busy = r.disk_busy_percent.map(|b| b * others);
            let psi = r.io_psi.map_or_else(Psi::default, |p| Psi {
                some_avg10: p.some_avg10 * others,
                full_avg10: p.full_avg10 * others,
            });
            let elevated = if playing {
                DISK_ELEVATED_PLAYING
            } else {
                DISK_ELEVATED
            };
            let busy_detail = |b: f32| format!("disk {b:.0}% busy with other work{during}");
            let (level, detail) = if busy.is_some_and(|b| b >= DISK_CRITICAL) {
                (Level::Critical, busy.map(busy_detail))
            } else if psi.full_avg10 > IO_CRITICAL_PSI_FULL {
                (
                    Level::Critical,
                    Some(format!(
                        "all tasks stalled on disk {:.0}% of the time",
                        psi.full_avg10
                    )),
                )
            } else if busy.is_some_and(|b| b >= elevated) {
                (Level::Elevated, busy.map(busy_detail))
            } else if psi.some_avg10 > IO_ELEVATED_PSI_SOME {
                (
                    Level::Elevated,
                    Some(format!(
                        "tasks stalled on disk {:.0}% of the time",
                        psi.some_avg10
                    )),
                )
            } else {
                (Level::Normal, None)
            };
            (level, detail)
        }
        Resource::Network => {
            let Some(tcp) = r.tcp_segments.filter(|t| t.sent >= NET_MIN_SEGMENTS) else {
                return (Level::Normal, None);
            };
            let ratio = tcp.retransmitted as f64 / tcp.sent as f64;
            let elevated = if playing {
                NET_ELEVATED_RETRANS_PLAYING
            } else {
                NET_ELEVATED_RETRANS
            };
            if ratio >= elevated {
                (
                    Level::Elevated,
                    Some(format!(
                        "{:.1}% of TCP segments resent{during}",
                        ratio * 100.0
                    )),
                )
            } else {
                (Level::Normal, None)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GIB: u64 = 1024 * 1024 * 1024;
    const TICK: Duration = Duration::from_secs(2);

    fn cpu(percent: f32) -> Readings {
        Readings {
            cpu_others_percent: Some(percent),
            ..Default::default()
        }
    }

    fn memory(available_gib: f64) -> Readings {
        Readings {
            mem_available_bytes: Some((available_gib * GIB as f64) as u64),
            mem_limit_bytes: Some(10 * GIB),
            ..Default::default()
        }
    }

    /// Feeds `samples` one tick apart and returns the level after each.
    fn levels(samples: impl IntoIterator<Item = Readings>) -> Vec<Level> {
        let mut monitor = PressureMonitor::new(PressureSettings::default());
        let handle = monitor.handle();
        let mut now = Instant::now();
        samples
            .into_iter()
            .map(|r| {
                now += TICK;
                monitor.observe(r, now);
                handle.overall()
            })
            .collect()
    }

    #[test]
    fn memory_is_spared_only_down_to_the_elevated_level() {
        const GIB: u64 = 1 << 30;
        let host = |available: u64| Readings {
            mem_available_bytes: Some(available * GIB),
            mem_limit_bytes: Some(16 * GIB),
            ..Readings::default()
        };
        // 15% of 16 GiB is 2.4.
        assert!(host(5).can_spare(2 * GIB));
        assert!(!host(4).can_spare(2 * GIB));
        assert!(!host(1).can_spare(2 * GIB));
        assert!(!Readings::default().can_spare(0));
    }

    #[test]
    fn a_single_cpu_spike_defers_nothing() {
        use Level::*;
        assert_eq!(
            levels([
                cpu(90.0),
                cpu(10.0),
                cpu(60.0),
                cpu(60.0),
                cpu(90.0),
                cpu(90.0)
            ]),
            [Normal, Normal, Normal, Elevated, Elevated, Critical]
        );
    }

    #[test]
    fn playback_lowers_the_bar_without_forcing_it() {
        let playing = |percent| Readings {
            playing: 1,
            ..cpu(percent)
        };
        assert_eq!(
            levels([playing(5.0), playing(5.0)]).last(),
            Some(&Level::Normal)
        );
        assert_eq!(
            levels([playing(35.0), playing(35.0)]).last(),
            Some(&Level::Elevated)
        );
        assert_eq!(levels([cpu(35.0), cpu(35.0)]).last(), Some(&Level::Normal));
    }

    #[test]
    fn memory_climbs_at_once_and_eases_off_slowly() {
        let mut samples = vec![memory(0.5)];
        // 30 s of plenty: 15 ticks to leave critical.
        samples.extend(std::iter::repeat_n(memory(8.0), 16));
        let seen = levels(samples);
        assert_eq!(seen[0], Level::Critical);
        let mut monitor = PressureMonitor::new(PressureSettings::default());
        monitor.observe(memory(0.5), Instant::now());
        monitor.observe(memory(8.0), Instant::now() + TICK);
        assert_eq!(
            monitor.handle().current().reasons[0].detail,
            "5% of memory available, easing"
        );
        assert_eq!(seen[14], Level::Critical);
        assert_eq!(seen[16], Level::Normal);
    }

    #[test]
    fn memory_stalls_count_without_a_shortfall() {
        let stalled = Readings {
            mem_psi: Some(Psi {
                some_avg10: 30.0,
                full_avg10: 8.0,
            }),
            ..memory(8.0)
        };
        assert_eq!(levels([stalled]), [Level::Critical]);
    }

    #[test]
    fn retransmits_raise_network_only_with_real_traffic() {
        let lossy = |sent| Readings {
            tcp_segments: Some(TcpSegments {
                sent,
                retransmitted: sent / 4,
            }),
            ..Default::default()
        };
        assert_eq!(levels([lossy(8), lossy(8)]).last(), Some(&Level::Normal));
        assert_eq!(
            levels([lossy(2000), lossy(2000)]).last(),
            Some(&Level::Elevated)
        );
    }

    #[test]
    fn a_disk_busy_with_background_tools_alone_is_normal() {
        let disk = |share| Readings {
            disk_busy_percent: Some(90.0),
            io_psi: Some(Psi {
                some_avg10: 60.0,
                full_avg10: 30.0,
            }),
            disk_background_share: share,
            ..Default::default()
        };
        assert_eq!(
            levels([disk(Some(1.0)), disk(Some(1.0))]).last(),
            Some(&Level::Normal)
        );
        assert_eq!(
            levels([disk(None), disk(None)]).last(),
            Some(&Level::Critical)
        );
        // Playback's or another program's half still counts.
        assert_eq!(
            levels([disk(Some(0.5)), disk(Some(0.5))]).last(),
            Some(&Level::Elevated)
        );
    }

    #[test]
    fn reasons_name_what_is_under_pressure() {
        let mut monitor = PressureMonitor::new(PressureSettings::default());
        monitor.observe(memory(0.5), Instant::now());
        let pressure = monitor.handle().current();
        assert_eq!(pressure.memory, Level::Critical);
        assert_eq!(pressure.reasons.len(), 1);
        assert_eq!(pressure.reasons[0].detail, "5% of memory available");
    }

    fn gate(settings: PressureSettings) -> (PressureMonitor, BackgroundGate) {
        let monitor = PressureMonitor::new(settings);
        let gate = monitor.handle().gate(&[Resource::Cpu, Resource::Disk]);
        (monitor, gate)
    }

    const DEFER: PressureSettings = PressureSettings {
        max_defer: Duration::from_secs(60),
    };

    #[tokio::test(start_paused = true)]
    async fn gate_admits_once_the_host_quiets() {
        let (mut monitor, mut gate) = gate(DEFER);
        monitor.observe(memory(1.0), Instant::now());
        let started = Instant::now();
        let quiet = async {
            sleep(Duration::from_secs(10)).await;
            monitor.observe(memory(8.0), Instant::now());
            sleep(COOL_DOWN).await;
            monitor.observe(memory(8.0), Instant::now());
        };
        tokio::join!(gate.admit(), quiet);
        assert_eq!(started.elapsed(), Duration::from_secs(10) + COOL_DOWN);
    }

    #[tokio::test(start_paused = true)]
    async fn gate_runs_work_on_a_host_that_never_quiets() {
        let (mut monitor, mut gate) = gate(DEFER);
        monitor.observe(memory(1.2), Instant::now());
        let started = Instant::now();
        gate.admit().await;
        assert_eq!(started.elapsed(), DEFER.max_defer);

        monitor.observe(memory(0.2), Instant::now());
        let started = Instant::now();
        gate.admit().await;
        assert_eq!(started.elapsed(), DEFER.max_defer * 6);
    }

    #[tokio::test(start_paused = true)]
    async fn a_polled_gate_keeps_its_wait_between_polls() {
        let (mut monitor, mut gate) = gate(DEFER);
        monitor.observe(memory(1.2), Instant::now());
        assert!(!gate.try_admit());
        sleep(DEFER.max_defer / 2).await;
        assert!(!gate.try_admit());
        sleep(DEFER.max_defer / 2).await;
        assert!(gate.try_admit());
        assert!(!gate.try_admit(), "an admission restarts the wait");
    }

    #[tokio::test(start_paused = true)]
    async fn a_new_wait_reaches_gates_already_waiting() {
        let (mut monitor, mut gate) = gate(DEFER);
        monitor.observe(memory(1.2), Instant::now());
        let handle = monitor.handle();
        let started = Instant::now();
        let shorten = async {
            sleep(Duration::from_secs(10)).await;
            handle.set_max_defer(Duration::from_secs(20));
        };
        tokio::join!(gate.admit(), shorten);
        assert_eq!(started.elapsed(), Duration::from_secs(20));

        handle.set_max_defer(Duration::from_secs(120));
        let started = Instant::now();
        gate.admit().await;
        assert_eq!(started.elapsed(), Duration::from_secs(120));
    }

    #[test]
    fn a_gate_waits_only_on_what_its_work_uses() {
        let (mut monitor, mut gate) = gate(DEFER);
        let lossy = Readings {
            tcp_segments: Some(TcpSegments {
                sent: 2000,
                retransmitted: 500,
            }),
            ..Default::default()
        };
        let now = Instant::now();
        monitor.observe(lossy.clone(), now);
        monitor.observe(lossy, now + TICK);
        assert_eq!(monitor.handle().overall(), Level::Elevated);
        assert!(gate.try_admit(), "disk and CPU work ignores the network");
        assert!(!monitor.handle().gate(&[Resource::Network]).try_admit());

        monitor.observe(memory(1.0), now + TICK * 2);
        assert!(!gate.try_admit(), "memory holds everything back");
    }

    #[tokio::test(start_paused = true)]
    async fn an_unmonitored_gate_never_waits() {
        let started = Instant::now();
        PressureHandle::unmonitored()
            .gate(&Resource::ALL)
            .admit()
            .await;
        assert!(
            PressureHandle::unmonitored()
                .gate(&Resource::ALL)
                .try_admit()
        );
        assert_eq!(started.elapsed(), Duration::ZERO);
    }
}
