import AppKit
import ApplicationServices
import Foundation

private let sourceTitle = "AITools Synthetic Drag"

func report(_ value: String) {
    FileHandle.standardOutput.write(Data((value + "\n").utf8))
}

final class DragSource: NSView, NSDraggingSource {
    let fixture: URL
    init(fixture: URL) { self.fixture = fixture; super.init(frame: .zero) }
    required init?(coder: NSCoder) { nil }
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }

    override func draw(_ dirtyRect: NSRect) {
        NSColor.systemBlue.setFill()
        NSBezierPath(rect: bounds).fill()
        ("Synthetic file source" as NSString).draw(at: NSPoint(x: 20, y: 20), withAttributes: [
            .foregroundColor: NSColor.white, .font: NSFont.systemFont(ofSize: 18),
        ])
    }

    override func mouseDown(with event: NSEvent) {
        report("native drag started")
        let item = NSDraggingItem(pasteboardWriter: fixture as NSURL)
        let icon = NSWorkspace.shared.icon(forFile: fixture.path)
        let origin = convert(event.locationInWindow, from: nil)
        item.setDraggingFrame(NSRect(x: origin.x - 16, y: origin.y - 16, width: 32, height: 32), contents: icon)
        beginDraggingSession(with: [item], event: event, source: self).animatesToStartingPositionsOnCancelOrFail = false
    }

    func draggingSession(_ session: NSDraggingSession, sourceOperationMaskFor context: NSDraggingContext) -> NSDragOperation {
        .copy
    }

    func draggingSession(_ session: NSDraggingSession, endedAt point: NSPoint, operation: NSDragOperation) {
        report(operation == .copy ? "native copy completed" : "native copy not completed")
    }
}

let args = CommandLine.arguments
if args.count == 3 && args[1] == "source" {
    let app = NSApplication.shared
    _ = app.setActivationPolicy(.regular)
    guard let screen = NSScreen.main?.visibleFrame else { exit(2) }
    let frame = NSRect(x: screen.minX + 76, y: screen.minY + 60, width: 235, height: 115)
    let window = NSWindow(contentRect: frame, styleMask: [.titled], backing: .buffered, defer: false)
    window.title = sourceTitle
    window.contentView = DragSource(fixture: URL(fileURLWithPath: args[2]))
    window.makeKeyAndOrderFront(nil)
    app.activate(ignoringOtherApps: true)
    report("source ready")
    withExtendedLifetime(window) { app.run() }
} else if args.count == 4 && args[1] == "send", let sourcePID = Int(args[2]), let launcherPID = Int(args[3]) {
    let windows = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID)
        as? [[String: Any]] ?? []
    func frame(_ pid: Int, _ title: String) -> CGRect? {
        guard let data = windows.first(where: {
            $0["kCGWindowOwnerPID"] as? Int == pid && $0["kCGWindowName"] as? String == title
        })?["kCGWindowBounds"] as? NSDictionary else { return nil }
        return CGRect(dictionaryRepresentation: data)
    }
    guard let start = frame(sourcePID, sourceTitle), let stop = frame(launcherPID, "aitools"), !start.intersects(stop) else {
        report("drag windows missing or intersecting")
        exit(1)
    }
    let from = CGPoint(x: start.midX, y: start.midY + 12)
    let to = CGPoint(x: stop.midX, y: stop.minY + 26)
    let eventSource = CGEventSource(stateID: .combinedSessionState)
    func emit(_ kind: CGEventType, _ point: CGPoint) {
        let event = CGEvent(mouseEventSource: eventSource, mouseType: kind, mouseCursorPosition: point, mouseButton: .left)
        event?.setIntegerValueField(.mouseEventClickState, value: 1)
        event?.post(tap: .cghidEventTap)
    }
    emit(.mouseMoved, from)
    Thread.sleep(forTimeInterval: 0.06)
    emit(.leftMouseDown, from)
    Thread.sleep(forTimeInterval: 0.20)
    for step in 1...25 {
        let t = CGFloat(step) / 25
        emit(.leftMouseDragged, CGPoint(x: from.x + (to.x - from.x) * t, y: from.y + (to.y - from.y) * t))
        Thread.sleep(forTimeInterval: 0.018)
    }
    Thread.sleep(forTimeInterval: 0.25)
    emit(.leftMouseUp, to)
} else { exit(2) }
