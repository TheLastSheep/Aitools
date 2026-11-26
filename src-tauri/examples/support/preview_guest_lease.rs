//! Park the HTML worker until exact guest destruction or loss of its owner socket.

use std::{
    io::{self, Read},
    net::Shutdown,
    os::unix::net::UnixStream,
    sync::mpsc,
    thread,
};

use anyhow::{ensure, Context};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum GuestEnd {
    Destroyed,
    OwnerLost,
}

pub(super) fn wait(
    mut lease: UnixStream,
    events: &mpsc::Receiver<GuestEnd>,
    signal: mpsc::SyncSender<GuestEnd>,
) -> anyhow::Result<()> {
    let listener = lease.try_clone()?;
    thread::scope(|scope| {
        thread::Builder::new()
            .name("preview-owner-lease".into())
            .spawn_scoped(scope, move || {
                // EOF, an I/O error, or unexpected data after Window all end
                // the lease. Never interpret bytes here as guest commands.
                loop {
                    match lease.read(&mut [0]) {
                        Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                        _ => break,
                    }
                }
                let _ = signal.try_send(GuestEnd::OwnerLost);
            })?;
        let end = events.recv();
        // Unblock the scoped reader if destruction won. There are no further
        // inputs; retirement acknowledgements use the still-open write side.
        let _ = listener.shutdown(Shutdown::Read);
        ensure!(
            end.context("guest event channel closed")? == GuestEnd::Destroyed,
            "native preview owner disconnected while guest was active"
        );
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spec_016_preview_guest_waits_for_destruction_not_a_dwell_timer() -> anyhow::Result<()> {
        use std::io::Write;
        let (guest, mut owner) = UnixStream::pair()?;
        let ack = guest.try_clone()?;
        let (tx, rx) = mpsc::sync_channel(1);
        let (finished, done) = mpsc::sync_channel(1);
        let signal = tx.clone();
        let worker = thread::spawn(move || {
            wait(guest, &rx, signal)?;
            (&ack).write_all(b"retired")?;
            finished.send(())?;
            Ok::<_, anyhow::Error>(())
        });
        assert!(matches!(done.try_recv(), Err(mpsc::TryRecvError::Empty)));
        tx.send(GuestEnd::Destroyed)?;
        done.recv_timeout(std::time::Duration::from_secs(2))?;
        let mut ack = [0; 7];
        owner.read_exact(&mut ack)?;
        assert_eq!(&ack, b"retired");
        worker.join().unwrap()
    }

    #[test]
    fn spec_016_preview_guest_detects_owner_disconnect() -> anyhow::Result<()> {
        let (guest, owner) = UnixStream::pair()?;
        let (tx, rx) = mpsc::sync_channel(1);
        let (finished, done) = mpsc::sync_channel(1);
        let worker = thread::spawn(move || finished.send(wait(guest, &rx, tx)));
        drop(owner);
        assert!(done
            .recv_timeout(std::time::Duration::from_secs(2))?
            .is_err());
        worker.join().unwrap()?;
        Ok(())
    }
}
