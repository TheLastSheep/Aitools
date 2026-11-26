import AppKit
import ApplicationServices
import Carbon
import Foundation

// Drive only an owned blank source and its corresponding test owner. No
// clipboard writes, input-source changes, AX dumps or screen captures.
private let sourceTitle = "aitools native fixture source"

private func fail(_ reason: String) -> Never {
    FileHandle.standardError.write(Data((reason + "\n").utf8))
    exit(1)
}

private func showSource() {
    let app = NSApplication.shared
    guard app.setActivationPolicy(.regular) else { fail("Could not set up fixture source") }
    let frame = NSScreen.main?.visibleFrame ?? .zero
    let window = NSWindow(contentRect: NSRect(x: frame.minX + 24, y: frame.minY + 40, width: 300, height: 85),
                          styleMask: [.titled], backing: .buffered, defer: false)
    window.title = sourceTitle
    let field = NSTextField(frame: NSRect(x: 12, y: 24, width: 276, height: 26))
    window.contentView?.addSubview(field)
    window.makeKeyAndOrderFront(nil)
    window.makeFirstResponder(field)
    app.activate()
    withExtendedLifetime(window) { app.run() }
}

private func attribute(_ element: AXUIElement, _ name: String) -> CFTypeRef? {
    var value: CFTypeRef?
    guard AXUIElementCopyAttributeValue(element, name as CFString, &value) == .success else { return nil }
    return value
}

private func atApplication(_ pid: pid_t) -> AXUIElement {
    let app = AXUIElementCreateApplication(pid)
    AXUIElementSetMessagingTimeout(app, 0.2)
    return app
}

private func find(_ element: AXUIElement, role: String, property: String, exact: String, depth: Int = 0) -> AXUIElement? {
    guard depth < 10 else { return nil }
    if (attribute(element, kAXRoleAttribute) as? String) == role,
       (attribute(element, property) as? String) == exact { return element }
    for child in attribute(element, kAXChildrenAttribute) as? [AXUIElement] ?? [] {
        if let match = find(child, role: role, property: property, exact: exact, depth: depth + 1) { return match }
    }
    return nil
}

private func inWindows(_ pid: pid_t, role: String, property: String, exact: String) -> AXUIElement? {
    for window in attribute(atApplication(pid), kAXWindowsAttribute) as? [AXUIElement] ?? [] {
        if let match = find(window, role: role, property: property, exact: exact) { return match }
    }
    return nil
}

private func isFrontmost(_ pid: pid_t) -> Bool {
    guard let session = CGSessionCopyCurrentDictionary() as? [String: Any],
          session["CGSSessionScreenIsLocked"] as? Bool != true else { return false }
    return NSWorkspace.shared.frontmostApplication?.processIdentifier == pid
}

private func until(_ duration: TimeInterval, _ check: () -> Bool) -> Bool {
    let deadline = ProcessInfo.processInfo.systemUptime + duration
    repeat {
        if check() { return true }
        RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.005))
    } while ProcessInfo.processInfo.systemUptime < deadline
    return false
}

private func activateSource(_ source: pid_t, title: String = sourceTitle) {
    func window() -> AXUIElement? {
        inWindows(source, role: kAXWindowRole, property: kAXTitleAttribute, exact: title)
    }
    guard until(3, { window() != nil }), let exactWindow = window(),
          let application = NSRunningApplication(processIdentifier: source) else { fail("Source fixture unavailable") }
    if isFrontmost(source) { return }
    _ = application.activate()
    if until(0.5, { isFrontmost(source) }) { return }
    _ = AXUIElementPerformAction(exactWindow, kAXRaiseAction as CFString)
    guard until(0.5, { isFrontmost(source) }) else {
        fail("Source fixture remained non-foreground after guarded activation; no shortcut posted")
    }
}

@discardableResult
private func preparePreviewSource(_ source: pid_t, todo: Bool, expected: String = "") -> AXUIElement {
    let title = todo ? "ToDo Quick Checklist" : sourceTitle
    activateSource(source, title: title)
    let app = atApplication(source)
    if todo {
        guard let window = inWindows(source, role: kAXWindowRole, property: kAXTitleAttribute, exact: title),
              let input = find(window, role: kAXTextFieldRole, property: kAXDescriptionAttribute, exact: "新建待办事项"),
              (attribute(input, kAXValueAttribute) as? String) == expected else {
            fail("Exact signed ToDo fixture field or its value is unavailable; no chord sent")
        }
        _ = AXUIElementSetAttributeValue(input, kAXFocusedAttribute as CFString, kCFBooleanTrue)
    }
    func focusedFixture() -> AXUIElement? {
        guard isFrontmost(source), let field = attribute(app, kAXFocusedUIElementAttribute),
              CFGetTypeID(field) == AXUIElementGetTypeID() else { return nil }
        let focused = field as! AXUIElement
        guard (attribute(focused, kAXRoleAttribute) as? String) == kAXTextFieldRole,
              (attribute(focused, kAXValueAttribute) as? String) == expected,
              !todo || (attribute(focused, kAXDescriptionAttribute) as? String) == "新建待办事项" else { return nil }
        return focused
    }
    // Focus belongs to the donor, not the candidate. Under load AppKit can
    // need longer than one window to apply it, so re-assert the same exact
    // field a bounded number of times. No chord is posted until it holds.
    for attempt in 0..<3 {
        if until(0.9, { focusedFixture() != nil }), let focused = focusedFixture() { return focused }
        guard attempt < 2 else { break }
        activateSource(source, title: title)
        if todo, let window = inWindows(source, role: kAXWindowRole, property: kAXTitleAttribute, exact: title),
           let input = find(window, role: kAXTextFieldRole, property: kAXDescriptionAttribute, exact: "新建待办事项") {
            _ = AXUIElementSetAttributeValue(input, kAXFocusedAttribute as CFString, kCFBooleanTrue)
        }
    }
    fail("Exact source field is not focused after 3 guarded attempts; no chord sent")
}

private func prepareSelectedToDo(_ source: pid_t, initialize: Bool, select: Bool) {
    let prefix = "fixture-prefix "
    let selected = "todo"
    let value = prefix + selected + " fixture-suffix"
    if initialize {
        preparePreviewSource(source, todo: true)
        let utf16 = Array(value.utf16)
        for down in [true, false] {
            guard isFrontmost(source), let event = CGEvent(keyboardEventSource: nil, virtualKey: 0, keyDown: down) else {
                fail("Exact ToDo source lost foreground before entering fixture text")
            }
            event.keyboardSetUnicodeString(stringLength: utf16.count, unicodeString: utf16)
            event.post(tap: .cghidEventTap)
        }
        guard until(1, {
            let focused = attribute(atApplication(source), kAXFocusedUIElementAttribute)
            guard let focused, CFGetTypeID(focused) == AXUIElementGetTypeID() else { return false }
            return (attribute(focused as! AXUIElement, kAXValueAttribute) as? String) == value
        }) else { fail("Owned ToDo did not receive the exact synthetic fixture text") }
    }
    let input = preparePreviewSource(source, todo: true, expected: value)
    var range = CFRange(location: prefix.utf16.count, length: select ? selected.utf16.count : 0)
    guard let axRange = AXValueCreate(.cfRange, &range),
          AXUIElementSetAttributeValue(input, kAXSelectedTextRangeAttribute as CFString, axRange) == .success,
          until(0.9, {
              guard isFrontmost(source), let actualRange = attribute(input, kAXSelectedTextRangeAttribute),
                    CFGetTypeID(actualRange) == AXValueGetTypeID() else { return false }
              var actual = CFRange()
              return AXValueGetValue(actualRange as! AXValue, .cfRange, &actual)
                  && actual.location == range.location && actual.length == range.length
                  && ((attribute(input, kAXSelectedTextAttribute) as? String) ?? "") == (select ? selected : "")
          }) else { fail("Exact foreground ToDo selection was not confirmed; no chord sent") }
}

private func send(_ code: CGKeyCode, _ flags: CGEventFlags = []) {
    guard let down = CGEvent(keyboardEventSource: nil, virtualKey: code, keyDown: true),
          let up = CGEvent(keyboardEventSource: nil, virtualKey: code, keyDown: false) else { fail("Could not build fixture key pair") }
    down.flags = flags
    up.flags = flags
    down.post(tap: .cghidEventTap)
    up.post(tap: .cghidEventTap)
}

private func requireVisibleSignedSource(_ source: pid_t) {
    guard CGPreflightScreenCaptureAccess() else { exit(2) }
    func exactSourceIsVisible() -> Bool {
        guard isFrontmost(source),
              let windows = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements],
                                                        kCGNullWindowID) as? [[String: Any]] else { return false }
        return windows.contains {
            $0[kCGWindowOwnerPID as String] as? pid_t == source &&
                $0[kCGWindowName as String] as? String == "aitools"
        }
    }
    guard until(3, exactSourceIsVisible), exactSourceIsVisible() else {
        fail("Signed fixture was not frontmost with its exact window; no input posted")
    }
}

private func postSignedChord(source: pid_t) {
    requireVisibleSignedSource(source)
    send(CGKeyCode(kVK_ANSI_J), [.maskControl, .maskShift])
    print("test chord posted")
}

private func signedWake(source: pid_t, owner: pid_t) {
    postSignedChord(source: source)
    guard until(3, { isFrontmost(owner) }) else {
        fail("Exact native owner did not become frontmost after test chord")
    }
    print("native owner frontmost")
}

private func exercise(source: pid_t, owner: pid_t) {
    // No change to the user's selected input source. A non-ASCII source is a
    // skip for this physical-keycode smoke, not evidence of IME failure.
    let sourceRef = TISCopyCurrentKeyboardInputSource().takeRetainedValue()
    guard let flag = TISGetInputSourceProperty(sourceRef, kTISPropertyInputSourceIsASCIICapable),
          CFBooleanGetValue(Unmanaged<CFBoolean>.fromOpaque(flag).takeUnretainedValue()) else {
        fail("Fixture requires the current keyboard input source to be ASCII-capable")
    }
    activateSource(source)
    guard isFrontmost(source) else { fail("Source focus changed before test shortcut") }
    send(CGKeyCode(kVK_F17), [.maskControl, .maskShift])
    guard until(2, { isFrontmost(owner) }) else { fail("Exact owner did not become frontmost after native shortcut") }
    for code in [kVK_ANSI_J, kVK_ANSI_S, kVK_ANSI_O, kVK_ANSI_N] {
        guard isFrontmost(owner) else { fail("Owner focus changed before fixture key") }
        send(CGKeyCode(code))
        RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.04))
    }
    guard until(3, { inWindows(owner, role: kAXStaticTextRole, property: kAXValueAttribute,
                               exact: "JSON Formatter & Codec") != nil }) else { fail("Exact native result label not observed through AX") }
}

let args = CommandLine.arguments
if args.dropFirst() == ["source"] {
    showSource()
} else if args.count == 4, let source = pid_t(args[2]), let owner = pid_t(args[3]),
          source > 1, owner > 1, source != owner, AXIsProcessTrusted(), CGPreflightPostEventAccess() {
    switch args[1] {
    case "exercise": exercise(source: source, owner: owner)
    case "preview-source", "preview-source-todo":
        preparePreviewSource(source, todo: args[1] == "preview-source-todo")
    case "preview-wake", "preview-wake-todo":
        preparePreviewSource(source, todo: args[1] == "preview-wake-todo")
        send(CGKeyCode(kVK_Space), [.maskAlternate])
        guard until(3, { isFrontmost(owner) }) else { fail("Signed preview owner did not become frontmost") }
    case "preview-wake-selected-todo", "preview-wake-reselect-todo", "preview-wake-unselected-todo":
        prepareSelectedToDo(source, initialize: args[1] == "preview-wake-selected-todo",
                            select: args[1] != "preview-wake-unselected-todo")
        send(CGKeyCode(kVK_Space), [.maskAlternate])
        guard until(3, { isFrontmost(owner) }) else { fail("Signed preview owner did not become frontmost") }
    case "signed-wake": signedWake(source: source, owner: owner)
    case "signed-post":
        postSignedChord(source: source)
        // CGEvent.post is asynchronous. Keep the posting client alive without
        // making the witness wait for a window that must remain hidden.
        RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.2))
    case "signed-visible": requireVisibleSignedSource(source)
    case "close":
        guard isFrontmost(owner), let close = inWindows(owner, role: kAXButtonRole, property: kAXTitleAttribute, exact: "Close"),
              AXUIElementPerformAction(close, kAXPressAction as CFString) == .success else { fail("Exact native Close button did not accept AXPress") }
    case "blur": activateSource(source)
    default: exit(2)
    }
} else {
    exit(2)
}
