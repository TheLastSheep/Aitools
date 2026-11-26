import AppKit
import WebKit

// Hidden-window control: run the same executable with and without a WKWebView.
// Neither mode actually activates the app or touches launcher state.
let application = NSApplication.shared
application.setActivationPolicy(.accessory)
let bounds = NSRect(x: 0, y: 0, width: 800, height: 58)
let window = NSWindow(contentRect: bounds, styleMask: [.borderless], backing: .buffered, defer: false)
if CommandLine.arguments.contains("webkit") {
    let webview = WKWebView(frame: bounds)
    window.contentView = webview
    webview.loadHTMLString("<!doctype html><title>RSS probe</title><input>", baseURL: nil)
}
withExtendedLifetime(window) { application.run() }
