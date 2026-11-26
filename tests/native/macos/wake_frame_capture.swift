import AppKit
import ApplicationServices
import CoreMedia
import ScreenCaptureKit

func launcherVisible(_ windowID: CGWindowID) -> Bool {
    let windows = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID)
        as? [[String: Any]] ?? []
    return windows.contains { $0[kCGWindowNumber as String] as? CGWindowID == windowID }
}

func key(_ code: CGKeyCode, _ down: Bool, _ flags: CGEventFlags = []) -> CGEvent? {
    let event = CGEvent(keyboardEventSource: nil, virtualKey: code, keyDown: down)
    event?.flags = flags
    return event
}

final class FrameProbe: NSObject, SCStreamOutput, @unchecked Sendable {
    // The callback's lock protects only timestamps and scalar state. No image
    // is retained, saved, or read from outside the filtered stream.
    private struct Counts {
        var callbacks = 0
        var imageFrames = 0
        var timestampedFrames = 0
        var preWakeBackgroundFrames = 0
        var preWakeForegroundFrames = 0
        var postWakeFrames = 0
        var postWakeForegroundFrames = 0
    }

    private struct State {
        var postedAt: UInt64?
        var firstFrame: UInt64?
        var counts: Counts?
        var sealed = false
        var initialPixelCounts: String?
    }
    private let state = NSLock()
    private var value: State
    private let diagnoseInitialPixels: Bool

    init(diagnose: Bool = false, diagnoseInitialPixels: Bool = false) {
        self.diagnoseInitialPixels = diagnoseInitialPixels
        value = State(counts: diagnose ? Counts() : nil)
    }

    func arm(at timestamp: UInt64) {
        state.withLock {
            value.postedAt = timestamp
            value.firstFrame = nil
            value.sealed = false
        }
    }

    func hasPreWakeBackground() -> Bool {
        state.withLock { (value.counts?.preWakeBackgroundFrames ?? 0) > 0 }
    }

    func hasPreWakeForeground() -> Bool {
        state.withLock { (value.counts?.preWakeForegroundFrames ?? 0) > 0 }
    }

    func hasNoImage() -> Bool {
        state.withLock { value.counts?.imageFrames == 0 }
    }

    func finish(requireClearBaseline: Bool = false) -> UInt64? {
        state.withLock {
            guard !value.sealed else { return nil }
            value.sealed = true
            guard !requireClearBaseline || value.counts?.preWakeForegroundFrames == 0,
                  let posted = value.postedAt, let frame = value.firstFrame else { return nil }
            return frame - posted
        }
    }

    func observedFrame() -> Bool { state.withLock { value.firstFrame != nil } }

    func printDiagnostics() {
        let (summary, counts) = state.withLock { (value.initialPixelCounts, value.counts) }
        if let summary { print(summary) }
        guard let counts else { return }
        print("native stream: callbacks=\(counts.callbacks) image=\(counts.imageFrames) timestamped=\(counts.timestampedFrames) pre-wake-background=\(counts.preWakeBackgroundFrames) pre-wake-foreground=\(counts.preWakeForegroundFrames) post-wake=\(counts.postWakeFrames) post-wake-foreground=\(counts.postWakeForegroundFrames)")
    }

    func stream(_ stream: SCStream, didOutputSampleBuffer buffer: CMSampleBuffer,
                of outputType: SCStreamOutputType) {
        guard outputType == .screen else { return }
        guard buffer.isValid,
              let entries = CMSampleBufferGetSampleAttachmentsArray(buffer, createIfNecessary: false)
                as? [[SCStreamFrameInfo: Any]], let entry = entries.first,
              let code = entry[.status] as? Int,
              code == SCFrameStatus.complete.rawValue || code == SCFrameStatus.started.rawValue,
              let pixels = CMSampleBufferGetImageBuffer(buffer) else {
            record(hasImage: false)
            return
        }
        guard let displayTime = entry[.displayTime] as? UInt64 else {
            record(hasImage: true)
            return
        }
        if diagnoseInitialPixels && state.withLock({ value.postedAt == nil && value.initialPixelCounts == nil }),
           let summary = Self.sampleInitialPixels(pixels) {
            state.withLock { value.initialPixelCounts = summary }
        }
        record(hasImage: true, timestamp: displayTime, foreground: Self.hasVisibleContent(pixels))
    }

    // Nil pixel evidence is still an image (and may carry a valid timestamp),
    // but it cannot establish a baseline or a foreground transition.
    private func record(hasImage: Bool, timestamp: UInt64? = nil, foreground: Bool? = nil) {
        state.withLock {
            guard !value.sealed else { return }
            value.counts?.callbacks += 1
            if hasImage { value.counts?.imageFrames += 1 }
            guard hasImage, let timestamp, timestamp != 0 else { return }
            value.counts?.timestampedFrames += 1
            guard let foreground else { return }
            guard let posted = value.postedAt, timestamp >= posted else {
                if foreground {
                    value.counts?.preWakeForegroundFrames += 1
                } else {
                    value.counts?.preWakeBackgroundFrames += 1
                }
                return
            }
            value.counts?.postWakeFrames += 1
            if foreground {
                value.counts?.postWakeForegroundFrames += 1
                if value.firstFrame == nil { value.firstFrame = timestamp }
            }
        }
    }

    static func testLateDiagnosticFrame() -> Bool {
        let output = FrameProbe(diagnose: true)
        guard !output.hasPreWakeBackground(), output.hasNoImage() else { return false }
        output.record(hasImage: true)
        guard !output.hasPreWakeBackground(), !output.hasNoImage() else { return false }
        output.record(hasImage: true, timestamp: 99, foreground: false)
        guard output.hasPreWakeBackground() else { return false }
        output.arm(at: 100)
        output.record(hasImage: true, timestamp: 110, foreground: true)
        guard output.finish(requireClearBaseline: true) == 10 else { return false }
        output.record(hasImage: true, timestamp: 120, foreground: true)
        guard !output.hasPreWakeForeground(), output.finish() == nil else { return false }

        let stale = FrameProbe(diagnose: true)
        stale.arm(at: 100)
        stale.record(hasImage: true, timestamp: 99, foreground: true)
        stale.record(hasImage: true, timestamp: 110, foreground: true)
        return stale.hasPreWakeForeground() && stale.finish(requireClearBaseline: true) == nil
    }

    static func testFrameEvidence() -> Bool {
        let zeroTime = FrameProbe(diagnose: true)
        zeroTime.record(hasImage: true, timestamp: 0, foreground: false)
        guard !zeroTime.hasPreWakeBackground(), !zeroTime.hasNoImage() else {
            print("zero displayTime supplied a clean baseline")
            return false
        }
        zeroTime.record(hasImage: true, timestamp: 99) // Valid timestamp, inconclusive pixels.
        guard !zeroTime.hasPreWakeBackground() else {
            print("inconclusive pixels supplied a clean baseline")
            return false
        }
        zeroTime.arm(at: 100)
        zeroTime.record(hasImage: true, timestamp: 0, foreground: true)
        zeroTime.record(hasImage: true, timestamp: nil, foreground: true)
        zeroTime.record(hasImage: true, timestamp: 110, foreground: true)
        guard zeroTime.finish(requireClearBaseline: true) == 10 else {
            print("invalid displayTime contaminated valid frame evidence")
            return false
        }

        let magenta: [UInt8] = [255, 0, 255, 255]
        let clear: [UInt8] = [0, 0, 0, 0]
        let clearMagenta: [UInt8] = [255, 0, 255, 0]
        let black: [UInt8] = [0, 0, 0, 255]
        let foreground: [UInt8] = [36, 32, 28, 255]
        let cases: [(String, [UInt8], [UInt8], Int, Bool?)] = [
            ("clean background", magenta, magenta, 36, false),
            ("transparent black", clear, clear, 36, nil),
            ("transparent magenta", clearMagenta, clearMagenta, 36, nil),
            ("black padding", black, black, 36, nil),
            ("mixed clear and magenta", clear, magenta, 5, nil),
            ("not enough content", foreground, black, 31, nil),
            ("enough content", foreground, magenta, 32, true),
        ]
        for (name, first, rest, count, expected) in cases {
            guard let buffer = makeTestFrame(first, rest, count) else {
                print("could not create frame for \(name)")
                return false
            }
            guard Self.hasVisibleContent(buffer) == expected else {
                print("unexpected evidence classification for \(name)")
                return false
            }
        }
        return true
    }

    private static func makeTestFrame(_ first: [UInt8], _ rest: [UInt8], _ count: Int) -> CVPixelBuffer? {
        let side = 18 // 36 sampled locations at the production three-pixel stride.
        var buffer: CVPixelBuffer?
        guard CVPixelBufferCreate(nil, side, side, kCVPixelFormatType_32BGRA, nil, &buffer) == kCVReturnSuccess,
              let buffer, CVPixelBufferLockBaseAddress(buffer, []) == kCVReturnSuccess else { return nil }
        defer { CVPixelBufferUnlockBaseAddress(buffer, []) }
        guard let address = CVPixelBufferGetBaseAddress(buffer) else { return nil }
        let rowBytes = CVPixelBufferGetBytesPerRow(buffer)
        let pixels = address.assumingMemoryBound(to: UInt8.self)
        for y in 0..<side {
            for x in 0..<side {
                let color = (y / 3) * (side / 3) + x / 3 < count ? first : rest
                let offset = y * rowBytes + x * 4
                for channel in 0..<4 { pixels[offset + channel] = color[channel] }
            }
        }
        return buffer
    }

    // Report only aggregate categories on a coarse grid; no pixels leave the
    // already owner-filtered stream. This does not choose the wake baseline.
    private static func sampleInitialPixels(_ buffer: CVPixelBuffer) -> String? {
        guard CVPixelBufferGetPixelFormatType(buffer) == kCVPixelFormatType_32BGRA,
              CVPixelBufferLockBaseAddress(buffer, .readOnly) == kCVReturnSuccess else { return nil }
        defer { CVPixelBufferUnlockBaseAddress(buffer, .readOnly) }
        guard let address = CVPixelBufferGetBaseAddress(buffer) else { return nil }
        let pixels = address.assumingMemoryBound(to: UInt8.self)
        let rowBytes = CVPixelBufferGetBytesPerRow(buffer)
        let width = CVPixelBufferGetWidth(buffer), height = CVPixelBufferGetHeight(buffer)
        var transparent = 0, black = 0, magenta = 0, other = 0
        var left = width, top = height, right = 0, bottom = 0
        for y in stride(from: 0, to: height, by: max(1, height / 32)) {
            for x in stride(from: 0, to: width, by: max(1, width / 32)) {
                let i = y * rowBytes + x * 4
                if pixels[i + 3] == 0 { transparent += 1 }
                else if pixels[i] <= 8 && pixels[i + 1] <= 8 && pixels[i + 2] <= 8 { black += 1 }
                else if pixels[i] >= 209 && pixels[i + 1] <= 48 && pixels[i + 2] >= 209 { magenta += 1 }
                else {
                    other += 1
                    left = min(left, x)
                    top = min(top, y)
                    right = max(right, x)
                    bottom = max(bottom, y)
                }
            }
        }
        return "native initial BGRA grid: zero-alpha=\(transparent) black=\(black) magenta=\(magenta) other=\(other) other-box=\(left),\(top)..\(right),\(bottom) size=\(width)x\(height)"
    }

    private static func hasVisibleContent(_ buffer: CVPixelBuffer) -> Bool? {
        guard CVPixelBufferGetPixelFormatType(buffer) == kCVPixelFormatType_32BGRA,
              CVPixelBufferGetWidth(buffer) > 0, CVPixelBufferGetHeight(buffer) > 0,
              CVPixelBufferLockBaseAddress(buffer, .readOnly) == kCVReturnSuccess else { return nil }
        defer { CVPixelBufferUnlockBaseAddress(buffer, .readOnly) }
        guard let address = CVPixelBufferGetBaseAddress(buffer) else { return nil }
        let pixels = address.assumingMemoryBound(to: UInt8.self)
        let rowBytes = CVPixelBufferGetBytesPerRow(buffer)
        var changed = 0
        var cleanBackground = true
        for y in stride(from: 0, to: CVPixelBufferGetHeight(buffer), by: 3) {
            for x in stride(from: 0, to: CVPixelBufferGetWidth(buffer), by: 3) {
                let index = y * rowBytes + x * 4
                let (b, g, r, a) = (pixels[index], pixels[index + 1], pixels[index + 2], pixels[index + 3])
                let magenta = b >= 209 && g <= 48 && r >= 209
                if a == 255 && magenta { continue }
                cleanBackground = false
                // Missing pixels and black padding are not launcher content.
                if a != 0 && !magenta && (b > 8 || g > 8 || r > 8) {
                    changed += 1
                    if changed >= 32 { return true }
                }
            }
        }
        return cleanBackground ? false : nil
    }
}

@MainActor func until(_ milliseconds: Int, _ check: () -> Bool) async -> Bool {
    let end = ContinuousClock.now + .milliseconds(milliseconds)
    repeat {
        if check() { return true }
        try? await Task.sleep(for: .milliseconds(8))
    } while ContinuousClock.now < end
    return false
}

struct ProbeError: Error, CustomStringConvertible {
    var description: String
    init(_ description: String) { self.description = description }
}
