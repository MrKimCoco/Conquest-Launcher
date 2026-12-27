use std::collections::HashMap;
use std::io::{BufWriter, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

use futures_util::StreamExt;
use sha1::{Digest, Sha1};
use sha2::{Sha256, Sha512};
use tokio::sync::Semaphore;

use crate::error::{AppResult, LauncherError};
use crate::models::DownloadProgressEvent;

const PARALLEL_MIN_BYTES: u64 = 4 * 1024 * 1024; // 4 MiB threshold for multi-connection Range download
const PARALLEL_MAX_CHUNKS: usize = 4; // 4 streams saturates bandwidth while reducing HTTP/2 CDN RST_STREAM drops
const DOWNLOAD_MAX_ATTEMPTS: usize = 5;
const STALE_PART_MAX_AGE_SECS: u64 = 6 * 3600;
const USER_AGENT_STR: &str = "ConquestLauncher/3.2.9 (https://www.conquestmc.top)";

pub type ProgressCallback = Arc<dyn Fn(DownloadProgressEvent) + Send + Sync>;

#[derive(Default)]
pub struct TaskRegistry {
    flags: Mutex<HashMap<String, Arc<AtomicBool>>>,
}

impl TaskRegistry {
    pub fn register(&self, task_id: &str) -> Arc<AtomicBool> {
        let flag = Arc::new(AtomicBool::new(false));
        let mut guard = self.flags.lock().expect("task registry lock");
        guard.insert(task_id.to_string(), flag.clone());
        flag
    }

    pub fn cancel(&self, task_id: &str) -> bool {
        let guard = self.flags.lock().expect("task registry lock");
        if let Some(flag) = guard.get(task_id) {
            flag.store(true, Ordering::Relaxed);
            true
        } else {
            false
        }
    }

    pub fn cancel_all(&self) {
        let guard = self.flags.lock().expect("task registry lock");
        for flag in guard.values() {
            flag.store(true, Ordering::Relaxed);
        }
    }

    pub fn finish(&self, task_id: &str) {
        let mut guard = self.flags.lock().expect("task registry lock");
        guard.remove(task_id);
    }
}

pub fn is_cancelled(cancel: Option<&Arc<AtomicBool>>) -> bool {
    cancel.is_some_and(|c| c.load(Ordering::Relaxed))
}

#[derive(Debug, Clone)]
pub struct DownloadTask {
    pub url: String,
    pub dest: PathBuf,
    pub sha1: Option<String>,
    pub sha512: Option<String>,
    pub sha256: Option<String>,
    pub display_name: String,
}

pub fn build_http_client() -> AppResult<reqwest::Client> {
    let client = reqwest::Client::builder()
        .user_agent(USER_AGENT_STR)
        .pool_idle_timeout(Duration::from_secs(60))
        .pool_max_idle_per_host(32)
        .http2_adaptive_window(true)
        .http2_keep_alive_interval(Duration::from_secs(15))
        .http2_keep_alive_timeout(Duration::from_secs(20))
        .http2_keep_alive_while_idle(true)
        .tcp_keepalive(Duration::from_secs(20))
        .tcp_nodelay(true)
        .read_timeout(Duration::from_secs(60))
        .connect_timeout(Duration::from_secs(15))
        .build()?;
    Ok(client)
}

/// Shared HTTP/1.1-only fallback client used automatically when HTTP/2 streams drop
/// (`error decoding response body`, `RST_STREAM`, or ISP/proxy truncation).
pub fn http1_fallback_client() -> Option<&'static reqwest::Client> {
    static FALLBACK: OnceLock<Option<reqwest::Client>> = OnceLock::new();
    FALLBACK
        .get_or_init(|| {
            reqwest::Client::builder()
                .user_agent(USER_AGENT_STR)
                .http1_only()
                .pool_idle_timeout(Duration::from_secs(30))
                .pool_max_idle_per_host(16)
                .tcp_keepalive(Duration::from_secs(15))
                .tcp_nodelay(true)
                .read_timeout(Duration::from_secs(60))
                .connect_timeout(Duration::from_secs(15))
                .build()
                .ok()
        })
        .as_ref()
}

pub fn is_stream_or_body_error(err: &LauncherError) -> bool {
    match err {
        LauncherError::Http(e) => {
            if e.is_body() || e.is_decode() || e.is_timeout() || e.is_connect() {
                return true;
            }
            let lower = e.to_string().to_ascii_lowercase();
            lower.contains("error decoding response body")
                || lower.contains("unexpected eof")
                || lower.contains("incomplete")
                || lower.contains("reset")
                || lower.contains("broken pipe")
                || lower.contains("connection closed")
        }
        LauncherError::Io(_) => true,
        LauncherError::Other(msg) => {
            let lower = msg.to_ascii_lowercase();
            lower.contains("incomplete download")
                || lower.contains("short range read")
                || lower.contains("truncated")
                || lower.contains("stream")
        }
        _ => false,
    }
}

pub fn is_non_retryable_client_error(err: &LauncherError) -> bool {
    if let LauncherError::Http(e) = err {
        if let Some(status) = e.status() {
            return status.is_client_error()
                && status != reqwest::StatusCode::REQUEST_TIMEOUT
                && status != reqwest::StatusCode::TOO_MANY_REQUESTS
                && status != reqwest::StatusCode::RANGE_NOT_SATISFIABLE;
        }
    }
    false
}

pub fn retry_backoff_delay(attempt: usize) -> Duration {
    match attempt {
        0 => Duration::from_millis(0),
        1 => Duration::from_secs(1),
        2 => Duration::from_secs(2),
        3 => Duration::from_secs(4),
        _ => Duration::from_secs(8),
    }
}

/// Parses RFC 9110 `Content-Range: bytes <start>-<end>/<total|*>`.
pub fn parse_content_range_header(raw: &str) -> Option<(u64, u64, Option<u64>)> {
    let rest = raw.trim().strip_prefix("bytes ")?.trim();
    let (range_part, total_part) = rest.split_once('/')?;
    let (start_s, end_s) = range_part.trim().split_once('-')?;
    let start: u64 = start_s.trim().parse().ok()?;
    let end: u64 = end_s.trim().parse().ok()?;
    if end < start {
        return None;
    }
    let total = if total_part.trim() == "*" {
        None
    } else {
        Some(total_part.trim().parse::<u64>().ok()?)
    };
    Some((start, end, total))
}

fn resumable_part_len(tmp_path: &Path) -> u64 {
    let Ok(meta) = std::fs::metadata(tmp_path) else {
        return 0;
    };
    if !meta.is_file() || meta.len() == 0 {
        return 0;
    }
    let too_old = meta
        .modified()
        .ok()
        .and_then(|m| SystemTime::now().duration_since(m).ok())
        .is_some_and(|age| age.as_secs() > STALE_PART_MAX_AGE_SECS);
    if too_old {
        let _ = std::fs::remove_file(tmp_path);
        return 0;
    }
    meta.len()
}

pub fn compute_sha1_file(path: &Path) -> AppResult<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha1::new();
    let mut buf = [0u8; 65536];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

pub fn compute_sha256_file(path: &Path) -> AppResult<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 65536];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

pub fn compute_sha512_file(path: &Path) -> AppResult<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha512::new();
    let mut buf = [0u8; 65536];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

pub fn file_matches_hashes(
    path: &Path,
    sha1: Option<&str>,
    sha512: Option<&str>,
    sha256: Option<&str>,
) -> AppResult<bool> {
    if !path.is_file() {
        return Ok(false);
    }
    if let Some(expected) = sha1.filter(|s| !s.trim().is_empty()) {
        if !compute_sha1_file(path)?.eq_ignore_ascii_case(expected.trim()) {
            return Ok(false);
        }
    }
    if let Some(expected) = sha512.filter(|s| !s.trim().is_empty()) {
        if !compute_sha512_file(path)?.eq_ignore_ascii_case(expected.trim()) {
            return Ok(false);
        }
    }
    if let Some(expected) = sha256.filter(|s| !s.trim().is_empty()) {
        if !compute_sha256_file(path)?.eq_ignore_ascii_case(expected.trim()) {
            return Ok(false);
        }
    }
    Ok(true)
}

pub async fn download_file_verified(
    client: &reqwest::Client,
    url: &str,
    dest: &Path,
    sha1: Option<&str>,
    sha512: Option<&str>,
    sha256: Option<&str>,
) -> AppResult<()> {
    download_file_verified_cancellable(client, url, dest, sha1, sha512, sha256, None).await
}

pub async fn download_file_verified_cancellable(
    client: &reqwest::Client,
    url: &str,
    dest: &Path,
    sha1: Option<&str>,
    sha512: Option<&str>,
    sha256: Option<&str>,
    cancel: Option<&Arc<AtomicBool>>,
) -> AppResult<()> {
    download_file_verified_progress(
        client,
        url,
        dest,
        sha1,
        sha512,
        sha256,
        None,
        cancel,
        &[],
        false,
    )
    .await
}

#[derive(Clone)]
pub struct ByteProgressSpec {
    pub task_id: String,
    pub stage: String,
    pub display_name: String,
    pub percent_start: f64,
    pub percent_end: f64,
    pub callback: ProgressCallback,
}

#[allow(clippy::too_many_arguments)]
pub async fn download_file_with_progress(
    client: &reqwest::Client,
    url: &str,
    dest: &Path,
    sha1: Option<&str>,
    sha512: Option<&str>,
    sha256: Option<&str>,
    spec: ByteProgressSpec,
    cancel: Option<&Arc<AtomicBool>>,
) -> AppResult<()> {
    download_file_verified_progress(
        client,
        url,
        dest,
        sha1,
        sha512,
        sha256,
        Some(&spec),
        cancel,
        &[],
        false,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub async fn download_file_with_headers_and_progress(
    client: &reqwest::Client,
    url: &str,
    dest: &Path,
    sha1: Option<&str>,
    sha512: Option<&str>,
    sha256: Option<&str>,
    spec: Option<&ByteProgressSpec>,
    cancel: Option<&Arc<AtomicBool>>,
    extra_headers: &[(&str, &str)],
    force_redownload_if_no_hash: bool,
) -> AppResult<()> {
    download_file_verified_progress(
        client,
        url,
        dest,
        sha1,
        sha512,
        sha256,
        spec,
        cancel,
        extra_headers,
        force_redownload_if_no_hash,
    )
    .await
}

pub fn compute_byte_ranges(total_bytes: u64, chunks: usize) -> Vec<(u64, u64)> {
    if total_bytes == 0 || chunks <= 1 {
        return if total_bytes == 0 {
            Vec::new()
        } else {
            vec![(0, total_bytes - 1)]
        };
    }
    let count = (chunks as u64).min(total_bytes);
    let base = total_bytes / count;
    let rem = total_bytes % count;
    let mut out = Vec::with_capacity(count as usize);
    let mut offset = 0u64;
    for i in 0..count {
        let len = base + if i < rem { 1 } else { 0 };
        let end = offset + len - 1;
        out.push((offset, end));
        offset = end + 1;
    }
    out
}

fn write_all_at(file: &std::fs::File, mut offset: u64, mut buf: &[u8]) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::FileExt;
        while !buf.is_empty() {
            let n = file.seek_write(buf, offset)?;
            if n == 0 {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::WriteZero,
                    "write zero bytes",
                ));
            }
            offset += n as u64;
            buf = &buf[n..];
        }
        Ok(())
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::FileExt;
        while !buf.is_empty() {
            let n = file.write_at(buf, offset)?;
            if n == 0 {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::WriteZero,
                    "write zero bytes",
                ));
            }
            offset += n as u64;
            buf = &buf[n..];
        }
        Ok(())
    }
}

fn emit_byte_progress(
    spec: &ByteProgressSpec,
    downloaded: u64,
    total_bytes: u64,
    started_at: Instant,
) {
    let frac = if total_bytes > 0 {
        (downloaded as f64 / total_bytes as f64).clamp(0.0, 1.0)
    } else {
        0.5
    };
    let pct = spec.percent_start + (spec.percent_end - spec.percent_start) * frac;
    let done_mb = downloaded as f64 / (1024.0 * 1024.0);
    let secs = started_at.elapsed().as_secs_f64().max(0.15);
    let speed_mbs = done_mb / secs;
    let current_file = if total_bytes > 0 {
        let tot_mb = total_bytes as f64 / (1024.0 * 1024.0);
        format!(
            "{} · {done_mb:.1} of {tot_mb:.1} MB · {speed_mbs:.1} MB/s",
            spec.display_name
        )
    } else {
        format!("{} · {done_mb:.1} MB · {speed_mbs:.1} MB/s", spec.display_name)
    };
    (spec.callback)(DownloadProgressEvent {
        task_id: spec.task_id.clone(),
        stage: spec.stage.clone(),
        completed: (pct.round() as usize).min(100),
        total: 100,
        current_file,
        percent: pct.clamp(0.0, 100.0),
    });
}

#[allow(clippy::too_many_arguments)]
async fn download_file_verified_progress(
    client: &reqwest::Client,
    url: &str,
    dest: &Path,
    sha1: Option<&str>,
    sha512: Option<&str>,
    sha256: Option<&str>,
    byte_progress: Option<&ByteProgressSpec>,
    cancel: Option<&Arc<AtomicBool>>,
    extra_headers: &[(&str, &str)],
    force_redownload_if_no_hash: bool,
) -> AppResult<()> {
    if is_cancelled(cancel) {
        return Err(LauncherError::Cancelled);
    }
    if sha1.is_some() || sha512.is_some() || sha256.is_some() {
        if file_matches_hashes(dest, sha1, sha512, sha256)? {
            return Ok(());
        }
    } else if !force_redownload_if_no_hash
        && dest.is_file()
        && std::fs::metadata(dest).map(|m| m.len() > 0).unwrap_or(false)
    {
        return Ok(());
    }

    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }

    let tmp_path = dest.with_extension(format!(
        "part.{}",
        dest.extension()
            .and_then(|s| s.to_str())
            .unwrap_or("tmp")
    ));

    let mut last_err: Option<LauncherError> = None;
    let mut use_http1_fallback = false;

    for attempt in 0..DOWNLOAD_MAX_ATTEMPTS {
        if is_cancelled(cancel) {
            let _ = std::fs::remove_file(&tmp_path);
            return Err(LauncherError::Cancelled);
        }
        if attempt > 0 {
            let delay = retry_backoff_delay(attempt);
            if !delay.is_zero() {
                tokio::time::sleep(delay).await;
            }
            if is_cancelled(cancel) {
                let _ = std::fs::remove_file(&tmp_path);
                return Err(LauncherError::Cancelled);
            }
        }

        let has_partial = resumable_part_len(&tmp_path) > 0;
        let allow_parallel = attempt == 0
            && !use_http1_fallback
            && !has_partial
            && extra_headers.is_empty();
        let active_client = if use_http1_fallback || attempt >= 1 {
            http1_fallback_client().unwrap_or(client)
        } else {
            client
        };

        let dl_res = if allow_parallel {
            download_once(active_client, url, &tmp_path, byte_progress, cancel).await
        } else {
            download_single_resumable(
                active_client,
                url,
                extra_headers,
                &tmp_path,
                byte_progress,
                cancel,
            )
            .await
        };

        match dl_res {
            Ok(()) => {
                if let Some(expected) = sha1.filter(|s| !s.trim().is_empty()) {
                    let actual = compute_sha1_file(&tmp_path)?;
                    if !actual.eq_ignore_ascii_case(expected.trim()) {
                        let _ = std::fs::remove_file(&tmp_path);
                        use_http1_fallback = true;
                        last_err = Some(LauncherError::HashMismatch {
                            file: dest.to_string_lossy().to_string(),
                            expected: expected.to_string(),
                            actual,
                        });
                        continue;
                    }
                }
                if let Some(expected) = sha512.filter(|s| !s.trim().is_empty()) {
                    let actual = compute_sha512_file(&tmp_path)?;
                    if !actual.eq_ignore_ascii_case(expected.trim()) {
                        let _ = std::fs::remove_file(&tmp_path);
                        use_http1_fallback = true;
                        last_err = Some(LauncherError::HashMismatch {
                            file: dest.to_string_lossy().to_string(),
                            expected: expected.to_string(),
                            actual,
                        });
                        continue;
                    }
                }
                if let Some(expected) = sha256.filter(|s| !s.trim().is_empty()) {
                    let actual = compute_sha256_file(&tmp_path)?;
                    if !actual.eq_ignore_ascii_case(expected.trim()) {
                        let _ = std::fs::remove_file(&tmp_path);
                        use_http1_fallback = true;
                        last_err = Some(LauncherError::HashMismatch {
                            file: dest.to_string_lossy().to_string(),
                            expected: expected.to_string(),
                            actual,
                        });
                        continue;
                    }
                }
                if dest.exists() {
                    let _ = std::fs::remove_file(dest);
                }
                std::fs::rename(&tmp_path, dest)?;
                return Ok(());
            }
            Err(LauncherError::Cancelled) => {
                let _ = std::fs::remove_file(&tmp_path);
                return Err(LauncherError::Cancelled);
            }
            Err(e) => {
                if is_non_retryable_client_error(&e) {
                    let _ = std::fs::remove_file(&tmp_path);
                    return Err(e);
                }
                if is_stream_or_body_error(&e) {
                    use_http1_fallback = true;
                }
                last_err = Some(e);
            }
        }
    }

    // Keep partial `.part` file on retryable stream/network failures (TTL 6h) so clicking Retry resumes cleanly.
    if last_err.as_ref().is_none_or(|e| !is_stream_or_body_error(e)) {
        let _ = std::fs::remove_file(&tmp_path);
    }
    Err(last_err.unwrap_or_else(|| LauncherError::Other(format!("Failed to download {url}"))))
}

async fn try_probe_parallel_range(
    client: &reqwest::Client,
    url: &str,
) -> Option<(String, u64)> {
    let head = client
        .head(url)
        .timeout(Duration::from_secs(8))
        .send()
        .await
        .ok()?;
    if !head.status().is_success() {
        return None;
    }
    let final_url = head.url().to_string();
    let accepts_bytes = head
        .headers()
        .get(reqwest::header::ACCEPT_RANGES)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_ascii_lowercase().contains("bytes"))
        .unwrap_or(false);
    let len = head.content_length().unwrap_or(0);
    if accepts_bytes && len >= PARALLEL_MIN_BYTES {
        Some((final_url, len))
    } else {
        None
    }
}

async fn download_parallel_chunks(
    client: &reqwest::Client,
    final_url: &str,
    total_bytes: u64,
    tmp_path: &Path,
    byte_progress: Option<&ByteProgressSpec>,
    cancel: Option<&Arc<AtomicBool>>,
) -> AppResult<()> {
    let chunk_count = if total_bytes >= 16 * 1024 * 1024 {
        PARALLEL_MAX_CHUNKS
    } else {
        4
    };
    let ranges = compute_byte_ranges(total_bytes, chunk_count);
    let file = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(tmp_path)?;
    file.set_len(total_bytes)?;
    let shared_file = Arc::new(file);

    let downloaded = Arc::new(AtomicU64::new(0));
    let started_at = Instant::now();
    let last_emit_ms = Arc::new(AtomicU64::new(0));
    let mut handles = Vec::with_capacity(ranges.len());

    for (start, end) in ranges {
        let client = client.clone();
        let url = final_url.to_string();
        let file = shared_file.clone();
        let downloaded = downloaded.clone();
        let last_emit_ms = last_emit_ms.clone();
        let spec = byte_progress.cloned();
        let cancel = cancel.cloned();

        handles.push(tokio::spawn(async move {
            let mut attempt_err: Option<LauncherError> = None;
            for attempt in 0..3 {
                if is_cancelled(cancel.as_ref()) {
                    return Err(LauncherError::Cancelled);
                }
                if attempt > 0 {
                    tokio::time::sleep(Duration::from_millis(250 * (1u64 << attempt))).await;
                }
                let range_hdr = format!("bytes={start}-{end}");
                let resp = match client
                    .get(&url)
                    .header(reqwest::header::RANGE, &range_hdr)
                    .send()
                    .await
                {
                    Ok(r) => r,
                    Err(e) => {
                        attempt_err = Some(LauncherError::Http(e));
                        continue;
                    }
                };
                if resp.status() != reqwest::StatusCode::PARTIAL_CONTENT {
                    return Err(LauncherError::Other(format!(
                        "Range request returned HTTP {} instead of 206",
                        resp.status()
                    )));
                }
                let expected_len = end - start + 1;
                let mut cursor = start;
                let mut written_in_attempt = 0u64;
                let mut stream = resp.bytes_stream();
                let mut chunk_failed = false;

                while let Some(item) = stream.next().await {
                    if is_cancelled(cancel.as_ref()) {
                        return Err(LauncherError::Cancelled);
                    }
                    let bytes = match item {
                        Ok(b) => b,
                        Err(e) => {
                            attempt_err = Some(LauncherError::Http(e));
                            chunk_failed = true;
                            break;
                        }
                    };
                    if let Err(e) = write_all_at(&file, cursor, &bytes) {
                        return Err(LauncherError::Io(e));
                    }
                    let n = bytes.len() as u64;
                    cursor += n;
                    written_in_attempt += n;
                    let total_now = downloaded.fetch_add(n, Ordering::Relaxed) + n;

                    if let Some(ref sp) = spec {
                        let now_ms = started_at.elapsed().as_millis() as u64;
                        let prev = last_emit_ms.load(Ordering::Relaxed);
                        if now_ms.saturating_sub(prev) >= 120
                            && last_emit_ms
                                .compare_exchange(prev, now_ms, Ordering::Relaxed, Ordering::Relaxed)
                                .is_ok()
                        {
                            emit_byte_progress(sp, total_now.min(total_bytes), total_bytes, started_at);
                        }
                    }
                }

                if !chunk_failed && written_in_attempt == expected_len {
                    return Ok(());
                }
                // Roll back byte counter for partial failed attempt before retry
                if written_in_attempt > 0 {
                    downloaded.fetch_sub(written_in_attempt, Ordering::Relaxed);
                }
                if attempt_err.is_none() {
                    attempt_err = Some(LauncherError::Other(format!(
                        "Short range read: got {written_in_attempt} of {expected_len} bytes"
                    )));
                }
            }
            Err(attempt_err.unwrap_or_else(|| LauncherError::Other("Chunk download failed".into())))
        }));
    }

    let mut first_err: Option<LauncherError> = None;
    let mut cancelled = false;
    for h in handles {
        match h.await {
            Ok(Ok(())) => {}
            Ok(Err(LauncherError::Cancelled)) => cancelled = true,
            Ok(Err(e)) => {
                if first_err.is_none() {
                    first_err = Some(e);
                }
            }
            Err(e) => {
                if first_err.is_none() {
                    first_err = Some(LauncherError::Other(format!("Range worker panicked: {e}")));
                }
            }
        }
    }
    shared_file.sync_data()?;
    drop(shared_file);

    if cancelled || is_cancelled(cancel) {
        let _ = std::fs::remove_file(tmp_path);
        return Err(LauncherError::Cancelled);
    }
    if let Some(e) = first_err {
        let _ = std::fs::remove_file(tmp_path);
        return Err(e);
    }
    if let Some(spec) = byte_progress {
        emit_byte_progress(spec, total_bytes, total_bytes, started_at);
    }
    Ok(())
}

async fn download_single_resumable(
    client: &reqwest::Client,
    url: &str,
    extra_headers: &[(&str, &str)],
    tmp_path: &Path,
    byte_progress: Option<&ByteProgressSpec>,
    cancel: Option<&Arc<AtomicBool>>,
) -> AppResult<()> {
    if is_cancelled(cancel) {
        return Err(LauncherError::Cancelled);
    }

    let mut existing_len = resumable_part_len(tmp_path);
    let send_get = |range_from: Option<u64>| {
        let mut req = client.get(url);
        for (k, v) in extra_headers {
            req = req.header(*k, *v);
        }
        if let Some(offset) = range_from {
            req = req.header(reqwest::header::RANGE, format!("bytes={offset}-"));
        }
        req.send()
    };

    let mut resp = send_get((existing_len > 0).then_some(existing_len)).await?;

    // If `.part` was already >= server size or remote file changed, reset and fetch from byte 0.
    if resp.status() == reqwest::StatusCode::RANGE_NOT_SATISFIABLE && existing_len > 0 {
        drop(resp);
        let _ = std::fs::remove_file(tmp_path);
        existing_len = 0;
        resp = send_get(None).await?;
    }

    let mut resuming = false;
    let mut expected_total: u64 = 0;

    if resp.status() == reqwest::StatusCode::PARTIAL_CONTENT && existing_len > 0 {
        let cr_valid = resp
            .headers()
            .get(reqwest::header::CONTENT_RANGE)
            .and_then(|v| v.to_str().ok())
            .and_then(parse_content_range_header);
        if let Some((start, _end, cr_total)) = cr_valid {
            if start == existing_len {
                resuming = true;
                expected_total = cr_total.unwrap_or_else(|| {
                    existing_len.saturating_add(resp.content_length().unwrap_or(0))
                });
            }
        }
        if !resuming {
            // Server returned 206 with mismatched/missing Content-Range — restart cleanly from 0.
            drop(resp);
            let _ = std::fs::remove_file(tmp_path);
            existing_len = 0;
            resp = send_get(None).await?.error_for_status()?;
            expected_total = resp.content_length().unwrap_or(0);
        }
    } else {
        resp = resp.error_for_status()?;
        existing_len = 0;
        expected_total = resp.content_length().unwrap_or(0);
    }

    let file = if resuming {
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(tmp_path)?
    } else {
        std::fs::File::create(tmp_path)?
    };
    let mut writer = BufWriter::with_capacity(256 * 1024, file);
    let mut downloaded: u64 = if resuming { existing_len } else { 0 };
    let started_at = Instant::now();
    let mut last_emit = Instant::now()
        .checked_sub(Duration::from_millis(200))
        .unwrap_or_else(Instant::now);

    if resuming && downloaded > 0 {
        if let Some(spec) = byte_progress {
            emit_byte_progress(spec, downloaded, expected_total.max(downloaded), started_at);
        }
    }

    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        if is_cancelled(cancel) {
            drop(writer);
            let _ = std::fs::remove_file(tmp_path);
            return Err(LauncherError::Cancelled);
        }
        let bytes = match chunk {
            Ok(b) => b,
            Err(e) => {
                // Flush already-received bytes to `.part` so the next attempt resumes from here.
                let _ = writer.flush();
                return Err(LauncherError::Http(e));
            }
        };
        writer.write_all(&bytes)?;
        downloaded = downloaded.saturating_add(bytes.len() as u64);

        if let Some(spec) = byte_progress {
            if last_emit.elapsed() >= Duration::from_millis(120) {
                last_emit = Instant::now();
                emit_byte_progress(spec, downloaded, expected_total, started_at);
            }
        }
    }
    writer.flush()?;

    if expected_total > 0 && downloaded < expected_total {
        return Err(LauncherError::Other(format!(
            "Incomplete download: received {downloaded} of {expected_total} bytes"
        )));
    }
    if let Some(spec) = byte_progress {
        emit_byte_progress(spec, downloaded, expected_total.max(downloaded), started_at);
    }
    Ok(())
}

async fn download_once(
    client: &reqwest::Client,
    url: &str,
    tmp_path: &Path,
    byte_progress: Option<&ByteProgressSpec>,
    cancel: Option<&Arc<AtomicBool>>,
) -> AppResult<()> {
    if is_cancelled(cancel) {
        return Err(LauncherError::Cancelled);
    }

    // Fast path: 4-stream parallel HTTP Range download ONLY for large tracked solo downloads
    // (Horizon, Java runtimes, client jar, modpack archive). Skipping HEAD probe for small batch
    // files (mods/assets/libraries) cuts HTTP requests in half and prevents CDN connection bursts.
    if byte_progress.is_some() {
        if let Some((final_url, total_bytes)) = try_probe_parallel_range(client, url).await {
            match download_parallel_chunks(
                client,
                &final_url,
                total_bytes,
                tmp_path,
                byte_progress,
                cancel,
            )
            .await
            {
                Ok(()) => return Ok(()),
                Err(LauncherError::Cancelled) => return Err(LauncherError::Cancelled),
                Err(_) => {
                    // Parallel chunks pre-allocate with set_len; wipe sparse temp and fall back to HTTP/1.1 single resumable stream.
                    let _ = std::fs::remove_file(tmp_path);
                    let fb = http1_fallback_client().unwrap_or(client);
                    return download_single_resumable(fb, url, &[], tmp_path, byte_progress, cancel)
                        .await;
                }
            }
        }
    }

    download_single_resumable(client, url, &[], tmp_path, byte_progress, cancel).await
}

pub async fn download_batch(
    client: &reqwest::Client,
    tasks: Vec<DownloadTask>,
    concurrency: usize,
    task_id: &str,
    stage: &str,
    progress: Option<ProgressCallback>,
) -> AppResult<()> {
    download_batch_cancellable(client, tasks, concurrency, task_id, stage, progress, None).await
}

pub async fn download_batch_cancellable(
    client: &reqwest::Client,
    tasks: Vec<DownloadTask>,
    concurrency: usize,
    task_id: &str,
    stage: &str,
    progress: Option<ProgressCallback>,
    cancel: Option<Arc<AtomicBool>>,
) -> AppResult<()> {
    let total = tasks.len();
    if total == 0 {
        return Ok(());
    }
    if is_cancelled(cancel.as_ref()) {
        return Err(LauncherError::Cancelled);
    }

    let sem = Arc::new(Semaphore::new(concurrency.clamp(1, 32)));
    let done = Arc::new(AtomicUsize::new(0));
    let mut handles = Vec::with_capacity(total);

    for t in tasks {
        let client = client.clone();
        let sem = sem.clone();
        let done = done.clone();
        let progress = progress.clone();
        let cancel = cancel.clone();
        let task_id = task_id.to_string();
        let stage = stage.to_string();

        handles.push(tokio::spawn(async move {
            if is_cancelled(cancel.as_ref()) {
                return Err(LauncherError::Cancelled);
            }
            let _permit = sem
                .acquire_owned()
                .await
                .map_err(|_| LauncherError::Other("Semaphore closed".into()))?;
            if is_cancelled(cancel.as_ref()) {
                return Err(LauncherError::Cancelled);
            }
            download_file_verified_cancellable(
                &client,
                &t.url,
                &t.dest,
                t.sha1.as_deref(),
                t.sha512.as_deref(),
                t.sha256.as_deref(),
                cancel.as_ref(),
            )
            .await?;

            let c = done.fetch_add(1, Ordering::Relaxed) + 1;
            if let Some(cb) = &progress {
                if c == total || c % 5 == 0 || total <= 12 {
                    cb(DownloadProgressEvent {
                        task_id,
                        stage,
                        completed: c,
                        total,
                        current_file: t.display_name,
                        percent: (c as f64 / total as f64) * 100.0,
                    });
                }
            }
            AppResult::Ok(())
        }));
    }

    let mut cancelled = false;
    let mut first_err: Option<LauncherError> = None;
    for h in handles {
        match h.await {
            Ok(Ok(())) => {}
            Ok(Err(LauncherError::Cancelled)) => {
                cancelled = true;
            }
            Ok(Err(e)) => {
                if first_err.is_none() {
                    first_err = Some(e);
                }
            }
            Err(e) => {
                if first_err.is_none() {
                    first_err = Some(LauncherError::Other(format!("Download task panicked: {e}")));
                }
            }
        }
    }
    if cancelled || is_cancelled(cancel.as_ref()) {
        return Err(LauncherError::Cancelled);
    }
    if let Some(e) = first_err {
        return Err(e);
    }
    Ok(())
}

/// Validates a relative archive path to reject Zip Slip / path traversal attempts.
pub fn safe_join_rel(root: &Path, raw_rel: &str) -> AppResult<PathBuf> {
    let cleaned = raw_rel.replace('\\', "/");
    let rel = Path::new(cleaned.trim_start_matches('/'));
    if rel.as_os_str().is_empty() {
        return Err(LauncherError::Validation(format!(
            "Empty relative path in archive: {raw_rel}"
        )));
    }
    let mut out = root.to_path_buf();
    for comp in rel.components() {
        match comp {
            Component::Normal(seg) => out.push(seg),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(LauncherError::Validation(format!(
                    "Unsafe path component in archive: {raw_rel}"
                )));
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compute_byte_ranges_covers_entire_file_without_gaps() {
        let ranges = compute_byte_ranges(76_234_567, 8);
        assert_eq!(ranges.len(), 8);
        assert_eq!(ranges.first().unwrap().0, 0);
        assert_eq!(ranges.last().unwrap().1, 76_234_566);
        for w in ranges.windows(2) {
            assert_eq!(w[0].1 + 1, w[1].0);
        }
    }

    #[test]
    fn safe_join_rejects_zip_slip() {
        let root = Path::new("C:\\Games\\Inst");
        assert!(safe_join_rel(root, "../../Windows/System32/evil.dll").is_err());
        assert!(safe_join_rel(root, "mods/../secrets.txt").is_err());
        let ok = safe_join_rel(root, "mods/sodium-fabric.jar").unwrap();
        assert!(ok.ends_with("sodium-fabric.jar"));
    }

    #[test]
    fn task_registry_cancels_and_clears() {
        let reg = TaskRegistry::default();
        let flag = reg.register("dl-1");
        assert!(!flag.load(Ordering::Relaxed));
        assert!(reg.cancel("dl-1"));
        assert!(flag.load(Ordering::Relaxed));
        reg.finish("dl-1");
        assert!(!reg.cancel("dl-1"));
    }

    #[tokio::test]
    async fn skips_network_for_existing_nonzero_file_when_no_hash_given() {
        let tmp = std::env::temp_dir().join(format!("conq_dl_cache_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        let cached = tmp.join("asm-9.10.1.jar");
        std::fs::write(&cached, b"cached-jar-bytes").unwrap();

        let client = build_http_client().unwrap();
        let res = download_file_verified_cancellable(
            &client,
            "http://127.0.0.1:1/unreachable.jar",
            &cached,
            None,
            None,
            None,
            None,
        )
        .await;
        assert!(res.is_ok());

        let _ = std::fs::remove_dir_all(tmp);
    }

    #[test]
    fn parse_content_range_validates_bounds_and_total() {
        assert_eq!(
            parse_content_range_header("bytes 20480-65535/65536"),
            Some((20480, 65535, Some(65536)))
        );
        assert_eq!(
            parse_content_range_header("bytes 0-1023/*"),
            Some((0, 1023, None))
        );
        assert_eq!(parse_content_range_header("bytes 500-100/1000"), None);
        assert_eq!(parse_content_range_header("items 0-10/20"), None);
    }

    #[test]
    fn retry_backoff_scales_exponentially_with_cap() {
        assert_eq!(retry_backoff_delay(0), Duration::from_millis(0));
        assert_eq!(retry_backoff_delay(1), Duration::from_secs(1));
        assert_eq!(retry_backoff_delay(2), Duration::from_secs(2));
        assert_eq!(retry_backoff_delay(3), Duration::from_secs(4));
        assert_eq!(retry_backoff_delay(4), Duration::from_secs(8));
        assert_eq!(retry_backoff_delay(9), Duration::from_secs(8));
    }

    #[tokio::test]
    async fn resumes_after_mid_body_tcp_drop_via_http_range() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let payload: Vec<u8> = (0u8..=255).cycle().take(65_536).collect();
        let expected_sha256 = hex::encode(Sha256::digest(&payload));
        let cut_at = 20_480usize;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let seen_range_header = Arc::new(AtomicBool::new(false));
        let seen_range_clone = seen_range_header.clone();
        let payload_srv = payload.clone();

        let srv = tokio::spawn(async move {
            // Request 1: advertise full Content-Length, send only cut_at bytes, then drop TCP mid-body!
            let (mut s1, _) = listener.accept().await.unwrap();
            let mut req1 = [0u8; 2048];
            let _ = s1.read(&mut req1).await.unwrap();
            let hdr1 = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nAccept-Ranges: bytes\r\nConnection: close\r\n\r\n",
                payload_srv.len()
            );
            let _ = s1.write_all(hdr1.as_bytes()).await;
            let _ = s1.write_all(&payload_srv[..cut_at]).await;
            let _ = s1.shutdown().await;
            drop(s1);

            // Request 2: expect Range: bytes=20480- and respond with 206 Partial Content
            let (mut s2, _) = listener.accept().await.unwrap();
            let mut req2 = [0u8; 2048];
            let n = s2.read(&mut req2).await.unwrap();
            let req_text = String::from_utf8_lossy(&req2[..n]);
            let lower = req_text.to_ascii_lowercase();
            let expected_range = format!("range: bytes={cut_at}-");
            if lower.contains(&expected_range) {
                seen_range_clone.store(true, Ordering::Relaxed);
                let rest = &payload_srv[cut_at..];
                let hdr2 = format!(
                    "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {}-{}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    cut_at,
                    payload_srv.len() - 1,
                    payload_srv.len(),
                    rest.len()
                );
                let _ = s2.write_all(hdr2.as_bytes()).await;
                let _ = s2.write_all(rest).await;
            } else {
                let hdr2 = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    payload_srv.len()
                );
                let _ = s2.write_all(hdr2.as_bytes()).await;
                let _ = s2.write_all(&payload_srv).await;
            }
            let _ = s2.shutdown().await;
        });

        let tmp = std::env::temp_dir().join(format!("conq_dl_resume_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        let dest = tmp.join("mod-file.jar");
        let client = build_http_client().unwrap();
        let url = format!("http://{addr}/mod-file.jar");

        download_file_verified_cancellable(
            &client,
            &url,
            &dest,
            None,
            None,
            Some(&expected_sha256),
            None,
        )
        .await
        .expect("resumable download should recover after mid-body TCP drop");

        srv.await.unwrap();
        assert!(
            seen_range_header.load(Ordering::Relaxed),
            "second attempt must send HTTP Range header to resume from truncated .part"
        );
        assert_eq!(std::fs::read(&dest).unwrap(), payload);
        let _ = std::fs::remove_dir_all(tmp);
    }

    #[tokio::test]
    async fn recovers_cleanly_from_416_range_not_satisfiable() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let payload = b"fresh-server-content-after-416".to_vec();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let payload_srv = payload.clone();

        let srv = tokio::spawn(async move {
            // Request 1: has Range beyond EOF -> 416
            let (mut s1, _) = listener.accept().await.unwrap();
            let mut req1 = [0u8; 2048];
            let _ = s1.read(&mut req1).await.unwrap();
            let _ = s1
                .write_all(b"HTTP/1.1 416 Range Not Satisfiable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .await;
            let _ = s1.shutdown().await;

            // Request 2: fresh GET without Range -> 200 OK
            let (mut s2, _) = listener.accept().await.unwrap();
            let mut req2 = [0u8; 2048];
            let _ = s2.read(&mut req2).await.unwrap();
            let hdr2 = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                payload_srv.len()
            );
            let _ = s2.write_all(hdr2.as_bytes()).await;
            let _ = s2.write_all(&payload_srv).await;
            let _ = s2.shutdown().await;
        });

        let tmp = std::env::temp_dir().join(format!("conq_dl_416_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        let dest = tmp.join("pack.zip");
        let stale_part = dest.with_extension("part.zip");
        std::fs::write(&stale_part, vec![0xAAu8; 4096]).unwrap();

        let client = build_http_client().unwrap();
        let url = format!("http://{addr}/pack.zip");
        download_file_verified_cancellable(&client, &url, &dest, None, None, None, None)
            .await
            .expect("416 should discard stale .part and download cleanly");

        srv.await.unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), payload);
        let _ = std::fs::remove_dir_all(tmp);
    }
}
