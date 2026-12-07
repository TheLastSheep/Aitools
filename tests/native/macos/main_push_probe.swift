// Exact, actionable mainPush row inspection for an owned launcher window.
import AppKit
import ApplicationServices
import CoreGraphics

let args = CommandLine.arguments
guard args.count == 4, let pid = pid_t(args[1]), pid > 0,
      ["ready", "selected", "click"].contains(args[3]), AXIsProcessTrusted() else { exit(2) }
let expected = args[2].split(whereSeparator: { $0.isWhitespace }).joined(separator: " ")
guard NSWorkspace.shared.frontmostApplication?.processIdentifier == pid else { exit(3) }

func attribute(_ element: AXUIElement, _ name: String) -> CFTypeRef? {
    var result: CFTypeRef?
    return AXUIElementCopyAttributeValue(element, name as CFString, &result) == .success ? result : nil
}

func frame(_ element: AXUIElement) -> CGRect? {
    guard let position = attribute(element, "AXPosition"), let size = attribute(element, "AXSize"),
          CFGetTypeID(position) == AXValueGetTypeID(), CFGetTypeID(size) == AXValueGetTypeID() else { return nil }
    var point = CGPoint.zero
    var dimensions = CGSize.zero
    guard AXValueGetValue(position as! AXValue, .cgPoint, &point),
          AXValueGetValue(size as! AXValue, .cgSize, &dimensions) else { return nil }
    return CGRect(origin: point, size: dimensions)
}

let cgWindows = CGWindowListCopyWindowInfo(
    [.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID
) as? [[String: Any]] ?? []
let owned = cgWindows.filter {
    $0[kCGWindowOwnerPID as String] as? pid_t == pid
        && $0[kCGWindowName as String] as? String == "aitools"
}
guard owned.count == 1,
      let rawBounds = owned[0][kCGWindowBounds as String] as? NSDictionary,
      let bounds = CGRect(dictionaryRepresentation: rawBounds),
      let windowID = owned[0][kCGWindowNumber as String] as? UInt32 else { exit(4) }

let app = AXUIElementCreateApplication(pid)
_ = AXUIElementSetMessagingTimeout(app, 0.2)
let windows = attribute(app, "AXWindows") as? [AXUIElement] ?? []
var matches: [AXUIElement] = []
var visited = 0
var matchingWindows = 0
let deadline = Date().addingTimeInterval(3)

func visit(_ element: AXUIElement, _ depth: Int) {
    guard depth < 25, visited < 3000, Date() < deadline else { return }
    visited += 1
    let role = attribute(element, "AXRole") as? String ?? ""
    var actions: CFArray?
    _ = AXUIElementCopyActionNames(element, &actions)
    let exactName = ["AXTitle", "AXDescription", "AXValue"].contains {
        (attribute(element, $0) as? String)?.split(whereSeparator: { $0.isWhitespace })
            .joined(separator: " ") == expected
    }
    if ["AXStaticText", "AXButton", "AXListBoxOption"].contains(role), exactName,
       (actions as? [String] ?? []).contains("AXPress"),
       !matches.contains(where: { CFEqual($0, element) }) {
        matches.append(element)
    }
    for child in attribute(element, "AXChildren") as? [AXUIElement] ?? [] {
        visit(child, depth + 1)
    }
}

// Scope traversal to the AX window whose frame matches the verified CG window.
for window in windows {
    guard let position = attribute(window, "AXPosition"),
          let size = attribute(window, "AXSize"),
          CFGetTypeID(position) == AXValueGetTypeID(),
          CFGetTypeID(size) == AXValueGetTypeID() else { continue }
    var point = CGPoint.zero
    var dimensions = CGSize.zero
    guard AXValueGetValue(position as! AXValue, .cgPoint, &point),
          AXValueGetValue(size as! AXValue, .cgSize, &dimensions),
          abs(point.x - bounds.minX) < 1, abs(point.y - bounds.minY) < 1,
          abs(dimensions.width - bounds.width) < 1,
          abs(dimensions.height - bounds.height) < 1 else { continue }
    matchingWindows += 1
    visit(window, 0)
}
guard matches.count == 1 else {
    print("ax_windows=\(windows.count) matching_windows=\(matchingWindows) actionable_matches=\(matches.count) visited=\(visited)")
    exit(1)
}
guard let target = matches.first,
      let position = attribute(target, "AXPosition"),
      let size = attribute(target, "AXSize"),
      CFGetTypeID(position) == AXValueGetTypeID(),
      CFGetTypeID(size) == AXValueGetTypeID() else { exit(1) }
var point = CGPoint.zero
var dimensions = CGSize.zero
guard AXValueGetValue(position as! AXValue, .cgPoint, &point),
      AXValueGetValue(size as! AXValue, .cgSize, &dimensions),
      dimensions.width > 0, dimensions.height > 0 else { exit(4) }
let withinWindowBounds = bounds.contains(point) && bounds.contains(CGPoint(
    x: point.x + dimensions.width - 1, y: point.y + dimensions.height - 1
))
let selected = attribute(target, "AXSelected") as? Bool ?? false
guard withinWindowBounds, args[3] != "selected" || selected else { exit(1) }
// AXScrollArea ancestors are diagnostic only: WebKit need not expose every CSS
// overflow clip as an AXScrollArea. Window containment is not a clip assertion.
var scrollAncestors: [[String: Double]] = []
var ancestor = target
for _ in 0..<25 {
    guard let parent = attribute(ancestor, "AXParent"),
          CFGetTypeID(parent) == AXUIElementGetTypeID() else { break }
    let element = parent as! AXUIElement
    var owner: pid_t = 0
    guard AXUIElementGetPid(element, &owner) == .success, owner == pid,
          !CFEqual(element, ancestor) else { break }
    if attribute(element, "AXRole") as? String == "AXScrollArea", let rect = frame(element) {
        scrollAncestors.append(["x": rect.minX, "y": rect.minY,
                                "width": rect.width, "height": rect.height])
    }
    if attribute(element, "AXRole") as? String == "AXWindow" { break }
    ancestor = element
}
let report: [String: Any] = [
    "window_id": windowID, "selected": selected, "within_window_bounds": withinWindowBounds,
    "ax_scroll_ancestor_bounds": scrollAncestors, "scroll_container_clip_verified": false,
    "role": attribute(target, "AXRole") as? String ?? "unknown",
    "x": point.x, "y": point.y, "width": dimensions.width, "height": dimensions.height,
]
if let data = try? JSONSerialization.data(withJSONObject: report, options: [.sortedKeys]),
   let json = String(data: data, encoding: .utf8) { print(json) }
if args[3] == "click" {
    // These are actual pointer events, not AXPress or a post-navigation JS invocation.
    let center = CGPoint(x: point.x + dimensions.width / 2, y: point.y + dimensions.height / 2)
    for type: CGEventType in [.mouseMoved, .leftMouseDown, .leftMouseUp] {
        CGEvent(mouseEventSource: nil, mouseType: type, mouseCursorPosition: center,
                mouseButton: .left)?.post(tap: .cghidEventTap)
        Thread.sleep(forTimeInterval: 0.05)
    }
    Thread.sleep(forTimeInterval: 0.2)
}
