// Records one app's main window to an H.264 MP4, until it gets SIGINT or SIGTERM.
//   swiftc -O scripts/record-window.swift -o record-window
//   record-window <pid> <out.mp4> [fps=30] [scale=2]
//   record-window --check          exit 0 if recording is allowed
// It captures the window itself (CGWindowListCreateImage), so other windows on top don't show,
// and nothing else on the screen is recorded. Needs Screen Recording permission for whatever
// runs it. Used by scripts/demo-app.sh.
import AVFoundation
import CoreGraphics
import Foundation

let args = CommandLine.arguments
// --check: exit 0 if this process may record the screen; otherwise ask macOS to list the terminal
// app under Screen Recording, and explain.
if args.count == 2 && args[1] == "--check" {
    if CGPreflightScreenCaptureAccess() { exit(0) }
    _ = CGRequestScreenCaptureAccess()
    FileHandle.standardError.write("""
        No Screen Recording permission, so windows would record blank. Turn it on for your terminal
        app in System Settings → Privacy & Security → Screen Recording, quit and reopen the
        terminal, and run this again.

        """.data(using: .utf8)!)
    exit(1)
}
guard args.count >= 3, let pid = Int32(args[1]) else {
    FileHandle.standardError.write("usage: record-window <pid> <out.mp4> [fps] [scale]\n".data(using: .utf8)!)
    exit(2)
}
let out = URL(fileURLWithPath: args[2])
let fps = args.count > 3 ? Int32(args[3]) ?? 30 : 30
let scale = args.count > 4 ? Double(args[4]) ?? 2 : 2

/// The largest on-screen window the process owns (its main window, not menus or tooltips).
func findWindow() -> (CGWindowID, CGRect)? {
    let list = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] ?? []
    var best: (CGWindowID, CGRect)?
    for w in list where (w[kCGWindowOwnerPID as String] as? Int32) == pid && (w[kCGWindowLayer as String] as? Int) == 0 {
        guard let id = w[kCGWindowNumber as String] as? CGWindowID,
              let b = w[kCGWindowBounds as String] as? [String: CGFloat],
              let rect = CGRect(dictionaryRepresentation: b as CFDictionary) else { continue }
        if best == nil || rect.width * rect.height > best!.1.width * best!.1.height { best = (id, rect) }
    }
    return best
}

var found: (CGWindowID, CGRect)?
for _ in 0..<200 { found = findWindow(); if found != nil { break }; usleep(50_000) }
guard let (wid, rect) = found else { FileHandle.standardError.write("no window for pid \(pid)\n".data(using: .utf8)!); exit(1) }
// H.264 wants even dimensions.
let W = Int(rect.width * scale) & ~1, H = Int(rect.height * scale) & ~1

try? FileManager.default.removeItem(at: out)
let writer = try! AVAssetWriter(outputURL: out, fileType: .mp4)
let input = AVAssetWriterInput(mediaType: .video, outputSettings: [
    AVVideoCodecKey: AVVideoCodecType.h264, AVVideoWidthKey: W, AVVideoHeightKey: H,
    AVVideoCompressionPropertiesKey: [AVVideoAverageBitRateKey: W * H * 4],
])
input.expectsMediaDataInRealTime = true
let adaptor = AVAssetWriterInputPixelBufferAdaptor(assetWriterInput: input, sourcePixelBufferAttributes: [
    kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA, kCVPixelBufferWidthKey as String: W, kCVPixelBufferHeightKey as String: H,
])
writer.add(input)
writer.startWriting()
writer.startSession(atSourceTime: .zero)

var stop = false
signal(SIGINT) { _ in stop = true }
signal(SIGTERM) { _ in stop = true }

let start = Date()
var frames = 0
let frameTime = 1.0 / Double(fps)
while !stop {
    let t = Date().timeIntervalSince(start)
    if let img = CGWindowListCreateImage(.null, .optionIncludingWindow, wid, [.boundsIgnoreFraming, .bestResolution]),
       input.isReadyForMoreMediaData, let pool = adaptor.pixelBufferPool {
        var pb: CVPixelBuffer?
        CVPixelBufferPoolCreatePixelBuffer(nil, pool, &pb)
        if let pb = pb {
            CVPixelBufferLockBaseAddress(pb, [])
            let ctx = CGContext(data: CVPixelBufferGetBaseAddress(pb), width: W, height: H, bitsPerComponent: 8,
                                bytesPerRow: CVPixelBufferGetBytesPerRow(pb), space: CGColorSpaceCreateDeviceRGB(),
                                bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue)!
            ctx.setFillColor(CGColor(red: 0, green: 0, blue: 0, alpha: 1))
            ctx.fill(CGRect(x: 0, y: 0, width: W, height: H))
            ctx.interpolationQuality = .high
            ctx.draw(img, in: CGRect(x: 0, y: 0, width: W, height: H))
            CVPixelBufferUnlockBaseAddress(pb, [])
            adaptor.append(pb, withPresentationTime: CMTime(seconds: t, preferredTimescale: 600))
            frames += 1
        }
    }
    let next = start.addingTimeInterval(Double(frames) * frameTime)
    let wait = next.timeIntervalSinceNow
    if wait > 0 { usleep(useconds_t(wait * 1_000_000)) }
}
input.markAsFinished()
let done = DispatchSemaphore(value: 0)
writer.finishWriting { done.signal() }
done.wait()
let secs = Date().timeIntervalSince(start)
print(String(format: "recorded %d frames in %.1f s (%.1f fps), %dx%d → %@", frames, secs, Double(frames) / secs, W, H, out.path))
