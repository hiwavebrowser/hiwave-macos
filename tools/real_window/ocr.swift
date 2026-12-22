// The words in a picture and where they are, read by macOS Vision (on this machine, no network, no grant).
//   ocr <png> ...     one JSON line per file: {"file", "w", "h", "words": [{"t", "x", "y", "w", "h", "c"}]}
// Boxes are pixels from the top-left corner.
import AppKit
import Foundation
import Vision

for path in CommandLine.arguments.dropFirst() {
    var out: [String: Any] = ["file": path, "words": [[String: Any]]()]
    if let img = NSImage(contentsOfFile: path), let cg = img.cgImage(forProposedRect: nil, context: nil, hints: nil) {
        let W = Double(cg.width), H = Double(cg.height)
        out["w"] = cg.width
        out["h"] = cg.height
        let req = VNRecognizeTextRequest()
        req.recognitionLevel = .accurate
        req.usesLanguageCorrection = false
        req.recognitionLanguages = ["en-US"]
        req.minimumTextHeight = 0.008
        do {
            try VNImageRequestHandler(cgImage: cg).perform([req])
            out["words"] = (req.results ?? []).compactMap { o -> [String: Any]? in
                guard let t = o.topCandidates(1).first else { return nil }
                let b = o.boundingBox
                return ["t": t.string, "c": Double(t.confidence), "x": b.minX * W, "y": (1 - b.maxY) * H,
                        "w": b.width * W, "h": b.height * H]
            }
        } catch { out["error"] = "\(error)" }
    } else {
        out["error"] = "not a picture"
    }
    print(String(data: try! JSONSerialization.data(withJSONObject: out, options: [.sortedKeys]), encoding: .utf8)!)
}
