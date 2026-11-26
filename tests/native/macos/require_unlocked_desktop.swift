import CoreGraphics
import Foundation

// A locked desktop can expose AX elements and receive a hotkey callback while
// rejecting clicks and source activation. Never interpret that as app failure.
let session = CGSessionCopyCurrentDictionary() as? [String: Any]
let failure: String?
if let session {
    failure = (session["CGSSessionScreenIsLocked"] as? Bool == true)
        ? "Native GUI verification requires an unlocked macOS desktop."
        : nil
} else {
    failure = "Native GUI verification requires an active macOS desktop session."
}
if let failure {
    FileHandle.standardError.write(Data((failure + "\n").utf8))
    exit(2)
}
