import AppKit
import QuartzCore

// A strictly hidden test client. It is not a production input implementation.
@MainActor
private final class KeyClient: NSView, @preconcurrency NSTextInputClient {
    private let textLayer = CATextLayer()
    private(set) var text = ""
    private var marked = NSRange(location: NSNotFound, length: 0)
    private var selected = NSRange(location: 0, length: 0)

    override var acceptsFirstResponder: Bool { true }

    override init(frame: NSRect) {
        super.init(frame: frame)
        wantsLayer = true
        textLayer.frame = bounds
        layer?.addSublayer(textLayer)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("fixture has no NSCoder form") }

    private func update(_ content: Any, replacementRange: NSRange) -> NSRange {
        let value = (content as? NSAttributedString)?.string ?? (content as? String ?? "")
        let source = text as NSString
        let range = replacementRange.location != NSNotFound ? replacementRange : (hasMarkedText() ? marked : selected)
        guard range.location <= source.length, range.length <= source.length - range.location else { exit(3) }
        text = source.replacingCharacters(in: range, with: value)
        textLayer.string = text
        return NSRange(location: range.location, length: value.utf16.count)
    }

    func insertText(_ string: Any, replacementRange: NSRange) {
        let edited = update(string, replacementRange: replacementRange)
        unmarkText()
        selected = NSRange(location: NSMaxRange(edited), length: 0)
    }

    func setMarkedText(_ string: Any, selectedRange: NSRange, replacementRange: NSRange) {
        marked = update(string, replacementRange: replacementRange)
        let start = min(marked.length, selectedRange.location)
        selected = NSRange(location: marked.location + start, length: min(marked.length - start, selectedRange.length))
    }

    func unmarkText() { marked = NSRange(location: NSNotFound, length: 0) }
    func hasMarkedText() -> Bool { marked.location != NSNotFound }
    func markedRange() -> NSRange { marked }
    func selectedRange() -> NSRange { selected }
    func validAttributesForMarkedText() -> [NSAttributedString.Key] { [] }
    func attributedSubstring(forProposedRange range: NSRange, actualRange: NSRangePointer?) -> NSAttributedString? {
        let source = text as NSString
        guard range.location <= source.length, range.length <= source.length - range.location else { return nil }
        actualRange?.pointee = range
        return NSAttributedString(string: source.substring(with: range))
    }
    func firstRect(forCharacterRange range: NSRange, actualRange: NSRangePointer?) -> NSRect {
        actualRange?.pointee = range
        return .zero // This probe never shows an input or candidate window.
    }
    func characterIndex(for point: NSPoint) -> Int { NSNotFound }
    override func doCommand(by selector: Selector) {}
}

private enum Mode: String {
    case direct, focus, characters, context, activate, handle, interpret
}

@MainActor
private func checkpoint(_ phase: String, elapsed: Double = 0) {
    print("\(phase) \(elapsed)")
    fflush(stdout)
    RunLoop.current.run(until: Date().addingTimeInterval(4.2))
}

@MainActor
private func keyEvents(_ window: NSWindow) -> [NSEvent] {
    [("j", 38), ("s", 1), ("o", 31), ("n", 45)].map { key, code in
        guard let event = NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: [], timestamp: 0,
                                           windowNumber: window.windowNumber, context: nil, characters: key,
                                           charactersIgnoringModifiers: key, isARepeat: false, keyCode: UInt16(code)) else {
            exit(4)
        }
        return event
    }
}

@MainActor
private func run(_ mode: Mode) {
    let app = NSApplication.shared
    guard app.setActivationPolicy(.accessory) else { exit(2) }
    app.finishLaunching()
    let frame = NSRect(x: 0, y: 0, width: 560, height: 120)
    let panel = NSPanel(contentRect: frame, styleMask: [.titled], backing: .buffered, defer: false)
    panel.isReleasedWhenClosed = false
    guard let root = panel.contentView else { exit(2) }
    weak var oldClient: KeyClient?
    checkpoint("before")
    autoreleasepool {
        let started = ProcessInfo.processInfo.systemUptime
        let client = KeyClient(frame: frame)
        oldClient = client
        root.addSubview(client)
        if mode != .direct {
            guard panel.makeFirstResponder(client), panel.firstResponder === client else { exit(3) }
        }
        let noRange = NSRange(location: NSNotFound, length: 0)
        var inputContext: NSTextInputContext?
        switch mode {
        case .direct, .focus:
            client.insertText("json", replacementRange: noRange)
        case .characters:
            for event in keyEvents(panel) {
                guard let value = event.characters else { exit(4) }
                client.insertText(value, replacementRange: noRange)
            }
        case .context, .activate, .handle:
            let context = NSTextInputContext(client: client)
            inputContext = context
            if mode != .context { context.activate() }
            if mode == .handle {
                for event in keyEvents(panel) {
                    guard context.handleEvent(event) else { exit(8) }
                }
            } else {
                client.insertText("json", replacementRange: noRange)
            }
        case .interpret:
            client.interpretKeyEvents(keyEvents(panel))
        }
        guard !panel.isVisible, client.text == "json" else { exit(6) }
        withExtendedLifetime(inputContext) {
            checkpoint("used", elapsed: (ProcessInfo.processInfo.systemUptime - started) * 1000)
        }
        if mode == .activate || mode == .handle { inputContext?.deactivate() }
        guard panel.makeFirstResponder(nil) else { exit(7) }
        client.removeFromSuperview()
    }
    guard !panel.isVisible, root.subviews.isEmpty, oldClient == nil else { exit(7) }
    checkpoint("released")
    panel.close()
}

@main
private struct InputProbe {
    @MainActor
    static func main() {
        guard CommandLine.arguments.count == 2,
              let mode = Mode(rawValue: CommandLine.arguments[1]) else { exit(2) }
        run(mode)
    }
}
