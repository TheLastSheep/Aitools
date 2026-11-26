import AppKit
import Vision

let args = CommandLine.arguments
guard args.count == 3 else { exit(2) }
let url = URL(fileURLWithPath: args[2])
switch args[1] {
case "generate":
    let image = NSImage(size: .init(width: 1000, height: 180), flipped: false) { rect in
        NSColor.white.setFill()
        rect.fill()
        ("NATIVE OCR SAMPLE 7342" as NSString).draw(at: .init(x: 40, y: 56), withAttributes: [
            .foregroundColor: NSColor.black,
            .font: NSFont.monospacedSystemFont(ofSize: 56, weight: .bold),
        ])
        return true
    }
    guard let tiff = image.tiffRepresentation, let bitmap = NSBitmapImageRep(data: tiff),
          let png = bitmap.representation(using: .png, properties: [:]) else { exit(2) }
    try png.write(to: url)
case "recognize":
    let request = VNRecognizeTextRequest()
    request.recognitionLevel = .accurate
    request.recognitionLanguages = ["en-US"]
    try VNImageRequestHandler(url: url).perform([request])
    print((request.results ?? []).compactMap { $0.topCandidates(1).first?.string }.joined(separator: "\n"))
default:
    exit(2)
}
