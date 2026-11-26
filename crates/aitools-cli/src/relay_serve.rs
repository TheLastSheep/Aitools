//! `aitools relay serve`: reference desktop receiver for the TBox phone relay (`SPEC-018-R5.8`).
//!
//! Binds only private addresses, prints a one-time pairing QR, and reports every new pairing
//! and every mapped [`ContextEnvelope`] as one
//! JSON line. It never acts on relayed content (`SPEC-018-R5.7`). The desktop static key and
//! the pinned phones live in a [`SecretStore`] (the OS Keychain unless `--ephemeral`).

use std::io::Write;
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use aitools_ai::clip_sync::{ClipStore, DesktopRelayHandler};
use aitools_ai::context_fusion::ContextEnvelope;
use aitools_ai::relay_context::RelayInbox;
use aitools_core::StorageEngine;
use aitools_native::secrets::{KeyringSecretStore, MemorySecretStore, SecretStore};
use aitools_relay::{
    accept, bind_private, is_private_bind, serve_session, AcceptContext, ActivityKind, ClipEntry,
    ClipHistory, PairingAuthority, PairingPayload, PinStore, PinnedDevice, RelayCounters,
    RelayError, RelayHandler, RelayItem, StaticKeypair, ValidatedPayload, DEFAULT_CLIP_CAPACITY,
    TOKEN_TTL_MS,
};
use aitools_telemetry::{TelemetryConfig, TelemetryHandle};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use serde_json::{json, Value};

use crate::collab_activity::record_collab_activity;
use crate::{CliError, Result};

/// Keychain service holding the relay desktop key and the pinned phones.
pub const RELAY_KEYCHAIN_SERVICE: &str = "aitools.relay";
const KEY_ACCOUNT: &str = "desktop-static-key";
const PINS_ACCOUNT: &str = "pinned-phones";
const IO_TIMEOUT: Duration = Duration::from_secs(15);

/// Receiver settings independent of where the listener and key store come from.
#[derive(Debug, Clone)]
pub struct RelayServeConfig {
    /// Private host put in the QR instead of the bound one (e.g. `10.0.2.2` for the emulator).
    pub advertise_host: Option<IpAddr>,
    /// Scratchpad directory for relayed images.
    pub scratch_dir: PathBuf,
    /// Stop after this many connections; `None` serves until the process ends.
    pub max_sessions: Option<usize>,
    /// LMDB directory of the `clipboard-history` plugin for opt-in clip sync (`SPEC-018-R11`).
    ///
    /// `None` refuses every `clips` batch. The directory must not be open in another process
    /// (LMDB is owned by one process), so pass it only while the desktop app is not running.
    pub clip_db: Option<PathBuf>,
    /// Telemetry directory for per-session collaboration activity records (`SPEC-018-R2`).
    ///
    /// `None` records nothing. Only a pseudonymous peer tag, the activity kind and a count are
    /// written, never payloads, labels or keys (`SPEC-010`).
    pub activity_log: Option<PathBuf>,
}

/// Item inbox, optionally combined with plugin-backed clip sync.
enum Receiver {
    ItemsOnly(RelayInbox),
    WithClips(DesktopRelayHandler),
}

impl Receiver {
    fn drain_envelopes(&mut self) -> Vec<ContextEnvelope> {
        match self {
            Self::ItemsOnly(inbox) => inbox.drain_envelopes(),
            Self::WithClips(handler) => handler.inbox_mut().drain_envelopes(),
        }
    }
}

impl RelayHandler for Receiver {
    fn on_item(
        &mut self,
        peer: &[u8; 32],
        item: &RelayItem,
        payload: ValidatedPayload,
    ) -> aitools_relay::Result<()> {
        match self {
            Self::ItemsOnly(inbox) => inbox.on_item(peer, item, payload),
            Self::WithClips(handler) => handler.on_item(peer, item, payload),
        }
    }

    fn on_clips(
        &mut self,
        peer: &[u8; 32],
        entries: Vec<ClipEntry>,
    ) -> aitools_relay::Result<Vec<ClipEntry>> {
        match self {
            Self::ItemsOnly(_) => Err(RelayError::Invalid("clip_sync_disabled")),
            Self::WithClips(handler) => handler.on_clips(peer, entries),
        }
    }
}

/// Runs the receiver on `bind`: JSON lines on stdout, the terminal QR on stderr.
///
/// # Errors
///
/// Returns [`CliError::Relay`] if `bind` or the advertised host is not private or the key
/// store fails, and [`CliError::Io`] / [`CliError::Json`] / [`CliError::Qr`] if output fails.
pub fn relay_serve(bind: SocketAddr, ephemeral: bool, config: &RelayServeConfig) -> Result<()> {
    let store: Box<dyn SecretStore> = if ephemeral {
        Box::new(MemorySecretStore::default())
    } else {
        Box::new(KeyringSecretStore::new(RELAY_KEYCHAIN_SERVICE))
    };
    let listener = bind_private(bind)?;
    let mut out = std::io::stdout().lock();
    let mut qr = std::io::stderr().lock();
    serve_relay(listener, store, config, &mut out, &mut qr)
}

/// Serves an already bound private listener (see [`relay_serve`]).
///
/// Connections are handled one at a time (the phone opens one connection per send). Pairing
/// consumes the QR token, so a fresh QR line follows every pairing and every attempt made
/// after the token expired.
///
/// # Errors
///
/// Returns [`CliError::Relay`] for a non-private advertised host or a key store failure, and
/// [`CliError::Io`] / [`CliError::Json`] / [`CliError::Qr`] if output cannot be written.
pub fn serve_relay(
    listener: TcpListener,
    store: Box<dyn SecretStore>,
    config: &RelayServeConfig,
    out: &mut dyn Write,
    qr_out: &mut dyn Write,
) -> Result<()> {
    let local = listener.local_addr()?;
    let host = config.advertise_host.unwrap_or(local.ip());
    for ip in [local.ip(), host] {
        if !is_private_bind(ip) {
            return Err(RelayError::BindNotPrivate(ip).into());
        }
    }
    let keypair = load_or_create_keypair(store.as_ref())?;
    let pins = SecretPinStore::new(store);
    let authority = PairingAuthority::new();
    let counters = RelayCounters::default();
    let activity = config
        .activity_log
        .as_ref()
        .map(|dir| TelemetryHandle::open_standalone(TelemetryConfig::new(dir.clone())))
        .transpose()?;
    let inbox = RelayInbox::new(
        config.scratch_dir.clone(),
        ClipHistory::new(DEFAULT_CLIP_CAPACITY),
    );
    let mut inbox = match &config.clip_db {
        None => Receiver::ItemsOnly(inbox),
        Some(dir) => {
            let storage = StorageEngine::open(dir)
                .map_err(|e| RelayError::Io(std::io::Error::other(e.to_string())))?;
            Receiver::WithClips(DesktopRelayHandler::new(
                inbox,
                ClipStore::new(std::sync::Arc::new(storage)),
            ))
        }
    };
    let advertised = SocketAddr::new(host, local.port());
    announce(&authority, &keypair, advertised, out, qr_out)?;

    let mut handled = 0_usize;
    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        handled += 1;
        if configure(&stream).is_ok() {
            let ctx = AcceptContext {
                keypair: &keypair,
                pins: &pins,
                authority: &authority,
                counters: &counters,
                now_ms: now_ms(),
            };
            match accept(stream, &ctx) {
                Ok(mut accepted) => {
                    if let Some(device) = &accepted.newly_paired {
                        emit(out, &paired_event(device))?;
                        announce(&authority, &keypair, advertised, out, qr_out)?;
                    }
                    let before = activity_counts(&counters);
                    let served =
                        serve_session(&mut accepted.session, &accepted.peer, &mut inbox, &counters);
                    if let Some(log) = &activity {
                        log_activity(log, &accepted.peer, &counters, before)?;
                    }
                    for envelope in inbox.drain_envelopes() {
                        let envelope = serde_json::to_value(&envelope)?;
                        emit(out, &json!({ "event": "envelope", "envelope": envelope }))?;
                    }
                    if let Err(e) = served {
                        emit(
                            out,
                            &json!({ "event": "session_closed", "reason": e.reason() }),
                        )?;
                    }
                }
                Err(e) => {
                    emit(
                        out,
                        &json!({ "event": "connection_refused", "reason": e.reason() }),
                    )?;
                    if matches!(e, RelayError::TokenExpired) {
                        announce(&authority, &keypair, advertised, out, qr_out)?;
                    }
                }
            }
        }
        if config.max_sessions.is_some_and(|max| handled >= max) {
            break;
        }
    }
    Ok(())
}

/// [`PinStore`] persisted as one JSON secret in a [`SecretStore`] (`SPEC-018-R5.3`).
pub struct SecretPinStore {
    store: Box<dyn SecretStore>,
    lock: Mutex<()>,
}

impl SecretPinStore {
    /// Wraps `store`; pins are kept under a fixed account of that store.
    #[must_use]
    pub fn new(store: Box<dyn SecretStore>) -> Self {
        Self {
            store,
            lock: Mutex::new(()),
        }
    }

    fn read(&self) -> aitools_relay::Result<Vec<PinnedDevice>> {
        match self.store.get_secret(PINS_ACCOUNT).map_err(store_error)? {
            None => Ok(Vec::new()),
            Some(raw) => serde_json::from_str(&raw).map_err(store_error),
        }
    }

    fn write(&self, devices: &[PinnedDevice]) -> aitools_relay::Result<()> {
        let raw = serde_json::to_string(devices).map_err(store_error)?;
        self.store
            .set_secret(PINS_ACCOUNT, &raw)
            .map_err(store_error)
    }

    fn locked<T>(
        &self,
        job: impl FnOnce(&Self) -> aitools_relay::Result<T>,
    ) -> aitools_relay::Result<T> {
        let _guard = self.lock.lock().map_err(|_| RelayError::Poisoned)?;
        job(self)
    }
}

impl PinStore for SecretPinStore {
    fn is_pinned(&self, public_key: &[u8; 32]) -> aitools_relay::Result<bool> {
        self.locked(|s| Ok(s.read()?.iter().any(|d| &d.public_key == public_key)))
    }

    fn pin(&self, device: PinnedDevice) -> aitools_relay::Result<()> {
        self.locked(|s| {
            let mut all = s.read()?;
            all.retain(|d| d.public_key != device.public_key);
            all.push(device);
            s.write(&all)
        })
    }

    fn revoke(&self, public_key: &[u8; 32]) -> aitools_relay::Result<bool> {
        self.locked(|s| {
            let mut all = s.read()?;
            let before = all.len();
            all.retain(|d| &d.public_key != public_key);
            if all.len() == before {
                return Ok(false);
            }
            s.write(&all)?;
            Ok(true)
        })
    }

    fn list(&self) -> aitools_relay::Result<Vec<PinnedDevice>> {
        self.locked(Self::read)
    }
}

fn store_error(e: impl std::fmt::Display) -> RelayError {
    RelayError::Store(e.to_string())
}

fn load_or_create_keypair(store: &dyn SecretStore) -> Result<StaticKeypair> {
    if let Some(secret) = store.get_secret(KEY_ACCOUNT).map_err(store_error)? {
        return Ok(StaticKeypair::from_secret(&secret)?);
    }
    let keypair = StaticKeypair::generate()?;
    store
        .set_secret(KEY_ACCOUNT, &keypair.to_secret())
        .map_err(store_error)?;
    Ok(keypair)
}

fn announce(
    authority: &PairingAuthority,
    keypair: &StaticKeypair,
    addr: SocketAddr,
    out: &mut dyn Write,
    qr_out: &mut dyn Write,
) -> Result<()> {
    let token = authority.issue(now_ms())?;
    let text = PairingPayload {
        host: addr.ip(),
        port: addr.port(),
        desktop_pk: keypair.public(),
        token,
    }
    .to_qr_text()?;
    emit(
        out,
        &json!({ "event": "pairing_qr", "qr": text, "expires_in_ms": TOKEN_TTL_MS }),
    )?;
    let code = qrcode::QrCode::new(text.as_bytes()).map_err(|e| CliError::Qr(e.to_string()))?;
    let art = code
        .render::<qrcode::render::unicode::Dense1x2>()
        .quiet_zone(true)
        .build();
    writeln!(
        qr_out,
        "{art}\n用 TBox「全能扫码」扫描以配对（{} 秒内有效，仅可使用一次）",
        TOKEN_TTL_MS / 1000
    )?;
    qr_out.flush()?;
    Ok(())
}

fn paired_event(device: &PinnedDevice) -> Value {
    json!({
        "event": "paired",
        "label": device.label,
        "public_key": URL_SAFE_NO_PAD.encode(device.public_key),
        "paired_at_ms": device.paired_at_ms,
    })
}

fn emit(out: &mut dyn Write, value: &Value) -> Result<()> {
    serde_json::to_writer(&mut *out, value)?;
    out.write_all(b"\n")?;
    out.flush()?;
    Ok(())
}

fn activity_counts(counters: &RelayCounters) -> [u64; ActivityKind::ALL.len()] {
    ActivityKind::ALL.map(|kind| counters.activity(kind))
}

/// Logs the activity `peer` added since `before` and flushes it to disk (`SPEC-018-R2`).
fn log_activity(
    log: &TelemetryHandle,
    peer: &[u8; 32],
    counters: &RelayCounters,
    before: [u64; ActivityKind::ALL.len()],
) -> Result<()> {
    for (kind, before) in ActivityKind::ALL.into_iter().zip(before) {
        let added = counters.activity(kind).saturating_sub(before);
        record_collab_activity(log, peer, kind, added);
    }
    log.flush()?;
    Ok(())
}

fn configure(stream: &TcpStream) -> std::io::Result<()> {
    stream.set_read_timeout(Some(IO_TIMEOUT))?;
    stream.set_write_timeout(Some(IO_TIMEOUT))?;
    stream.set_nodelay(true)
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}
