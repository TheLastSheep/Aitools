//! Path-only macOS application launch for a user-selected catalog result.

use std::{
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use crate::app_catalog::LauncherApp;

/// An exact, nonredirected application bundle observed while rendering a catalog row.
pub struct InstalledApplication {
    path: PathBuf,
    identity: BundleIdentity,
}

#[derive(PartialEq, Eq)]
struct BundleIdentity {
    directory: (u64, u64),
    plist: (u64, u64),
}

impl InstalledApplication {
    /// Binds the row to its current bundle and Info.plist, not just its name.
    pub fn from_catalog(app: &LauncherApp) -> Option<Self> {
        app.bundle_id.as_ref().filter(|id| !id.is_empty())?;
        let path = PathBuf::from(&app.path);
        let identity = BundleIdentity::read(&path)?;
        Some(Self { path, identity })
    }

    fn revalidate(&self) -> bool {
        BundleIdentity::read(&self.path).is_some_and(|identity| identity == self.identity)
    }

    /// Revalidates the exact path before asking macOS to open it. A stale UI can veto
    /// after the filesystem check. Never retries with a Launch Services name lookup.
    pub fn launch(&self, is_current: impl FnOnce() -> bool) -> bool {
        self.revalidate()
            && is_current()
            && Command::new("/usr/bin/open")
                .arg(&self.path)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|status| status.success())
    }
}

impl BundleIdentity {
    fn read(path: &Path) -> Option<Self> {
        if !path.is_absolute() || path.extension()? != "app" || path.canonicalize().ok()? != path {
            return None;
        }
        let directory = fs::symlink_metadata(path).ok()?;
        let plist_path = path.join("Contents/Info.plist");
        if plist_path.canonicalize().ok()? != plist_path {
            return None;
        }
        let plist = fs::symlink_metadata(plist_path).ok()?;
        (directory.is_dir() && plist.is_file()).then(|| Self {
            directory: (directory.dev(), directory.ino()),
            plist: (plist.dev(), plist.ino()),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use super::*;

    #[test]
    fn spec_016_native_app_launch_revalidates_catalog_identity() -> std::io::Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().canonicalize()?;
        let bundle = root.join("Witness.app");
        let held = root.join("held.app");
        fs::create_dir_all(bundle.join("Contents"))?;
        fs::write(bundle.join("Contents/Info.plist"), b"fixture")?;
        let app = LauncherApp {
            name: "Witness".into(),
            path: bundle.to_string_lossy().into_owned(),
            aliases: Vec::new(),
            bundle_id: Some("dev.aitools.test.witness".into()),
            icon_path: None,
        };
        let target = InstalledApplication::from_catalog(&app).expect("original bundle");
        assert!(target.revalidate());
        assert!(!target.launch(|| false));
        fs::rename(&bundle, &held)?;
        assert!(!target.launch(|| panic!("missing target must not reach the launch guard")));
        symlink(&held, &bundle)?;
        assert!(InstalledApplication::from_catalog(&app).is_none());
        assert!(!target.revalidate());
        fs::remove_file(&bundle)?;
        fs::create_dir_all(bundle.join("Contents"))?;
        fs::write(bundle.join("Contents/Info.plist"), b"replacement")?;
        assert!(!target.launch(|| panic!("replaced target must not reach the launch guard")));
        Ok(())
    }
}
