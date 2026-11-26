//! Bounded pipe records for one trusted, synthetic list fixture; not product IPC.

use std::io::{BufRead, Read, Write};

use anyhow::{ensure, Context};
use serde::{de::DeserializeOwned, Deserialize, Serialize};

const MAX_FRAME: u64 = 1024;
pub const PLUGIN: &str = "aitools-split-list-fixture";
pub const FEATURE: &str = "split-list";
pub const QUERY: &str = "aitools-split-fixture-exact";
pub const FILTER: &str = "fixture-filter";
pub const ROW_TITLE: &str = "SPLIT FILTER fixture-filter";

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    Enter {
        plugin: String,
        feature: String,
        query: String,
    },
    EnterRegex {
        plugin: String,
        feature: String,
        query: String,
    },
    Filter {
        query: String,
    },
    SelectFirst {},
    Shutdown {},
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "event", rename_all = "snake_case", deny_unknown_fields)]
pub enum Event {
    Ready { entries: usize, persisted: bool },
    Entered { title: String },
    Filtered { title: String },
    Selected { message: String, retired: bool },
}

pub fn read<T: DeserializeOwned>(from: &mut impl BufRead) -> anyhow::Result<T> {
    let mut frame = Vec::new();
    from.take(MAX_FRAME + 1).read_until(b'\n', &mut frame)?;
    ensure!(
        frame.len() as u64 <= MAX_FRAME,
        "list fixture frame above limit"
    );
    ensure!(frame.pop() == Some(b'\n'), "incomplete list fixture frame");
    serde_json::from_slice(&frame).context("invalid list fixture frame")
}

pub fn encode_frame<T: Serialize>(message: &T) -> anyhow::Result<Vec<u8>> {
    let frame = serde_json::to_vec(message)?;
    ensure!(
        (frame.len() as u64) < MAX_FRAME,
        "list fixture frame above limit"
    );
    Ok(frame)
}

pub fn write<T: Serialize>(to: &mut impl Write, message: &T) -> anyhow::Result<()> {
    let frame = encode_frame(message)?;
    to.write_all(&frame)?;
    to.write_all(b"\n")?;
    to.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_fixture_pipe_rejects_unframed_oversize_and_unknown_fields() {
        for mut frame in [
            b"".as_slice(),
            b"{\"kind\":\"shutdown\"}",
            b"{\"kind\":\"shutdown\",\"unexpected\":true}\n",
            b"{\"kind\":\"launch_anything\"}\n",
            b"{\"kind\":\"select_first\",\"index\":10}\n",
            &vec![b' '; MAX_FRAME as usize + 1],
        ] {
            assert!(read::<Request>(&mut frame).is_err());
        }
    }

    #[test]
    fn list_fixture_pipe_leaves_the_next_frame_intact() -> anyhow::Result<()> {
        let mut frames = Vec::new();
        write(
            &mut frames,
            &Request::Filter {
                query: FILTER.to_owned(),
            },
        )?;
        write(&mut frames, &Request::Shutdown {})?;
        let mut input = frames.as_slice();
        assert!(
            matches!(read::<Request>(&mut input)?, Request::Filter { query } if query == FILTER)
        );
        assert!(matches!(read::<Request>(&mut input)?, Request::Shutdown {}));
        assert!(input.is_empty());
        Ok(())
    }
}
