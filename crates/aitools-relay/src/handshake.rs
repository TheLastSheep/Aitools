//! Noise `XXpsk3` pairing and `IK` reconnect handshakes (`SPEC-018-R5.3`).

use std::io::{ErrorKind, Read, Write};

use snow::{Builder, HandshakeState};

use crate::counters::RelayCounters;
use crate::error::{noise, RelayError, Result};
use crate::framing::{read_frame, write_frame, MAX_FRAME};
use crate::keys::StaticKeypair;
use crate::message::RelayMessage;
use crate::pairing::{pairing_psk, PairingAuthority, PairingPayload};
use crate::pins::{validate_label, PinStore, PinnedDevice};
use crate::session::RelaySession;

const MODE_PAIR: u8 = 1;
const MODE_RECONNECT: u8 = 2;
const PAIR_PARAMS: &str = "Noise_XXpsk3_25519_ChaChaPoly_SHA256";
const RECONNECT_PARAMS: &str = "Noise_IK_25519_ChaChaPoly_SHA256";
const PAIR_ACK_ID: &str = "pair";

fn prologue(mode: u8) -> [u8; 17] {
    let mut p = [0_u8; 17];
    p[..16].copy_from_slice(b"aitools-relay/v1");
    p[16] = mode;
    p
}

fn builder(params: &str) -> Result<Builder<'static>> {
    Ok(Builder::new(params.parse().map_err(noise)?))
}

fn write_hs<S: Write>(stream: &mut S, hs: &mut HandshakeState, payload: &[u8]) -> Result<()> {
    let mut buf = vec![0_u8; MAX_FRAME];
    let n = hs.write_message(payload, &mut buf).map_err(noise)?;
    write_frame(stream, &buf[..n])
}

fn read_hs<S: Read>(stream: &mut S, hs: &mut HandshakeState) -> Result<Vec<u8>> {
    let frame = read_frame(stream)?;
    let mut buf = vec![0_u8; MAX_FRAME];
    let n = hs.read_message(&frame, &mut buf).map_err(noise)?;
    buf.truncate(n);
    Ok(buf)
}

fn remote_key(hs: &HandshakeState) -> Result<[u8; 32]> {
    hs.get_remote_static()
        .and_then(|k| <[u8; 32]>::try_from(k).ok())
        .ok_or_else(|| RelayError::Noise("missing remote static key".into()))
}

/// Phone side of first pairing: `Noise_XXpsk3` with the PSK derived from the QR token.
///
/// Aborts unless the desktop's static key equals the QR key, then waits for the desktop's
/// pairing `ack`. The caller pins `qr.desktop_pk`, host and port after success.
///
/// # Errors
///
/// [`RelayError::Invalid`] (`label`), [`RelayError::DesktopKeyMismatch`],
/// [`RelayError::Noise`], [`RelayError::Rejected`], [`RelayError::Closed`] (the desktop closes
/// on a wrong or expired token), [`RelayError::Io`].
pub fn pair_as_phone<S: Read + Write>(
    mut stream: S,
    keypair: &StaticKeypair,
    qr: &PairingPayload,
    label: &str,
) -> Result<RelaySession<S>> {
    validate_label(label)?;
    let psk = pairing_psk(&qr.token);
    let prologue = prologue(MODE_PAIR);
    let mut hs = builder(PAIR_PARAMS)?
        .local_private_key(keypair.private())
        .and_then(|b| b.psk(3, &psk))
        .and_then(|b| b.prologue(&prologue))
        .and_then(Builder::build_initiator)
        .map_err(noise)?;
    stream.write_all(&[MODE_PAIR])?;
    write_hs(&mut stream, &mut hs, &[])?;
    read_hs(&mut stream, &mut hs)?;
    if remote_key(&hs)? != qr.desktop_pk {
        return Err(RelayError::DesktopKeyMismatch);
    }
    write_hs(&mut stream, &mut hs, label.as_bytes())?;
    let mut session = RelaySession::new(stream, hs.into_transport_mode().map_err(noise)?);
    match session.recv()? {
        Some(RelayMessage::Ack { id }) if id == PAIR_ACK_ID => Ok(session),
        Some(RelayMessage::Reject { reason, .. }) => Err(RelayError::Rejected(reason)),
        Some(_) => Err(RelayError::Malformed("unexpected pairing reply".into())),
        None => Err(RelayError::Closed),
    }
}

/// Phone side of a reconnect: `Noise_IK` against the pinned desktop key.
///
/// # Errors
///
/// [`RelayError::Noise`], [`RelayError::Closed`] (the desktop closes for an unpinned phone),
/// [`RelayError::Io`].
pub fn reconnect_as_phone<S: Read + Write>(
    mut stream: S,
    keypair: &StaticKeypair,
    desktop_pk: &[u8; 32],
) -> Result<RelaySession<S>> {
    let prologue = prologue(MODE_RECONNECT);
    let mut hs = builder(RECONNECT_PARAMS)?
        .local_private_key(keypair.private())
        .and_then(|b| b.remote_public_key(desktop_pk))
        .and_then(|b| b.prologue(&prologue))
        .and_then(Builder::build_initiator)
        .map_err(noise)?;
    stream.write_all(&[MODE_RECONNECT])?;
    write_hs(&mut stream, &mut hs, &[])?;
    read_hs(&mut stream, &mut hs)?;
    Ok(RelaySession::new(
        stream,
        hs.into_transport_mode().map_err(noise)?,
    ))
}

/// Desktop-side state needed to accept a connection.
pub struct AcceptContext<'a> {
    /// Desktop static keypair (loaded from the OS Keychain by the caller).
    pub keypair: &'a StaticKeypair,
    /// Pinned phones.
    pub pins: &'a dyn PinStore,
    /// Pairing token issuer.
    pub authority: &'a PairingAuthority,
    /// Drop counters.
    pub counters: &'a RelayCounters,
    /// Current time, Unix epoch milliseconds.
    pub now_ms: u64,
}

/// An accepted, authenticated connection.
pub struct Accepted<S> {
    /// Encrypted session.
    pub session: RelaySession<S>,
    /// Authenticated phone static key.
    pub peer: [u8; 32],
    /// Present when this connection was a first pairing.
    pub newly_paired: Option<PinnedDevice>,
}

/// Desktop side: reads the mode byte and runs the pairing or reconnect handshake.
///
/// Callers should set socket read/write timeouts before calling. Failures are counted in
/// `ctx.counters`; the caller drops the stream on error.
///
/// # Errors
///
/// [`RelayError::UnknownMode`], [`RelayError::TokenExpired`], [`RelayError::Unpaired`],
/// [`RelayError::Noise`], [`RelayError::Invalid`] (`label`), [`RelayError::Store`],
/// [`RelayError::Closed`], [`RelayError::Io`].
pub fn accept<S: Read + Write>(stream: S, ctx: &AcceptContext<'_>) -> Result<Accepted<S>> {
    let result = accept_inner(stream, ctx);
    if let Err(e) = &result {
        ctx.counters.record_error(e);
    }
    result
}

fn accept_inner<S: Read + Write>(mut stream: S, ctx: &AcceptContext<'_>) -> Result<Accepted<S>> {
    let mut mode = [0_u8; 1];
    stream.read_exact(&mut mode).map_err(|e| {
        if e.kind() == ErrorKind::UnexpectedEof {
            RelayError::Closed
        } else {
            e.into()
        }
    })?;
    match mode[0] {
        MODE_PAIR => accept_pair(stream, ctx),
        MODE_RECONNECT => accept_reconnect(stream, ctx),
        other => Err(RelayError::UnknownMode(other)),
    }
}

fn accept_pair<S: Read + Write>(mut stream: S, ctx: &AcceptContext<'_>) -> Result<Accepted<S>> {
    let token = ctx.authority.current(ctx.now_ms)?;
    let psk = pairing_psk(&token);
    let prologue = prologue(MODE_PAIR);
    let mut hs = builder(PAIR_PARAMS)?
        .local_private_key(ctx.keypair.private())
        .and_then(|b| b.psk(3, &psk))
        .and_then(|b| b.prologue(&prologue))
        .and_then(Builder::build_responder)
        .map_err(noise)?;
    read_hs(&mut stream, &mut hs)?;
    write_hs(&mut stream, &mut hs, &[])?;
    let label = String::from_utf8(read_hs(&mut stream, &mut hs)?)
        .map_err(|_| RelayError::Invalid("label"))?;
    validate_label(&label)?;
    let peer = remote_key(&hs)?;
    ctx.authority.consume(&token, ctx.now_ms)?;
    let device = PinnedDevice {
        public_key: peer,
        label,
        paired_at_ms: ctx.now_ms,
    };
    ctx.pins.pin(device.clone())?;
    let mut session = RelaySession::new(stream, hs.into_transport_mode().map_err(noise)?);
    session.send(&RelayMessage::Ack {
        id: PAIR_ACK_ID.into(),
    })?;
    Ok(Accepted {
        session,
        peer,
        newly_paired: Some(device),
    })
}

fn accept_reconnect<S: Read + Write>(
    mut stream: S,
    ctx: &AcceptContext<'_>,
) -> Result<Accepted<S>> {
    let prologue = prologue(MODE_RECONNECT);
    let mut hs = builder(RECONNECT_PARAMS)?
        .local_private_key(ctx.keypair.private())
        .and_then(|b| b.prologue(&prologue))
        .and_then(Builder::build_responder)
        .map_err(noise)?;
    read_hs(&mut stream, &mut hs)?;
    let peer = remote_key(&hs)?;
    if !ctx.pins.is_pinned(&peer)? {
        return Err(RelayError::Unpaired);
    }
    write_hs(&mut stream, &mut hs, &[])?;
    Ok(Accepted {
        session: RelaySession::new(stream, hs.into_transport_mode().map_err(noise)?),
        peer,
        newly_paired: None,
    })
}
