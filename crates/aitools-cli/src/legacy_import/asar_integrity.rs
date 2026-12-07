//! Streaming SHA-256 verification for ASAR payloads, without block-sized allocation.
use super::{refusal, Result};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::io::{Read, Write};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Integrity {
    algorithm: String,
    hash: String,
    #[serde(rename = "blockSize")]
    block_size: u64,
    blocks: Vec<String>,
}

fn digest_matches(hash: &str, actual: impl std::fmt::LowerHex) -> bool {
    hash.len() == 64
        && hash.bytes().all(|b| b.is_ascii_hexdigit())
        && hash.eq_ignore_ascii_case(&format!("{actual:x}"))
}

pub(super) fn transfer(
    input: &mut impl Read,
    output: &mut dyn Write,
    size: u64,
    integrity: Option<&Integrity>,
) -> Result<()> {
    if let Some(i) = integrity {
        if i.algorithm != "SHA256" || i.block_size == 0 {
            return Err(refusal("unsupported/malformed ASAR integrity"));
        }
        let blocks = size.div_ceil(i.block_size).max(1);
        // Official 4.1.0 additionally hashes the empty flush block at exact boundaries.
        let extra_empty =
            size > 0 && size.is_multiple_of(i.block_size) && i.blocks.len() as u64 == blocks + 1;
        if i.blocks.len() as u64 != blocks && !extra_empty {
            return Err(refusal("ASAR integrity block count mismatch"));
        }
    }
    let mut whole = Sha256::new();
    let mut block = Sha256::new();
    let mut block_bytes = 0u64;
    let mut block_index = 0;
    let mut remaining = size;
    let mut buffer = [0u8; 64 * 1024];
    while remaining > 0 {
        let capacity = integrity.map_or(buffer.len() as u64, |i| {
            (i.block_size - block_bytes).min(buffer.len() as u64)
        });
        let count = remaining.min(capacity) as usize;
        input.read_exact(&mut buffer[..count])?;
        output.write_all(&buffer[..count])?;
        whole.update(&buffer[..count]);
        block.update(&buffer[..count]);
        remaining -= count as u64;
        block_bytes += count as u64;
        if let Some(i) = integrity {
            if block_bytes == i.block_size {
                if !digest_matches(&i.blocks[block_index], block.finalize_reset()) {
                    return Err(refusal("ASAR integrity block hash mismatch"));
                }
                block_index += 1;
                block_bytes = 0;
            }
        }
    }
    if let Some(i) = integrity {
        if block_bytes > 0 || size == 0 {
            if !digest_matches(&i.blocks[block_index], block.finalize()) {
                return Err(refusal("ASAR integrity block hash mismatch"));
            }
            block_index += 1;
        }
        if block_index < i.blocks.len()
            && !digest_matches(&i.blocks[block_index], Sha256::digest(b""))
        {
            return Err(refusal("ASAR integrity empty block mismatch"));
        }
        if !digest_matches(&i.hash, whole.finalize()) {
            return Err(refusal("ASAR integrity file hash mismatch"));
        }
    }
    Ok(())
}
