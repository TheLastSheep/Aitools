//! AppKit panel and main-thread fixture shortcut registration for the native controls.

use std::cell::{Cell, RefCell};

use anyhow::{ensure, Context};
use global_hotkey::{
    hotkey::{Code, HotKey, Modifiers},
    GlobalHotKeyManager,
};
use objc2::{
    rc::{autoreleasepool, Retained},
    MainThreadMarker,
};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSBackingStoreType, NSPanel, NSWindowStyleMask,
};
use objc2_foundation::{NSDate, NSRunLoop, NSString};

use crate::{
    panel_text_layers::{add_text, rect, view},
    visible_panel::{borderless_key_panel, Chrome, NATIVE_PANEL_TITLE},
};

pub struct Standby {
    panel: Retained<NSPanel>,
    shortcut: Cell<HotKey>,
    registration: RefCell<Option<(GlobalHotKeyManager, HotKey)>>,
}

impl Standby {
    pub fn prepare() -> anyhow::Result<Self> {
        Self::prepare_with_shortcut(true)
    }

    pub fn prepare_with_shortcut(register: bool) -> anyhow::Result<Self> {
        Self::prepare_panel(register, None)
    }

    pub fn prepare_interactive(chrome: Chrome) -> anyhow::Result<Self> {
        Self::prepare_panel(false, Some(chrome))
    }

    fn prepare_panel(register: bool, chrome: Option<Chrome>) -> anyhow::Result<Self> {
        let mtm = MainThreadMarker::new().context("standby must be prepared on the main thread")?;
        let panel = autoreleasepool(|_| {
            let app = NSApplication::sharedApplication(mtm);
            ensure!(app.setActivationPolicy(NSApplicationActivationPolicy::Accessory));
            app.finishLaunching();
            if matches!(
                chrome,
                Some(Chrome::Borderless | Chrome::FrameControl | Chrome::DeferredTiming)
            ) {
                let frame_control = matches!(chrome, Some(Chrome::FrameControl));
                let panel = borderless_key_panel(mtm, !frame_control);
                if frame_control {
                    panel.setTitle(&NSString::from_str(NATIVE_PANEL_TITLE));
                    panel.center();
                    ensure!(panel.windowNumber() > 0, "missing hidden capture window");
                }
                return Ok(panel);
            }
            let interactive = chrome.is_some();
            let height = if interactive { 204.0 } else { 120.0 };
            let panel = NSPanel::initWithContentRect_styleMask_backing_defer(
                mtm.alloc(),
                rect(0.0, 0.0, 560.0, height),
                NSWindowStyleMask::Borderless,
                NSBackingStoreType::Buffered,
                interactive,
            );
            if !interactive {
                let content = view(mtm);
                add_text(&content, "Search applications and commands", 76.0)?;
                panel.setContentView(Some(&content));
            }
            Ok::<_, anyhow::Error>(panel)
        })?;
        let standby = Self {
            panel,
            shortcut: Cell::new(fixture_shortcut()),
            registration: RefCell::new(None),
        };
        if register {
            standby.claim_shortcut()?;
        }
        Ok(standby)
    }

    pub fn select_desktop_shortcut(&self) {
        self.shortcut
            .set(HotKey::new(Some(Modifiers::ALT), Code::Space));
    }

    pub fn shortcut(&self) -> HotKey {
        self.shortcut.get()
    }

    pub fn claim_shortcut(&self) -> anyhow::Result<()> {
        let mut registration = self.registration.borrow_mut();
        ensure!(registration.is_none(), "shortcut already registered");
        let shortcut = self.shortcut();
        let manager = GlobalHotKeyManager::new().context("initialize fixture shortcut manager")?;
        manager
            .register(shortcut)
            .context("register standby shortcut")?;
        *registration = Some((manager, shortcut));
        Ok(())
    }

    pub fn release_shortcut(&self) -> anyhow::Result<()> {
        let mut registration = self.registration.borrow_mut();
        let (manager, shortcut) = registration
            .as_ref()
            .context("shortcut is not registered")?;
        manager
            .unregister(*shortcut)
            .context("unregister standby shortcut")?;
        *registration = None;
        Ok(())
    }

    pub fn panel(&self) -> &NSPanel {
        &self.panel
    }

    pub fn check_hidden(&self) -> anyhow::Result<()> {
        autoreleasepool(|_| {
            NSRunLoop::currentRunLoop().runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(0.01));
            ensure!(!self.panel.isVisible(), "standby must stay hidden");
            Ok(())
        })
    }
}

impl Drop for Standby {
    fn drop(&mut self) {
        if let Some((manager, shortcut)) = self.registration.get_mut() {
            let _ = manager.unregister(*shortcut);
        }
    }
}

/// Kept distinct from the installed product's Option+Space shortcut.
pub fn fixture_shortcut() -> HotKey {
    let key = if std::env::var_os("AITOOLS_FIXTURE_PORTABLE_KEY").as_deref()
        == Some(std::ffi::OsStr::new("1"))
    {
        Code::KeyJ
    } else {
        Code::F17
    };
    HotKey::new(Some(Modifiers::CONTROL | Modifiers::SHIFT), key)
}
