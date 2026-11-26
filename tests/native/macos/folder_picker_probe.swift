import AppKit
import ApplicationServices

// Report only the owned window IDs and operate on the marked fixture picker.
func visibleIDs(_ pid: pid_t) -> Set<UInt32> {
    let rows = CGWindowListCopyWindowInfo(
        [.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID
    ) as? [[String: Any]] ?? []
    return Set(rows.compactMap { row in
        guard row[kCGWindowOwnerPID as String] as? pid_t == pid else { return nil }
        return row[kCGWindowNumber as String] as? UInt32
    })
}

func read(_ node: AXUIElement, _ key: String) -> CFTypeRef? {
    var value: CFTypeRef?
    return AXUIElementCopyAttributeValue(node, key as CFString, &value) == .success ? value : nil
}

func asElement(_ value: CFTypeRef?) -> AXUIElement? {
    guard let value, CFGetTypeID(value) == AXUIElementGetTypeID() else { return nil }
    return (value as! AXUIElement)
}

func labels(_ node: AXUIElement) -> [String] {
    ["AXTitle", "AXValue", "AXDescription", "AXHelp"].compactMap { read(node, $0) as? String }
}

struct OwnedPicker {
    let pid: pid_t
    let windowIDs: Set<UInt32>
    let name: String

    func ownsForeground() -> Bool {
        NSWorkspace.shared.frontmostApplication?.processIdentifier == pid && visibleIDs(pid) == windowIDs
    }

    func owns(_ node: AXUIElement) -> Bool {
        var actual: pid_t = 0
        return AXUIElementGetPid(node, &actual) == .success && actual == pid
    }

    func nodes(_ roots: [AXUIElement], limit: Int) -> [AXUIElement] {
        var queue = Array(roots.filter(owns).prefix(limit))
        var cursor = 0
        while cursor < queue.count && queue.count < limit {
            let children = read(queue[cursor], "AXChildren") as? [AXUIElement] ?? []
            for child in children.prefix(limit - queue.count) where owns(child) {
                if !queue.contains(where: { CFEqual($0, child) }) { queue.append(child) }
            }
            cursor += 1
        }
        return queue
    }

    func sheet(_ app: AXUIElement) -> AXUIElement? {
        var candidates: [AXUIElement] = []
        func add(_ node: AXUIElement) {
            guard owns(node), read(node, "AXRole") as? String == "AXSheet",
                  !candidates.contains(where: { CFEqual($0, node) }) else { return }
            candidates.append(node)
        }
        if let focused = asElement(read(app, "AXFocusedWindow")) { add(focused) }
        for window in read(app, "AXWindows") as? [AXUIElement] ?? [] {
            add(window)
            for key in ["AXSheets", "AXChildren"] {
                for child in read(window, key) as? [AXUIElement] ?? [] { add(child) }
            }
        }
        return candidates.count == 1 ? candidates.first : nil
    }

    func markedContents(_ app: AXUIElement, _ marker: String) -> [AXUIElement]? {
        guard ownsForeground(), let picker = sheet(app) else { return nil }
        let contents = nodes([picker], limit: 300)
        let matchesMarker = contents.contains { node in
            let role = read(node, "AXRole") as? String
            return (role == "AXSheet" || role == "AXStaticText") && labels(node).contains(marker)
        }
        return matchesMarker ? contents : nil
    }

    func selectOrAccept() -> Int32 {
        let app = AXUIElementCreateApplication(pid)
        _ = AXUIElementSetMessagingTimeout(app, 0.15)
        guard let contents = markedContents(app, "aitools folder success fixture") else { return 1 }
        let files = contents.filter { node in
            let role = read(node, "AXRole") as? String
            return (role == "AXStaticText" || role == "AXTextField") && labels(node).contains(name)
        }
        guard files.count == 1, let label = files.first else { return 1 }
        var selected: [AXUIElement] = contents.flatMap { read($0, "AXSelectedRows") as? [AXUIElement] ?? [] }
        selected += contents.filter { read($0, "AXRole") as? String == "AXRow" && read($0, "AXSelected") as? Bool == true }
        if !nodes(selected, limit: 35).contains(where: { labels($0).contains(name) }) {
            var ancestor: AXUIElement? = label
            for _ in 0..<5 {
                guard let node = ancestor, owns(node) else { break }
                if read(node, "AXRole") as? String == "AXRow" {
                    guard ownsForeground() else { return 1 }
                    _ = AXUIElementSetAttributeValue(node, kAXSelectedAttribute as CFString, kCFBooleanTrue)
                    break
                }
                ancestor = asElement(read(node, "AXParent"))
            }
            return 1 // Observe the actual selection in a fresh call before accepting.
        }
        return press(contents, ["Open", "打开", "Choose", "选取", "选择"])
    }

    func selectBothOrAccept(_ otherName: String) -> Int32 {
        let app = AXUIElementCreateApplication(pid)
        _ = AXUIElementSetMessagingTimeout(app, 0.15)
        guard let contents = markedContents(app, "aitools multi-folder success fixture") else { return 4 }
        let requested = Set([name, otherName])
        func names(_ rows: [AXUIElement]) -> Set<String> {
            Set(nodes(rows, limit: 35).flatMap(labels)).intersection(requested)
        }
        let candidates = contents.compactMap { table -> (AXUIElement, [AXUIElement])? in
            guard let rows = read(table, "AXRows") as? [AXUIElement] else { return nil }
            let matches = rows.prefix(80).filter { row in !names([row]).isEmpty }
            guard matches.count == 2, matches.allSatisfy(owns), names(matches) == requested else { return nil }
            return (table, matches)
        }
        let writable = candidates.filter { table, _ in
            var settable = DarwinBoolean(false)
            return AXUIElementIsAttributeSettable(table, kAXSelectedRowsAttribute as CFString, &settable) == .success
                && settable.boolValue
        }
        guard candidates.count > 0 else { return 10 }
        guard writable.count == 1, let (table, matches) = writable.first else { return 11 }
        guard ownsForeground() else { return 3 }
        let selected = read(table, "AXSelectedRows") as? [AXUIElement] ?? []
        if selected.count != 2 || names(selected) != requested {
            let set = AXUIElementSetAttributeValue(table, kAXSelectedRowsAttribute as CFString, matches as CFArray)
            return set == .success ? 7 : 8
        }
        return press(contents, ["Open", "打开", "Choose", "选取", "选择"])
    }

    func nameOrSave() -> Int32 {
        let app = AXUIElementCreateApplication(pid)
        _ = AXUIElementSetMessagingTimeout(app, 0.15)
        guard ownsForeground() else { return 3 }
        guard let contents = markedContents(app, "aitools save success fixture") else { return 4 }
        guard let focused = asElement(read(app, "AXFocusedUIElement")), owns(focused),
              contents.contains(where: { CFEqual($0, focused) }) else { return 5 }
        guard read(focused, "AXRole") as? String == "AXTextField",
              ownsForeground() else { return 6 }
        if read(focused, "AXValue") as? String != name {
            let set = AXUIElementSetAttributeValue(focused, kAXValueAttribute as CFString, name as CFString)
            return set == .success ? 7 : 8 // Observe the filename again before accepting.
        }
        return press(contents, ["Save", "存储", "保存"]) == 0 ? 0 : 9
    }

    func press(_ contents: [AXUIElement], _ acceptable: [String]) -> Int32 {
        let buttons = contents.filter { node in
            read(node, "AXRole") as? String == "AXButton" && read(node, "AXEnabled") as? Bool == true &&
                labels(node).contains(where: { acceptable.contains($0) })
        }
        guard buttons.count == 1, let button = buttons.first, ownsForeground() else { return 1 }
        let result = AXUIElementPerformAction(button, kAXPressAction as CFString)
        // A closing modal can invalidate the element before the action reply.
        // The driver still requires the exact folder path to reach the guest.
        return result == .success || result == .cannotComplete ? 0 : 1
    }
}

let args = CommandLine.arguments
guard args.count >= 3, let pid = pid_t(args[2]), pid > 1, CGPreflightScreenCaptureAccess() else { exit(2) }
if args[1] == "ids", args.count == 3 {
    for id in visibleIDs(pid).sorted() { print(id) }
    exit(0)
}
guard args.count == 6, let first = UInt32(args[3]), let second = UInt32(args[4]),
      first != second, AXIsProcessTrusted() else { exit(2) }
let path = URL(fileURLWithPath: args[5])
let parent = path.deletingLastPathComponent().resolvingSymlinksInPath()
let temporaryRoot = URL(fileURLWithPath: "/private/tmp", isDirectory: true).resolvingSymlinksInPath()
guard parent.deletingLastPathComponent().path == temporaryRoot.path,
      parent.lastPathComponent.hasPrefix("aitools-folder-pick-") else { exit(2) }
let picker = OwnedPicker(pid: pid, windowIDs: [first, second], name: path.lastPathComponent)
let files = FileManager.default
switch args[1] {
case "open", "multi":
    func isFolder(_ url: URL) -> Bool {
        var isDirectory: ObjCBool = false
        return files.fileExists(atPath: url.path, isDirectory: &isDirectory) && isDirectory.boolValue
    }
    guard picker.name == "fixture-folder", isFolder(path) else { exit(2) }
    if args[1] == "multi" {
        let peer = parent.appendingPathComponent("fixture-folder-two", isDirectory: true)
        guard isFolder(peer) else { exit(2) }
        exit(picker.selectBothOrAccept(peer.lastPathComponent))
    }
    exit(picker.selectOrAccept())
case "save":
    guard picker.name == "fixture-save.txt", !files.fileExists(atPath: path.path) else { exit(2) }
    exit(picker.nameOrSave())
default:
    exit(2)
}
