use std::{
    collections::BTreeSet,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Component, Path, PathBuf},
};

use serde::de::DeserializeOwned;
use sha2::{Digest, Sha256};

use super::{contract::MAX_JSON, invalid, strict_json};
use crate::Result;

fn absolute(path: &Path) -> Result<PathBuf> {
    if path.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(invalid("parent traversal is refused"));
    }
    let path = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()?.join(path)
    };
    // Normalize harmless `.` components before lstat: `alias/.` must not hide a
    // selected symlink by making the kernel inspect the symlink target instead.
    Ok(path.components().collect())
}

pub(super) fn regular_path(path: &Path, directory: bool) -> Result<PathBuf> {
    let path = absolute(path)?;
    require_kind(&path, directory)?;
    // The caller's parent is an offline trust boundary. Canonicalization also resolves
    // platform aliases such as macOS /var; the selected leaf itself cannot be a symlink.
    Ok(fs::canonicalize(path)?)
}

pub(super) fn require_kind(path: &Path, directory: bool) -> Result<()> {
    let meta = fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink()
        || (directory && !meta.is_dir())
        || (!directory && !meta.is_file())
    {
        return Err(invalid("symlink or unexpected/special file type"));
    }
    #[cfg(unix)]
    if !directory {
        use std::os::unix::fs::MetadataExt;
        if meta.nlink() != 1 {
            return Err(invalid("hard-linked managed/input file refused"));
        }
    }
    Ok(())
}

pub(super) fn new_path(path: &Path) -> Result<PathBuf> {
    let path = absolute(path)?;
    let name = path
        .file_name()
        .ok_or_else(|| invalid("output needs a leaf name"))?;
    let parent = path
        .parent()
        .ok_or_else(|| invalid("output needs an existing parent"))?;
    let parent = fs::canonicalize(parent)?;
    require_kind(&parent, true)?;
    let output = parent.join(name);
    match fs::symlink_metadata(&output) {
        Ok(_) => Err(invalid("output already exists")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(output),
        Err(error) => Err(error.into()),
    }
}

pub(super) fn disjoint(first: &Path, second: &Path) -> Result<()> {
    if first.starts_with(second) || second.starts_with(first) {
        return Err(invalid("source and output/sandbox overlap"));
    }
    Ok(())
}

pub(super) fn read_bytes(path: &Path, maximum: usize) -> Result<Vec<u8>> {
    require_kind(path, false)?;
    let file = File::open(path)?;
    if file.metadata()?.len() > maximum as u64 {
        return Err(invalid("file byte budget exceeded"));
    }
    let mut bytes = Vec::new();
    file.take(maximum as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > maximum {
        return Err(invalid("file byte budget exceeded"));
    }
    Ok(bytes)
}

pub(super) fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T> {
    strict_json::decode(&read_bytes(path, MAX_JSON)?)
}

pub(super) fn write_new(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
    let result = (|| {
        file.write_all(bytes)?;
        file.sync_all()?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(path);
    }
    result
}

pub(super) fn entries(path: &Path, maximum: usize) -> Result<BTreeSet<String>> {
    require_kind(path, true)?;
    let mut names = BTreeSet::new();
    for entry in fs::read_dir(path)? {
        let name = entry?
            .file_name()
            .into_string()
            .map_err(|_| invalid("non-UTF-8 managed filename"))?;
        if !names.insert(name) || names.len() > maximum {
            return Err(invalid("managed directory entry budget exceeded"));
        }
    }
    Ok(names)
}

pub(super) fn exact_entries(path: &Path, expected: &[&str]) -> Result<()> {
    let actual = entries(path, expected.len())?;
    let expected: BTreeSet<String> = expected.iter().map(|s| (*s).into()).collect();
    if actual != expected {
        return Err(invalid("missing or foreign managed file"));
    }
    Ok(())
}

pub(super) fn hash_file(path: &Path) -> Result<String> {
    require_kind(path, false)?;
    let mut file = File::open(path)?;
    let limit = 256 * 1024 * 1024;
    if file.metadata()?.len() > limit {
        return Err(invalid("generation file byte budget exceeded"));
    }
    let mut hasher = Sha256::new();
    let mut buffer = [0_u8; 64 * 1024];
    let mut total = 0;
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        total += count as u64;
        if total > limit {
            return Err(invalid("generation file byte budget exceeded"));
        }
        hasher.update(&buffer[..count]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

pub(super) struct Lock(PathBuf);
impl Lock {
    pub fn acquire(root: &Path) -> Result<Self> {
        let path = root.join("LOCK");
        write_new(&path, b"aitools offline migration writer v1\n").map_err(|_| {
            invalid("sandbox writer lock unavailable (never remove another writer's lock)")
        })?;
        Ok(Self(path))
    }
}
impl Drop for Lock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

pub(super) struct OwnedStage(pub PathBuf);
impl Drop for OwnedStage {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
