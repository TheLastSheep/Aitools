//! Opt-in error telemetry for agent-assisted repair (`SPEC-028`).
//!
//! This module is deliberately separate from the always-on chronological log (`SPEC-010`):
//!
//! - It is **disabled by default**. `AITOOLS_ERROR_TELEMETRY=1` is the explicit opt-in.
//! - Events are written to a local JSONL spool first; upload is an optional [`ErrorSink`].
//! - A missing sink, a full disk or a failed upload never blocks the caller and never loses the
//!   local record.
//! - File paths, user names, host names, clipboard contents and plugin sources are never recorded.
//!   A plugin id is replaced by a salted-free SHA-256 prefix; stacks are reduced to redacted text.
//!
//! The export format is intentionally agent-friendly: events with the same fingerprint are grouped,
//! each group carries the SPEC pointer and affected file/symbol hints, and the package is plain JSON.

use chrono::{DateTime, Duration as ChronoDuration, SecondsFormat, Utc};
use regex::Regex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, SyncSender};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant, SystemTime};
use thiserror::Error;

/// Schema identifier written into every event and export.
pub const ERROR_SCHEMA: &str = "aitools.error.v1";
/// Schema identifier written into an aggregated export package.
pub const ERROR_EXPORT_SCHEMA: &str = "aitools.error-export.v1";
/// Environment variable that turns error telemetry on. Any value other than `1` leaves it off.
pub const ENABLE_ENV: &str = "AITOOLS_ERROR_TELEMETRY";
/// Optional override for the local spool directory.
pub const DIR_ENV: &str = "AITOOLS_ERROR_TELEMETRY_DIR";
/// Build-time commit environment variable, if the release pipeline provides one.
pub const COMMIT_ENV: &str = "AITOOLS_BUILD_COMMIT";

const SPOOL_PREFIX: &str = "errors-";
const SPOOL_SUFFIX: &str = ".jsonl";
const SPOOL_RETENTION_DAYS: i64 = 14;
const MAX_STACK_LINES: usize = 20;
const MAX_TEXT_CHARS: usize = 512;
const RATE_WINDOW: Duration = Duration::from_secs(60);
const MAX_RATE_FINGERPRINTS: usize = 512;
const CURSOR_FILE: &str = "sink-cursor.json";

/// Configuration for the opt-in error spool.
#[derive(Debug, Clone)]
pub struct ErrorTelemetryConfig {
    /// Whether telemetry is enabled. `false` makes [`ErrorTelemetry::open`] fail closed.
    pub enabled: bool,
    /// Local spool directory. Created on first use; never a real plugin directory.
    pub dir: PathBuf,
    /// Maximum bytes in one daily JSONL file.
    pub max_file_bytes: u64,
    /// Maximum bytes across all retained spool files.
    pub max_total_bytes: u64,
    /// Global records accepted in one minute.
    pub max_records_per_minute: u32,
    /// Records accepted per fingerprint in one minute.
    pub max_records_per_fingerprint: u32,
    /// Capture and redact a native backtrace for each accepted event.
    pub capture_stack: bool,
}

impl ErrorTelemetryConfig {
    /// Builds an enabled configuration with conservative defaults.
    #[must_use]
    pub fn enabled(dir: impl Into<PathBuf>) -> Self {
        Self {
            enabled: true,
            dir: dir.into(),
            max_file_bytes: 2 * 1024 * 1024,
            max_total_bytes: 20 * 1024 * 1024,
            max_records_per_minute: 60,
            max_records_per_fingerprint: 5,
            capture_stack: true,
        }
    }

    /// Builds a disabled configuration. No directory is created and no records are accepted.
    #[must_use]
    pub fn disabled(dir: impl Into<PathBuf>) -> Self {
        Self {
            enabled: false,
            dir: dir.into(),
            max_file_bytes: 0,
            max_total_bytes: 0,
            max_records_per_minute: 0,
            max_records_per_fingerprint: 0,
            capture_stack: false,
        }
    }
}

/// One error answer, before hashing, redaction and fingerprinting.
#[derive(Debug, Clone, Default)]
pub struct ErrorReport {
    /// Machine-readable error name, e.g. `capability_unavailable`.
    pub name: Option<String>,
    /// HTTP-style status code.
    pub status: u16,
    /// SPEC pointer carried by the host answer.
    pub spec: Option<String>,
    /// Machine-readable reason, e.g. `unknown_plugin` or `not_implemented`.
    pub reason: Option<String>,
    /// Calling member or sync op, e.g. `system/screenCapture`.
    pub member: String,
    /// Raw plugin id. It is hashed before persistence and never stored.
    pub plugin_id: Option<String>,
    /// Host application version.
    pub app_version: String,
    /// Safe caller surface label (`sync-protocol`, `preload`, `cli`).
    pub surface: String,
    /// Payload size only; payload content is never accepted by this API.
    pub payload_bytes: u64,
}

/// Persisted, redacted error event (`SPEC-028-R2`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ErrorEvent {
    /// Schema identifier.
    pub schema: String,
    /// UTC timestamp with microsecond precision.
    pub ts: String,
    /// Host application version.
    pub app_version: String,
    /// Build commit, or `unknown` when the build did not provide one.
    pub commit: String,
    /// Operating system family.
    pub os: String,
    /// CPU architecture.
    pub arch: String,
    /// Machine-readable error name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// HTTP-style status code.
    pub status: u16,
    /// SPEC pointer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spec: Option<String>,
    /// Machine-readable reason.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Calling member or op.
    pub member: String,
    /// Redacted stack lines; empty when stack capture is disabled.
    pub stack: Vec<String>,
    /// Whether this answer is a structured unimplemented-capability stub.
    pub is_stub: bool,
    /// SHA-256 prefix of the plugin id, never the raw id.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plugin_id_hash: Option<String>,
    /// Safe caller surface label.
    pub surface: String,
    /// Payload size only.
    pub payload_bytes: u64,
    /// Stable grouping key; not a secret.
    pub fingerprint: String,
}

/// Pluggable upload destination. The default is no sink at all.
pub trait ErrorSink: Send + Sync {
    /// Delivers one batch. Returning `Err` keeps the local spool intact for a later retry.
    ///
    /// # Errors
    ///
    /// The implementation should return a short, non-sensitive reason when delivery fails.
    fn deliver(&self, events: &[ErrorEvent]) -> Result<(), String>;
}

/// Default sink: accepts nothing, which leaves every byte in the local spool.
#[derive(Debug, Default)]
pub struct NoopSink;

impl ErrorSink for NoopSink {
    fn deliver(&self, _events: &[ErrorEvent]) -> Result<(), String> {
        Ok(())
    }
}

/// Errors raised by opening the spool, delivering a batch, or reading an export.
#[derive(Debug, Error)]
pub enum ErrorTelemetryError {
    /// The configuration is disabled; callers must not create a spool.
    #[error("error telemetry is disabled")]
    Disabled,
    /// Filesystem failure.
    #[error("error telemetry I/O error: {0}")]
    Io(#[from] io::Error),
    /// JSON failure.
    #[error("error telemetry JSON error: {0}")]
    Json(#[from] serde_json::Error),
    /// The worker thread is gone.
    #[error("error telemetry worker is unavailable")]
    WorkerUnavailable,
    /// A sink rejected a batch.
    #[error("error telemetry sink rejected the batch: {0}")]
    Sink(String),
    /// A time window could not be parsed.
    #[error("invalid error telemetry window: {0}")]
    InvalidWindow(String),
}

/// Aggregated export package consumed by an agent (`SPEC-028-R5`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ErrorExport {
    /// Export schema identifier.
    pub schema: String,
    /// Export time.
    pub generated_at: String,
    /// Window start (inclusive).
    pub since: String,
    /// Window end (exclusive).
    pub until: String,
    /// Number of events in the window.
    pub total_events: usize,
    /// Number of fingerprints.
    pub total_groups: usize,
    /// Malformed spool lines skipped during export.
    pub skipped_lines: usize,
    /// One entry per fingerprint.
    pub groups: Vec<ErrorGroup>,
}

/// One fingerprint with its count, sample stack, contexts and repair hints.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ErrorGroup {
    /// Stable grouping key.
    pub fingerprint: String,
    /// Number of events in the window.
    pub count: usize,
    /// First occurrence.
    pub first_seen: String,
    /// Last occurrence.
    pub last_seen: String,
    /// Versions observed in this group.
    pub app_versions: Vec<String>,
    /// Machine-readable error name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// HTTP-style status code.
    pub status: u16,
    /// SPEC pointer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spec: Option<String>,
    /// Machine-readable reason.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Calling member or op.
    pub member: String,
    /// Whether this group is a structured 501 stub.
    pub is_stub: bool,
    /// Hashed plugin id.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plugin_id_hash: Option<String>,
    /// One redacted stack sample.
    pub stack: Vec<String>,
    /// Minimal repro contexts, aggregated by surface and payload size.
    pub contexts: Vec<ErrorContextSummary>,
    /// SPEC document and file/symbol hints.
    pub spec_reference: SpecReference,
}

/// Minimal, non-sensitive repro context.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ErrorContextSummary {
    /// Safe caller surface label.
    pub surface: String,
    /// Payload size only.
    pub payload_bytes: u64,
    /// Occurrence count for this context.
    pub count: usize,
}

/// Agent repair hints for one SPEC pointer.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SpecReference {
    /// SPEC clause carried by the error.
    pub spec: String,
    /// Repository document for the clause.
    pub document: String,
    /// Likely affected files.
    pub files: Vec<String>,
    /// Likely affected symbols.
    pub symbols: Vec<String>,
    /// Suggested next step.
    pub next_step: String,
}

/// A running, opt-in error spool. Writes are queued and never block the caller.
pub struct ErrorTelemetry {
    config: ErrorTelemetryConfig,
    queue: SyncSender<Command>,
    dropped: Arc<AtomicU64>,
    rate: Mutex<RateState>,
    sink: RwLock<Option<Arc<dyn ErrorSink>>>,
}

enum Command {
    Record(Box<ErrorEvent>),
    Flush(SyncSender<()>),
}

struct RateState {
    window_start: Instant,
    global: u32,
    per_fingerprint: BTreeMap<String, u32>,
}

impl RateState {
    fn new() -> Self {
        Self {
            window_start: Instant::now(),
            global: 0,
            per_fingerprint: BTreeMap::new(),
        }
    }

    fn allow(&mut self, fingerprint: &str, config: &ErrorTelemetryConfig) -> bool {
        if self.window_start.elapsed() >= RATE_WINDOW {
            self.window_start = Instant::now();
            self.global = 0;
            self.per_fingerprint.clear();
        }
        if self.global >= config.max_records_per_minute {
            return false;
        }
        if self.per_fingerprint.len() >= MAX_RATE_FINGERPRINTS {
            self.per_fingerprint.clear();
        }
        let count = self
            .per_fingerprint
            .entry(fingerprint.to_string())
            .or_insert(0);
        if *count >= config.max_records_per_fingerprint {
            return false;
        }
        *count += 1;
        self.global += 1;
        true
    }
}

impl ErrorTelemetry {
    /// Opens the local spool and starts the writer thread.
    ///
    /// # Errors
    ///
    /// Returns [`ErrorTelemetryError::Disabled`] when the configuration is off, or an I/O error
    /// when the spool directory or worker cannot be created.
    pub fn open(config: ErrorTelemetryConfig) -> Result<Arc<Self>, ErrorTelemetryError> {
        if !config.enabled {
            return Err(ErrorTelemetryError::Disabled);
        }
        fs::create_dir_all(&config.dir)?;
        let (queue, commands) = mpsc::sync_channel(256);
        let worker_config = config.clone();
        let dropped = Arc::new(AtomicU64::new(0));
        let worker = std::thread::Builder::new()
            .name("aitools-error-telemetry".into())
            .spawn(move || run_worker(&worker_config, commands))?;
        // Detach: the thread exits when the queue's sender is dropped.
        drop(worker);
        Ok(Arc::new(Self {
            config,
            queue,
            dropped,
            rate: Mutex::new(RateState::new()),
            sink: RwLock::new(None),
        }))
    }

    /// Returns the configuration in use.
    #[must_use]
    pub fn config(&self) -> &ErrorTelemetryConfig {
        &self.config
    }

    /// Records one error. Returns `false` when disabled, rate-limited or the queue is full.
    /// Never blocks the caller and never returns an I/O error.
    pub fn record(&self, report: ErrorReport) -> bool {
        if !self.config.enabled {
            return false;
        }
        let event = event_from_report(&self.config, report);
        let allowed = self
            .rate
            .lock()
            .map(|mut rate| rate.allow(&event.fingerprint, &self.config))
            .unwrap_or(false);
        if !allowed {
            self.dropped.fetch_add(1, Ordering::Relaxed);
            return false;
        }
        match self.queue.try_send(Command::Record(Box::new(event))) {
            Ok(()) => true,
            Err(_) => {
                self.dropped.fetch_add(1, Ordering::Relaxed);
                false
            }
        }
    }

    /// Flushes queued events to disk, bounded so a stuck disk cannot hang a caller.
    ///
    /// # Errors
    ///
    /// Returns [`ErrorTelemetryError::WorkerUnavailable`] if the worker is gone or does not answer
    /// within two seconds.
    pub fn flush(&self) -> Result<(), ErrorTelemetryError> {
        let (reply, result) = mpsc::sync_channel(1);
        self.queue
            .send(Command::Flush(reply))
            .map_err(|_| ErrorTelemetryError::WorkerUnavailable)?;
        result
            .recv_timeout(Duration::from_secs(2))
            .map_err(|_| ErrorTelemetryError::WorkerUnavailable)
    }

    /// Number of records dropped by rate limiting or a full queue.
    #[must_use]
    pub fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }

    /// Installs an optional upload sink. The default remains no sink.
    pub fn set_sink(&self, sink: Arc<dyn ErrorSink>) {
        if let Ok(mut guard) = self.sink.write() {
            *guard = Some(sink);
        }
    }

    /// Removes the sink; local records stay in the spool.
    pub fn clear_sink(&self) {
        if let Ok(mut guard) = self.sink.write() {
            *guard = None;
        }
    }

    /// Delivers unacknowledged spool events to the configured sink.
    ///
    /// The spool is never deleted, so a failed upload can be retried offline. A successful batch
    /// advances a per-file byte cursor so the next call does not resend it.
    ///
    /// # Errors
    ///
    /// Returns [`ErrorTelemetryError::Sink`] when the sink rejects a batch, or an I/O error when
    /// the spool or cursor cannot be read or written.
    pub fn flush_to_sink(&self) -> Result<usize, ErrorTelemetryError> {
        let sink = {
            let guard = self
                .sink
                .read()
                .map_err(|_| ErrorTelemetryError::WorkerUnavailable)?;
            guard.clone()
        };
        let Some(sink) = sink else {
            return Ok(0);
        };
        let cursor_path = self.config.dir.join(CURSOR_FILE);
        let mut cursor = load_cursor(&cursor_path)?;
        let mut delivered = 0usize;
        for path in spool_files(&self.config.dir)? {
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or_default()
                .to_string();
            let len = fs::metadata(&path)?.len();
            let offset = cursor.get(&name).copied().unwrap_or(0).min(len);
            let mut file = File::open(&path)?;
            file.seek(SeekFrom::Start(offset))?;
            let mut events = Vec::new();
            for line in BufReader::new(file).lines() {
                let line = line?;
                if let Ok(event) = serde_json::from_str::<ErrorEvent>(&line) {
                    events.push(event);
                }
            }
            if events.is_empty() {
                cursor.insert(name.clone(), len);
                continue;
            }
            sink.deliver(&events).map_err(ErrorTelemetryError::Sink)?;
            delivered += events.len();
            cursor.insert(name, len);
            save_cursor(&cursor_path, &cursor)?;
        }
        Ok(delivered)
    }
}

/// Reads `AITOOLS_ERROR_TELEMETRY` and opens the spool only when it is exactly `1`.
///
/// `dir` is the application default; `AITOOLS_ERROR_TELEMETRY_DIR` overrides it. Returns `None`
/// when telemetry is off, which is the default.
#[must_use]
pub fn init_from_env(dir: impl Into<PathBuf>) -> Option<Arc<ErrorTelemetry>> {
    let enabled = std::env::var(ENABLE_ENV)
        .map(|value| value.trim() == "1")
        .unwrap_or(false);
    if !enabled {
        return None;
    }
    let requested = std::env::var(DIR_ENV)
        .ok()
        .filter(|value| !value.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| dir.into());
    ErrorTelemetry::open(ErrorTelemetryConfig::enabled(requested)).ok()
}

/// Parses an export window such as `30m`, `24h` or `7d`.
///
/// # Errors
///
/// Returns [`ErrorTelemetryError::InvalidWindow`] for an empty, unitless or overflowing value.
pub fn parse_since(window: &str) -> Result<ChronoDuration, ErrorTelemetryError> {
    let window = window.trim();
    let split = window
        .find(|c: char| !c.is_ascii_digit())
        .ok_or_else(|| ErrorTelemetryError::InvalidWindow(window.to_string()))?;
    let (number, unit) = window.split_at(split);
    let amount: i64 = number
        .parse()
        .map_err(|_| ErrorTelemetryError::InvalidWindow(window.to_string()))?;
    let seconds = match unit {
        "m" => amount.checked_mul(60),
        "h" => amount.checked_mul(60 * 60),
        "d" => amount.checked_mul(24 * 60 * 60),
        _ => None,
    }
    .ok_or_else(|| ErrorTelemetryError::InvalidWindow(window.to_string()))?;
    if seconds <= 0 {
        return Err(ErrorTelemetryError::InvalidWindow(window.to_string()));
    }
    Ok(ChronoDuration::seconds(seconds))
}

/// Reads the spool, filters by `since`, groups by fingerprint and attaches repair hints.
///
/// # Errors
///
/// Returns an I/O error when the spool cannot be read or a window is invalid.
pub fn export_errors(
    dir: impl AsRef<Path>,
    since: ChronoDuration,
) -> Result<ErrorExport, ErrorTelemetryError> {
    if since.num_seconds() < 0 {
        return Err(ErrorTelemetryError::InvalidWindow(
            "negative error telemetry window".to_string(),
        ));
    }
    let now = Utc::now();
    let cutoff = now - since;
    let files = spool_files(dir.as_ref())?;
    let mut events = Vec::new();
    let mut skipped_lines = 0usize;
    for path in files {
        let file = File::open(path)?;
        for line in BufReader::new(file).lines() {
            let line = line?;
            if line.trim().is_empty() {
                continue;
            }
            match serde_json::from_str::<ErrorEvent>(&line) {
                Ok(event) => {
                    let in_window = DateTime::parse_from_rfc3339(&event.ts)
                        .map(|ts| ts.with_timezone(&Utc) >= cutoff)
                        .unwrap_or(false);
                    if in_window {
                        events.push(event);
                    }
                }
                Err(_) => skipped_lines += 1,
            }
        }
    }
    Ok(build_export(events, skipped_lines, cutoff, now))
}

/// Convenience wrapper around [`export_errors`] that accepts a window string such as `24h`.
///
/// # Errors
///
/// Returns a window, I/O or JSON error.
pub fn export_errors_since(
    dir: impl AsRef<Path>,
    window: &str,
) -> Result<ErrorExport, ErrorTelemetryError> {
    export_errors(dir, parse_since(window)?)
}

/// Writes a pretty JSON export package.
///
/// # Errors
///
/// Returns an I/O or JSON error.
pub fn export_errors_to_path(
    dir: impl AsRef<Path>,
    window: &str,
    out: &Path,
) -> Result<ErrorExport, ErrorTelemetryError> {
    let export = export_errors_since(dir, window)?;
    if let Some(parent) = out.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    fs::write(out, serde_json::to_vec_pretty(&export)?)?;
    Ok(export)
}

/// Redacts one text line and caps it at 512 characters.
///
/// Removes URLs, e-mail addresses, Windows and POSIX paths, the current user name and host name.
/// It never receives clipboard content or plugin source from this module.
#[must_use]
pub fn sanitize_text(input: &str) -> String {
    let mut output = input.to_string();
    if let Some(patterns) = redaction_patterns() {
        output = patterns.url.replace_all(&output, "<url>").into_owned();
        output = patterns.email.replace_all(&output, "<email>").into_owned();
        output = patterns
            .windows_path
            .replace_all(&output, "<path>")
            .into_owned();
        output = patterns
            .posix_path
            .replace_all(&output, "<path>")
            .into_owned();
    }
    for token in sensitive_tokens() {
        if token.chars().count() >= 3 {
            output = output.replace(&token, "<redacted>");
        }
    }
    if output.chars().count() > MAX_TEXT_CHARS {
        output = output.chars().take(MAX_TEXT_CHARS).collect();
    }
    output
}

/// Sanitizes a raw stack into at most 20 redacted lines.
#[must_use]
pub fn sanitize_stack(raw: &str) -> Vec<String> {
    raw.lines()
        .map(sanitize_text)
        .filter(|line| !line.trim().is_empty())
        .take(MAX_STACK_LINES)
        .collect()
}

fn event_from_report(config: &ErrorTelemetryConfig, report: ErrorReport) -> ErrorEvent {
    let plugin_id_hash = report
        .plugin_id
        .as_deref()
        .filter(|id| !id.trim().is_empty())
        .map(plugin_hash);
    let stack = if config.capture_stack {
        sanitize_stack(&std::backtrace::Backtrace::force_capture().to_string())
    } else {
        Vec::new()
    };
    let fingerprint = fingerprint(
        report.name.as_deref(),
        report.status,
        report.spec.as_deref(),
        report.reason.as_deref(),
        &report.member,
        plugin_id_hash.as_deref(),
    );
    ErrorEvent {
        schema: ERROR_SCHEMA.to_string(),
        ts: Utc::now().to_rfc3339_opts(SecondsFormat::Micros, true),
        app_version: report.app_version,
        commit: option_env!("AITOOLS_BUILD_COMMIT")
            .or(option_env!("GIT_COMMIT"))
            .unwrap_or("unknown")
            .to_string(),
        os: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        is_stub: report.status == 501 || report.name.as_deref() == Some("capability_unavailable"),
        name: report.name,
        status: report.status,
        spec: report.spec,
        reason: report.reason,
        member: report.member,
        stack,
        plugin_id_hash,
        surface: report.surface,
        payload_bytes: report.payload_bytes,
        fingerprint,
    }
}

fn plugin_hash(plugin_id: &str) -> String {
    hash16("aitools-plugin:v1", &[plugin_id])
}

fn fingerprint(
    name: Option<&str>,
    status: u16,
    spec: Option<&str>,
    reason: Option<&str>,
    member: &str,
    plugin_id_hash: Option<&str>,
) -> String {
    let status = status.to_string();
    hash16(
        "aitools-error:v1",
        &[
            name.unwrap_or_default(),
            &status,
            spec.unwrap_or_default(),
            reason.unwrap_or_default(),
            member,
            plugin_id_hash.unwrap_or_default(),
        ],
    )
}

fn hash16(prefix: &str, parts: &[&str]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(prefix.as_bytes());
    for part in parts {
        hasher.update(b"\0");
        hasher.update(part.as_bytes());
    }
    let digest = hasher.finalize();
    digest[..8]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

struct RedactionPatterns {
    url: Regex,
    email: Regex,
    windows_path: Regex,
    posix_path: Regex,
}

fn redaction_patterns() -> Option<&'static RedactionPatterns> {
    static PATTERNS: OnceLock<Option<RedactionPatterns>> = OnceLock::new();
    PATTERNS
        .get_or_init(|| {
            Some(RedactionPatterns {
                url: Regex::new(r"(?i)\b(?:https?|ftp)://[^\s]+").ok()?,
                email: Regex::new(r"\b[\w.+-]+@[\w.-]+\.[A-Za-z]{2,}\b").ok()?,
                windows_path: Regex::new(r#"\b[A-Za-z]:\\[^\s:()\[\]]+"#).ok()?,
                posix_path: Regex::new(r"/[^\s:()\[\]]+").ok()?,
            })
        })
        .as_ref()
}

fn sensitive_tokens() -> Vec<String> {
    let mut tokens = Vec::new();
    for name in ["USER", "USERNAME", "HOSTNAME", "COMPUTERNAME"] {
        if let Ok(value) = std::env::var(name) {
            let value = value.trim().to_string();
            if !value.is_empty() {
                tokens.push(value);
            }
        }
    }
    tokens
}

fn run_worker(config: &ErrorTelemetryConfig, commands: mpsc::Receiver<Command>) {
    let mut spool = match Spool::open(config) {
        Ok(spool) => spool,
        Err(error) => {
            tracing::warn!(%error, "error telemetry spool could not start");
            return;
        }
    };
    for command in commands {
        match command {
            Command::Record(event) => {
                if let Err(error) = spool.append(&event) {
                    tracing::warn!(%error, "error telemetry record was not persisted");
                }
            }
            Command::Flush(reply) => {
                let _ = spool.flush();
                let _ = reply.send(());
            }
        }
    }
    let _ = spool.flush();
}

struct Spool {
    dir: PathBuf,
    max_file_bytes: u64,
    max_total_bytes: u64,
    day: String,
    file: Option<File>,
    file_bytes: u64,
    writes: u64,
}

impl Spool {
    fn open(config: &ErrorTelemetryConfig) -> Result<Self, ErrorTelemetryError> {
        fs::create_dir_all(&config.dir)?;
        let mut spool = Self {
            dir: config.dir.clone(),
            max_file_bytes: config.max_file_bytes,
            max_total_bytes: config.max_total_bytes,
            day: current_day(),
            file: None,
            file_bytes: 0,
            writes: 0,
        };
        spool.prune();
        let day = spool.day.clone();
        spool.open_day(&day)?;
        Ok(spool)
    }

    fn append(&mut self, event: &ErrorEvent) -> Result<(), ErrorTelemetryError> {
        let day = current_day();
        if day != self.day || self.file.is_none() {
            self.open_day(&day)?;
        }
        let mut line = serde_json::to_string(event)?;
        line.push('\n');
        let bytes = line.as_bytes();
        if self.file_bytes.saturating_add(bytes.len() as u64) > self.max_file_bytes {
            return Err(ErrorTelemetryError::Io(io::Error::other(
                "error telemetry daily file is full",
            )));
        }
        if let Some(file) = self.file.as_mut() {
            file.write_all(bytes)?;
            file.flush()?;
            self.file_bytes += bytes.len() as u64;
        }
        self.writes += 1;
        if self.writes.is_multiple_of(128) {
            self.prune();
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<(), ErrorTelemetryError> {
        if let Some(file) = self.file.as_mut() {
            file.flush()?;
        }
        Ok(())
    }

    fn open_day(&mut self, day: &str) -> Result<(), ErrorTelemetryError> {
        let path = self.dir.join(format!("{SPOOL_PREFIX}{day}{SPOOL_SUFFIX}"));
        let file = OpenOptions::new().create(true).append(true).open(&path)?;
        self.file_bytes = file.metadata()?.len();
        self.file = Some(file);
        self.day = day.to_string();
        Ok(())
    }

    fn prune(&self) {
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return;
        };
        let cutoff = SystemTime::now()
            .checked_sub(Duration::from_secs(
                (SPOOL_RETENTION_DAYS * 24 * 60 * 60) as u64,
            ))
            .unwrap_or(SystemTime::UNIX_EPOCH);
        let mut files: Vec<(PathBuf, u64, SystemTime)> = entries
            .flatten()
            .filter_map(|entry| {
                let path = entry.path();
                let name = path.file_name()?.to_str()?;
                if !name.starts_with(SPOOL_PREFIX) || !name.ends_with(SPOOL_SUFFIX) {
                    return None;
                }
                let metadata = entry.metadata().ok()?;
                let modified = metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH);
                Some((path, metadata.len(), modified))
            })
            .collect();
        files.sort_by_key(|(_, _, modified)| *modified);
        let mut total = files.iter().map(|(_, size, _)| *size).sum::<u64>();
        for (path, size, modified) in files {
            if total <= self.max_total_bytes && modified >= cutoff {
                continue;
            }
            if path.file_name().and_then(|name| name.to_str())
                == Some(format!("{SPOOL_PREFIX}{}{SPOOL_SUFFIX}", self.day).as_str())
            {
                continue;
            }
            if fs::remove_file(&path).is_ok() {
                total = total.saturating_sub(size);
            }
        }
    }
}

fn current_day() -> String {
    Utc::now().format("%Y%m%d").to_string()
}

fn spool_files(dir: &Path) -> io::Result<Vec<PathBuf>> {
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let mut files: Vec<PathBuf> = fs::read_dir(dir)?
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let name = path.file_name()?.to_str()?;
            (name.starts_with(SPOOL_PREFIX) && name.ends_with(SPOOL_SUFFIX)).then_some(path)
        })
        .collect();
    files.sort();
    Ok(files)
}

fn load_cursor(path: &Path) -> Result<BTreeMap<String, u64>, ErrorTelemetryError> {
    match fs::read(path) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes).unwrap_or_default()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(BTreeMap::new()),
        Err(error) => Err(error.into()),
    }
}

fn save_cursor(path: &Path, cursor: &BTreeMap<String, u64>) -> Result<(), ErrorTelemetryError> {
    let temporary = path.with_extension("tmp");
    fs::write(&temporary, serde_json::to_vec(cursor)?)?;
    fs::rename(temporary, path)?;
    Ok(())
}

fn build_export(
    events: Vec<ErrorEvent>,
    skipped_lines: usize,
    cutoff: DateTime<Utc>,
    now: DateTime<Utc>,
) -> ErrorExport {
    let mut grouped: BTreeMap<String, Vec<ErrorEvent>> = BTreeMap::new();
    for event in events {
        grouped
            .entry(event.fingerprint.clone())
            .or_default()
            .push(event);
    }
    let mut groups = Vec::with_capacity(grouped.len());
    for (fingerprint, mut events) in grouped {
        events.sort_by(|a, b| a.ts.cmp(&b.ts));
        let first = events.first().cloned().unwrap_or_else(|| ErrorEvent {
            schema: ERROR_SCHEMA.to_string(),
            ts: now.to_rfc3339_opts(SecondsFormat::Micros, true),
            app_version: String::new(),
            commit: "unknown".to_string(),
            os: std::env::consts::OS.to_string(),
            arch: std::env::consts::ARCH.to_string(),
            name: None,
            status: 0,
            spec: None,
            reason: None,
            member: String::new(),
            stack: Vec::new(),
            is_stub: false,
            plugin_id_hash: None,
            surface: String::new(),
            payload_bytes: 0,
            fingerprint: fingerprint.clone(),
        });
        let count = events.len();
        let first_seen = events
            .first()
            .map(|event| event.ts.clone())
            .unwrap_or_default();
        let last_seen = events
            .last()
            .map(|event| event.ts.clone())
            .unwrap_or_default();
        let mut versions = BTreeSet::new();
        let mut contexts: BTreeMap<(String, u64), usize> = BTreeMap::new();
        let mut stack = Vec::new();
        for event in &events {
            versions.insert(event.app_version.clone());
            *contexts
                .entry((event.surface.clone(), event.payload_bytes))
                .or_insert(0) += 1;
            if stack.is_empty() && !event.stack.is_empty() {
                stack = event.stack.clone();
            }
        }
        groups.push(ErrorGroup {
            fingerprint,
            count,
            first_seen,
            last_seen,
            app_versions: versions.into_iter().collect(),
            name: first.name.clone(),
            status: first.status,
            spec: first.spec.clone(),
            reason: first.reason.clone(),
            member: first.member.clone(),
            is_stub: first.is_stub,
            plugin_id_hash: first.plugin_id_hash.clone(),
            stack,
            contexts: contexts
                .into_iter()
                .map(|((surface, payload_bytes), count)| ErrorContextSummary {
                    surface,
                    payload_bytes,
                    count,
                })
                .collect(),
            spec_reference: spec_reference(first.spec.as_deref(), &first.member),
        });
    }
    groups.sort_by(|a, b| {
        b.count
            .cmp(&a.count)
            .then_with(|| b.last_seen.cmp(&a.last_seen))
            .then_with(|| a.fingerprint.cmp(&b.fingerprint))
    });
    let total_events = groups.iter().map(|group| group.count).sum();
    ErrorExport {
        schema: ERROR_EXPORT_SCHEMA.to_string(),
        generated_at: now.to_rfc3339_opts(SecondsFormat::Micros, true),
        since: cutoff.to_rfc3339_opts(SecondsFormat::Micros, true),
        until: now.to_rfc3339_opts(SecondsFormat::Micros, true),
        total_events,
        total_groups: groups.len(),
        skipped_lines,
        groups,
    }
}

/// Returns SPEC document and repair hints for a known clause.
#[must_use]
pub fn spec_reference(spec: Option<&str>, member: &str) -> SpecReference {
    let spec = spec.unwrap_or("SPEC-028-R2").to_string();
    let (document, files, symbols, next_step) = match spec.as_str() {
        "SPEC-015-R6e" => (
            "docs/specs/SPEC-015-ztools-zero-mod-runtime.md",
            vec!["crates/tauri-plugin-aitools/src/session_ops.rs"],
            vec!["exec_window_op", "findInPage"],
            "The host has no find-in-page capability; inspect the window op table and keep the explicit 501.",
        ),
        "SPEC-015-R6h" => (
            "docs/specs/SPEC-015-ztools-zero-mod-runtime.md",
            vec![
                "crates/tauri-plugin-aitools/src/session_ops.rs",
                "crates/tauri-plugin-aitools/src/session.rs",
            ],
            vec!["resolve_native_id", "screenCapture", "simulateKeyboardTap"],
            "Check the recorded non-equivalent member table and the host answer for this op.",
        ),
        "SPEC-016-R4a" => (
            "docs/specs/SPEC-016-desktop-wiring-and-security.md",
            vec![
                "crates/tauri-plugin-aitools/src/session.rs",
                "crates/tauri-plugin-aitools/src/protocols.rs",
            ],
            vec!["check_sync_permission", "SyncOpError::permission_denied"],
            "A permission or caller check failed; inspect the loaded plugin, manifest permissions and caller label.",
        ),
        "SPEC-016-R4b" => (
            "docs/specs/SPEC-016-desktop-wiring-and-security.md",
            vec![
                "crates/tauri-plugin-aitools/src/session.rs",
                "crates/aitools-js-bridge/src/shim.rs",
            ],
            vec!["capability_unavailable", "UNAVAILABLE_CAPABILITIES"],
            "This is a structured unimplemented-capability answer; follow nextStep in the host message.",
        ),
        "SPEC-019-R2" | "SPEC-019-R3" => (
            "docs/specs/SPEC-019-input-injection-paste-and-drag.md",
            vec![
                "crates/tauri-plugin-aitools/src/session_ops.rs",
                "crates/aitools-js-bridge/src/shim.rs",
            ],
            vec!["hideMainWindowTypeString", "simulateKeyboardTap"],
            "Input injection requires macOS Accessibility; do not add a clipboard or fake-success fallback.",
        ),
        "SPEC-020-R2" => (
            "docs/specs/SPEC-020-scheduled-tasks.md",
            vec!["crates/aitools-js-bridge/src/shim.rs"],
            vec!["onScheduleTrigger", "getSchedules"],
            "No scheduler exists; keep the 501 stub and never return an empty list.",
        ),
        "SPEC-021-R2" => (
            "docs/specs/SPEC-021-per-command-hotkeys.md",
            vec!["crates/aitools-js-bridge/src/shim.rs"],
            vec!["redirectHotKeySetting", "getCmdHotKey"],
            "No hotkey editor exists; keep the 501 stub and never return null.",
        ),
        "SPEC-022-R2" => (
            "docs/specs/SPEC-022-trash-and-recycle-bin.md",
            vec!["crates/tauri-plugin-aitools/src/session_ops.rs"],
            vec!["shellTrashItem"],
            "The filesystem-move degradation is rejected; wait for NSFileManager.trashItem.",
        ),
        "SPEC-023-R3" => (
            "docs/specs/SPEC-023-screen-capture-and-color-pick.md",
            vec!["crates/tauri-plugin-aitools/src/session_ops.rs"],
            vec!["screenCapture", "captureDisplay", "screenColorPick"],
            "Screen capture needs ScreenCaptureKit and TCC; do not return clipboard images.",
        ),
        "SPEC-024-R2" => (
            "docs/specs/SPEC-024-plugin-data-and-temp-directories.md",
            vec!["crates/aitools-js-bridge/src/shim.rs"],
            vec!["getPluginLocalDataPath", "getPluginTempPath"],
            "The data/temp layout contract is not defined; keep the 501 stub.",
        ),
        "SPEC-025-R2" => (
            "docs/specs/SPEC-025-custom-browser-window-and-parent-messaging.md",
            vec!["crates/aitools-js-bridge/src/shim.rs"],
            vec!["createBrowserWindow", "sendToParent"],
            "Multi-window label binding is undecided; keep the 501 stub.",
        ),
        "SPEC-026-R2" => (
            "docs/specs/SPEC-026-media-processing.md",
            vec!["crates/aitools-js-bridge/src/shim.rs"],
            vec!["sharp", "runFFmpeg"],
            "Media processing needs a bounded native pipeline; keep the 501 stub.",
        ),
        "SPEC-027-R2" | "SPEC-027-R3" => (
            "docs/specs/SPEC-027-ubrowser-management-and-automation.md",
            vec!["crates/aitools-js-bridge/src/shim.rs"],
            vec!["ubrowser", "createUBrowserStub"],
            "uBrowser is a documented non-goal; do not add a fake chain object.",
        ),
        _ => (
            "docs/specs/SPEC-028-error-telemetry.md",
            vec![
                "crates/aitools-telemetry/src/errors.rs",
                "crates/aitools-js-bridge/src/shim.rs",
            ],
            vec!["ErrorTelemetry::record", "export_errors"],
            "Inspect the SPEC pointer and the recorded member; the export keeps raw payloads out.",
        ),
    };
    SpecReference {
        spec,
        document: document.to_string(),
        files: files.into_iter().map(str::to_string).collect(),
        symbols: symbols.into_iter().map(str::to_string).collect(),
        next_step: format!("{next_step} Affected member: {member}."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn report(member: &str, spec: &str, status: u16) -> ErrorReport {
        ErrorReport {
            name: Some("capability_unavailable".to_string()),
            status,
            spec: Some(spec.to_string()),
            reason: Some("not_implemented".to_string()),
            member: member.to_string(),
            plugin_id: Some("plugin-secret-name".to_string()),
            app_version: "1.2.3".to_string(),
            surface: "sync-protocol".to_string(),
            payload_bytes: 42,
        }
    }

    #[test]
    fn spec_028_r1_disabled_config_creates_no_spool_and_accepts_nothing() {
        let dir = TempDir::new().unwrap();
        let spool = dir.path().join("errors");
        assert!(matches!(
            ErrorTelemetry::open(ErrorTelemetryConfig::disabled(&spool)),
            Err(ErrorTelemetryError::Disabled)
        ));
        assert!(!spool.exists());

        let enabled = ErrorTelemetry::open(ErrorTelemetryConfig::enabled(&spool)).unwrap();
        assert!(enabled.record(report("system/screenCapture", "SPEC-023-R3", 501)));
        enabled.flush().unwrap();
        assert!(spool.exists());
    }

    #[test]
    fn spec_028_r2_event_has_required_fields_and_stable_redacted_fingerprint() {
        let dir = TempDir::new().unwrap();
        let telemetry = ErrorTelemetry::open(ErrorTelemetryConfig {
            capture_stack: false,
            ..ErrorTelemetryConfig::enabled(dir.path())
        })
        .unwrap();
        assert!(telemetry.record(report("system/screenCapture", "SPEC-023-R3", 501)));
        assert!(telemetry.record(report("system/screenCapture", "SPEC-023-R3", 501)));
        telemetry.flush().unwrap();

        let export = export_errors(dir.path(), ChronoDuration::hours(1)).unwrap();
        assert_eq!(export.schema, ERROR_EXPORT_SCHEMA);
        assert_eq!(export.total_events, 2);
        assert_eq!(export.total_groups, 1);
        let group = &export.groups[0];
        assert_eq!(group.count, 2);
        assert_eq!(group.member, "system/screenCapture");
        assert_eq!(group.spec.as_deref(), Some("SPEC-023-R3"));
        assert!(group.is_stub);
        assert_eq!(group.status, 501);
        assert_eq!(group.spec_reference.spec, "SPEC-023-R3");
        assert_eq!(group.app_versions, vec!["1.2.3".to_string()]);
        let hash = group.plugin_id_hash.as_deref().expect("plugin hash");
        assert_eq!(hash.len(), 16);
        assert!(hash.chars().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(hash, "plugin-secret-name");
        assert!(!serde_json::to_string(&export)
            .unwrap()
            .contains("plugin-secret-name"));
        assert_eq!(group.contexts[0].surface, "sync-protocol");
        assert_eq!(group.contexts[0].payload_bytes, 42);
    }

    #[test]
    fn spec_028_r3_redaction_removes_paths_users_hosts_urls_and_email() {
        let raw = "/Users/alice/project/src/main.rs:42 at C:\\Users\\bob\\app\\lib.rs \
                   https://example.com/a/b alice@example.com";
        let clean = sanitize_text(raw);
        assert!(clean.contains("<path>"), "{clean}");
        assert!(clean.contains("<url>"), "{clean}");
        assert!(clean.contains("<email>"), "{clean}");
        assert!(!clean.contains("/Users/alice"), "{clean}");
        assert!(!clean.contains("C:\\\\Users\\\\bob"), "{clean}");
        assert!(!clean.contains("example.com"), "{clean}");

        // Clipboard content and plugin source have no field on `ErrorReport`: only a byte count
        // crosses the API, so there is nothing to serialize even if a caller tries.
        assert_eq!(
            report("system/screenCapture", "SPEC-023-R3", 501).payload_bytes,
            42
        );

        let stack = sanitize_stack(raw);
        assert_eq!(stack.len(), 1);
        assert!(stack[0].chars().count() <= MAX_TEXT_CHARS);
    }

    #[test]
    fn spec_028_r4_rate_limit_and_size_cap_keep_the_spool_bounded() {
        let dir = TempDir::new().unwrap();
        let config = ErrorTelemetryConfig {
            max_records_per_minute: 2,
            max_records_per_fingerprint: 1,
            capture_stack: false,
            ..ErrorTelemetryConfig::enabled(dir.path())
        };
        let telemetry = ErrorTelemetry::open(config).unwrap();
        for _ in 0..10 {
            telemetry.record(report("system/screenCapture", "SPEC-023-R3", 501));
        }
        telemetry.flush().unwrap();
        let export = export_errors(dir.path(), ChronoDuration::hours(1)).unwrap();
        assert_eq!(export.total_events, 1);
        assert!(telemetry.dropped() >= 9);
    }

    #[test]
    fn spec_028_r4_daily_file_size_cap_drops_overflow_instead_of_growing() {
        let dir = TempDir::new().unwrap();
        let config = ErrorTelemetryConfig {
            max_file_bytes: 700,
            max_records_per_minute: 100,
            max_records_per_fingerprint: 100,
            capture_stack: false,
            ..ErrorTelemetryConfig::enabled(dir.path())
        };
        let telemetry = ErrorTelemetry::open(config).unwrap();
        for index in 0..20 {
            telemetry.record(report(
                &format!("system/member-{index}"),
                "SPEC-023-R3",
                501,
            ));
        }
        telemetry.flush().unwrap();
        let files = spool_files(dir.path()).unwrap();
        assert_eq!(files.len(), 1);
        assert!(fs::metadata(&files[0]).unwrap().len() <= 700);
        let export = export_errors(dir.path(), ChronoDuration::hours(1)).unwrap();
        assert!(export.total_events >= 1);
        assert!(export.total_events < 20);
    }

    #[test]
    fn spec_028_r5_sink_is_optional_and_failure_keeps_the_offline_spool() {
        #[derive(Default)]
        struct Failing;
        impl ErrorSink for Failing {
            fn deliver(&self, _events: &[ErrorEvent]) -> Result<(), String> {
                Err("offline".to_string())
            }
        }
        struct Counting(Arc<AtomicU64>);
        impl ErrorSink for Counting {
            fn deliver(&self, events: &[ErrorEvent]) -> Result<(), String> {
                self.0.fetch_add(events.len() as u64, Ordering::Relaxed);
                Ok(())
            }
        }

        let dir = TempDir::new().unwrap();
        let telemetry = ErrorTelemetry::open(ErrorTelemetryConfig {
            capture_stack: false,
            ..ErrorTelemetryConfig::enabled(dir.path())
        })
        .unwrap();
        assert_eq!(telemetry.flush_to_sink().unwrap(), 0);
        assert!(telemetry.record(report("system/screenCapture", "SPEC-023-R3", 501)));
        telemetry.flush().unwrap();

        telemetry.set_sink(Arc::new(Failing));
        assert!(matches!(
            telemetry.flush_to_sink(),
            Err(ErrorTelemetryError::Sink(_))
        ));
        let before = export_errors(dir.path(), ChronoDuration::hours(1)).unwrap();
        assert_eq!(before.total_events, 1);

        let delivered = Arc::new(AtomicU64::new(0));
        telemetry.set_sink(Arc::new(Counting(Arc::clone(&delivered))));
        assert_eq!(telemetry.flush_to_sink().unwrap(), 1);
        assert_eq!(delivered.load(Ordering::Relaxed), 1);
        // The cursor prevents a duplicate delivery, while the spool remains exported offline.
        assert_eq!(telemetry.flush_to_sink().unwrap(), 0);
        assert_eq!(delivered.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn spec_028_r6_export_groups_by_fingerprint_with_repair_hints() {
        let dir = TempDir::new().unwrap();
        let telemetry = ErrorTelemetry::open(ErrorTelemetryConfig {
            capture_stack: false,
            ..ErrorTelemetryConfig::enabled(dir.path())
        })
        .unwrap();
        telemetry.record(report("system/screenCapture", "SPEC-023-R3", 501));
        telemetry.record(ErrorReport {
            name: Some("permission_denied".to_string()),
            status: 403,
            spec: Some("SPEC-016-R4a".to_string()),
            reason: Some("unknown_plugin".to_string()),
            member: "db/get".to_string(),
            plugin_id: Some("missing".to_string()),
            app_version: "1.2.3".to_string(),
            surface: "sync-protocol".to_string(),
            payload_bytes: 2,
        });
        telemetry.flush().unwrap();

        let export = export_errors_since(dir.path(), "1h").unwrap();
        assert_eq!(export.total_events, 2);
        assert_eq!(export.total_groups, 2);
        let capture = export
            .groups
            .iter()
            .find(|group| group.member == "system/screenCapture")
            .unwrap();
        assert_eq!(
            capture.spec_reference.document,
            "docs/specs/SPEC-023-screen-capture-and-color-pick.md"
        );
        assert!(capture
            .spec_reference
            .files
            .contains(&"crates/tauri-plugin-aitools/src/session_ops.rs".to_string()));
        assert!(capture
            .spec_reference
            .symbols
            .contains(&"screenCapture".to_string()));
        assert!(capture
            .spec_reference
            .next_step
            .contains("system/screenCapture"));
        assert!(!serde_json::to_string(&export).unwrap().contains("/Users/"));
    }

    #[test]
    fn spec_028_r6_parse_since_accepts_minutes_hours_days_and_rejects_garbage() {
        assert_eq!(parse_since("30m").unwrap(), ChronoDuration::minutes(30));
        assert_eq!(parse_since("24h").unwrap(), ChronoDuration::hours(24));
        assert_eq!(parse_since("7d").unwrap(), ChronoDuration::days(7));
        assert!(parse_since("24").is_err());
        assert!(parse_since("0h").is_err());
        assert!(parse_since("h").is_err());
        assert!(parse_since("-1h").is_err());
    }
}
