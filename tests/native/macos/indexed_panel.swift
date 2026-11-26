import AppKit
import Foundation

// Unbundled native view for the split-process architecture control. All search
// and indexing are performed by the owning Rust process over inherited pipes.
private struct PanelEvent: Encodable {
    let event: String
    var text: String?
    var foundFixture: Bool?

    private enum CodingKeys: String, CodingKey {
        case event, text
        case foundFixture = "found_fixture"
    }
}

private struct PanelReply: Decodable {
    struct Row: Decodable {
        let plugin: String
        let label: String
    }

    var rows: [Row]?
    var close: Bool?
    var prepare: Bool?
    var seed: String?
}

private func send(_ event: PanelEvent) {
    guard var message = try? JSONEncoder().encode(event) else { exit(2) }
    message.append(10)
    FileHandle.standardOutput.write(message)
}

private func receive() -> PanelReply {
    guard let line = readLine(),
          let reply = try? JSONDecoder().decode(PanelReply.self, from: Data(line.utf8)) else { exit(2) }
    return reply
}

private enum PanelMode: String {
    case exercise = "--exercise"
    case exerciseEditor = "--exercise-editor"
    case exerciseHandoff = "--exercise-handoff"
    case live = "--live"
}

@MainActor
private final class IndexedPanel: NSObject, NSSearchFieldDelegate, NSWindowDelegate {
    private let app = NSApplication.shared
    private let window: NSPanel
    private let search = NSSearchField()
    private let list = NSStackView()
    private let line = NSTextField(labelWithString: "Type to search")
    private let pipe = DispatchQueue(label: "indexed-panel.pipe")
    private let mode: PanelMode
    private var pendingQuery: String?
    private var lookupInFlight = false

    init(mode: PanelMode) {
        self.mode = mode
        window = NSPanel(contentRect: NSRect(x: 0, y: 0, width: 560, height: 310),
                         styleMask: [.titled, .closable], backing: .buffered, defer: false)
        super.init()
        window.title = "Indexed launcher experiment"
        window.delegate = self
        window.isReleasedWhenClosed = false
        window.center()
        search.placeholderString = "Search applications and commands"
        search.setAccessibilityLabel("Search applications and commands")
        search.delegate = self
        list.orientation = .vertical
        list.alignment = .leading
        list.spacing = 6
        let body = NSStackView(views: [search, line, list])
        body.orientation = .vertical
        body.alignment = .leading
        body.spacing = 10
        guard let content = window.contentView else { exit(2) }
        body.translatesAutoresizingMaskIntoConstraints = false
        content.addSubview(body)
        NSLayoutConstraint.activate([
            body.leadingAnchor.constraint(equalTo: content.leadingAnchor, constant: 20),
            body.trailingAnchor.constraint(equalTo: content.trailingAnchor, constant: -20),
            body.topAnchor.constraint(equalTo: content.topAnchor, constant: 16),
            search.widthAnchor.constraint(equalTo: body.widthAnchor),
        ])
    }

    func run() {
        switch mode {
        case .live:
            window.makeKeyAndOrderFront(nil)
            window.makeFirstResponder(search)
            app.activate()
            send(PanelEvent(event: "ready"))
        case .exercise:
            send(PanelEvent(event: "ready"))
            search.stringValue = "json"
            controlTextDidChange(Notification(name: NSControl.textDidChangeNotification, object: search))
        case .exerciseEditor:
            send(PanelEvent(event: "ready"))
            startFixtureQuery("json", in: prepareHiddenEditor())
        case .exerciseHandoff:
            pipe.async { [self] in
                let reply = receive()
                if reply.close == true {
                    DispatchQueue.main.async { NSApplication.shared.terminate(nil) }
                    return
                }
                guard reply.prepare == true else { exit(2) }
                DispatchQueue.main.async { self.acceptHandoff() }
            }
        }
        app.run()
    }

    private func prepareHiddenEditor() -> NSText {
        search.selectText(nil)
        guard let editor = search.currentEditor(), editor.isEditable, !window.isVisible else { exit(3) }
        return editor
    }

    private func acceptHandoff() {
        _ = prepareHiddenEditor()
        send(PanelEvent(event: "ready"))
        pipe.async { [self] in
            guard let seed = receive().seed, seed.utf8.count <= 1024 else { exit(2) }
            DispatchQueue.main.async {
                guard let editor = self.search.currentEditor(), editor.isEditable, !self.window.isVisible else { exit(3) }
                self.startFixtureQuery(seed, in: editor)
            }
        }
    }

    private func startFixtureQuery(_ text: String, in editor: NSText) {
        editor.string = text
        pendingQuery = editor.string
        startLatestQuery()
    }

    func controlTextDidChange(_ notification: Notification) {
        pendingQuery = String(decoding: search.stringValue.utf8.prefix(900), as: UTF8.self)
        startLatestQuery()
    }

    func control(_ control: NSControl, textView: NSTextView, doCommandBy selector: Selector) -> Bool {
        guard selector == #selector(NSResponder.cancelOperation(_:)) else { return false }
        window.close()
        return true
    }

    func windowWillClose(_ notification: Notification) {
        app.terminate(nil)
    }

    private func startLatestQuery() {
        guard !lookupInFlight, let text = pendingQuery else { return }
        pendingQuery = nil
        lookupInFlight = true
        pipe.async { [self] in
            send(PanelEvent(event: "query", text: text))
            guard let rows = receive().rows, rows.count <= 8 else { exit(2) }
            DispatchQueue.main.async { self.apply(rows) }
        }
    }

    private func apply(_ rows: [PanelReply.Row]) {
        lookupInFlight = false
        if pendingQuery != nil {
            startLatestQuery()
            return
        }
        for view in list.arrangedSubviews {
            list.removeArrangedSubview(view)
            view.removeFromSuperview()
        }
        for row in rows {
            let label = NSTextField(labelWithString: row.label)
            label.identifier = NSUserInterfaceItemIdentifier(row.plugin)
            label.lineBreakMode = .byTruncatingTail
            list.addArrangedSubview(label)
        }
        line.stringValue = rows.isEmpty ? "No matching commands" : "Search results"
        if mode != .live {
            let found = list.arrangedSubviews.compactMap { $0 as? NSTextField }.contains {
                $0.identifier?.rawValue == "json-codec" && $0.stringValue == "JSON Formatter & Codec"
            }
            send(PanelEvent(event: "rendered", foundFixture: found))
            pipe.async {
                guard receive().close == true else { exit(2) }
                DispatchQueue.main.async { NSApplication.shared.terminate(nil) }
            }
        }
    }
}

MainActor.assumeIsolated {
    guard CommandLine.arguments.count == 2, let mode = PanelMode(rawValue: CommandLine.arguments[1]) else { exit(2) }
    if mode == .live {
        guard let session = CGSessionCopyCurrentDictionary() as? [String: Any],
              session["CGSSessionScreenIsLocked"] as? Bool != true else { exit(2) }
    }
    let app = NSApplication.shared
    app.setActivationPolicy(.accessory)
    let panel = IndexedPanel(mode: mode)
    withExtendedLifetime(panel) { panel.run() }
}
