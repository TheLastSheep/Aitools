import AppKit
import ApplicationServices
import CoreMedia
import ScreenCaptureKit

private enum NativeFrameMode: String {
    case exactWindow = "native-first"
    case independent = "native-independent"
    case ownerDisplay = "native-owner-display"
}

// The signed app is only the controlled foreground source. This path never
// captures its pixels or measures the normal signed launcher gate.
@MainActor private func measureNativeFirstFrame(_ owner: pid_t, _ source: pid_t, mode: NativeFrameMode) async throws {
    let independent = mode == .independent
    let verifyBaseline = mode != .exactWindow
    guard CGPreflightPostEventAccess(), CGPreflightScreenCaptureAccess() else {
        throw ProbeError("native frame probe requires input posting and Screen Recording permissions")
    }
    func signedSourceIsFrontmost() -> Bool {
        guard NSWorkspace.shared.frontmostApplication?.processIdentifier == source,
              let session = CGSessionCopyCurrentDictionary() as? [String: Any],
              session["CGSSessionScreenIsLocked"] as? Bool != true else { return false }
        let windows = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID)
            as? [[String: Any]] ?? []
        return windows.contains {
            $0[kCGWindowOwnerPID as String] as? pid_t == source && $0[kCGWindowName as String] as? String == "aitools"
        }
    }
    let content = try await SCShareableContent.excludingDesktopWindows(true, onScreenWindowsOnly: false)
    let windows = content.windows.filter { $0.owningApplication?.processID == owner }
    guard windows.count == 1, let window = windows.first, window.windowID != 0,
          window.title == "aitools Native Wake Control", !window.isOnScreen,
          let display = content.displays.first(where: { $0.frame.contains(CGPoint(x: window.frame.midX, y: window.frame.midY)) }) else {
        throw ProbeError("cannot resolve exact offscreen native window and display before wake")
    }
    print("native exact window confirmed offscreen")
    // The desktop-independent filter needs an initialized AppKit connection.
    // Creating the shared application does not order a window or activate it.
    if independent { _ = NSApplication.shared }
    let filter: SCContentFilter
    switch mode {
    case .independent:
        filter = SCContentFilter(desktopIndependentWindow: window)
    case .exactWindow:
        filter = SCContentFilter(display: display, including: [window])
    case .ownerDisplay:
        guard #available(macOS 14.2, *),
              let application = content.applications.first(where: { $0.processID == owner }) else {
            throw ProbeError("cannot isolate owner in display filter")
        }
        // Admit only the owned process; the experiment verifies it has exactly
        // one candidate window. Never include the signed source or other apps.
        filter = SCContentFilter(display: display, including: [application], exceptingWindows: [])
        filter.includeMenuBar = false
    }
    let config = SCStreamConfiguration()
    config.width = independent ? Int(window.frame.width) : display.width / 3
    config.height = independent ? Int(window.frame.height) : display.height / 3
    config.pixelFormat = kCVPixelFormatType_32BGRA
    config.minimumFrameInterval = CMTime(value: 1, timescale: 240)
    config.showsCursor = false
    let background = CGColor(red: 1, green: 0, blue: 1, alpha: 1)
    config.backgroundColor = background
    defer { withExtendedLifetime(background) {} }
    let output = FrameProbe(diagnose: true)
    let stream = try await startNativeCapture(filter, config, output)
    if verifyBaseline { try await Task.sleep(for: .milliseconds(150)) }
    guard await until(3000, signedSourceIsFrontmost), signedSourceIsFrontmost() else {
        try await stream.stopCapture()
        throw ProbeError("exact signed source is not visible and frontmost on an unlocked desktop; no hotkey posted")
    }
    guard !launcherVisible(window.windowID),
          let down = key(38, true, [.maskControl, .maskShift]), let up = key(38, false, [.maskControl, .maskShift]) else {
        try await stream.stopCapture()
        throw ProbeError("target baseline changed or key pair unavailable; no hotkey posted")
    }
    if verifyBaseline && output.hasPreWakeForeground() {
        try await stream.stopCapture()
        output.printDiagnostics()
        throw ProbeError("capture already contains pixels before wake; no hotkey posted")
    }
    let posted = mach_absolute_time()
    output.arm(at: posted)
    down.post(tap: .cghidEventTap)
    up.post(tap: .cghidEventTap)
    _ = await until(1300, { output.observedFrame() })
    let interval = output.finish(requireClearBaseline: verifyBaseline)
    let onScreen = launcherVisible(window.windowID)
    let frontmost = NSWorkspace.shared.frontmostApplication?.processIdentifier == owner
    try await stream.stopCapture()
    output.printDiagnostics()
    print("native exact owner frontmost at frame check: \(frontmost)")
    if independent {
        print("native independent control: saw-pixels=\(interval != nil) exact-window-on-screen=\(onScreen)")
        guard interval != nil, onScreen else {
            throw ProbeError("no observable foreground transition in the independent stream")
        }
        // Independent windows can provide backing pixels before compositing to a
        // display. Never treat their timestamps as wake-to-visible measurements.
        guard await until(500, { NSWorkspace.shared.frontmostApplication?.processIdentifier == owner }) else {
            throw ProbeError("exact owner did not become frontmost")
        }
        return
    }
    guard let interval, onScreen else {
        if onScreen && frontmost {
            do {
                try await diagnoseVisibleSubscription(owner, window.windowID, config)
            } catch {
                print("visible capture control unavailable: \(error)")
            }
        }
        throw ProbeError("invalid native frame: saw-pixels=\(interval != nil) exact-window-on-screen=\(onScreen)")
    }
    var timebase = mach_timebase_info_data_t()
    mach_timebase_info(&timebase)
    guard timebase.denom != 0 else { throw ProbeError("invalid host clock timebase") }
    let milliseconds = Double(interval) * Double(timebase.numer) / Double(timebase.denom) / 1_000_000
    if mode == .ownerDisplay {
        let visible = try await SCShareableContent.excludingDesktopWindows(true, onScreenWindowsOnly: true)
        let owned = visible.windows.filter { $0.owningApplication?.processID == owner && $0.isOnScreen }
        guard owned.map(\.windowID) == [window.windowID] else {
            throw ProbeError("owner-filter pixels cannot be assigned to the single exact target")
        }
    }
    let marker = mode == .ownerDisplay ? "native-owner-display-first-frame-ms" : "native-first-frame-ms"
    print("\(marker) \(milliseconds)")
    print("native probe mach ticks: posted=\(posted) frame=\(posted + interval) scale=\(timebase.numer)/\(timebase.denom)")
    guard await until(500, { NSWorkspace.shared.frontmostApplication?.processIdentifier == owner }) else {
        throw ProbeError("native frame observed but exact owner did not become frontmost")
    }
}

@MainActor func startNativeCapture(_ filter: SCContentFilter, _ config: SCStreamConfiguration,
                                   _ output: FrameProbe) async throws -> SCStream {
    let stream = SCStream(filter: filter, configuration: config, delegate: nil)
    try stream.addStreamOutput(output, type: .screen, sampleHandlerQueue: DispatchQueue(label: "probe.native-frame"))
    try await stream.startCapture()
    return stream
}

// Recovery of pixels after opening a fresh stream is a control, not a wake sample.
@MainActor func diagnoseVisibleSubscription(_ owner: pid_t, _ id: CGWindowID,
                                            _ config: SCStreamConfiguration) async throws {
    let content = try await SCShareableContent.excludingDesktopWindows(true, onScreenWindowsOnly: true)
    guard let window = content.windows.first(where: {
        $0.windowID == id && $0.owningApplication?.processID == owner && $0.isOnScreen
    }), let display = content.displays.first(where: { $0.frame.contains(CGPoint(x: window.frame.midX, y: window.frame.midY)) }) else {
        throw ProbeError("same onscreen native window absent from refreshed shareable content")
    }
    let output = FrameProbe(diagnose: true)
    let filter = SCContentFilter(display: display, including: [window])
    output.arm(at: mach_absolute_time())
    let stream = try await startNativeCapture(filter, config, output)
    let pixels = await until(900, { output.observedFrame() })
    let onScreen = launcherVisible(id)
    _ = output.finish()
    try await stream.stopCapture()
    print("native already-visible control: saw-pixels=\(pixels) exact-window-on-screen=\(onScreen)")
    output.printDiagnostics()
}

@main struct NativeWakeFrameProbe {
    @MainActor static func main() async {
        let arguments = CommandLine.arguments
        if arguments.dropFirst() == ["--self-test-baseline"] {
            exit(FrameProbe.testLateDiagnosticFrame() && FrameProbe.testFrameEvidence() ? 0 : 1)
        }
        guard arguments.count == 4, let owner = pid_t(arguments[2]), let source = pid_t(arguments[3]),
              owner > 1, source > 1, owner != source else { exit(2) }
        do {
            let mode = arguments[1]
            if ["native-preview", "native-preview-todo", "native-preview-todo-backed", "native-preview-todo-backed-isolated", "native-preview-todo-backed-observe", "native-preview-todo-exclusive"].contains(mode) {
                try await measurePreviewFrame(owner, source, todo: mode != "native-preview",
                                              backed: mode.contains("-backed"), isolatedSource: mode.hasSuffix("-isolated"),
                                              observeOffscreen: mode.hasSuffix("-observe"),
                                              excludeOthers: mode.hasSuffix("-exclusive"))
            } else if let mode = NativeFrameMode(rawValue: arguments[1]) {
                try await measureNativeFirstFrame(owner, source, mode: mode)
            } else {
                exit(2)
            }
        } catch {
            FileHandle.standardError.write(Data("\(error)\n".utf8))
            exit(1)
        }
    }
}
