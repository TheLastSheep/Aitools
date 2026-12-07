//! ZIP framing guard independent of zip 2.6.1's name-keyed central-directory map.
//! CRC/decompression are still checked by zip; no extraction API is used.
use super::*;
use std::{collections::BTreeSet, io::Cursor};

struct Entry<'a> {
    name: &'a str,
    flags: u16,
    method: u16,
    crc: u32,
    compressed: u32,
    size: u32,
    offset: usize,
    data: usize,
    end: usize,
    directory: bool,
    executable: bool,
}
fn slice(bytes: &[u8], at: usize, len: usize) -> Result<&[u8]> {
    bytes
        .get(
            at..at
                .checked_add(len)
                .ok_or_else(|| refusal("ZIP range overflow"))?,
        )
        .ok_or_else(|| refusal("truncated ZIP structure/range"))
}
fn u16at(bytes: &[u8], at: usize) -> Result<u16> {
    let b = slice(bytes, at, 2)?;
    Ok(u16::from_le_bytes([b[0], b[1]]))
}
fn u32at(bytes: &[u8], at: usize) -> Result<u32> {
    let b = slice(bytes, at, 4)?;
    Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}
fn extras(bytes: &[u8]) -> Result<()> {
    let mut at = 0;
    while at < bytes.len() {
        let tag = u16at(bytes, at)?;
        let len = u16at(bytes, at + 2)? as usize;
        // Extra fields can change how another reader interprets an entry (ASi
        // Unix link metadata, reparse declarations, name overrides, encryption).
        // Only inert timestamp/UID/GID tags are tolerated, and they are ignored
        // rather than applied to the destination.
        if !matches!(tag, 0x000a | 0x5455 | 0x5855 | 0x7855 | 0x7875) {
            return Err(refusal(format!(
                "ZIP extra field {tag:#06x} refused (only inert timestamp/UID/GID metadata allowed)"
            )));
        }
        slice(bytes, at + 4, len)?;
        at += 4 + len;
    }
    Ok(())
}
fn directory(bytes: &[u8], max_entries: usize) -> Result<(Vec<Entry<'_>>, usize)> {
    let start = bytes.len().saturating_sub(22 + u16::MAX as usize);
    let eocd = (start..bytes.len().saturating_sub(21))
        .rev()
        .find(|&at| {
            bytes.get(at..at + 4) == Some(b"PK\x05\x06")
                && u16at(bytes, at + 20).is_ok_and(|len| at + 22 + len as usize == bytes.len())
        })
        .ok_or_else(|| refusal("missing/truncated ZIP end record or trailing bytes"))?;
    let count = u16at(bytes, eocd + 10)? as usize;
    let size = u32at(bytes, eocd + 12)? as usize;
    let central = u32at(bytes, eocd + 16)? as usize;
    if u16at(bytes, eocd + 4)? != 0
        || u16at(bytes, eocd + 6)? != 0
        || u16at(bytes, eocd + 8)? as usize != count
    {
        return Err(refusal("split/multidisk ZIP refused"));
    }
    if count == u16::MAX as usize || size == u32::MAX as usize || central == u32::MAX as usize {
        return Err(refusal("ZIP64 refused"));
    }
    if count > max_entries {
        return Err(refusal("ZIP entry limit exceeded"));
    }
    if central.checked_add(size) != Some(eocd) {
        return Err(refusal(
            "ZIP central directory range mismatch/ZIP64 refused",
        ));
    }
    let mut at = central;
    let mut entries = Vec::new();
    let mut names = BTreeSet::new();
    for _ in 0..count {
        if u32at(bytes, at)? != 0x02014b50 {
            return Err(refusal("invalid ZIP central entry"));
        }
        slice(bytes, at, 46)?;
        let flags = u16at(bytes, at + 8)?;
        let method = u16at(bytes, at + 10)?;
        if flags & !0x080e != 0 {
            return Err(refusal("encrypted/unsupported ZIP flags"));
        }
        if method != 0 && method != 8 {
            return Err(refusal("only Stored/Deflate ZIP supported"));
        }
        if method == 0 && flags & 6 != 0 {
            return Err(refusal("invalid Stored ZIP flags"));
        }
        let compressed = u32at(bytes, at + 20)?;
        let size = u32at(bytes, at + 24)?;
        let offset = u32at(bytes, at + 42)?;
        if [compressed, size, offset].contains(&u32::MAX) || u16at(bytes, at + 6)? >= 45 {
            return Err(refusal("ZIP64/unsupported ZIP version refused"));
        }
        if u16at(bytes, at + 34)? != 0 {
            return Err(refusal("multidisk ZIP entry refused"));
        }
        let name_len = u16at(bytes, at + 28)? as usize;
        let extra_len = u16at(bytes, at + 30)? as usize;
        let comment_len = u16at(bytes, at + 32)? as usize;
        let name = std::str::from_utf8(slice(bytes, at + 46, name_len)?)
            .map_err(|_| refusal("non-ASCII ZIP name"))?;
        if !names.insert(name) {
            return Err(refusal("duplicate ZIP central entry name"));
        }
        extras(slice(bytes, at + 46 + name_len, extra_len)?)?;
        slice(bytes, at + 46 + name_len + extra_len, comment_len)?;
        let attrs = u32at(bytes, at + 38)?;
        let mode = attrs >> 16;
        let directory = name.ends_with('/');
        let kind = mode & 0o170000;
        if !matches!(kind, 0 | 0o100000 | 0o040000)
            || (kind == 0o040000 && !directory)
            || (kind == 0o100000 && directory)
            || (attrs & 0x10 != 0 && !directory)
            || attrs & 0x08 != 0
            // DOS reparse-point/device attributes would let a Windows extractor
            // reinterpret the entry; refuse instead of silently copying bytes.
            || attrs & 0x400 != 0
            || attrs & 0x40 != 0
        {
            return Err(refusal(
                "ZIP symlink/special file, reparse/device attribute or directory mode conflict",
            ));
        }
        if directory && size != 0 {
            return Err(refusal("ZIP directory has payload"));
        }
        let mut entry = Entry {
            name,
            flags,
            method,
            crc: u32at(bytes, at + 16)?,
            compressed,
            size,
            offset: offset as usize,
            data: 0,
            end: 0,
            directory,
            executable: mode & 0o111 != 0,
        };
        local(bytes, &mut entry)?;
        if entry.end > central {
            return Err(refusal("ZIP local data overlaps central directory"));
        }
        entries.push(entry);
        at += 46 + name_len + extra_len + comment_len;
        if at > eocd {
            return Err(refusal("ZIP central directory exceeds declared range"));
        }
    }
    if at != eocd {
        return Err(refusal("ZIP central entry count/size mismatch"));
    }
    let mut ranges: Vec<_> = entries.iter().map(|e| (e.offset, e.end)).collect();
    ranges.sort_unstable();
    let mut end = 0;
    for (offset, next) in ranges {
        if offset != end {
            return Err(refusal(
                "ZIP overlapping ranges, prefix or undeclared local bytes",
            ));
        }
        end = next;
    }
    if end != central {
        return Err(refusal("ZIP trailing/undeclared local bytes"));
    }
    Ok((entries, central))
}
fn local(bytes: &[u8], entry: &mut Entry<'_>) -> Result<()> {
    let at = entry.offset;
    if u32at(bytes, at)? != 0x04034b50
        || u16at(bytes, at + 4)? >= 45
        || u16at(bytes, at + 6)? != entry.flags
        || u16at(bytes, at + 8)? != entry.method
    {
        return Err(refusal("ZIP local/central header mismatch"));
    }
    let name_len = u16at(bytes, at + 26)? as usize;
    let extra_len = u16at(bytes, at + 28)? as usize;
    if slice(bytes, at + 30, name_len)? != entry.name.as_bytes() {
        return Err(refusal("ZIP local/central name mismatch"));
    }
    extras(slice(bytes, at + 30 + name_len, extra_len)?)?;
    for (offset, expected) in [(14, entry.crc), (18, entry.compressed), (22, entry.size)] {
        let actual = u32at(bytes, at + offset)?;
        if actual != expected && !(entry.flags & 8 != 0 && actual == 0) {
            return Err(refusal("ZIP local/central CRC or size mismatch"));
        }
    }
    entry.data = at + 30 + name_len + extra_len;
    slice(bytes, entry.data, entry.compressed as usize)?;
    entry.end = entry.data + entry.compressed as usize;
    if entry.flags & 8 != 0 {
        if u32at(bytes, entry.end)? == 0x08074b50 {
            entry.end += 4;
        }
        for expected in [entry.crc, entry.compressed, entry.size] {
            if u32at(bytes, entry.end)? != expected {
                return Err(refusal("ZIP data descriptor mismatch"));
            }
            entry.end += 4;
        }
    }
    Ok(())
}

/// Cross-check ZIP framing, namespace, budgets, observed stream lengths and CRCs.
pub(super) fn inspect(
    bytes: &[u8],
    budget: &mut Budget,
    report: &mut LegacyEntryReport,
) -> Result<Package> {
    let (entries, central) = directory(
        bytes,
        budget.limits.max_entries.saturating_sub(budget.entries),
    )?;
    let mut paths = Paths(BTreeMap::new());
    let mut members = Vec::new();
    // Validate all paths and declared budgets before any member decompression.
    for entry in &entries {
        paths.insert(entry.name, entry.directory, budget)?;
        budget.bytes(entry.size as u64)?;
        if entry.name == "plugin.json" && entry.size as u64 > budget.limits.max_manifest_bytes {
            return Err(refusal("manifest byte limit exceeded"));
        }
    }
    let mut archive = ::zip::ZipArchive::new(Cursor::new(bytes))
        .map_err(|e| refusal(format!("invalid ZIP: {e}")))?;
    if archive.len() != entries.len() || archive.central_directory_start() != central as u64 {
        return Err(refusal(
            "ZIP central count/offset disagreement (duplicates refused)",
        ));
    }
    for (index, entry) in entries.iter().enumerate() {
        let mut file = archive
            .by_index(index)
            .map_err(|e| refusal(format!("ZIP entry refused: {e}")))?;
        if file.name_raw() != entry.name.as_bytes()
            || file.header_start() != entry.offset as u64
            || file.data_start() != entry.data as u64
            || file.compressed_size() != entry.compressed as u64
            || file.size() != entry.size as u64
            || file.crc32() != entry.crc
            || file.encrypted()
        {
            return Err(refusal("ZIP parser metadata disagreement"));
        }
        if entry.method == 8 {
            compression::deflate_exact(
                slice(bytes, entry.data, entry.compressed as usize)?,
                entry.size as u64,
            )?;
        } else if entry.compressed != entry.size {
            return Err(refusal("Stored ZIP size mismatch"));
        }
        // Read through EOF even for empty/directory entries; zip's CRC reader checks
        // CRC at EOF. Actual size is bounded independently of central metadata.
        let output = compression::bounded_read(&mut file, entry.size as u64)?;
        if output.len() as u64 != entry.size as u64 {
            return Err(refusal("ZIP declared/actual size mismatch"));
        }
        if !entry.directory {
            let relative = PathBuf::from(entry.name);
            if relative
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("node"))
            {
                report.risks.push(format!(
                    "native .node addon requires manual review; not executed: {}",
                    relative.display()
                ));
            }
            report.files += 1;
            report.total_bytes += output.len() as u64;
            members.push(Member {
                relative,
                bytes: Some(output),
                executable: entry.executable,
            });
        }
    }
    // BTree order places each parent before its descendants, including empty dirs.
    let mut directories = paths.directories();
    directories.append(&mut members);
    Ok(Package {
        members: directories,
    })
}
