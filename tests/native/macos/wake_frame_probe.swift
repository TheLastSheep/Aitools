import AppKit
import ApplicationServices
import CoreMedia
import ScreenCaptureKit

// Source window owns the focused text (no read/write of the general pasteboard
// by this probe). The recorder captures only the launcher window.
let sourceText = "AITools synthetic selection"

func runSource() {
    let app = NSApplication.shared
    app.setActivationPolicy(.regular)
    let area = NSScreen.main?.visibleFrame ?? .zero
    let window = NSWindow(contentRect: NSRect(x: area.minX + 20, y: area.minY + 40, width: 320, height: 90),
                          styleMask: [.titled], backing: .buffered, defer: false)
    window.title = "Wake probe source"
    let field = NSTextField(frame: NSRect(x: 12, y: 25, width: 296, height: 30))
    field.stringValue = sourceText
    window.contentView?.addSubview(field)
    window.makeKeyAndOrderFront(nil)
    window.makeFirstResponder(field)
    app.activate()
    withExtendedLifetime(window) { app.run() }
}

func clickSource(_ pid: pid_t) -> Bool {
    guard NSWorkspace.shared.frontmostApplication?.processIdentifier == pid else { return false }
    let windows = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID)
        as? [[String: Any]] ?? []
    for window in windows where window[kCGWindowOwnerPID as String] as? pid_t == pid {
        guard let bounds = window[kCGWindowBounds as String] as? [String: Double],
              let x = bounds["X"], let y = bounds["Y"],
              let width = bounds["Width"], width >= 300,
              let height = bounds["Height"], height >= 90 else { continue }
        let point = CGPoint(x: x + width / 2, y: y + height - 40)
        for type: CGEventType in [.leftMouseDown, .leftMouseUp] {
            CGEvent(mouseEventSource: nil, mouseType: type, mouseCursorPosition: point, mouseButton: .left)?
                .post(tap: .cghidEventTap)
        }
        return true
    }
    return false
}

func focusedSourceField(_ pid: pid_t) -> AXUIElement? {
    guard NSWorkspace.shared.frontmostApplication?.processIdentifier == pid else { return nil }
    let app = AXUIElementCreateApplication(pid)
    _ = AXUIElementSetMessagingTimeout(app, 0.2)
    var value: CFTypeRef?
    guard AXUIElementCopyAttributeValue(app, kAXFocusedUIElementAttribute as CFString, &value) == .success,
          let value, CFGetTypeID(value) == AXUIElementGetTypeID() else { return nil }
    let field = value as! AXUIElement
    var owner: pid_t = 0
    var text: CFTypeRef?
    guard AXUIElementGetPid(field, &owner) == .success, owner == pid,
          AXUIElementCopyAttributeValue(field, kAXValueAttribute as CFString, &text) == .success,
          text as? String == sourceText else { return nil }
    return field
}

func matchesSourceSelection(_ range: CFRange?, _ text: String?, _ selected: Bool) -> Bool {
    guard let range else { return false }
    if selected {
        return range.location == 0 && range.length == sourceText.utf16.count && text == sourceText
    }
    return range.location >= 0 && range.location <= sourceText.utf16.count && range.length == 0
}

func sourceSelectionConfirmed(_ field: AXUIElement, _ selected: Bool) -> Bool {
    var raw: CFTypeRef?
    guard AXUIElementCopyAttributeValue(field, kAXSelectedTextRangeAttribute as CFString, &raw) == .success,
          let raw, CFGetTypeID(raw) == AXValueGetTypeID() else { return false }
    var range = CFRange()
    guard AXValueGetValue(raw as! AXValue, .cfRange, &range) else { return false }
    if !selected { return matchesSourceSelection(range, nil, false) }
    var text: CFTypeRef?
    guard AXUIElementCopyAttributeValue(field, kAXSelectedTextAttribute as CFString, &text) == .success else {
        return false
    }
    return matchesSourceSelection(range, text as? String, true)
}

func prepareSourceSelection(_ pid: pid_t, _ selected: Bool) -> Bool {
    guard let field = focusedSourceField(pid) else { return false }
    if sourceSelectionConfirmed(field, selected) { return true }
    var range = CFRange(location: 0, length: selected ? sourceText.utf16.count : 0)
    guard let axRange = AXValueCreate(.cfRange, &range),
          AXUIElementSetAttributeValue(field, kAXSelectedTextRangeAttribute as CFString, axRange) == .success else {
        return false
    }
    return sourceSelectionConfirmed(field, selected)
}

@MainActor func measure(_ candidate: pid_t, _ source: pid_t, _ samples: Int, _ selected: Bool) async throws {
    guard AXIsProcessTrusted(), CGPreflightPostEventAccess(), CGPreflightScreenCaptureAccess() else {
        throw ProbeError("requires Accessibility, input posting, and Screen Recording permissions")
    }
    let shareable = try await SCShareableContent.excludingDesktopWindows(true, onScreenWindowsOnly: false)
    let candidates = shareable.windows.filter {
        $0.owningApplication?.processID == candidate && $0.title == "aitools" && $0.frame.width >= 400
    }
    guard candidates.count == 1, let window = candidates.first,
          let display = shareable.displays.first(where: { $0.frame.contains(CGPoint(x: window.frame.midX, y: window.frame.midY)) }) else {
        throw ProbeError("cannot resolve a unique launcher window and its display")
    }
    let filter = SCContentFilter(display: display, including: [window])
    let config = SCStreamConfiguration()
    config.width = display.width / 3
    config.height = display.height / 3
    config.pixelFormat = kCVPixelFormatType_32BGRA
    config.minimumFrameInterval = CMTime(value: 1, timescale: 240)
    config.showsCursor = false
    let background = CGColor(red: 1, green: 0, blue: 1, alpha: 1)
    config.backgroundColor = background
    defer { withExtendedLifetime(background) {} }
    let output = FrameProbe()
    let stream = SCStream(filter: filter, configuration: config, delegate: nil)
    try stream.addStreamOutput(output, type: .screen, sampleHandlerQueue: DispatchQueue(label: "probe.frames"))
    try await stream.startCapture()
    var timebase = mach_timebase_info_data_t()
    mach_timebase_info(&timebase)
    for trial in 1...samples {
        for _ in 0..<4 where launcherVisible(window.windowID) {
            guard NSWorkspace.shared.frontmostApplication?.processIdentifier == candidate else { break }
            key(53, true)?.post(tap: .cghidEventTap) // Clear wake context or hide with Escape.
            key(53, false)?.post(tap: .cghidEventTap)
            if await until(120, { !launcherVisible(window.windowID) }) { break }
        }
        let sourceApp = NSRunningApplication(processIdentifier: source)
        var sourceFocused = false
        for _ in 0..<3 {
            _ = sourceApp?.activate()
            if await until(500, { NSWorkspace.shared.frontmostApplication?.processIdentifier == source }) {
                sourceFocused = true
                break
            }
        }
        guard sourceFocused else {
            print("invalid \(trial) source-not-frontmost"); continue
        }
        if focusedSourceField(source) == nil && !clickSource(source) {
            print("invalid \(trial) source-field-unconfirmed"); continue
        }
        guard await until(1000, { prepareSourceSelection(source, selected) }) else {
            print("invalid \(trial) source-selection-unconfirmed"); continue
        }
        guard await until(1500, { !launcherVisible(window.windowID) }) else {
            print("invalid \(trial) no-hidden-baseline"); continue
        }
        guard let readyField = focusedSourceField(source), sourceSelectionConfirmed(readyField, selected) else {
            print("invalid \(trial) source-selection-changed"); continue
        }
        guard NSWorkspace.shared.frontmostApplication?.processIdentifier == source else {
            print("invalid \(trial) source-focus-changed"); continue
        }
        key(58, true, .maskAlternate)?.post(tap: .cghidEventTap)
        try? await Task.sleep(for: .milliseconds(80))
        guard NSWorkspace.shared.frontmostApplication?.processIdentifier == source else {
            key(58, false)?.post(tap: .cghidEventTap)
            print("invalid \(trial) source-focus-changed"); continue
        }
        guard !launcherVisible(window.windowID), let down = key(49, true, .maskAlternate) else {
            key(58, false)?.post(tap: .cghidEventTap)
            print("invalid \(trial) baseline-changed"); continue
        }
        output.arm(at: mach_absolute_time())
        down.post(tap: .cghidEventTap)
        try? await Task.sleep(for: .milliseconds(35))
        key(49, false, .maskAlternate)?.post(tap: .cghidEventTap)
        key(58, false)?.post(tap: .cghidEventTap)
        _ = await until(1300, { output.observedFrame() })
        let captured = output.finish()
        if let interval = captured, launcherVisible(window.windowID) {
            let milliseconds = Double(interval) * Double(timebase.numer) / Double(timebase.denom) / 1_000_000
            print("sample \(trial) \(milliseconds)")
            // The next activation should follow focus delivery, not race it.
            _ = await until(500, { NSWorkspace.shared.frontmostApplication?.processIdentifier == candidate })
        } else {
            print("invalid \(trial) frame=\(captured != nil) window-visible=\(launcherVisible(window.windowID))")
        }
    }
    try await stream.stopCapture()
}

func testSourceSelection() -> Bool {
    let length = sourceText.utf16.count
    let caret = CFRange(location: length, length: 0)
    let full = CFRange(location: 0, length: length)
    let cases: [(CFRange?, String?, Bool, Bool)] = [
        (caret, nil, false, true),          // AppKit may omit AXSelectedText at an ordinary caret.
        (nil, "", false, false),           // Missing range cannot prove no selection.
        (full, nil, false, false),
        (CFRange(location: -1, length: 0), nil, false, false),
        (CFRange(location: length + 1, length: 0), nil, false, false),
        (full, sourceText, true, true),
        (full, nil, true, false),
        (caret, sourceText, true, false),
    ]
    return cases.allSatisfy { range, text, selected, expected in
        matchesSourceSelection(range, text, selected) == expected
    }
}

@main struct WakeFrameProbe {
    @MainActor static func main() {
        let arguments = CommandLine.arguments
        if arguments.dropFirst() == ["--self-test-baseline"] {
            exit(FrameProbe.testLateDiagnosticFrame() && FrameProbe.testFrameEvidence() ? 0 : 1)
        } else if arguments.dropFirst() == ["--self-test-selection"] {
            exit(testSourceSelection() ? 0 : 1)
        } else if arguments.dropFirst() == ["source"] {
            runSource()
        } else if arguments.count == 5, let candidate = pid_t(arguments[1]), let source = pid_t(arguments[2]),
                  let count = Int(arguments[3]), (1...500).contains(count), ["selection", "empty"].contains(arguments[4]) {
            Task { @MainActor in
                do {
                    try await measure(candidate, source, count, arguments[4] == "selection")
                    exit(0)
                } catch {
                    FileHandle.standardError.write(Data("\(error)\n".utf8))
                    exit(1)
                }
            }
            RunLoop.main.run()
        } else {
            exit(2)
        }
    }
}
