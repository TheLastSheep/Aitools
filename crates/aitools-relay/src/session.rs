//! Encrypted message session over Noise transport frames (`SPEC-018-R5.4`).

use std::io::{Read, Write};

use crate::error::{noise, RelayError, Result};
use crate::framing::{read_frame, read_frame_or_eof, write_frame, MAX_FRAME};
use crate::message::RelayMessage;

/// Largest plaintext per Noise transport frame (65 535 − 16-byte tag).
pub const MAX_PLAINTEXT_CHUNK: usize = MAX_FRAME - 16;
/// Largest application message (JSON) in bytes.
pub const MAX_MESSAGE_BYTES: usize = 14 * 1024 * 1024;

/// An authenticated, encrypted relay session.
///
/// Replay and reordering are rejected because Noise transport nonces are implicit counters:
/// any such frame fails AEAD and yields [`RelayError::Aead`].
pub struct RelaySession<S> {
    stream: S,
    transport: snow::TransportState,
}

impl<S: Read + Write> RelaySession<S> {
    pub(crate) fn new(stream: S, transport: snow::TransportState) -> Self {
        Self { stream, transport }
    }

    /// The authenticated peer static public key.
    #[must_use]
    pub fn remote_static(&self) -> Option<[u8; 32]> {
        self.transport
            .get_remote_static()
            .and_then(|k| <[u8; 32]>::try_from(k).ok())
    }

    /// Encrypts and sends one message.
    ///
    /// # Errors
    ///
    /// Returns [`RelayError::Oversized`] over [`MAX_MESSAGE_BYTES`], [`RelayError::Noise`] on
    /// encryption failure, or [`RelayError::Io`].
    pub fn send(&mut self, msg: &RelayMessage) -> Result<()> {
        let body = serde_json::to_vec(msg).map_err(|e| RelayError::Malformed(e.to_string()))?;
        if body.len() > MAX_MESSAGE_BYTES {
            return Err(RelayError::Oversized(body.len()));
        }
        let total = u32::try_from(body.len()).map_err(|_| RelayError::Oversized(body.len()))?;
        let mut plain = Vec::with_capacity(4 + body.len());
        plain.extend_from_slice(&total.to_be_bytes());
        plain.extend_from_slice(&body);
        let mut out = vec![0_u8; MAX_FRAME];
        for chunk in plain.chunks(MAX_PLAINTEXT_CHUNK) {
            let n = self
                .transport
                .write_message(chunk, &mut out)
                .map_err(noise)?;
            write_frame(&mut self.stream, &out[..n])?;
        }
        Ok(())
    }

    /// Receives one message; `Ok(None)` on a clean close between messages.
    ///
    /// # Errors
    ///
    /// [`RelayError::Aead`] (tamper/replay; close), [`RelayError::Oversized`] (declared length
    /// over the limit, rejected before allocation; close), [`RelayError::Malformed`] (bad length
    /// header or JSON; the message is dropped and the session may continue),
    /// [`RelayError::Closed`] / [`RelayError::Io`].
    pub fn recv(&mut self) -> Result<Option<RelayMessage>> {
        let Some(first) = read_frame_or_eof(&mut self.stream)? else {
            return Ok(None);
        };
        let mut buf = vec![0_u8; MAX_FRAME];
        let n = self.decrypt(&first, &mut buf)?;
        let Some(header) = buf.get(..4).filter(|_| n >= 4) else {
            return Err(RelayError::Malformed("short length header".into()));
        };
        let total = u32::from_be_bytes([header[0], header[1], header[2], header[3]]) as usize;
        if total > MAX_MESSAGE_BYTES {
            return Err(RelayError::Oversized(total));
        }
        let mut body = Vec::with_capacity(total);
        body.extend_from_slice(&buf[4..n]);
        while body.len() < total {
            let frame = read_frame(&mut self.stream)?;
            let n = self.decrypt(&frame, &mut buf)?;
            body.extend_from_slice(&buf[..n]);
        }
        if body.len() != total {
            return Err(RelayError::Malformed("length mismatch".into()));
        }
        serde_json::from_slice(&body)
            .map(Some)
            .map_err(|e| RelayError::Malformed(e.to_string()))
    }

    fn decrypt(&mut self, frame: &[u8], buf: &mut [u8]) -> Result<usize> {
        self.transport
            .read_message(frame, buf)
            .map_err(|_| RelayError::Aead)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::io;

    use super::*;
    use crate::message::{ItemKind, RelayItem};

    #[derive(Default)]
    struct Pipe(VecDeque<u8>);

    impl Read for Pipe {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.0.read(buf)
        }
    }

    impl Write for Pipe {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0.extend(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    fn transports() -> Result<(snow::TransportState, snow::TransportState)> {
        let params: snow::params::NoiseParams =
            "Noise_NN_25519_ChaChaPoly_SHA256".parse().map_err(noise)?;
        let mut a = snow::Builder::new(params.clone())
            .build_initiator()
            .map_err(noise)?;
        let mut b = snow::Builder::new(params)
            .build_responder()
            .map_err(noise)?;
        let (mut m, mut p) = (vec![0_u8; MAX_FRAME], vec![0_u8; MAX_FRAME]);
        let n = a.write_message(&[], &mut m).map_err(noise)?;
        b.read_message(&m[..n], &mut p).map_err(noise)?;
        let n = b.write_message(&[], &mut m).map_err(noise)?;
        a.read_message(&m[..n], &mut p).map_err(noise)?;
        Ok((
            a.into_transport_mode().map_err(noise)?,
            b.into_transport_mode().map_err(noise)?,
        ))
    }

    fn big_item() -> RelayMessage {
        let text = "界".repeat(60_000);
        RelayMessage::Item(RelayItem::text(
            "big".into(),
            ItemKind::Text,
            text,
            "app.tbox.ocr".into(),
            1,
        ))
    }

    #[test]
    fn spec_018_r5_multi_frame_round_trip_and_replay_is_rejected() -> Result<()> {
        let (a, b) = transports()?;
        let mut tx = RelaySession::new(Pipe::default(), a);
        let msg = big_item();
        tx.send(&msg)?;
        let wire: Vec<u8> = tx.stream.0.iter().copied().collect();
        assert!(wire.len() > 2 * MAX_FRAME, "spans several frames");
        let mut rx = RelaySession::new(Pipe(wire.clone().into()), b);
        assert_eq!(rx.recv()?, Some(msg));
        assert_eq!(rx.recv()?, None, "clean close");
        rx.stream = Pipe(wire.into());
        assert!(
            matches!(rx.recv(), Err(RelayError::Aead)),
            "replayed frames fail AEAD"
        );
        Ok(())
    }

    #[test]
    fn spec_018_r5_tampered_frame_fails_and_oversized_length_is_rejected_before_alloc() -> Result<()>
    {
        let (a, b) = transports()?;
        let mut tx = RelaySession::new(Pipe::default(), a);
        tx.send(&RelayMessage::Ack { id: "x".into() })?;
        let mut wire: Vec<u8> = tx.stream.0.iter().copied().collect();
        let last = wire.len() - 1;
        wire[last] ^= 1;
        let mut rx = RelaySession::new(Pipe(wire.into()), b);
        assert!(matches!(rx.recv(), Err(RelayError::Aead)));

        let (mut a, b) = transports()?;
        let mut out = vec![0_u8; MAX_FRAME];
        let header = u32::try_from(MAX_MESSAGE_BYTES + 1)
            .unwrap_or(u32::MAX)
            .to_be_bytes();
        let n = a.write_message(&header, &mut out).map_err(noise)?;
        let mut pipe = Pipe::default();
        crate::framing::write_frame(&mut pipe, &out[..n])?;
        let mut rx = RelaySession::new(pipe, b);
        assert!(matches!(rx.recv(), Err(RelayError::Oversized(n)) if n == MAX_MESSAGE_BYTES + 1));
        Ok(())
    }
}
