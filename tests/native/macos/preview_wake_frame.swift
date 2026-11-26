import AppKit
import ApplicationServices
import Carbon
import CoreMedia
import ScreenCaptureKit

private func visibleWindows(_ owner: pid_t) -> [[String: Any]]? {
    let windows = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID)
        as? [[String: Any]]
    return windows?.filter { $0[kCGWindowOwnerPID as String] as? pid_t == owner }
}

private func isOnlyVisiblePanel(_ owner: pid_t, _ panel: CGWindowID) -> Bool {
    guard let windows = visibleWindows(owner), windows.count == 1 else { return false }
    return windows[0][kCGWindowNumber as String] as? CGWindowID == panel
}

@MainActor private func isExactOffscreenPanel(_ owner: pid_t, _ panel: CGWindowID,
                                             title: String) async throws -> Bool {
    let content = try await SCShareableContent.excludingDesktopWindows(true, onScreenWindowsOnly: false)
    let windows = content.windows.filter { $0.owningApplication?.processID == owner }
    guard windows.count == 1, let window = windows.first else { return false }
    return window.windowID == panel && window.title == title && !window.isOnScreen
}

private func foregroundSource(_ source: pid_t, title: String) -> Bool {
    guard NSWorkspace.shared.frontmostApplication?.processIdentifier == source,
          let session = CGSessionCopyCurrentDictionary() as? [String: Any],
          session["CGSSessionScreenIsLocked"] as? Bool != true else { return false }
    guard let windows = visibleWindows(source), windows.count == 1 else { return false }
    guard windows[0][kCGWindowName as String] as? String == title else { return false }
    let app = AXUIElementCreateApplication(source)
    _ = AXUIElementSetMessagingTimeout(app, 0.15)
    var focused: CFTypeRef?
    guard AXUIElementCopyAttributeValue(app, kAXFocusedUIElementAttribute as CFString, &focused) == .success,
          let focused, CFGetTypeID(focused) == AXUIElementGetTypeID() else { return false }
    let field = focused as! AXUIElement
    var role: CFTypeRef?
    var value: CFTypeRef?
    return AXUIElementCopyAttributeValue(field, kAXRoleAttribute as CFString, &role) == .success
        && (role as? String) == kAXTextFieldRole
        && AXUIElementCopyAttributeValue(field, kAXValueAttribute as CFString, &value) == .success
        && (value as? String) == ""
}

@MainActor func measurePreviewFrame(_ owner: pid_t, _ source: pid_t, todo: Bool, backed: Bool,
                                    isolatedSource: Bool, observeOffscreen: Bool,
                                    excludeOthers: Bool = false) async throws {
    let sourceTitle = todo ? "ToDo Quick Checklist" : "aitools native fixture source"
    guard #available(macOS 14.2, *), CGPreflightPostEventAccess(), CGPreflightScreenCaptureAccess(),
          foregroundSource(source, title: sourceTitle), visibleWindows(owner)?.isEmpty == true else {
        throw ProbeError("preview requires an unlocked owned foreground source, no visible owner window, and capture/posting permissions")
    }
    let content = try await SCShareableContent.excludingDesktopWindows(true, onScreenWindowsOnly: false)
    let panelTitle = "aitools Native Wake Control"
    let hidden: SCWindow?
    if backed {
        let own = content.windows.filter { $0.owningApplication?.processID == owner }
        guard own.count == 1, let window = own.first, !window.isOnScreen,
              window.windowID != 0, window.title == panelTitle else {
            throw ProbeError("backed control lacks one exact offscreen WindowServer ID; no input posted")
        }
        hidden = window
    } else {
        hidden = nil
    }
    let display: SCDisplay?
    if let hidden {
        display = content.displays.first { $0.frame.contains(hidden.frame) }
    } else {
        display = content.displays.first { $0.displayID == CGMainDisplayID() }
    }
    guard let display else {
        throw ProbeError("no shareable display matches the expected panel placement; no input posted")
    }
    let filter: SCContentFilter
    // Applications enumerated before wake; pixels from them are never admitted.
    var excludedPIDs = Set<pid_t>()
    if excludeOthers {
        // Deferred owners have no WindowServer window (and so no shareable
        // application) before wake. Exclude every application that already
        // exists, including the signed donor, so only a newly appearing
        // application can contribute pixels; attribution is checked after.
        guard !backed, content.applications.allSatisfy({ $0.processID != owner }),
              content.applications.contains(where: { $0.processID == source }) else {
            throw ProbeError("exclusive capture requires an unenumerated deferred owner and an enumerated donor; no input posted")
        }
        excludedPIDs = Set(content.applications.map(\.processID))
        // An application-excluding filter freezes its admitted set when it is
        // created (observed: 100 post-wake frames, none with the new owner).
        // A window-excluding display filter admits windows created later, so
        // exclude every existing window, desktop elements included.
        let everything = try await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: false)
        guard everything.windows.allSatisfy({ $0.owningApplication?.processID != owner }) else {
            throw ProbeError("deferred owner already has a window; no input posted")
        }
        excludedPIDs.formUnion(everything.windows.compactMap { $0.owningApplication?.processID })
        filter = SCContentFilter(display: display, excludingWindows: everything.windows)
    } else if let hidden, !isolatedSource {
        // Backed control has a stable exact window ID; exclude all other windows
        // even if a separate process (the ToDo fixture) belongs to the same bundle.
        filter = SCContentFilter(display: display, including: [hidden])
    } else {
        guard let application = content.applications.first(where: { $0.processID == owner }) else {
            throw ProbeError("ScreenCaptureKit did not enumerate the exact owner; no input posted")
        }
        // The OS can group windows by bundle identity. Unless the source is
        // independently identified, never arm this application-wide control.
        guard !application.bundleIdentifier.isEmpty,
              let donor = content.applications.first(where: { $0.processID == source }),
              !donor.bundleIdentifier.isEmpty, donor.bundleIdentifier != application.bundleIdentifier,
              content.applications.filter({ $0.bundleIdentifier == application.bundleIdentifier }).map(\.processID) == [owner] else {
            throw ProbeError("owner-filter capture requires distinct and unique bundle identities; no input posted")
        }
        filter = SCContentFilter(display: display, including: [application], exceptingWindows: [])
    }
    filter.includeMenuBar = false
    let config = SCStreamConfiguration()
    config.width = display.width / 3
    config.height = display.height / 3
    config.pixelFormat = kCVPixelFormatType_32BGRA
    config.minimumFrameInterval = CMTime(value: 1, timescale: 240)
    config.showsCursor = false
    let background = CGColor(red: 1, green: 0, blue: 1, alpha: 1)
    config.backgroundColor = background
    defer { withExtendedLifetime(background) {} }
    let output = FrameProbe(diagnose: true, diagnoseInitialPixels: true)
    let stream = try await startNativeCapture(filter, config, output)
    let hasBackground = await until(900, { output.hasPreWakeBackground() })
    let quietWindow: Bool
    if observeOffscreen, !hasBackground, let hidden {
        quietWindow = try await isExactOffscreenPanel(owner, hidden.windowID, title: panelTitle)
            && output.hasNoImage()
    } else {
        quietWindow = false
    }
    guard (hasBackground || quietWindow), !output.hasPreWakeForeground(),
          foregroundSource(source, title: sourceTitle), visibleWindows(owner)?.isEmpty == true,
          let down = key(CGKeyCode(kVK_Space), true, .maskAlternate),
          let up = key(CGKeyCode(kVK_Space), false, .maskAlternate) else {
        try await stream.stopCapture()
        output.printDiagnostics()
        throw ProbeError("missing clean preview baseline or exact foreground source; no hotkey posted")
    }
    let posted = mach_absolute_time()
    output.arm(at: posted)
    down.post(tap: .cghidEventTap)
    up.post(tap: .cghidEventTap)
    _ = await until(1300, { output.observedFrame() })
    let interval = output.finish(requireClearBaseline: true)
    try await stream.stopCapture()
    output.printDiagnostics()
    let visible = try await SCShareableContent.excludingDesktopWindows(true, onScreenWindowsOnly: true)
    let panels = visible.windows.filter { $0.owningApplication?.processID == owner && $0.isOnScreen }
    if excludeOthers {
        // Every admitted on-screen window must be the owner's single panel.
        let admitted = visible.windows.filter {
            $0.isOnScreen && display.frame.intersects($0.frame)
                && !excludedPIDs.contains($0.owningApplication?.processID ?? 0)
        }
        guard admitted.map(\.windowID) == panels.map(\.windowID) else {
            throw ProbeError("exclusive capture admitted windows other than the owner panel; sample rejected")
        }
    }
    guard let interval, panels.count == 1, let panel = panels.first, panel.windowID != 0,
          panel.title == panelTitle, display.frame.contains(panel.frame),
          hidden.map({ $0.windowID == panel.windowID }) ?? true,
          isOnlyVisiblePanel(owner, panel.windowID), NSWorkspace.shared.frontmostApplication?.processIdentifier == owner else {
        throw ProbeError("preview frame not attributable to one exact newly visible foreground panel; saw-pixels=\(interval != nil), visible-owner-windows=\(panels.count)")
    }
    var timebase = mach_timebase_info_data_t()
    mach_timebase_info(&timebase)
    guard timebase.denom != 0 else { throw ProbeError("invalid host clock timebase") }
    let ms = Double(interval) * Double(timebase.numer) / Double(timebase.denom) / 1_000_000
    let marker = observeOffscreen ? "native-preview-observed-frame-upper-bound-ms"
        : excludeOthers ? "native-preview-exclusive-first-frame-ms" : "native-preview-first-frame-ms"
    print("\(marker) \(ms) exact-window-id \(panel.windowID)")
}
