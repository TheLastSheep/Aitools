//! Measurement control only: Carbon global shortcut and event loop without AppKit or Tauri.
//! Compile with `rustc --edition=2024 -O resident_hotkey_probe.rs` on macOS.

use std::ffi::c_void;
use std::io::{self, Write};
use std::ptr::null_mut;

#[repr(C)]
struct EventTypeSpec {
    class: u32,
    kind: u32,
}

#[repr(C)]
struct EventHotKeyId {
    signature: u32,
    id: u32,
}

type CarbonRef = *mut c_void;
type EventHandler = extern "C" fn(CarbonRef, CarbonRef, *mut c_void) -> i32;

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn GetApplicationEventTarget() -> CarbonRef;
    fn InstallEventHandler(
        target: CarbonRef,
        callback: EventHandler,
        count: u32,
        types: *const EventTypeSpec,
        data: *mut c_void,
        handler: *mut CarbonRef,
    ) -> i32;
    fn RegisterEventHotKey(
        key: u32,
        modifiers: u32,
        id: EventHotKeyId,
        target: CarbonRef,
        options: u32,
        hotkey: *mut CarbonRef,
    ) -> i32;
    fn RunApplicationEventLoop();
}

extern "C" fn hotkey_pressed(_: CarbonRef, _: CarbonRef, _: *mut c_void) -> i32 {
    // Non-panicking write; no borrowed platform pointer outlives this callback.
    if writeln!(io::stdout().lock(), "hotkey").is_ok() {
        0
    } else {
        -9874 // eventNotHandledErr
    }
}

pub(crate) fn run() -> io::Result<()> {
    run_registered(49, 1 << 11, hotkey_pressed, || {
        let mut output = io::stdout().lock();
        writeln!(output, "ready")?;
        output.flush()
    })
}

pub(crate) fn run_registered(
    key: u32,
    modifiers: u32,
    callback: EventHandler,
    ready: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    let event = EventTypeSpec {
        class: u32::from_be_bytes(*b"keyb"),
        kind: 5, // kEventHotKeyPressed
    };
    // SAFETY: main thread owns the application event loop. Carbon copies the one
    // event type; the static callback uses no user data. The non-null output
    // slot lives across registration, and registrations are process-owned.
    unsafe {
        let target = GetApplicationEventTarget();
        if target.is_null() {
            return Err(io::Error::other("no application event target"));
        }
        let installed = InstallEventHandler(target, callback, 1, &event, null_mut(), null_mut());
        if installed != 0 {
            return Err(io::Error::other(format!("install handler: {installed}")));
        }
        let mut hotkey = null_mut();
        let status = RegisterEventHotKey(
            key,
            modifiers,
            EventHotKeyId {
                signature: u32::from_be_bytes(*b"ATRS"),
                id: 1,
            },
            target,
            1, // kEventHotKeyExclusive
            &mut hotkey,
        );
        if status != 0 {
            return Err(io::Error::other(format!("register hotkey: {status}")));
        }
        ready()?;
        RunApplicationEventLoop();
    }
    Ok(())
}

// The standalone rustc target uses this entry point; the indexed control imports `run`.
#[allow(dead_code)]
fn main() -> io::Result<()> {
    run()
}
