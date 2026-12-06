// SPDX-License-Identifier: AGPL-3.0-only

use std::{collections::HashMap, path::PathBuf, sync::Arc};

use anyhow::Context as _;
use async_trait::async_trait;
use noflex_core::ids::MediaFileId;
use serde::{Deserialize, Serialize};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::{Child, ChildStderr, ChildStdout},
    sync::{Mutex, watch},
};

use crate::{
    JobHandle, TranscodeRequest, Transcoder,
    hls::HlsVariant,
    segmented::{Artifact, FetchError, Fetched, SegmentedJob, SegmentedRequest},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobStatus {
    Running,
    Completed,
    Failed,
    Cancelled,
}

impl JobStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            JobStatus::Running => "running",
            JobStatus::Completed => "completed",
            JobStatus::Failed => "failed",
            JobStatus::Cancelled => "cancelled",
        }
    }
}

/// Latest ffmpeg `-progress` block.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct JobProgress {
    /// Output timestamp reached.
    pub position_secs: f64,
    /// Share of the media processed. Only computable when the
    /// request carries a duration — ffmpeg reports the output
    /// timestamp, not the source length.
    pub percent: Option<f64>,
    /// Encoded frames per second; `None` before the first frame or
    /// for audio-only output.
    pub fps: Option<f64>,
    /// Realtime multiple (`1.0` = realtime).
    pub speed: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct TranscodeJob {
    pub id: String,
    pub media: MediaFileId,
    /// For an on-demand session, its first variant's.
    pub request: TranscodeRequest,
    pub status: JobStatus,
    pub progress: Option<JobProgress>,
    pub error: Option<String>,
    pub output_dir: PathBuf,
    /// What the master playlist announces, best first.
    pub variants: Vec<HlsVariant>,
    /// Encoded segment by segment as players ask (`crate::segmented`), and
    /// running until stopped.
    pub on_demand: bool,
}

#[derive(Default, Clone)]
pub struct TranscodeJobRegistry {
    inner: Arc<Mutex<HashMap<String, TranscodeJob>>>,
}

impl TranscodeJobRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub async fn register(&self, job: TranscodeJob) {
        let mut g = self.inner.lock().await;
        g.insert(job.id.clone(), job);
    }

    pub async fn set_progress(&self, id: &str, progress: JobProgress) {
        let mut g = self.inner.lock().await;
        if let Some(j) = g.get_mut(id) {
            j.progress = Some(progress);
        }
    }

    /// Terminal transition: Running → Completed/Failed/Cancelled.
    /// Never applied over an already-terminal job.
    pub async fn finish(&self, id: &str, status: JobStatus, error: Option<String>) {
        let mut g = self.inner.lock().await;
        if let Some(j) = g.get_mut(id)
            && j.status == JobStatus::Running
        {
            j.status = status;
            j.error = error;
        }
    }

    pub async fn get(&self, id: &str) -> Option<TranscodeJob> {
        let g = self.inner.lock().await;
        g.get(id).cloned()
    }

    pub async fn remove(&self, id: &str) -> Option<TranscodeJob> {
        let mut g = self.inner.lock().await;
        g.remove(id)
    }
}

/// Starts and stops ffmpeg processes, each a registered job.
#[derive(Clone)]
pub(crate) struct Launcher {
    ffmpeg_path: PathBuf,
    pub(crate) registry: TranscodeJobRegistry,
    cancellations: Arc<Mutex<HashMap<String, watch::Sender<bool>>>>,
}

impl Launcher {
    /// Register `request` as job `id` writing under `output_dir`, and start it.
    pub(crate) async fn launch(
        &self,
        id: String,
        media: MediaFileId,
        request: TranscodeRequest,
        output_dir: PathBuf,
    ) -> anyhow::Result<JobHandle> {
        self.registry
            .register(TranscodeJob {
                id: id.clone(),
                media,
                variants: vec![request.variant.clone()],
                request: request.clone(),
                status: JobStatus::Running,
                progress: None,
                error: None,
                output_dir: output_dir.clone(),
                on_demand: false,
            })
            .await;
        let handle = JobHandle {
            id: id.clone(),
            output_dir,
        };
        let ffmpeg = self.ffmpeg_path.to_string_lossy().into_owned();
        let spawned = match crate::spawn::spawn(&request, &ffmpeg, handle.clone()).await {
            Ok(s) => s,
            Err(e) => {
                let msg = format!("spawn {}: {e}", self.ffmpeg_path.display());
                self.registry
                    .finish(&id, JobStatus::Failed, Some(msg.clone()))
                    .await;
                return Err(anyhow::anyhow!(msg));
            }
        };
        if let Some(child) = spawned.into_child() {
            let (cancel_tx, cancel_rx) = watch::channel(false);
            self.cancellations
                .lock()
                .await
                .insert(id.clone(), cancel_tx);
            tokio::spawn(run_job(
                child,
                self.registry.clone(),
                Arc::clone(&self.cancellations),
                id,
                request.duration_secs,
                cancel_rx,
            ));
        }
        Ok(handle)
    }

    /// Kill job `id` if it's running. The driver flips its status to
    /// Cancelled once the process is actually dead; terminal jobs keep theirs.
    pub(crate) async fn cancel(&self, id: &str) {
        let running = self
            .registry
            .get(id)
            .await
            .is_some_and(|j| j.status == JobStatus::Running);
        if running && let Some(tx) = self.cancellations.lock().await.get(id) {
            let _ = tx.send(true);
        }
    }
}

pub struct FfmpegJobManager {
    cache_dir: PathBuf,
    launcher: Launcher,
    segmented: Mutex<HashMap<String, Arc<SegmentedJob>>>,
}

impl FfmpegJobManager {
    pub fn new(ffmpeg_path: impl Into<PathBuf>, cache_dir: impl Into<PathBuf>) -> Self {
        Self {
            cache_dir: cache_dir.into(),
            launcher: Launcher {
                ffmpeg_path: ffmpeg_path.into(),
                registry: TranscodeJobRegistry::new(),
                cancellations: Arc::new(Mutex::new(HashMap::new())),
            },
            segmented: Mutex::new(HashMap::new()),
        }
    }

    pub fn registry(&self) -> &TranscodeJobRegistry {
        &self.launcher.registry
    }

    /// The ffmpeg binary jobs spawn; other one-shot ffmpeg work (e.g.
    /// subtitle extraction) reuses it so overrides apply everywhere.
    pub fn ffmpeg_path(&self) -> &std::path::Path {
        &self.launcher.ffmpeg_path
    }

    fn next_id() -> String {
        uuid::Uuid::now_v7().to_string()
    }

    /// Start an on-demand session (`crate::segmented`) with its first
    /// variant encoding from segment `first`. The handle's id is the
    /// session's, registered as a job that runs until stopped; its runs are
    /// jobs of their own.
    pub async fn start_segmented(
        &self,
        media: MediaFileId,
        request: SegmentedRequest,
        first: u32,
    ) -> anyhow::Result<JobHandle> {
        let id = Self::next_id();
        let output_dir = self.cache_dir.join(&id);
        tokio::fs::create_dir_all(&output_dir)
            .await
            .with_context(|| format!("create job dir {}", output_dir.display()))?;
        let lead = request
            .variants
            .first()
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("an on-demand session needs a variant"))?;
        self.launcher
            .registry
            .register(TranscodeJob {
                id: id.clone(),
                media,
                variants: request
                    .variants
                    .iter()
                    .map(|variant| variant.variant.clone())
                    .collect(),
                request: lead,
                status: JobStatus::Running,
                progress: None,
                error: None,
                output_dir: output_dir.clone(),
                on_demand: true,
            })
            .await;
        let job = match SegmentedJob::start(
            id.clone(),
            media,
            output_dir.clone(),
            request,
            first,
            self.launcher.clone(),
        )
        .await
        {
            Ok(job) => job,
            Err(error) => {
                self.launcher
                    .registry
                    .finish(&id, JobStatus::Failed, Some(error.to_string()))
                    .await;
                return Err(error);
            }
        };
        self.segmented.lock().await.insert(id.clone(), job);
        Ok(JobHandle { id, output_dir })
    }

    /// Answer a request for `filename` of on-demand session `id`, waiting
    /// for its encode if need be. `None` when `id` isn't an on-demand session.
    pub async fn fetch_segmented(
        &self,
        id: &str,
        filename: &str,
    ) -> Option<Result<Fetched, FetchError>> {
        let job = self.segmented.lock().await.get(id).cloned()?;
        Some(match Artifact::parse(filename) {
            Some(artifact) => job.fetch(artifact).await,
            None => Err(FetchError::NotFound),
        })
    }
}

#[async_trait]
impl Transcoder for FfmpegJobManager {
    async fn start_job(
        &self,
        media: MediaFileId,
        request: TranscodeRequest,
    ) -> anyhow::Result<JobHandle> {
        let id = Self::next_id();
        let output_dir = self.cache_dir.join(&id);
        tokio::fs::create_dir_all(&output_dir)
            .await
            .with_context(|| format!("create job dir {}", output_dir.display()))?;
        // A relative output resolves inside the job's own dir so
        // stream endpoints can pass "index.m3u8" without knowing
        // the cache layout; absolute paths stay caller-owned.
        let mut request = request;
        if request.output.is_relative() {
            request.output = output_dir.join(&request.output);
        }
        self.launcher.launch(id, media, request, output_dir).await
    }

    async fn stop_job(&self, job: &JobHandle) -> anyhow::Result<()> {
        let segmented = self.segmented.lock().await.remove(&job.id);
        let Some(segmented) = segmented else {
            self.launcher.cancel(&job.id).await;
            return Ok(());
        };
        segmented.stop().await;
        self.launcher
            .registry
            .finish(&job.id, JobStatus::Cancelled, None)
            .await;
        // What it encoded is only ever this session's.
        let dir = segmented.dir().to_path_buf();
        tokio::spawn(async move {
            // Let the runs it just killed let go of their files.
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            if let Err(error) = tokio::fs::remove_dir_all(&dir).await {
                tracing::debug!(%error, dir = %dir.display(), "on-demand session cleanup failed");
            }
        });
        Ok(())
    }
}

/// Owns the child for the rest of its life: pipes stderr
/// progress into the registry, answers cancellation, and maps
/// the exit status onto the job's terminal state.
async fn run_job(
    mut child: Child,
    registry: TranscodeJobRegistry,
    cancellations: Arc<Mutex<HashMap<String, watch::Sender<bool>>>>,
    job_id: String,
    duration_secs: Option<f64>,
    mut cancel_rx: watch::Receiver<bool>,
) {
    let tail = Arc::new(Mutex::new(Vec::new()));
    let reader = child
        .stderr
        .take()
        .map(|stderr| tokio::spawn(read_stderr_tail(stderr, Arc::clone(&tail))));
    let progress = child.stdout.take().map(|stdout| {
        tokio::spawn(read_progress(
            stdout,
            registry.clone(),
            job_id.clone(),
            duration_secs,
        ))
    });

    let mut cancelled = false;
    let wait_result = tokio::select! {
        _ = cancel_rx.changed() => {
            cancelled = true;
            // May already have exited between the select and
            // here; the wait below settles it either way.
            let _ = child.start_kill();
            child.wait().await
        }
        result = child.wait() => result,
    };

    if let Some(reader) = reader {
        // stderr hits EOF when the process dies, so the reader
        // ends on its own — but only once every holder of the
        // pipe's write end (grandchildren included) is gone, so
        // don't wait forever. A bounded wait still lets the
        // reader drain the final chunks the error tail below is
        // built from; aborting immediately could preempt that.
        let _ = tokio::time::timeout(STDERR_DRAIN_TIMEOUT, reader).await;
    }
    if let Some(progress) = progress {
        // The final block only matters while the job is live; don't
        // hold the terminal transition hostage to it.
        progress.abort();
    }

    let (status, error) = match wait_result {
        Err(e) => (JobStatus::Failed, Some(format!("wait on ffmpeg: {e}"))),
        Ok(_) if cancelled => (JobStatus::Cancelled, None),
        Ok(exit) if exit.success() => (JobStatus::Completed, None),
        Ok(exit) => {
            let stderr_tail = String::from_utf8_lossy(&tail.lock().await)
                .trim()
                .to_string();
            let msg = if stderr_tail.is_empty() {
                format!("ffmpeg exited with {exit}")
            } else {
                format!("ffmpeg exited with {exit}: {stderr_tail}")
            };
            (JobStatus::Failed, Some(msg))
        }
    };
    registry.finish(&job_id, status, error).await;
    cancellations.lock().await.remove(&job_id);
}

/// How much of ffmpeg's stderr to retain for error reporting.
const STDERR_TAIL_CAP: usize = 8 * 1024;

/// Grace period for the stderr reader to reach EOF after the
/// child exits. Real ffmpeg closes its end at death; shell
/// wrappers can leave grandchildren holding the pipe.
const STDERR_DRAIN_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(500);

/// Keep a rolling tail of stderr for the failure message.
async fn read_stderr_tail(stderr: ChildStderr, tail: Arc<Mutex<Vec<u8>>>) {
    let mut chunks = BufReader::new(stderr).split(b'\n');
    while let Ok(Some(mut chunk)) = chunks.next_segment().await {
        chunk.push(b'\n');
        let mut t = tail.lock().await;
        t.extend_from_slice(&chunk);
        if t.len() > STDERR_TAIL_CAP {
            let excess = t.len() - STDERR_TAIL_CAP;
            t.drain(..excess);
        }
    }
}

/// Forward ffmpeg's `-progress` blocks into the registry: `key=value`
/// lines, each block terminated by `progress=continue|end`.
async fn read_progress(
    stdout: ChildStdout,
    registry: TranscodeJobRegistry,
    job_id: String,
    duration_secs: Option<f64>,
) {
    let mut lines = BufReader::new(stdout).lines();
    let mut parser = ProgressParser::default();
    while let Ok(Some(line)) = lines.next_line().await {
        if let Some(mut progress) = parser.feed(&line) {
            progress.percent = duration_secs
                .filter(|d| *d > 0.0)
                .map(|d| (progress.position_secs / d * 100.0).clamp(0.0, 100.0));
            registry.set_progress(&job_id, progress).await;
        }
    }
}

#[derive(Default)]
struct ProgressParser {
    current: JobProgress,
}

impl ProgressParser {
    /// Feed one line; returns the completed block on its `progress=` line.
    fn feed(&mut self, line: &str) -> Option<JobProgress> {
        let (key, value) = line.trim().split_once('=')?;
        let value = value.trim();
        match key {
            "fps" => self.current.fps = value.parse().ok().filter(|f: &f64| *f > 0.0),
            "speed" => {
                self.current.speed = value.trim_end_matches('x').trim().parse().ok();
            }
            // Despite the name, `out_time_ms` is microseconds too.
            "out_time_us" | "out_time_ms" => {
                if let Ok(us) = value.parse::<i64>()
                    && us >= 0
                {
                    self.current.position_secs = us as f64 / 1_000_000.0;
                }
            }
            "out_time" => {
                if let Some(secs) = parse_timestamp(value) {
                    self.current.position_secs = secs;
                }
            }
            "progress" => return Some(std::mem::take(&mut self.current)),
            _ => {}
        }
        None
    }
}

fn parse_timestamp(s: &str) -> Option<f64> {
    let (hours, rest) = s.split_once(':')?;
    let (minutes, seconds) = rest.split_once(':')?;
    Some(
        hours.trim().parse::<f64>().ok()? * 3600.0
            + minutes.parse::<f64>().ok()? * 60.0
            + seconds.parse::<f64>().ok()?,
    )
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use noflex_core::{AudioCodec, VideoCodec};

    use super::*;
    use crate::{
        Encoder,
        decision::{AudioPlan, HlsSegmentContainer, TranscodePlan, VideoPlan, VideoRange},
        ffmpeg_argv::{LadderEntry, SubtitleBurnSource, TranscodeInput},
        probe::ProbeReport,
    };

    fn make_request(input: PathBuf, output: PathBuf) -> TranscodeRequest {
        TranscodeRequest::new(
            TranscodeInput::File(input),
            output,
            TranscodePlan {
                segment_container: HlsSegmentContainer::Ts,
                video: VideoPlan::Encode {
                    codec: VideoCodec::H264,
                    width: 1280,
                    height: 720,
                    tonemap: false,
                    profile: noflex_core::VideoProfile::H264High,
                },
                audio: AudioPlan::Encode {
                    codec: AudioCodec::Aac,
                    channels: 2,
                },
            },
            Encoder::Software264,
            LadderEntry {
                max_pixels: 921_600,
                video_codec: VideoCodec::H264,
                video_profile: noflex_core::VideoProfile::H264High,
                audio_codec: AudioCodec::Aac,
                container: "ts".to_string(),
                bitrate_kbps: 4000,
            },
        )
    }

    /// A shell script standing in for the ffmpeg binary.
    /// Returns (binary path, scratch dir).
    fn make_mock_ffmpeg(script_body: &str) -> (PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!("noflex-job-test-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(&dir).unwrap();
        let mock = dir.join("ffmpeg");
        std::fs::write(&mock, format!("#!/bin/sh\n{script_body}\n")).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = std::fs::metadata(&mock).unwrap().permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(&mock, perms).unwrap();
        }
        (mock, dir)
    }

    async fn wait_terminal(mgr: &FfmpegJobManager, id: &str, timeout: Duration) -> TranscodeJob {
        let deadline = Instant::now() + timeout;
        loop {
            let job = mgr.registry().get(id).await.expect("job registered");
            if job.status != JobStatus::Running || Instant::now() >= deadline {
                return job;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }

    #[tokio::test]
    async fn registry_records_started_jobs() {
        let (mock, dir) = make_mock_ffmpeg("sleep 5");
        let mgr = FfmpegJobManager::new(&mock, &dir);
        let media = MediaFileId::from_uuid(uuid::Uuid::now_v7());
        let request = make_request(dir.join("in.mp4"), dir.join("out.m3u8"));
        let handle = mgr.start_job(media, request).await.expect("start_job");
        let stored = mgr.registry().get(&handle.id).await.expect("stored");
        assert_eq!(stored.status, JobStatus::Running);
        assert_eq!(stored.media, media);
        assert!(stored.output_dir.starts_with(&dir));
        // Reap the sleeping mock so the test doesn't leak it.
        mgr.stop_job(&handle).await.expect("stop_job");
        let job = wait_terminal(&mgr, &handle.id, Duration::from_secs(10)).await;
        assert_eq!(job.status, JobStatus::Cancelled);
    }

    #[tokio::test]
    async fn stop_job_marks_cancelled() {
        let (mock, dir) = make_mock_ffmpeg("sleep 5");
        let mgr = FfmpegJobManager::new(&mock, &dir);
        let media = MediaFileId::from_uuid(uuid::Uuid::now_v7());
        let handle = mgr
            .start_job(
                media,
                make_request(dir.join("in.mp4"), dir.join("out.m3u8")),
            )
            .await
            .expect("start_job");
        mgr.stop_job(&handle).await.expect("stop_job");
        let job = wait_terminal(&mgr, &handle.id, Duration::from_secs(10)).await;
        assert_eq!(job.status, JobStatus::Cancelled);
    }

    #[tokio::test]
    async fn stop_unknown_job_is_a_noop() {
        let (mock, dir) = make_mock_ffmpeg("exit 0");
        let mgr = FfmpegJobManager::new(&mock, &dir);
        let bogus = JobHandle {
            id: "does-not-exist".to_string(),
            output_dir: dir.clone(),
        };
        mgr.stop_job(&bogus).await.expect("stop_job noop");
    }

    #[tokio::test]
    async fn stop_terminal_job_keeps_its_status() {
        let (mock, dir) = make_mock_ffmpeg("exit 0");
        let mgr = FfmpegJobManager::new(&mock, &dir);
        let media = MediaFileId::from_uuid(uuid::Uuid::now_v7());
        let handle = mgr
            .start_job(
                media,
                make_request(dir.join("in.mp4"), dir.join("out.m3u8")),
            )
            .await
            .expect("start_job");
        let job = wait_terminal(&mgr, &handle.id, Duration::from_secs(10)).await;
        assert_eq!(job.status, JobStatus::Completed);
        mgr.stop_job(&handle).await.expect("stop_job");
        let job = mgr.registry().get(&handle.id).await.expect("stored");
        assert_eq!(job.status, JobStatus::Completed);
    }

    #[tokio::test]
    async fn progress_flows_from_stdout_into_registry() {
        let (mock, dir) = make_mock_ffmpeg(
            "printf 'frame=42\\nfps=23.5\\nout_time_us=1500000\\nspeed=1.25x\\nprogress=continue\\n'\nsleep 5",
        );
        let mgr = FfmpegJobManager::new(&mock, &dir);
        let media = MediaFileId::from_uuid(uuid::Uuid::now_v7());
        let mut request = make_request(dir.join("in.mp4"), dir.join("out.m3u8"));
        request.duration_secs = Some(3.0);
        let handle = mgr.start_job(media, request).await.expect("start_job");
        let deadline = Instant::now() + Duration::from_secs(10);
        let progress = loop {
            let job = mgr.registry().get(&handle.id).await.expect("stored");
            if let Some(p) = job.progress {
                break p;
            }
            assert!(Instant::now() < deadline, "progress never arrived");
            tokio::time::sleep(Duration::from_millis(25)).await;
        };
        assert_eq!(progress.position_secs, 1.5);
        assert_eq!(progress.percent, Some(50.0));
        assert_eq!(progress.fps, Some(23.5));
        assert_eq!(progress.speed, Some(1.25));
        mgr.stop_job(&handle).await.expect("cleanup stop");
        wait_terminal(&mgr, &handle.id, Duration::from_secs(10)).await;
    }

    #[tokio::test]
    async fn failed_exit_records_stderr_tail() {
        let (mock, dir) = make_mock_ffmpeg("echo 'something exploded' >&2\nexit 1");
        let mgr = FfmpegJobManager::new(&mock, &dir);
        let media = MediaFileId::from_uuid(uuid::Uuid::now_v7());
        let handle = mgr
            .start_job(
                media,
                make_request(dir.join("in.mp4"), dir.join("out.m3u8")),
            )
            .await
            .expect("start_job");
        let job = wait_terminal(&mgr, &handle.id, Duration::from_secs(10)).await;
        assert_eq!(job.status, JobStatus::Failed);
        let error = job.error.expect("error message");
        assert!(error.contains("something exploded"), "error: {error}");
    }

    #[tokio::test]
    async fn spawn_failure_marks_job_failed() {
        let dir = std::env::temp_dir().join(format!("noflex-job-test-{}", uuid::Uuid::now_v7()));
        let mgr = FfmpegJobManager::new(dir.join("missing-ffmpeg"), &dir);
        let media = MediaFileId::from_uuid(uuid::Uuid::now_v7());
        let result = mgr
            .start_job(
                media,
                make_request(dir.join("in.mp4"), dir.join("out.m3u8")),
            )
            .await;
        let err = result.expect_err("spawn should fail");
        assert!(err.to_string().contains("missing-ffmpeg"), "err: {err}");
    }

    #[tokio::test]
    async fn relative_output_resolves_into_job_dir() {
        let (mock, dir) = make_mock_ffmpeg("sleep 5");
        let mgr = FfmpegJobManager::new(&mock, &dir);
        let media = MediaFileId::from_uuid(uuid::Uuid::now_v7());
        let request = make_request(dir.join("in.mp4"), PathBuf::from("index.m3u8"));
        let handle = mgr.start_job(media, request).await.expect("start_job");
        let stored = mgr.registry().get(&handle.id).await.expect("stored");
        assert_eq!(stored.request.output, handle.output_dir.join("index.m3u8"));
        mgr.stop_job(&handle).await.expect("cleanup stop");
        wait_terminal(&mgr, &handle.id, Duration::from_secs(10)).await;
    }

    #[tokio::test]
    async fn stop_job_kills_the_subprocess() {
        let dir = std::env::temp_dir().join(format!("noflex-job-test-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(&dir).unwrap();
        let pidfile = dir.join("ffmpeg.pid");
        let (mock, _) = make_mock_ffmpeg(&format!("echo $$ > {}\nsleep 60", pidfile.display()));
        // make_mock_ffmpeg made its own scratch dir; use it for the
        // cache but keep the pidfile in `dir` for a stable path.
        let mgr = FfmpegJobManager::new(&mock, &dir);
        let media = MediaFileId::from_uuid(uuid::Uuid::now_v7());
        let handle = mgr
            .start_job(
                media,
                make_request(dir.join("in.mp4"), dir.join("out.m3u8")),
            )
            .await
            .expect("start_job");
        let pid: i32 = {
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                // The shell creates the pidfile before writing it, so an
                // empty or partial read just means "not yet".
                if let Some(pid) = std::fs::read_to_string(&pidfile)
                    .ok()
                    .and_then(|s| s.trim().parse().ok())
                {
                    break pid;
                }
                assert!(Instant::now() < deadline, "pidfile never appeared");
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        };
        mgr.stop_job(&handle).await.expect("stop_job");
        let job = wait_terminal(&mgr, &handle.id, Duration::from_secs(10)).await;
        assert_eq!(job.status, JobStatus::Cancelled);
        let kill = std::process::Command::new("kill")
            .args(["-0", &pid.to_string()])
            .status()
            .expect("kill binary");
        assert!(!kill.success(), "pid {pid} should be dead");
    }

    /// What the server's shutdown relies on: dropping the runtime drops the
    /// task watching ffmpeg, and that has to take ffmpeg with it.
    #[test]
    fn shutting_down_the_runtime_kills_the_subprocess() {
        let dir = std::env::temp_dir().join(format!("noflex-job-test-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(&dir).unwrap();
        let pidfile = dir.join("ffmpeg.pid");
        // `exec` so the pid is the long-running process itself, not a shell
        // whose death would leave its `sleep` behind.
        let (mock, _) =
            make_mock_ffmpeg(&format!("echo $$ > {}\nexec sleep 60", pidfile.display()));
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let pid: i32 = runtime.block_on(async {
            let mgr = FfmpegJobManager::new(&mock, &dir);
            mgr.start_job(
                MediaFileId::from_uuid(uuid::Uuid::now_v7()),
                make_request(dir.join("in.mp4"), dir.join("out.m3u8")),
            )
            .await
            .expect("start_job");
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                if let Some(pid) = std::fs::read_to_string(&pidfile)
                    .ok()
                    .and_then(|s| s.trim().parse().ok())
                {
                    break pid;
                }
                assert!(Instant::now() < deadline, "pidfile never appeared");
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        });
        runtime.shutdown_timeout(Duration::from_secs(5));
        let alive = || {
            std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|stat| {
                !stat
                    .rsplit(')')
                    .next()
                    .unwrap_or("")
                    .trim_start()
                    .starts_with('Z')
            })
        };
        let deadline = Instant::now() + Duration::from_secs(5);
        while alive() {
            assert!(Instant::now() < deadline, "pid {pid} outlived the runtime");
            std::thread::sleep(Duration::from_millis(25));
        }
    }

    #[test]
    fn progress_parser_emits_one_block_per_progress_line() {
        let mut p = ProgressParser::default();
        for line in [
            "frame=100",
            "fps=0.00",
            "out_time=00:01:02.500000",
            "speed=N/A",
        ] {
            assert_eq!(p.feed(line), None);
        }
        let block = p.feed("progress=continue").expect("block");
        assert_eq!(block.position_secs, 62.5);
        assert_eq!(block.fps, None);
        assert_eq!(block.speed, None);
        assert_eq!(p.feed("out_time_us=-9223372036854775807"), None);
        assert_eq!(p.feed("progress=end").expect("block").position_secs, 0.0);
        assert_eq!(p.feed("garbage"), None);
    }

    fn find_ffmpeg() -> Option<PathBuf> {
        let paths = std::env::var_os("PATH")?;
        std::env::split_paths(&paths)
            .map(|p| p.join("ffmpeg"))
            .find(|p| p.is_file())
    }

    #[tokio::test]
    async fn real_ffmpeg_hls_end_to_end() {
        let Some(ffmpeg) = find_ffmpeg() else {
            eprintln!("ffmpeg not on PATH; skipping real_ffmpeg_hls_end_to_end");
            return;
        };
        let dir = std::env::temp_dir().join(format!("noflex-job-e2e-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(&dir).unwrap();
        let input = dir.join("input.mp4");
        let gen_output = tokio::process::Command::new(&ffmpeg)
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "testsrc=duration=2:size=320x240:rate=10",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=2",
                "-pix_fmt",
                "yuv420p",
            ])
            .arg(&input)
            .output()
            .await
            .expect("generate test input");
        assert!(
            gen_output.status.success(),
            "input generation failed: {}",
            String::from_utf8_lossy(&gen_output.stderr)
        );

        let mgr = FfmpegJobManager::new(&ffmpeg, &dir);
        let media = MediaFileId::from_uuid(uuid::Uuid::now_v7());
        let output = dir.join("out.m3u8");
        let mut request = make_request(input, output.clone());
        request.duration_secs = Some(2.0);
        let handle = mgr.start_job(media, request).await.expect("start_job");
        let job = wait_terminal(&mgr, &handle.id, Duration::from_secs(60)).await;
        assert_eq!(job.status, JobStatus::Completed, "error: {:?}", job.error);
        assert!(output.exists(), "playlist missing");
        let has_segment = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(Result::ok)
            .any(|e| e.path().extension().is_some_and(|ext| ext == "ts"));
        assert!(has_segment, "no .ts segments in {}", dir.display());
    }

    /// Generate a 2s 10-bit HDR10-tagged HEVC + stereo AAC Matroska
    /// file; `None` when this ffmpeg lacks libx265.
    async fn hevc_hdr_input(ffmpeg: &PathBuf, path: &std::path::Path) -> Option<()> {
        let out = tokio::process::Command::new(ffmpeg)
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "testsrc=duration=2:size=320x240:rate=10",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=2",
                "-c:v",
                "libx265",
                "-pix_fmt",
                "yuv420p10le",
                "-x265-params",
                // libx265 only writes colour VUI from its own params.
                "log-level=error:colorprim=bt2020:transfer=smpte2084:colormatrix=bt2020nc",
                "-c:a",
                "aac",
                "-ac",
                "2",
            ])
            .arg(path)
            .output()
            .await
            .ok()?;
        out.status.success().then_some(())
    }

    #[tokio::test]
    async fn real_ffmpeg_fmp4_copy_and_tonemap_encode() {
        let Some(ffmpeg) = find_ffmpeg() else {
            eprintln!("ffmpeg not on PATH; skipping real_ffmpeg_fmp4_copy_and_tonemap_encode");
            return;
        };
        let dir = std::env::temp_dir().join(format!("noflex-job-fmp4-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(&dir).unwrap();
        // A `:` in the name must not be read as a protocol prefix.
        let input = dir.join("hdr:movie.mkv");
        if hevc_hdr_input(&ffmpeg, &input).await.is_none() {
            eprintln!("ffmpeg lacks libx265; skipping");
            return;
        }
        let mgr = FfmpegJobManager::new(&ffmpeg, &dir);
        let ladder = LadderEntry {
            max_pixels: 102_240,
            video_codec: VideoCodec::H264,
            video_profile: noflex_core::VideoProfile::H264High,
            audio_codec: AudioCodec::Aac,
            container: "mp4".to_string(),
            bitrate_kbps: 500,
        };

        let copy = TranscodePlan {
            segment_container: HlsSegmentContainer::Fmp4,
            video: VideoPlan::Copy {
                codec: VideoCodec::H265,
                range: crate::decision::VideoRange::Hdr10,
                source: crate::decision::VideoRange::Hdr10,
            },
            audio: AudioPlan::Encode {
                codec: AudioCodec::Aac,
                channels: 2,
            },
        };
        let mut request = TranscodeRequest::new(
            TranscodeInput::File(input.clone()),
            "index.m3u8",
            copy,
            Encoder::Software264,
            ladder.clone(),
        );
        request.duration_secs = Some(2.0);
        let handle = mgr
            .start_job(MediaFileId::new(), request)
            .await
            .expect("start copy");
        let job = wait_terminal(&mgr, &handle.id, Duration::from_secs(60)).await;
        assert_eq!(job.status, JobStatus::Completed, "error: {:?}", job.error);
        assert!(
            handle.output_dir.join("init.mp4").exists(),
            "no init segment"
        );
        let playlist = std::fs::read_to_string(handle.output_dir.join("index.m3u8")).unwrap();
        assert!(
            playlist.contains("#EXT-X-MAP:URI=\"init.mp4\""),
            "{playlist}"
        );
        assert!(playlist.contains(".m4s"), "{playlist}");
        assert!(
            job.progress.is_some_and(|p| p.position_secs > 0.0),
            "{:?}",
            job.progress
        );

        let encode = TranscodePlan {
            segment_container: HlsSegmentContainer::Ts,
            video: VideoPlan::Encode {
                codec: VideoCodec::H264,
                width: 426,
                height: 240,
                tonemap: true,
                profile: noflex_core::VideoProfile::H264High,
            },
            audio: AudioPlan::Copy {
                codec: AudioCodec::Aac,
            },
        };
        let request = TranscodeRequest::new(
            TranscodeInput::File(input),
            "index.m3u8",
            encode,
            Encoder::Software264,
            ladder,
        );
        let handle = mgr
            .start_job(MediaFileId::new(), request)
            .await
            .expect("start encode");
        let job = wait_terminal(&mgr, &handle.id, Duration::from_secs(60)).await;
        assert_eq!(job.status, JobStatus::Completed, "error: {:?}", job.error);
        assert!(handle.output_dir.join("segment_00000.ts").exists());
    }

    /// Seconds of video and of audio in the HLS output at `playlist`, from
    /// its packet counts at `fps` and 1024-sample AAC frames at 48 kHz.
    async fn output_seconds(
        ffmpeg: &std::path::Path,
        playlist: &std::path::Path,
        fps: f64,
    ) -> (f64, f64) {
        let out = tokio::process::Command::new(ffmpeg.with_file_name("ffprobe"))
            .args(["-v", "error", "-count_packets"])
            .args(["-show_entries", "stream=codec_type,nb_read_packets"])
            .args(["-of", "csv=p=0"])
            .arg(playlist)
            .output()
            .await
            .expect("ffprobe");
        let text = String::from_utf8_lossy(&out.stdout);
        let packets = |kind: &str| {
            text.lines()
                .find_map(|line| {
                    line.strip_prefix(kind)?
                        .strip_prefix(',')?
                        .parse::<f64>()
                        .ok()
                })
                .unwrap_or_else(|| panic!("no {kind} packets in {text}"))
        };
        (packets("video") / fps, packets("audio") * 1024.0 / 48_000.0)
    }

    #[tokio::test]
    async fn real_ffmpeg_copy_from_a_keyframe_starts_on_it() {
        let Some(ffmpeg) = find_ffmpeg() else {
            eprintln!("ffmpeg not on PATH; skipping");
            return;
        };
        let dir = std::env::temp_dir().join(format!("noflex-job-seek-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(&dir).unwrap();
        // Matroska with B-frames: ffmpeg seeks it 3/23 s before the time
        // asked, into the GOP before a keyframe asked for exactly.
        let input = dir.join("gop.mkv");
        let generated = tokio::process::Command::new(&ffmpeg)
            .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi"])
            .args(["-i", "testsrc2=size=160x120:rate=24:duration=25"])
            .args(["-f", "lavfi"])
            .args(["-i", "sine=frequency=440:sample_rate=48000:duration=25"])
            .args(["-c:v", "libx264", "-g", "240", "-keyint_min", "240"])
            .args(["-sc_threshold", "0", "-bf", "3", "-c:a", "aac"])
            .arg(&input)
            .output()
            .await
            .expect("generate test input");
        if !generated.status.success() {
            eprintln!(
                "can't generate the input; skipping: {}",
                String::from_utf8_lossy(&generated.stderr)
            );
            return;
        }

        let mgr = FfmpegJobManager::new(&ffmpeg, &dir);
        let ladder = LadderEntry {
            max_pixels: 19_200,
            video_codec: VideoCodec::H264,
            video_profile: noflex_core::VideoProfile::H264High,
            audio_codec: AudioCodec::Aac,
            container: "ts".to_string(),
            bitrate_kbps: 200,
        };
        let copied = AudioPlan::Copy {
            codec: AudioCodec::Aac,
        };
        let encoded = AudioPlan::Encode {
            codec: AudioCodec::Aac,
            channels: 2,
        };
        for audio in [copied, encoded] {
            let plan = TranscodePlan {
                segment_container: HlsSegmentContainer::Ts,
                video: VideoPlan::Copy {
                    codec: VideoCodec::H264,
                    range: crate::decision::VideoRange::Sdr,
                    source: crate::decision::VideoRange::Sdr,
                },
                audio,
            };
            let mut request = TranscodeRequest::new(
                TranscodeInput::File(input.clone()),
                "index.m3u8",
                plan,
                Encoder::Software264,
                ladder.clone(),
            );
            // The keyframe at 10 s, where the server reports the stream starts.
            request.start_secs = Some(10.0);
            let handle = mgr
                .start_job(MediaFileId::new(), request)
                .await
                .expect("start copy");
            let job = wait_terminal(&mgr, &handle.id, Duration::from_secs(60)).await;
            assert_eq!(
                job.status,
                JobStatus::Completed,
                "{audio:?}: {:?}",
                job.error
            );

            let (video, audio_secs) =
                output_seconds(&ffmpeg, &handle.output_dir.join("index.m3u8"), 24.0).await;
            assert!((video - 15.0).abs() < 0.05, "{audio:?}: {video} s of video");
            assert!(
                (audio_secs - video).abs() < 0.1,
                "{audio:?}: {audio_secs} s of audio to {video} s of video"
            );
        }
    }

    /// `mp4`, whose `moov` follows its `mdat`, with a Dolby Vision
    /// configuration record for `profile` in its first sample entry, as a
    /// Dolby Vision encoder writes. It carries no RPUs: ffmpeg's encoders
    /// only pass on those of a Dolby Vision source, so this is as close as
    /// the pinned ffmpeg gets to making one.
    fn with_dovi_record(mut mp4: Vec<u8>, profile: u8) -> Vec<u8> {
        fn sample_entry(mp4: &[u8], start: usize, end: usize, path: &mut Vec<usize>) -> bool {
            let mut at = start;
            while at + 8 <= end {
                let size = u32::from_be_bytes(mp4[at..at + 4].try_into().unwrap()) as usize;
                match &mp4[at + 4..at + 8] {
                    b"moov" | b"trak" | b"mdia" | b"minf" | b"stbl" => {
                        path.push(at);
                        if sample_entry(mp4, at + 8, at + size, path) {
                            return true;
                        }
                        path.pop();
                    }
                    // A full box header and an entry count precede the entry.
                    b"stsd" => {
                        path.extend([at, at + 16]);
                        return true;
                    }
                    _ => {}
                }
                at += size;
            }
            false
        }
        let mut path = Vec::new();
        assert!(
            sample_entry(&mp4, 0, mp4.len(), &mut path),
            "no sample entry"
        );
        let (el, compat) = match profile {
            5 => (0, 0),
            7 => (1, 6),
            _ => (0, 1),
        };
        // profile(7) level(6) rpu el bl, then the base layer's compatibility.
        let fields =
            (u16::from(profile) << 9) | (6 << 3) | (1 << 2) | (el << 1) | u16::from(profile != 5);
        let mut record = [&[1, 0][..], &fields.to_be_bytes(), &[compat << 4]].concat();
        record.resize(24, 0);
        let kind: &[u8; 4] = if profile > 7 { b"dvvC" } else { b"dvcC" };
        let added = [&32_u32.to_be_bytes()[..], kind, &record].concat();
        let entry = *path.last().unwrap();
        let entry_end =
            entry + u32::from_be_bytes(mp4[entry..entry + 4].try_into().unwrap()) as usize;
        mp4.splice(entry_end..entry_end, added);
        for at in path {
            let size = u32::from_be_bytes(mp4[at..at + 4].try_into().unwrap()) + 32;
            mp4[at..at + 4].copy_from_slice(&size.to_be_bytes());
        }
        mp4
    }

    async fn ffprobe_report(ffmpeg: &std::path::Path, path: &std::path::Path) -> ProbeReport {
        let out = tokio::process::Command::new(ffmpeg.with_file_name("ffprobe"))
            .args([
                "-v",
                "error",
                "-show_streams",
                "-show_format",
                "-of",
                "json",
            ])
            .arg(path)
            .output()
            .await
            .expect("ffprobe");
        ProbeReport::from_ffprobe_json(serde_json::from_slice(&out.stdout).expect("json"))
            .expect("probe")
    }

    #[tokio::test]
    async fn real_ffmpeg_copies_dolby_vision_only_to_whoever_presents_it() {
        let Some(ffmpeg) = find_ffmpeg() else {
            eprintln!("ffmpeg not on PATH; skipping");
            return;
        };
        let dir = std::env::temp_dir().join(format!("noflex-job-dovi-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(&dir).unwrap();
        let plain = dir.join("plain.mp4");
        if hevc_hdr_input(&ffmpeg, &plain).await.is_none() {
            eprintln!("ffmpeg lacks libx265; skipping");
            return;
        }
        let mgr = FfmpegJobManager::new(&ffmpeg, &dir);
        let copy = |input: &std::path::Path, range, source| {
            let mut request = make_request(input.to_path_buf(), "index.m3u8".into());
            request.plan = TranscodePlan {
                segment_container: HlsSegmentContainer::Fmp4,
                video: VideoPlan::Copy {
                    codec: VideoCodec::H265,
                    range,
                    source,
                },
                audio: AudioPlan::None,
            };
            request.duration_secs = Some(2.0);
            request
        };
        let init_has_dovi = |init: Vec<u8>| init.windows(4).any(|w| w == b"dvcC" || w == b"dvvC");

        for (profile, source, kept) in [
            (
                8,
                VideoRange::DoviWithHdr10,
                Some(VideoRange::DoviWithHdr10),
            ),
            (8, VideoRange::DoviWithHdr10, None),
            (7, VideoRange::DoviWithEl, None),
        ] {
            let input = dir.join(format!("profile{profile}.mp4"));
            std::fs::write(
                &input,
                with_dovi_record(std::fs::read(&plain).unwrap(), profile),
            )
            .unwrap();
            let probed = ffprobe_report(&ffmpeg, &input).await;
            assert_eq!(VideoRange::of(probed.video.as_ref().unwrap()), source);

            let range = kept.unwrap_or(VideoRange::Hdr10);
            let handle = mgr
                .start_job(MediaFileId::new(), copy(&input, range, source))
                .await
                .expect("start copy");
            let job = wait_terminal(&mgr, &handle.id, Duration::from_secs(60)).await;
            assert_eq!(job.status, JobStatus::Completed, "error: {:?}", job.error);
            let init = std::fs::read(handle.output_dir.join("init.mp4")).unwrap();
            assert_eq!(
                init_has_dovi(init),
                kept.is_some(),
                "profile {profile} as {range:?}"
            );
            let out = ffprobe_report(&ffmpeg, &handle.output_dir.join("index.m3u8")).await;
            let video = out.video.expect("video");
            assert_eq!(video.dovi_profile.is_some(), kept.is_some());
            assert_eq!(video.transfer, Some(noflex_core::HdrTransfer::Pq));
        }
    }

    /// A PGS stream (`.sup`) on a `canvas`-sized screen, showing an opaque
    /// white `(x, y, w, h)` box from `from_ms` until `to_ms`.
    fn pgs_box(
        canvas: (u16, u16),
        rect: (u16, u16, u16, u16),
        from_ms: u32,
        to_ms: u32,
    ) -> Vec<u8> {
        fn segment(out: &mut Vec<u8>, ms: u32, kind: u8, data: &[u8]) {
            out.extend(b"PG");
            out.extend((ms * 90).to_be_bytes());
            out.extend(0_u32.to_be_bytes());
            out.push(kind);
            out.extend(u16::try_from(data.len()).unwrap().to_be_bytes());
            out.extend(data);
        }
        let be = u16::to_be_bytes;
        let (x, y, w, h) = rect;
        let composition = |number, state, objects| {
            [
                &be(canvas.0)[..],
                &be(canvas.1),
                &[0x10],
                &be(number),
                &[state, 0, 0, objects],
            ]
            .concat()
        };
        let window = [&[1, 0][..], &be(x), &be(y), &be(w), &be(h)].concat();
        // Each line is one run of `w` pixels in palette entry 1, then its end.
        let rle = [0, 0xC0 | (w >> 8) as u8, w as u8, 1, 0, 0].repeat(usize::from(h));
        let length = u32::try_from(rle.len() + 4).unwrap().to_be_bytes();
        let object = [&be(0)[..], &[0, 0xC0], &length[1..], &be(w), &be(h), &rle].concat();

        let mut out = Vec::new();
        let shown = [
            composition(0, 0x80, 1),
            [&be(0)[..], &[0, 0], &be(x), &be(y)].concat(),
        ];
        segment(&mut out, from_ms, 0x16, &shown.concat());
        segment(&mut out, from_ms, 0x17, &window);
        segment(&mut out, from_ms, 0x14, &[0, 0, 1, 235, 128, 128, 255]);
        segment(&mut out, from_ms, 0x15, &object);
        segment(&mut out, from_ms, 0x80, &[]);
        segment(&mut out, to_ms, 0x16, &composition(1, 0, 0));
        segment(&mut out, to_ms, 0x17, &window);
        segment(&mut out, to_ms, 0x80, &[]);
        out
    }

    /// Each frame's mean brightness inside `crop` (`w:h:x:y`).
    async fn brightness(ffmpeg: &PathBuf, video: &std::path::Path, crop: &str) -> Vec<u8> {
        let out = tokio::process::Command::new(ffmpeg)
            .args(["-v", "error", "-i"])
            .arg(video)
            .args([
                "-vf",
                &format!("crop={crop},scale=1:1:flags=area,format=gray"),
            ])
            .args(["-f", "rawvideo", "pipe:1"])
            .output()
            .await
            .expect("decode output");
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        out.stdout
    }

    #[tokio::test]
    async fn real_ffmpeg_burns_in_image_subtitles() {
        let Some(ffmpeg) = find_ffmpeg() else {
            eprintln!("ffmpeg not on PATH; skipping real_ffmpeg_burns_in_image_subtitles");
            return;
        };
        let dir = std::env::temp_dir().join(format!("noflex-job-burn-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(&dir).unwrap();
        let sup = dir.join("box.sup");
        std::fs::write(&sup, pgs_box((320, 240), (80, 180, 160, 40), 500, 1500)).unwrap();
        // Black video with B-frames, which put video packets ahead of the
        // subtitles in the file. Stream 0 is the PGS, stream 1 a DVD copy.
        let input = dir.join("subs.mkv");
        let generated = tokio::process::Command::new(&ffmpeg)
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
            ])
            .arg("color=c=black:size=320x240:rate=10:duration=3")
            .args(["-fix_sub_duration", "-f", "sup", "-i"])
            .arg(&sup)
            .args(["-copyts", "-map", "0:v", "-map", "1:s", "-map", "1:s"])
            .args([
                "-c:v", "libx264", "-bf", "2", "-c:s:0", "copy", "-c:s:1", "dvdsub",
            ])
            .arg(&input)
            .output()
            .await
            .expect("generate test input");
        if !generated.status.success() {
            eprintln!(
                "can't generate the input; skipping: {}",
                String::from_utf8_lossy(&generated.stderr)
            );
            return;
        }

        let mgr = FfmpegJobManager::new(&ffmpeg, &dir);
        let ladder = LadderEntry {
            max_pixels: 19_200,
            video_codec: VideoCodec::H264,
            video_profile: noflex_core::VideoProfile::H264High,
            audio_codec: AudioCodec::Aac,
            container: "ts".to_string(),
            bitrate_kbps: 200,
        };
        let plan = TranscodePlan {
            segment_container: HlsSegmentContainer::Ts,
            video: VideoPlan::Encode {
                codec: VideoCodec::H264,
                width: 160,
                height: 120,
                tonemap: false,
                profile: noflex_core::VideoProfile::H264High,
            },
            audio: AudioPlan::None,
        };
        // At 10 fps, and the box scaled with the picture to (40, 90, 80, 20).
        for (stream, codec) in [(0, "PGS"), (1, "DVD")] {
            // From the start the box comes and goes; a run started at 1 s,
            // mid-cue, shows it from its first frame and still clears it.
            for (start, lit, dark) in [(None, vec![10], vec![2, 18]), (Some(1.0), vec![0], vec![8])]
            {
                let mut request = TranscodeRequest::new(
                    TranscodeInput::File(input.clone()),
                    "index.m3u8",
                    plan,
                    Encoder::Software264,
                    ladder.clone(),
                );
                request.start_secs = start;
                request.duration_secs = Some(2.0 - start.unwrap_or(0.0));
                request.subtitle_burn = Some(SubtitleBurnSource::EmbeddedImage(stream));
                let handle = mgr
                    .start_job(MediaFileId::new(), request)
                    .await
                    .expect("start burn-in");
                let job = wait_terminal(&mgr, &handle.id, Duration::from_secs(60)).await;
                assert_eq!(job.status, JobStatus::Completed, "{codec}: {:?}", job.error);

                let frames = brightness(
                    &ffmpeg,
                    &handle.output_dir.join("segment_00000.ts"),
                    "60:10:50:95",
                )
                .await;
                let at = |i: usize| frames.get(i).copied();
                for i in &lit {
                    assert!(at(*i) > Some(200), "{codec} from {start:?}: {frames:?}");
                }
                for i in &dark {
                    assert!(at(*i) < Some(50), "{codec} from {start:?}: {frames:?}");
                }
            }
        }
    }
}
