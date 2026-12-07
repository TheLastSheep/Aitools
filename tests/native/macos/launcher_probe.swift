import AppKit
import ApplicationServices
import Carbon
import Foundation

// Probe a single owned candidate, never dump the accessibility tree to stdout.
let args = CommandLine.arguments
func emit(_ key: CGKeyCode, _ down: Bool, _ flags: CGEventFlags = [], text: [UInt16] = []) {
    let event = CGEvent(keyboardEventSource: nil, virtualKey: key, keyDown: down)
    event?.flags = flags
    if !text.isEmpty { event?.keyboardSetUnicodeString(stringLength: text.count, unicodeString: text) }
    event?.post(tap: .cghidEventTap)
}

func inputId(_ source: TISInputSource) -> String {
    guard let value = TISGetInputSourceProperty(source, kTISPropertyInputSourceID) else { return "" }
    return Unmanaged<CFString>.fromOpaque(value).takeUnretainedValue() as String
}

func checkFront(_ pid: pid_t) {
    guard NSWorkspace.shared.frontmostApplication?.processIdentifier == pid else { exit(3) }
}

func attribute(_ element: AXUIElement, _ name: String) -> CFTypeRef? {
    var value: CFTypeRef?
    guard AXUIElementCopyAttributeValue(element, name as CFString, &value) == .success else { return nil }
    return value
}

func findElement(_ element: AXUIElement, _ role: String, _ expected: String,
                 exactValue: Bool, depth: Int = 0) -> AXUIElement? {
    guard depth < 20 else { return nil }
    let actualRole = attribute(element, "AXRole") as? String
    if actualRole == role {
        if exactValue {
            if (attribute(element, "AXValue") as? String) == expected { return element }
        } else {
            let labels = ["AXTitle", "AXDescription", "AXValue", "AXPlaceholderValue"]
            if labels.contains(where: { (attribute(element, $0) as? String)?.localizedCaseInsensitiveContains(expected) == true }) {
                return element
            }
        }
    }
    let children = attribute(element, "AXChildren") as? [AXUIElement] ?? []
    for child in children {
        if let match = findElement(child, role, expected, exactValue: exactValue, depth: depth + 1) { return match }
    }
    return nil
}

func findInWindows(_ pid: pid_t, _ role: String, _ expected: String, exactValue: Bool = false) -> AXUIElement? {
    let app = AXUIElementCreateApplication(pid)
    _ = AXUIElementSetMessagingTimeout(app, 0.3)
    let windows = attribute(app, "AXWindows") as? [AXUIElement] ?? []
    for window in windows {
        if let match = findElement(window, role, expected, exactValue: exactValue) { return match }
    }
    return nil
}

func click(_ element: AXUIElement) -> Bool {
    guard let position = attribute(element, "AXPosition"), let size = attribute(element, "AXSize"),
        CFGetTypeID(position) == AXValueGetTypeID(), CFGetTypeID(size) == AXValueGetTypeID() else { return false }
    var point = CGPoint.zero
    var bounds = CGSize.zero
    guard AXValueGetValue(position as! AXValue, .cgPoint, &point),
        AXValueGetValue(size as! AXValue, .cgSize, &bounds), bounds.height > 0 else { return false }
    point.x += max(1, bounds.width / 2)
    point.y += bounds.height / 2
    for type: CGEventType in [.mouseMoved, .leftMouseDown, .leftMouseUp] {
        CGEvent(mouseEventSource: nil, mouseType: type, mouseCursorPosition: point, mouseButton: .left)?.post(tap: .cghidEventTap)
        Thread.sleep(forTimeInterval: 0.05)
    }
    return true
}

// Classify an exact-value miss without printing any accessibility value.
func diagnoseValue(_ pid: pid_t, _ role: String, _ expected: String) -> String {
    let app = AXUIElementCreateApplication(pid)
    _ = AXUIElementSetMessagingTimeout(app, 0.3)
    var windows: CFTypeRef?
    let status = AXUIElementCopyAttributeValue(app, "AXWindows" as CFString, &windows)
    guard status == .success, let list = windows as? [AXUIElement] else { return "windows-error \(status.rawValue)" }
    var roles = 0, failures = 0
    func visit(_ element: AXUIElement, _ depth: Int) -> Bool {
        guard depth < 20 else { return false }
        var role: CFTypeRef?
        let roleStatus = AXUIElementCopyAttributeValue(element, "AXRole" as CFString, &role)
        if roleStatus != .success && roleStatus != .noValue && roleStatus != .attributeUnsupported { failures += 1 }
        if role as? String == role_ {
            roles += 1
            var value: CFTypeRef?
            let valueStatus = AXUIElementCopyAttributeValue(element, "AXValue" as CFString, &value)
            if valueStatus == .success && value as? String == expected { return true }
            if valueStatus != .success && valueStatus != .noValue { failures += 1 }
        }
        var children: CFTypeRef?
        let childStatus = AXUIElementCopyAttributeValue(element, "AXChildren" as CFString, &children)
        if childStatus != .success && childStatus != .noValue && childStatus != .attributeUnsupported { failures += 1 }
        return (children as? [AXUIElement] ?? []).contains { visit($0, depth + 1) }
    }
    let role_ = role
    if list.contains(where: { visit($0, 0) }) { return "match" }
    return "windows=\(list.count) role_matches=\(roles) ax_failures=\(failures)"
}

guard args.count > 1 else { exit(2) }
switch args[1] {
case "permissions":
    exit(AXIsProcessTrusted() && CGPreflightPostEventAccess() && CGPreflightScreenCaptureAccess() ? 0 : 2)
case "ax-permission":
    exit(AXIsProcessTrusted() ? 0 : 2)
case "input":
    print(inputId(TISCopyCurrentKeyboardInputSource().takeRetainedValue()))
    if args.count == 3 {
        if args[2] == "ascii" {
            TISSelectInputSource(TISCopyCurrentASCIICapableKeyboardInputSource().takeRetainedValue())
        } else {
            let sources = TISCreateInputSourceList(nil, false).takeRetainedValue() as NSArray
            for case let source as TISInputSource in sources where inputId(source) == args[2] {
                TISSelectInputSource(source)
                break
            }
        }
    }
case "visible":
    let windows = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID)
        as? [[String: Any]] ?? []
    let visible = windows.contains {
        $0["kCGWindowOwnerPID"] as? Int == Int(args[2]) && $0["kCGWindowName"] as? String == "aitools"
    }
    exit(visible ? 0 : 1)
case "launcher-window", "native-panel":
    guard (3...4).contains(args.count), let pid = pid_t(args[2]), pid > 0,
          CGPreflightScreenCaptureAccess(),
          let windows = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID)
              as? [[String: Any]] else { exit(2) }
    let expectedID = args.count == 4 ? UInt32(args[3]) : nil
    if args.count == 4 && (expectedID == nil || expectedID == 0) { exit(2) }
    let matches = windows.filter {
        guard $0[kCGWindowOwnerPID as String] as? pid_t == pid else { return false }
        let name = $0[kCGWindowName as String] as? String
        let id = $0[kCGWindowNumber as String] as? UInt32
        if let expectedID = expectedID, args[1] == "native-panel" { return expectedID == id }
        let title = args[1] == "native-panel" ? "aitools Native Wake Control" : "aitools"
        return name == title || (expectedID != nil && expectedID == id)
    }
    if matches.isEmpty { exit(1) }
    guard matches.count == 1, let id = matches[0][kCGWindowNumber as String] as? UInt32, id > 0 else { exit(2) }
    print(id)
case "activate":
    _ = NSRunningApplication(processIdentifier: Int32(args[2])!)?.activate()
case "ax":
    exit(findInWindows(Int32(args[2])!, args[3], args[4]) == nil ? 1 : 0)
case "ax-value":
    guard args.count == 5, let pid = pid_t(args[2]), pid > 0, AXIsProcessTrusted() else { exit(2) }
    exit(findInWindows(pid, args[3], args[4], exactValue: true) == nil ? 1 : 0)
case "ax-diagnose":
    guard args.count == 5, let pid = pid_t(args[2]), pid > 0, AXIsProcessTrusted() else { exit(2) }
    print(diagnoseValue(pid, args[3], args[4]))
case "press-plugin-language":
    guard args.count == 4, let pid = pid_t(args[2]), pid > 0, AXIsProcessTrusted(),
          ["English", "简体中文"].contains(args[3]),
          let element = findInWindows(pid, "AXButton", args[3]),
          ["AXTitle", "AXDescription", "AXValue"].contains(where: {
              (attribute(element, $0) as? String) == args[3]
          }) else { exit(1) }
    exit(AXUIElementPerformAction(element, kAXPressAction as CFString) == .success ? 0 : 1)
case "pasteboard-generation":
    guard args.count == 2 else { exit(2) }
    print(NSPasteboard.general.changeCount)
case "preview-selection-chip":
    guard args.count >= 4, let pid = pid_t(args[2]), pid > 0, AXIsProcessTrusted(),
          ["选区：todo", "清除选区"].contains(args[3]) else { exit(2) }
    checkFront(pid)
    guard let element = findInWindows(pid, "AXButton", args[3]),
          (attribute(element, "AXTitle") as? String) == args[3] else { exit(1) }
    if args.count == 5 && args[4] == "press" {
        exit(AXUIElementPerformAction(element, kAXPressAction as CFString) == .success ? 0 : 1)
    }
    exit(args.count == 4 ? 0 : 2)
case "close-owned-window":
    guard args.count == 5, let pid = pid_t(args[2]), pid > 0, AXIsProcessTrusted() else { exit(2) }
    let app = AXUIElementCreateApplication(pid)
    _ = AXUIElementSetMessagingTimeout(app, 0.3)
    guard let windows = attribute(app, kAXWindowsAttribute as String) as? [AXUIElement] else { exit(1) }
    let matching = windows.filter { findElement($0, args[3], args[4], exactValue: false) != nil }
    guard matching.count == 1,
          let button = attribute(matching[0], kAXCloseButtonAttribute as String),
          CFGetTypeID(button) == AXUIElementGetTypeID() else { exit(1) }
    exit(AXUIElementPerformAction(button as! AXUIElement, kAXPressAction as CFString) == .success ? 0 : 1)
case "focus-owned-field":
    guard args.count == 5, let pid = pid_t(args[2]), pid > 0, AXIsProcessTrusted() else { exit(2) }
    checkFront(pid)
    guard let element = findInWindows(pid, args[3], args[4]) else { exit(1) }
    if AXUIElementSetAttributeValue(element, kAXFocusedAttribute as CFString, kCFBooleanTrue) != .success {
        guard click(element) else { exit(1) }
    }
case "focus-input":
    let pid = Int32(args[2])!
    checkFront(pid)
    guard let element = findInWindows(pid, "AXComboBox", args[3]) else { exit(1) }
    if AXUIElementSetAttributeValue(element, kAXFocusedAttribute as CFString, kCFBooleanTrue) != .success {
        guard click(element) else { exit(1) }
    }
case "set-input":
    let pid = Int32(args[2])!
    checkFront(pid)
    guard let element = findInWindows(pid, "AXComboBox", args[3]) else { exit(1) }
    let result = AXUIElementSetAttributeValue(element, kAXValueAttribute as CFString, args[4] as CFString)
    exit(result == .success ? 0 : 1)
case "option-space":
    emit(58, true, .maskAlternate)
    Thread.sleep(forTimeInterval: 0.04)
    emit(49, true, .maskAlternate)
    Thread.sleep(forTimeInterval: 0.04)
    emit(49, false, .maskAlternate)
    emit(58, false)
    // Keep the test sender alive through delivery; its process may otherwise exit
    // before the window server finishes dispatching the synthetic chord.
    Thread.sleep(forTimeInterval: 0.2)
case "keys":
    let pid = Int32(args[2])!
    for key in args.dropFirst(3) {
        checkFront(pid)
        let code = UInt16(key)!
        emit(code, true)
        emit(code, false)
        Thread.sleep(forTimeInterval: 0.11)
    }
case "replace-owned-field":
    guard args.count == 5, let pid = pid_t(args[2]), pid > 0, AXIsProcessTrusted() else { exit(2) }
    checkFront(pid)
    guard let field = findInWindows(pid, "AXTextField", args[3], exactValue: true),
          (attribute(field, kAXFocusedAttribute as String) as? Bool) == true else { exit(1) }
    if !args[3].isEmpty {
        var whole = CFRange(location: 0, length: args[3].utf16.count)
        guard let selection = AXValueCreate(.cfRange, &whole),
              AXUIElementSetAttributeValue(field, kAXSelectedTextRangeAttribute as CFString, selection) == .success,
              let confirmed = attribute(field, kAXSelectedTextRangeAttribute as String),
              CFGetTypeID(confirmed) == AXValueGetTypeID() else { exit(4) }
        var measured = CFRange()
        guard AXValueGetValue(confirmed as! AXValue, .cfRange, &measured),
              measured.location == whole.location, measured.length == whole.length else { exit(4) }
    }
    checkFront(pid)
    let text = Array(args[4].utf16)
    if text.isEmpty {
        emit(CGKeyCode(kVK_Delete), true)
        emit(CGKeyCode(kVK_Delete), false)
    } else {
        emit(0, true, text: text)
        emit(0, false, text: text)
    }
    Thread.sleep(forTimeInterval: 0.2)
case "text":
    checkFront(Int32(args[2])!)
    let text = Array(args[3].utf16)
    emit(0, true, text: text)
    emit(0, false, text: text)
    // Keep the sender alive while WindowServer dispatches the Unicode events.
    Thread.sleep(forTimeInterval: 0.2)
default:
    exit(2)
}
