//! Opt-in, off-main-thread barriers for the real shortcut-continuity diagnostic.

use std::{
    io::{Read, Write},
    os::unix::net::UnixStream,
    path::PathBuf,
    time::Duration,
};

use anyhow::{ensure, Context};

use crate::autonomous_replacement::TransferStage;

pub struct Witness(PathBuf);

impl Witness {
    pub fn from_env() -> anyhow::Result<Option<Self>> {
        let Some(path) = std::env::var_os("AITOOLS_FIXTURE_HANDOFF_SOCKET").map(PathBuf::from)
        else {
            return Ok(None);
        };
        ensure!(
            path.is_absolute(),
            "handoff witness socket must be absolute"
        );
        Ok(Some(Self(path)))
    }

    pub fn observe(&self, stage: TransferStage) -> anyhow::Result<()> {
        let mut peer = UnixStream::connect(&self.0).context("connect to handoff witness")?;
        let timeout = Some(Duration::from_secs(4));
        peer.set_read_timeout(timeout)?;
        peer.set_write_timeout(timeout)?;
        peer.write_all(match stage {
            TransferStage::Prewarmed => b"W",
            TransferStage::Released => b"R",
            TransferStage::Claimed => b"A",
        })?;
        let mut acknowledged = [0];
        peer.read_exact(&mut acknowledged)
            .context("handoff witness did not acknowledge stage")?;
        ensure!(acknowledged == *b"K", "unexpected handoff acknowledgement");
        Ok(())
    }
}
