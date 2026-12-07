// SPDX-License-Identifier: AGPL-3.0-only
//
// Host and process sampling. sysinfo reports CPU usage as the delta
// between two refreshes and network counters as running totals, so the
// sampler is stateful: it keeps the previous totals and derives
// per-second rates from its own clock rather than trusting the
// refresh cadence.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    time::Instant,
};

use noflex_graphql::admin_status::{
    CpuBreakdown, CpuCore, CpuStatus, DiskDevice, DiskIo, HostInfo, LoadAverage, MemoryStatus,
    NetworkInterface, NetworkTotals, ProcessStatus, ServerTraffic, Traffic,
};
use noflex_plugin_host::pressure::{Psi, TcpSegments};
use sysinfo::{
    CpuRefreshKind, MemoryRefreshKind, Networks, Pid, ProcessRefreshKind, ProcessesToUpdate,
    RefreshKind, System,
};
use time::OffsetDateTime;

/// One host reading, minus the parts the service assembles itself.
#[derive(Debug, Clone, Default)]
pub struct HostSample {
    pub host: HostInfo,
    pub cpu: CpuStatus,
    pub memory: MemoryStatus,
    pub process: ProcessStatus,
    pub network: Vec<NetworkInterface>,
    pub network_total: NetworkTotals,
    pub server_traffic: ServerTraffic,
    /// Every block device the OS counts, by name, without mount points.
    pub disks: HashMap<String, DiskDevice>,
    pub server_io: Option<DiskIo>,
    pub pressure: PressureInputs,
}

/// What host pressure is judged from beyond the figures above. Each is
/// `None` where the platform doesn't provide it (PSI and TCP counters are
/// Linux-only).
#[derive(Debug, Clone, Default)]
pub struct PressureInputs {
    /// Memory NoFlex can still use: the host's available memory, or what
    /// its cgroup's limit leaves when that is less.
    pub mem_available_bytes: Option<u64>,
    /// The cgroup's limit when it has one below the host's total, else the
    /// total.
    pub mem_limit_bytes: Option<u64>,
    /// The worse of the host's and NoFlex's cgroup's.
    pub mem_psi: Option<Psi>,
    pub io_psi: Option<Psi>,
    /// TCP segments sent and resent since the previous sample.
    pub tcp_segments: Option<TcpSegments>,
    /// CPU NoFlex's background tools used, in percent of the host.
    pub background_cpu_percent: Option<f32>,
    /// Bytes per second NoFlex's background tools read from and wrote to
    /// storage.
    pub background_io_bytes_per_sec: Option<f64>,
}

/// NoFlex's own byte counters at one instant, each `(received, sent)`
/// since the process started.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TrafficTotals {
    pub clients: (u64, u64),
    pub plugins: (u64, u64),
}

pub struct HostSampler {
    system: Option<System>,
    networks: Option<Networks>,
    pid: Option<Pid>,
    prev_net: HashMap<String, (u64, u64)>,
    prev_traffic: Option<TrafficTotals>,
    prev_disks: HashMap<String, DiskCounters>,
    prev_io: Option<(u64, u64)>,
    prev_cpu_times: HashMap<String, CpuTimes>,
    /// Each child's CPU ticks at the last sample, by pid.
    prev_child_ticks: HashMap<u32, u64>,
    /// Each background tool's storage bytes at the last sample, by pid.
    prev_background_io: HashMap<u32, u64>,
    /// TCP `(OutSegs, RetransSegs)` at the last sample.
    prev_tcp: Option<(u64, u64)>,
    /// NoFlex's own cgroup v2 directory, when it has one.
    cgroup: Option<PathBuf>,
    prev_at: Option<Instant>,
}

impl HostSampler {
    /// Never fails: a platform sysinfo can't read yields zeroed figures.
    pub fn new() -> Self {
        let system = System::new_with_specifics(
            RefreshKind::nothing()
                .with_cpu(CpuRefreshKind::nothing().with_usage().with_frequency())
                .with_memory(MemoryRefreshKind::everything()),
        )
        .ok();
        Self {
            system,
            networks: Networks::new_with_refreshed_list().ok(),
            pid: sysinfo::get_current_pid().ok(),
            prev_net: HashMap::new(),
            prev_traffic: None,
            prev_disks: HashMap::new(),
            prev_io: None,
            prev_cpu_times: HashMap::new(),
            prev_child_ticks: HashMap::new(),
            prev_background_io: HashMap::new(),
            prev_tcp: None,
            cgroup: own_cgroup(),
            prev_at: None,
        }
    }

    /// Refresh and read, taking NoFlex's own counters as read by the
    /// caller. Blocking (reads `/proc`); call off the async executor. CPU
    /// figures and rates are meaningful from the second call on.
    pub fn sample(&mut self, traffic: TrafficTotals) -> HostSample {
        let now = Instant::now();
        let elapsed = self.prev_at.map(|t| now.duration_since(t).as_secs_f64());
        self.prev_at = Some(now);

        let mut out = HostSample {
            host: host_info(),
            ..HostSample::default()
        };
        if let Some(sys) = self.system.as_mut() {
            sys.refresh_cpu_specifics(CpuRefreshKind::nothing().with_usage().with_frequency());
            sys.refresh_memory();
            if let Some(pid) = self.pid {
                sys.refresh_processes_specifics(
                    ProcessesToUpdate::Some(&[pid]),
                    true,
                    ProcessRefreshKind::nothing()
                        .with_cpu()
                        .with_memory()
                        .with_tasks(),
                );
            }
            out.cpu = cpu_status(sys);
            out.memory = memory_status(sys);
            let (available, limit) = memory_headroom(
                out.memory.available_bytes,
                out.memory.total_bytes,
                self.cgroup.as_deref().and_then(cgroup_memory),
            );
            out.pressure.mem_available_bytes = Some(available);
            out.pressure.mem_limit_bytes = Some(limit).filter(|&l| l > 0);
            out.process = self
                .pid
                .and_then(|pid| sys.process(pid))
                .map(|p| process_status(p, out.cpu.logical_cores))
                .unwrap_or_default();
        }
        if let Some(times) = read_cpu_times() {
            out.cpu.breakdown = times
                .get("cpu")
                .and_then(|cur| Some(cur.since(self.prev_cpu_times.get("cpu")?)));
            for core in &mut out.cpu.cores {
                let name = format!("cpu{}", core.index);
                core.breakdown = times
                    .get(&name)
                    .and_then(|cur| Some(cur.since(self.prev_cpu_times.get(&name)?)));
            }
            self.prev_cpu_times = times;
        }
        if let Some(children) = child_stats() {
            out.process.child_processes = Some(u32::try_from(children.len()).unwrap_or(u32::MAX));
            // A child new since the last sample started within it, so all
            // its time and I/O fall in the interval.
            let spent = |only_background: bool| -> u64 {
                children
                    .iter()
                    .filter(|(_, c)| !only_background || c.background)
                    .map(|(pid, c)| {
                        c.ticks
                            .saturating_sub(self.prev_child_ticks.get(pid).copied().unwrap_or(0))
                    })
                    .sum()
            };
            let percent =
                |ticks: u64, dt: f64| (ticks as f64 / clock_ticks_per_sec() / dt * 100.0) as f32;
            out.process.children_cpu_percent = elapsed.map(|dt| percent(spent(false), dt));
            let cores = out.cpu.logical_cores.max(1) as f32;
            out.pressure.background_cpu_percent =
                elapsed.map(|dt| percent(spent(true), dt) / cores);
            let background_io: HashMap<u32, u64> = children
                .iter()
                .filter(|(_, c)| c.background)
                .filter_map(|(&pid, _)| Some((pid, child_io_bytes(pid)?)))
                .collect();
            out.pressure.background_io_bytes_per_sec = elapsed.filter(|&dt| dt > 0.0).map(|dt| {
                let moved: u64 = background_io
                    .iter()
                    .map(|(pid, &bytes)| {
                        bytes.saturating_sub(self.prev_background_io.get(pid).copied().unwrap_or(0))
                    })
                    .sum();
                moved as f64 / dt
            });
            self.prev_child_ticks = children
                .into_iter()
                .map(|(pid, c)| (pid, c.ticks))
                .collect();
            self.prev_background_io = background_io;
        }
        if let Some(networks) = self.networks.as_mut() {
            networks.refresh(true);
            let (ifaces, totals) = network_status(networks, &mut self.prev_net, elapsed);
            out.network = ifaces;
            out.network_total = totals;
        }
        let prev = self.prev_traffic.replace(traffic);
        out.server_traffic = ServerTraffic {
            clients: traffic_since(prev.map(|p| p.clients), traffic.clients, elapsed),
            plugins: traffic_since(prev.map(|p| p.plugins), traffic.plugins, elapsed),
        };
        let disks = read_diskstats();
        out.disks = disks
            .iter()
            .map(|(name, cur)| {
                let device = disk_since(name, self.prev_disks.get(name), cur, elapsed);
                (name.clone(), device)
            })
            .collect();
        self.prev_disks = disks;
        // Cumulative, so never lower: a child exited but not yet reaped
        // reads as zero for a moment before the kernel adds it to ours.
        let io = own_io().map(|(r, w)| match self.prev_io {
            Some((pr, pw)) => (r.max(pr), w.max(pw)),
            None => (r, w),
        });
        out.server_io = io.map(|(r, w)| {
            let (read_rate, write_rate) = match (self.prev_io, elapsed) {
                (Some((pr, pw)), Some(dt)) => (rate(pr, r, dt), rate(pw, w, dt)),
                _ => (0.0, 0.0),
            };
            DiskIo {
                read_bytes_per_sec: read_rate,
                write_bytes_per_sec: write_rate,
                read_total_bytes: r,
                write_total_bytes: w,
            }
        });
        self.prev_io = io;
        out.pressure.mem_psi = worse_psi(
            read_psi(Path::new("/proc/pressure/memory")),
            self.cgroup
                .as_deref()
                .and_then(|dir| read_psi(&dir.join("memory.pressure"))),
        );
        out.pressure.io_psi = worse_psi(
            read_psi(Path::new("/proc/pressure/io")),
            self.cgroup
                .as_deref()
                .and_then(|dir| read_psi(&dir.join("io.pressure"))),
        );
        let tcp = std::fs::read_to_string("/proc/net/snmp")
            .ok()
            .and_then(|t| parse_snmp_tcp(&t));
        out.pressure.tcp_segments = match (self.prev_tcp, tcp) {
            (Some((out_prev, re_prev)), Some((out_cur, re_cur))) => Some(TcpSegments {
                sent: out_cur.saturating_sub(out_prev),
                retransmitted: re_cur.saturating_sub(re_prev),
            }),
            _ => None,
        };
        self.prev_tcp = tcp;
        out
    }
}

/// What memory NoFlex has left and what that is a share of. A cgroup limit
/// below the host's total wins, counting the cgroup's inactive page cache as
/// available, as the kernel reclaims it before failing an allocation.
fn memory_headroom(
    host_available: u64,
    host_total: u64,
    cgroup: Option<CgroupMemory>,
) -> (u64, u64) {
    match cgroup {
        Some(c) if c.max < host_total => {
            let used = c.current.saturating_sub(c.inactive_file);
            (c.max.saturating_sub(used).min(host_available), c.max)
        }
        _ => (host_available, host_total),
    }
}

/// A cgroup v2's memory figures, in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CgroupMemory {
    max: u64,
    current: u64,
    inactive_file: u64,
}

/// `None` when the cgroup has no limit (`max`) or the files aren't there.
fn cgroup_memory(dir: &Path) -> Option<CgroupMemory> {
    let read = |name: &str| std::fs::read_to_string(dir.join(name)).ok();
    let max = read("memory.max")?.trim().parse().ok()?;
    let current = read("memory.current")?.trim().parse().ok()?;
    let inactive_file = read("memory.stat")
        .and_then(|stat| {
            stat.lines()
                .find_map(|l| l.strip_prefix("inactive_file ")?.trim().parse().ok())
        })
        .unwrap_or(0);
    Some(CgroupMemory {
        max,
        current,
        inactive_file,
    })
}

/// NoFlex's cgroup v2 directory under `/sys/fs/cgroup`. `None` on cgroup v1,
/// outside Linux, or where the directory isn't mounted.
fn own_cgroup() -> Option<PathBuf> {
    let table = std::fs::read_to_string("/proc/self/cgroup").ok()?;
    let path = parse_cgroup_v2(&table)?;
    let dir = Path::new("/sys/fs/cgroup").join(path.trim_start_matches('/'));
    dir.is_dir().then_some(dir)
}

/// The unified hierarchy's path from `/proc/self/cgroup` (the `0::` line).
fn parse_cgroup_v2(table: &str) -> Option<&str> {
    table.lines().find_map(|l| l.strip_prefix("0::"))
}

fn read_psi(path: &Path) -> Option<Psi> {
    parse_psi(&std::fs::read_to_string(path).ok()?)
}

/// `avg10` of a PSI file's `some` and `full` lines. A file without a `full`
/// line (CPU, on older kernels) reads it as 0.
fn parse_psi(text: &str) -> Option<Psi> {
    let avg10 = |kind: &str| {
        text.lines()
            .find(|l| l.starts_with(kind))?
            .split_whitespace()
            .find_map(|f| f.strip_prefix("avg10=")?.parse::<f32>().ok())
    };
    Some(Psi {
        some_avg10: avg10("some ")?,
        full_avg10: avg10("full ").unwrap_or(0.0),
    })
}

fn worse_psi(a: Option<Psi>, b: Option<Psi>) -> Option<Psi> {
    match (a, b) {
        (Some(a), Some(b)) => Some(Psi {
            some_avg10: a.some_avg10.max(b.some_avg10),
            full_avg10: a.full_avg10.max(b.full_avg10),
        }),
        (a, b) => a.or(b),
    }
}

/// `(OutSegs, RetransSegs)` from `/proc/net/snmp`, whose `Tcp:` lines are a
/// header row of names and a row of values.
fn parse_snmp_tcp(table: &str) -> Option<(u64, u64)> {
    let mut rows = table.lines().filter(|l| l.starts_with("Tcp:"));
    let names = rows.next()?.split_whitespace();
    let values = rows.next()?.split_whitespace();
    let mut out = None;
    let mut retrans = None;
    for (name, value) in names.zip(values) {
        match name {
            "OutSegs" => out = value.parse().ok(),
            "RetransSegs" => retrans = value.parse().ok(),
            _ => {}
        }
    }
    Some((out?, retrans?))
}

impl Default for HostSampler {
    fn default() -> Self {
        Self::new()
    }
}

fn host_info() -> HostInfo {
    let booted_at = System::boot_time()
        .ok()
        .and_then(|s| OffsetDateTime::from_unix_timestamp(i64::try_from(s).ok()?).ok());
    HostInfo {
        hostname: System::host_name().ok(),
        os_name: System::name().ok(),
        os_version: System::long_os_version()
            .ok()
            .or_else(|| System::os_version().ok()),
        kernel_version: System::kernel_version().ok(),
        arch: System::cpu_arch(),
        booted_at,
        uptime_seconds: System::uptime().ok(),
    }
}

fn cpu_status(sys: &System) -> CpuStatus {
    let cpus = sys.cpus();
    CpuStatus {
        usage_percent: sys.global_cpu_usage(),
        brand: cpus
            .first()
            .map(|c| c.brand().trim().to_owned())
            .unwrap_or_default(),
        physical_cores: System::physical_core_count()
            .ok()
            .and_then(|n| u32::try_from(n).ok()),
        logical_cores: u32::try_from(cpus.len()).unwrap_or(u32::MAX),
        cores: cpus
            .iter()
            .enumerate()
            .map(|(i, c)| CpuCore {
                index: u32::try_from(i).unwrap_or(u32::MAX),
                usage_percent: c.usage(),
                frequency_mhz: c.frequency(),
                breakdown: None,
            })
            .collect(),
        load_average: System::load_average().ok().map(|l| LoadAverage {
            one: l.one,
            five: l.five,
            fifteen: l.fifteen,
        }),
        breakdown: None,
    }
}

fn memory_status(sys: &System) -> MemoryStatus {
    MemoryStatus {
        total_bytes: sys.total_memory(),
        used_bytes: sys.used_memory(),
        available_bytes: sys.available_memory(),
        swap_total_bytes: sys.total_swap(),
        swap_used_bytes: sys.used_swap(),
        cgroup_limit_bytes: sys
            .cgroup_limits()
            .map(|c| c.total_memory)
            // An unlimited cgroup reports the host total or more.
            .filter(|&limit| limit > 0 && limit < sys.total_memory()),
    }
}

fn process_status(p: &sysinfo::Process, logical_cores: u32) -> ProcessStatus {
    let cpu = p.cpu_usage();
    ProcessStatus {
        pid: p.pid().as_u32(),
        cpu_percent: cpu,
        cpu_percent_of_host: if logical_cores == 0 {
            cpu
        } else {
            cpu / logical_cores as f32
        },
        rss_bytes: p.memory(),
        virtual_bytes: p.virtual_memory(),
        threads: p.tasks().and_then(|t| u32::try_from(t.len()).ok()),
        open_files: p.open_files().and_then(|n| u32::try_from(n).ok()),
        open_files_limit: p.open_files_limit().and_then(|n| u32::try_from(n).ok()),
        child_processes: None,
        children_cpu_percent: None,
    }
}

fn network_status(
    networks: &Networks,
    prev: &mut HashMap<String, (u64, u64)>,
    elapsed_secs: Option<f64>,
) -> (Vec<NetworkInterface>, NetworkTotals) {
    let mut next = HashMap::with_capacity(networks.len());
    let mut totals = NetworkTotals::default();
    let mut ifaces: Vec<NetworkInterface> = networks
        .iter()
        .map(|(name, data)| {
            let name = name.to_string_lossy().into_owned();
            let rx = data.total_received();
            let tx = data.total_transmitted();
            let (rx_rate, tx_rate) = match (prev.get(&name), elapsed_secs) {
                (Some(&(prx, ptx)), Some(dt)) => (rate(prx, rx, dt), rate(ptx, tx, dt)),
                _ => (0.0, 0.0),
            };
            next.insert(name.clone(), (rx, tx));
            let addresses: Vec<String> = data
                .ip_networks()
                .iter()
                .map(|n| format!("{}/{}", n.addr, n.prefix))
                .collect();
            let loopback = name == "lo"
                || (!data.ip_networks().is_empty()
                    && data.ip_networks().iter().all(|n| n.addr.is_loopback()));
            if !loopback {
                totals.rx_bytes_per_sec += rx_rate;
                totals.tx_bytes_per_sec += tx_rate;
            }
            let mac = data.mac_address();
            NetworkInterface {
                name,
                loopback,
                state: data.operational_state().to_string().to_lowercase(),
                mac_address: (!mac.is_unspecified()).then(|| mac.to_string()),
                addresses,
                rx_bytes_per_sec: rx_rate,
                tx_bytes_per_sec: tx_rate,
                rx_total_bytes: rx,
                tx_total_bytes: tx,
                rx_errors_total: data.total_errors_on_received(),
                tx_errors_total: data.total_errors_on_transmitted(),
            }
        })
        .collect();
    ifaces.sort_by(|a, b| a.name.cmp(&b.name));
    *prev = next;
    (ifaces, totals)
}

fn traffic_since(prev: Option<(u64, u64)>, cur: (u64, u64), elapsed: Option<f64>) -> Traffic {
    let (rx_bytes_per_sec, tx_bytes_per_sec) = match (prev, elapsed) {
        (Some((prx, ptx)), Some(dt)) => (rate(prx, cur.0, dt), rate(ptx, cur.1, dt)),
        _ => (0.0, 0.0),
    };
    Traffic {
        rx_bytes_per_sec,
        tx_bytes_per_sec,
        rx_total_bytes: cur.0,
        tx_total_bytes: cur.1,
    }
}

/// One `/proc/diskstats` row's running totals.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DiskCounters {
    pub read_bytes: u64,
    pub write_bytes: u64,
    /// Milliseconds with I/O in flight.
    pub busy_ms: u64,
}

fn disk_since(
    name: &str,
    prev: Option<&DiskCounters>,
    cur: &DiskCounters,
    elapsed: Option<f64>,
) -> DiskDevice {
    let (read, write, busy) = match (prev, elapsed) {
        (Some(p), Some(dt)) if dt > 0.0 => (
            rate(p.read_bytes, cur.read_bytes, dt),
            rate(p.write_bytes, cur.write_bytes, dt),
            (rate(p.busy_ms, cur.busy_ms, dt) / 10.0).min(100.0),
        ),
        _ => (0.0, 0.0, 0.0),
    };
    DiskDevice {
        name: name.to_owned(),
        mount_points: Vec::new(),
        read_bytes_per_sec: read,
        write_bytes_per_sec: write,
        busy_percent: busy as f32,
        read_total_bytes: cur.read_bytes,
        write_total_bytes: cur.write_bytes,
    }
}

/// Every block device's counters; empty where `/proc` isn't available
/// (anything but Linux).
pub fn read_diskstats() -> HashMap<String, DiskCounters> {
    std::fs::read_to_string("/proc/diskstats")
        .map(|s| parse_diskstats(&s))
        .unwrap_or_default()
}

/// Rows of `major minor name` and then counters; sectors are 512 bytes
/// whatever the device's own sector size.
pub fn parse_diskstats(table: &str) -> HashMap<String, DiskCounters> {
    table
        .lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace().skip(2);
            let name = parts.next()?.to_owned();
            let f: Vec<u64> = parts
                .take(10)
                .map(|v| v.parse().ok())
                .collect::<Option<_>>()?;
            (f.len() == 10).then(|| {
                let counters = DiskCounters {
                    read_bytes: f[2].saturating_mul(512),
                    write_bytes: f[6].saturating_mul(512),
                    busy_ms: f[9],
                };
                (name, counters)
            })
        })
        .collect()
}

/// `read_bytes` and `write_bytes` from a `/proc/<pid>/io`: what reached
/// storage, so not reads the page cache answered.
fn parse_proc_io(text: &str) -> Option<(u64, u64)> {
    let field = |key: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix(key)?.trim().parse::<u64>().ok())
    };
    Some((field("read_bytes:")?, field("write_bytes:")?))
}

/// One `/proc/stat` CPU row, in clock ticks.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CpuTimes {
    user: u64,
    system: u64,
    idle: u64,
    iowait: u64,
    steal: u64,
}

impl CpuTimes {
    fn total(&self) -> u64 {
        self.user + self.system + self.idle + self.iowait + self.steal
    }

    /// Shares of the interval since `prev`; all zero if none passed.
    fn since(&self, prev: &Self) -> CpuBreakdown {
        let total = self.total().saturating_sub(prev.total());
        let share = |cur: u64, old: u64| {
            if total == 0 {
                0.0
            } else {
                (cur.saturating_sub(old) as f64 / total as f64 * 100.0) as f32
            }
        };
        CpuBreakdown {
            user_percent: share(self.user, prev.user),
            system_percent: share(self.system, prev.system),
            iowait_percent: share(self.iowait, prev.iowait),
            steal_percent: share(self.steal, prev.steal),
        }
    }
}

/// `cpu` (the machine) and `cpuN` rows; `None` without `/proc`.
fn read_cpu_times() -> Option<HashMap<String, CpuTimes>> {
    std::fs::read_to_string("/proc/stat")
        .ok()
        .map(|s| parse_cpu_times(&s))
}

/// Columns are user, nice, system, idle, iowait, irq, softirq, steal;
/// guest time is already inside user.
pub fn parse_cpu_times(table: &str) -> HashMap<String, CpuTimes> {
    table
        .lines()
        .filter(|l| l.starts_with("cpu"))
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let name = parts.next()?.to_owned();
            let f: Vec<u64> = parts
                .take(8)
                .map(|v| v.parse().ok())
                .collect::<Option<_>>()?;
            (f.len() == 8).then(|| {
                let times = CpuTimes {
                    user: f[0] + f[1],
                    system: f[2] + f[5] + f[6],
                    idle: f[3],
                    iowait: f[4],
                    steal: f[7],
                };
                (name, times)
            })
        })
        .collect()
}

/// Pids of this process's children, from every thread's `children`.
/// `None` without `/proc`.
fn child_pids() -> Option<Vec<u32>> {
    let tasks = std::fs::read_dir("/proc/self/task").ok()?;
    Some(
        tasks
            .flatten()
            .filter_map(|task| std::fs::read_to_string(task.path().join("children")).ok())
            .flat_map(|list| {
                list.split_whitespace()
                    .filter_map(|pid| pid.parse().ok())
                    .collect::<Vec<u32>>()
            })
            .collect(),
    )
}

/// A running child's CPU ticks and whether it's a background tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ChildStat {
    /// User and system ticks used.
    ticks: u64,
    /// Niced, as `subprocess::background_command` starts the tools sweeps
    /// run; playback's ffmpeg runs at the default priority.
    background: bool,
}

/// Each running child, by pid.
fn child_stats() -> Option<HashMap<u32, ChildStat>> {
    Some(
        child_pids()?
            .into_iter()
            .filter_map(|pid| {
                let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
                Some((pid, parse_child_stat(&stat)?))
            })
            .collect(),
    )
}

/// Bytes a child has read from and written to storage.
fn child_io_bytes(pid: u32) -> Option<u64> {
    let (read, write) = parse_proc_io(&std::fs::read_to_string(format!("/proc/{pid}/io")).ok()?)?;
    Some(read.saturating_add(write))
}

/// [`ChildStat`] from a `/proc/<pid>/stat`.
fn parse_child_stat(stat: &str) -> Option<ChildStat> {
    // Fields after the command's close: state is 3rd, nice the 19th.
    let nice: i64 = stat
        .get(stat.rfind(')')? + 1..)?
        .split_whitespace()
        .nth(16)?
        .parse()
        .ok()?;
    Some(ChildStat {
        ticks: parse_stat_ticks(stat)?,
        background: nice > 0,
    })
}

/// utime plus stime from a `/proc/<pid>/stat`. The command name is in
/// parentheses and may hold spaces, so fields count from its close.
fn parse_stat_ticks(stat: &str) -> Option<u64> {
    let mut fields = stat
        .get(stat.rfind(')')? + 1..)?
        .split_whitespace()
        .skip(11);
    let utime: u64 = fields.next()?.parse().ok()?;
    let stime: u64 = fields.next()?.parse().ok()?;
    Some(utime + stime)
}

#[cfg(unix)]
fn clock_ticks_per_sec() -> f64 {
    // SAFETY: sysconf reads a constant and has no preconditions.
    let ticks = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
    if ticks > 0 { ticks as f64 } else { 100.0 }
}

#[cfg(not(unix))]
fn clock_ticks_per_sec() -> f64 {
    100.0
}

/// This process's storage I/O plus its running children's (ffmpeg). The
/// kernel adds a child's into ours when it's reaped, so the sum runs on.
/// `None` without `/proc`: Windows and macOS count I/O differently (all
/// of it, cache hits and sockets included), so their figures would
/// mean something else.
fn own_io() -> Option<(u64, u64)> {
    let (mut read, mut write) = parse_proc_io(&std::fs::read_to_string("/proc/self/io").ok()?)?;
    for pid in child_pids().unwrap_or_default() {
        if let Some((r, w)) = std::fs::read_to_string(format!("/proc/{pid}/io"))
            .ok()
            .and_then(|t| parse_proc_io(&t))
        {
            read = read.saturating_add(r);
            write = write.saturating_add(w);
        }
    }
    Some((read, write))
}

/// Bytes per second between two readings of a monotonic counter. A
/// counter that went backwards (interface reset, 32-bit wrap) or a
/// non-positive interval yields 0 rather than a bogus spike.
pub fn rate(prev: u64, cur: u64, elapsed_secs: f64) -> f64 {
    if elapsed_secs <= 0.0 || cur < prev {
        return 0.0;
    }
    (cur - prev) as f64 / elapsed_secs
}

/// Capacity of the filesystem holding a path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FsUsage {
    pub total: u64,
    pub available: u64,
    pub used: u64,
}

/// Filesystem capacity for `path`. Blocking, and can hang on a dead
/// network mount: call off the executor with a timeout.
#[cfg(unix)]
pub fn fs_usage(path: &Path) -> std::io::Result<FsUsage> {
    use std::{ffi::CString, mem::MaybeUninit, os::unix::ffi::OsStrExt};

    let c_path = CString::new(path.as_os_str().as_bytes())?;
    let mut st = MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: `c_path` is NUL-terminated and outlives the call; `st` is
    // a valid out-pointer statvfs fully initialises on success.
    let rc = unsafe { libc::statvfs(c_path.as_ptr(), st.as_mut_ptr()) };
    if rc != 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: rc == 0, so statvfs wrote the struct.
    let st = unsafe { st.assume_init() };
    // statvfs field widths differ per platform (u32 on some BSDs).
    #[allow(clippy::unnecessary_cast)]
    let (frsize, blocks, bavail, bfree) = (
        if st.f_frsize == 0 {
            st.f_bsize as u64
        } else {
            st.f_frsize as u64
        },
        st.f_blocks as u64,
        st.f_bavail as u64,
        st.f_bfree as u64,
    );
    let total = blocks.saturating_mul(frsize);
    Ok(FsUsage {
        total,
        available: bavail.saturating_mul(frsize),
        used: total.saturating_sub(bfree.saturating_mul(frsize)),
    })
}

/// Filesystem capacity for `path`, from the volume holding it among
/// those the OS lists. `Unsupported` for a path that exists on none of
/// them, such as a UNC share. Blocking.
#[cfg(not(unix))]
pub fn fs_usage(path: &Path) -> std::io::Result<FsUsage> {
    let path = plain_path(&std::fs::canonicalize(path)?);
    let disks = sysinfo::Disks::new_with_refreshed_list_specifics(
        sysinfo::DiskRefreshKind::nothing().with_storage(),
    )
    .map_err(std::io::Error::other)?;
    let disk = disks
        .iter()
        .filter(|d| path.starts_with(d.mount_point()))
        .max_by_key(|d| d.mount_point().as_os_str().len())
        .ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                "no local volume holds this folder",
            )
        })?;
    let (total, available) = (disk.total_space(), disk.available_space());
    Ok(FsUsage {
        total,
        available,
        used: total.saturating_sub(available),
    })
}

/// `path` without Windows' verbatim prefix (`\\?\C:\…`), which
/// `canonicalize` adds and volume mount points (`C:\`) lack, so
/// `starts_with` would never match. Unchanged elsewhere.
pub fn plain_path(path: &Path) -> PathBuf {
    match path.to_str().and_then(|s| s.strip_prefix(r"\\?\")) {
        Some(rest) if !rest.starts_with("UNC") => PathBuf::from(rest),
        _ => path.to_path_buf(),
    }
}

/// One `/proc/self/mounts` row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mount {
    /// What's mounted: `/dev/nvme0n1p2`, `nas:/media`, `tmpfs`.
    pub source: String,
    pub mount_point: PathBuf,
    pub fs_type: String,
}

impl Mount {
    /// The block device's kernel name, as `/proc/diskstats` lists it.
    /// `None` for what isn't a device: tmpfs, a network share. Blocking:
    /// resolves `/dev/mapper` and `/dev/disk/by-*` links.
    pub fn device(&self) -> Option<String> {
        let path = Path::new(&self.source);
        if !path.starts_with("/dev") {
            return None;
        }
        let real = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        Some(real.file_name()?.to_string_lossy().into_owned())
    }
}

/// The current mount table, empty where `/proc` isn't available.
#[cfg(target_os = "linux")]
pub fn read_mounts() -> Vec<Mount> {
    std::fs::read_to_string("/proc/self/mounts")
        .map(|s| parse_mounts(&s))
        .unwrap_or_default()
}

/// The volumes the OS lists (Windows' drives, macOS's mounts), without
/// asking any for its capacity.
#[cfg(not(target_os = "linux"))]
pub fn read_mounts() -> Vec<Mount> {
    sysinfo::Disks::new_with_refreshed_list_specifics(
        sysinfo::DiskRefreshKind::nothing().with_kind(),
    )
    .map(|disks| {
        disks
            .iter()
            .map(|d| Mount {
                source: d.name().to_string_lossy().into_owned(),
                mount_point: d.mount_point().to_path_buf(),
                fs_type: d.file_system().to_string_lossy().into_owned(),
            })
            .collect()
    })
    .unwrap_or_default()
}

#[cfg(any(target_os = "linux", test))]
pub fn parse_mounts(table: &str) -> Vec<Mount> {
    table
        .lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let source = unescape_mount(parts.next()?);
            let mount_point = unescape_mount(parts.next()?);
            let fs_type = parts.next()?.to_owned();
            Some(Mount {
                source,
                mount_point: PathBuf::from(mount_point),
                fs_type,
            })
        })
        .collect()
}

/// `/proc/self/mounts` escapes space, tab, newline and backslash as
/// three-digit octal (`\040`).
#[cfg(any(target_os = "linux", test))]
fn unescape_mount(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let octal = (bytes[i] == b'\\' && i + 3 < bytes.len())
            .then(|| &bytes[i + 1..i + 4])
            .filter(|d| d.iter().all(|b| (b'0'..=b'7').contains(b)))
            .and_then(|d| {
                let v = d.iter().fold(0u16, |acc, b| acc * 8 + u16::from(b - b'0'));
                u8::try_from(v).ok()
            });
        if let Some(v) = octal {
            out.push(v);
            i += 4;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The mount holding `path`: the longest mount point that is a
/// component-wise prefix. Later rows shadow earlier ones on ties, as
/// the kernel does for stacked mounts.
pub fn mount_for<'a>(mounts: &'a [Mount], path: &Path) -> Option<&'a Mount> {
    mounts
        .iter()
        .filter(|m| path.starts_with(&m.mount_point))
        .fold(None, |best: Option<&Mount>, m| match best {
            Some(b) if b.mount_point.as_os_str().len() > m.mount_point.as_os_str().len() => Some(b),
            _ => Some(m),
        })
}

/// What [`dir_size`] found under a directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DirSize {
    pub bytes: u64,
    pub files: u64,
    /// False when the walk stopped at its entry cap.
    pub complete: bool,
}

/// Total bytes and count of regular files under `root`, without
/// following symlinks. Stops after `max_entries` entries. Blocking.
pub fn dir_size(root: &Path, max_entries: usize) -> DirSize {
    let mut total = 0u64;
    let mut files = 0u64;
    let mut seen = 0usize;
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            seen += 1;
            if seen > max_entries {
                return DirSize {
                    bytes: total,
                    files,
                    complete: false,
                };
            }
            let Ok(ft) = entry.file_type() else { continue };
            if ft.is_dir() {
                stack.push(entry.path());
            } else if ft.is_file() {
                files += 1;
                total = total.saturating_add(entry.metadata().map(|m| m.len()).unwrap_or(0));
            }
        }
    }
    DirSize {
        bytes: total,
        files,
        complete: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rate_divides_delta_by_interval() {
        assert_eq!(rate(1_000, 3_000, 2.0), 1_000.0);
        assert_eq!(rate(0, 0, 2.0), 0.0);
    }

    #[test]
    fn rate_ignores_resets_and_bad_intervals() {
        assert_eq!(rate(5_000, 100, 2.0), 0.0);
        assert_eq!(rate(0, 100, 0.0), 0.0);
        assert_eq!(rate(0, 100, -1.0), 0.0);
    }

    #[test]
    fn mount_table_parses_and_unescapes() {
        let table = "/dev/nvme0n1p2 / ext4 rw 0 0\n\
                     nas:/media /mnt/my\\040media nfs4 rw 0 0\n\
                     tmpfs /tmp tmpfs rw 0 0\n";
        let mounts = parse_mounts(table);
        assert_eq!(mounts.len(), 3);
        assert_eq!(mounts[1].mount_point, PathBuf::from("/mnt/my media"));
        assert_eq!(mounts[1].fs_type, "nfs4");
    }

    #[test]
    fn verbatim_drive_paths_lose_their_prefix() {
        assert_eq!(
            plain_path(Path::new(r"\\?\C:\NoFlex\cache")),
            PathBuf::from(r"C:\NoFlex\cache")
        );
        let unc = Path::new(r"\\?\UNC\nas\media");
        assert_eq!(plain_path(unc), unc);
        assert_eq!(plain_path(Path::new("/srv/media")), Path::new("/srv/media"));
    }

    #[test]
    fn cpu_times_split_into_shares_of_the_interval() {
        let before = parse_cpu_times("cpu  100 0 50 800 10 0 0 0 0 0\n");
        let after = parse_cpu_times(
            "cpu  160 10 60 900 20 5 5 0 0 0\ncpu0 1 2 3 4 5 6 7 8 0 0\nintr 1 2 3\n",
        );
        assert!(after.contains_key("cpu0"));
        assert!(!after.contains_key("intr"));
        // 200 ticks passed: 70 user, 20 system, 100 idle, 10 iowait.
        let shares = after["cpu"].since(&before["cpu"]);
        assert_eq!(shares.user_percent, 35.0);
        assert_eq!(shares.system_percent, 10.0);
        assert_eq!(shares.iowait_percent, 5.0);
        assert_eq!(shares.steal_percent, 0.0);
    }

    #[test]
    fn stat_ticks_skip_a_command_name_with_spaces() {
        let stat = "42 (ff mpeg) R 1 42 42 0 -1 4194304 340 0 0 0 7 3 0 0 20 0 1 0 1 1 1";
        assert_eq!(parse_stat_ticks(stat), Some(10));
    }

    #[test]
    fn a_niced_child_is_a_background_tool() {
        let stat = |nice| {
            format!("42 (ffmpeg) R 1 42 42 0 -1 4194304 340 0 0 0 7 3 0 0 30 {nice} 1 0 1 1 1")
        };
        let child = |nice| parse_child_stat(&stat(nice)).map(|c| c.background);
        assert_eq!(child(10), Some(true));
        assert_eq!(child(0), Some(false), "playback's ffmpeg");
    }

    #[test]
    fn diskstats_parse_to_bytes_and_busy_time() {
        let table = " 259       2 nvme0n1p2 402 174 22264 56 6983 64075 568464 97291 0 11516 97405 17 1 134217720 57 0 0\n\
                       7       0 loop0 1 0 2 0 0 0 0 0 0 0 0\n";
        let disks = parse_diskstats(table);
        assert_eq!(
            disks["nvme0n1p2"],
            DiskCounters {
                read_bytes: 22264 * 512,
                write_bytes: 568464 * 512,
                busy_ms: 11516,
            }
        );
        assert!(disks.contains_key("loop0"));
    }

    #[test]
    fn proc_io_reads_storage_bytes_not_chars() {
        let io = "rchar: 8971\nwchar: 8\nsyscr: 12\nsyscw: 1\nread_bytes: 4096\nwrite_bytes: 512\ncancelled_write_bytes: 0\n";
        assert_eq!(parse_proc_io(io), Some((4096, 512)));
        assert_eq!(parse_proc_io("rchar: 1\n"), None);
    }

    #[test]
    fn mount_for_picks_longest_component_prefix() {
        let mounts =
            parse_mounts("a / ext4 rw 0 0\nb /mnt/media nfs4 rw 0 0\nc /mnt/med xfs rw 0 0\n");
        let m = mount_for(&mounts, Path::new("/mnt/media/movies")).map(|m| m.fs_type.as_str());
        assert_eq!(m, Some("nfs4"));
        let m = mount_for(&mounts, Path::new("/mnt/medx")).map(|m| m.fs_type.as_str());
        assert_eq!(m, Some("ext4"));
    }

    #[test]
    fn dir_size_sums_files_and_respects_cap() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("a"), [0u8; 10]).expect("write");
        std::fs::create_dir(dir.path().join("sub")).expect("mkdir");
        std::fs::write(dir.path().join("sub/b"), [0u8; 5]).expect("write");
        assert_eq!(
            dir_size(dir.path(), 100),
            DirSize {
                bytes: 15,
                files: 2,
                complete: true
            }
        );
        assert!(!dir_size(dir.path(), 1).complete);
    }

    #[cfg(unix)]
    #[test]
    fn fs_usage_reports_a_filesystem() {
        let dir = tempfile::tempdir().expect("tempdir");
        let usage = fs_usage(dir.path()).expect("statvfs");
        assert!(usage.total > 0);
        assert!(usage.available <= usage.total);
        assert!(fs_usage(Path::new("/definitely/not/here")).is_err());
    }

    #[test]
    fn psi_reads_ten_second_averages() {
        let text = "some avg10=12.50 avg60=3.00 avg300=1.00 total=123\n\
                    full avg10=4.25 avg60=1.00 avg300=0.50 total=45\n";
        assert_eq!(
            parse_psi(text),
            Some(Psi {
                some_avg10: 12.5,
                full_avg10: 4.25
            })
        );
        assert_eq!(
            parse_psi("some avg10=1.00 avg60=0 avg300=0 total=1\n").map(|p| p.full_avg10),
            Some(0.0)
        );
    }

    #[test]
    fn cgroup_path_comes_from_the_unified_line() {
        let v2 = "0::/system.slice/noflex.service\n";
        assert_eq!(parse_cgroup_v2(v2), Some("/system.slice/noflex.service"));
        let v1 = "12:memory:/docker/abc\n11:cpu,cpuacct:/docker/abc\n";
        assert_eq!(parse_cgroup_v2(v1), None);
    }

    #[test]
    fn a_cgroup_limit_counts_its_page_cache_as_available() {
        const GIB: u64 = 1 << 30;
        let cgroup = CgroupMemory {
            max: 2 * GIB,
            current: 2 * GIB,
            inactive_file: GIB,
        };
        assert_eq!(
            memory_headroom(10 * GIB, 16 * GIB, Some(cgroup)),
            (GIB, 2 * GIB)
        );
        // A limit above the host's memory doesn't bind.
        let loose = CgroupMemory {
            max: 64 * GIB,
            ..cgroup
        };
        assert_eq!(
            memory_headroom(10 * GIB, 16 * GIB, Some(loose)),
            (10 * GIB, 16 * GIB)
        );
    }

    #[test]
    fn snmp_tcp_pairs_names_with_values() {
        let table = "Ip: Forwarding DefaultTTL\nIp: 1 64\n\
                     Tcp: RtoAlgorithm RtoMin InSegs OutSegs RetransSegs InErrs\n\
                     Tcp: 1 200 5000 4000 37 0\n\
                     Udp: InDatagrams\nUdp: 9\n";
        assert_eq!(parse_snmp_tcp(table), Some((4000, 37)));
    }

    #[test]
    fn sampler_produces_rates_on_second_sample() {
        let mut s = HostSampler::new();
        let first = s.sample(TrafficTotals::default());
        assert!(first.network.iter().all(|n| n.rx_bytes_per_sec == 0.0));
        assert_eq!(first.server_traffic.clients.tx_bytes_per_sec, 0.0);
        std::thread::sleep(std::time::Duration::from_millis(250));
        let second = s.sample(TrafficTotals {
            clients: (0, 1_000),
            plugins: (0, 0),
        });
        assert!(second.server_traffic.clients.tx_bytes_per_sec > 0.0);
        assert_eq!(second.server_traffic.clients.tx_total_bytes, 1_000);
        assert!(second.memory.total_bytes > 0);
        assert!(second.cpu.logical_cores > 0);
        assert!(second.process.pid > 0);
        assert!(second.process.rss_bytes > 0);
        assert!(second.network.iter().all(|n| n.rx_bytes_per_sec >= 0.0));
    }
}
