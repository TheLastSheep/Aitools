import AppKit
import WebKit

// No presentation, system clipboard, plugin code, or navigation to remote URLs.
@MainActor
final class LoadProbe: NSObject, WKNavigationDelegate {
    var outcome: Bool?

    func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
        webView.evaluateJavaScript("""
            (() => {
                const field = document.getElementById('fixture');
                if (!field) return '';
                field.value = 'json';
                return field.value;
            })()
            """) { value, error in
            self.outcome = error == nil && (value as? String) == "json"
        }
    }

    func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
        outcome = false
    }

    func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) {
        outcome = false
    }
}

@MainActor
func run(mode: String) {
    let app = NSApplication.shared
    app.setActivationPolicy(.accessory)
    app.finishLaunching()
    let frame = NSRect(x: 0, y: 0, width: 800, height: 58)

    func runLoopStep() {
        RunLoop.current.run(until: Date().addingTimeInterval(0.02))
    }

    func checkpoint(_ phase: String, _ elapsed: Double = 0) {
        print("\(phase) \(elapsed)")
        fflush(stdout)
        let until = ProcessInfo.processInfo.systemUptime + 4.2
        while ProcessInfo.processInfo.systemUptime < until { runLoopStep() }
    }

    checkpoint("before")
    for cycle in 1...2 {
        weak var oldView: WKWebView?
        weak var oldWindow: NSWindow?
        autoreleasepool {
            let start = ProcessInfo.processInfo.systemUptime
            let window = NSWindow(contentRect: frame, styleMask: [.borderless], backing: .buffered, defer: false)
            window.isReleasedWhenClosed = false
            oldWindow = window
            if mode == "webkit" {
                let config = WKWebViewConfiguration()
                config.websiteDataStore = .nonPersistent()
                let view = WKWebView(frame: frame, configuration: config)
                let delegate = LoadProbe()
                oldView = view
                window.contentView = view
                view.navigationDelegate = delegate
                view.loadHTMLString("<!doctype html><title>Local fixture</title><input id='fixture'>", baseURL: nil)
                let deadline = start + 8
                while delegate.outcome == nil && ProcessInfo.processInfo.systemUptime < deadline {
                    runLoopStep()
                }
                guard delegate.outcome == true else { exit(3) }
                view.navigationDelegate = nil
            }
            guard !window.isVisible else { exit(4) }
            let elapsed = (ProcessInfo.processInfo.systemUptime - start) * 1000
            checkpoint("attached-\(cycle)", elapsed)
            window.contentView = nil
            window.close()
        }
        let releaseDeadline = ProcessInfo.processInfo.systemUptime + 5
        while (oldView != nil || oldWindow != nil) && ProcessInfo.processInfo.systemUptime < releaseDeadline {
            runLoopStep()
        }
        guard oldView == nil && oldWindow == nil else { exit(5) }
        checkpoint("released-\(cycle)")
    }
}

@main
struct RecycleProbe {
    @MainActor
    static func main() {
        guard CommandLine.arguments.count == 2,
              ["appkit", "webkit"].contains(CommandLine.arguments[1]) else { exit(2) }
        run(mode: CommandLine.arguments[1])
    }
}
