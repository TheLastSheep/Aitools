//! 2-byte big-endian length framing for Noise messages (`SPEC-018-R5.3`).

use std::io::{ErrorKind, Read, Write};

use crate::error::{RelayError, Result};

/// Largest Noise message (handshake or transport) in bytes.
pub(crate) const MAX_FRAME: usize = u16::MAX as usize;

pub(crate) fn write_frame<W: Write>(w: &mut W, body: &[u8]) -> Result<()> {
    let len = u16::try_from(body.len()).map_err(|_| RelayError::Oversized(body.len()))?;
    let mut buf = Vec::with_capacity(2 + body.len());
    buf.extend_from_slice(&len.to_be_bytes());
    buf.extend_from_slice(body);
    w.write_all(&buf)?;
    w.flush()?;
    Ok(())
}

pub(crate) fn read_frame<R: Read>(r: &mut R) -> Result<Vec<u8>> {
    read_frame_or_eof(r)?.ok_or(RelayError::Closed)
}

/// Reads one frame; `Ok(None)` only on a clean EOF before the first length byte.
pub(crate) fn read_frame_or_eof<R: Read>(r: &mut R) -> Result<Option<Vec<u8>>> {
    let mut len = [0_u8; 2];
    let mut got = 0;
    while got < len.len() {
        match r.read(&mut len[got..]) {
            Ok(0) if got == 0 => return Ok(None),
            Ok(0) => return Err(RelayError::Closed),
            Ok(n) => got += n,
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) => return Err(e.into()),
        }
    }
    let mut body = vec![0_u8; usize::from(u16::from_be_bytes(len))];
    r.read_exact(&mut body).map_err(|e| {
        if e.kind() == ErrorKind::UnexpectedEof {
            RelayError::Closed
        } else {
            e.into()
        }
    })?;
    Ok(Some(body))
}
