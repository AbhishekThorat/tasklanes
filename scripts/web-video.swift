// Turns a screen recording into a small H.264 MP4 for the website, plus a poster frame.
//   swiftc -O scripts/web-video.swift -o web-video
//   web-video <in.mov> <out.mp4> <poster.jpg> [width=1280] [kbit/s=900] [poster at s=1]
// Scales to the width (keeping the aspect), caps at 30 fps, drops audio, and moves the index to
// the front so the browser can start playing before the whole file has loaded.
import AVFoundation
import AppKit

let a = CommandLine.arguments
guard a.count >= 4 else { print("usage: web-video <in> <out.mp4> <poster.jpg> [width] [kbps] [poster s]"); exit(2) }
let asset = AVURLAsset(url: URL(fileURLWithPath: a[1]))
let out = URL(fileURLWithPath: a[2])
let width = a.count > 4 ? Double(a[4])! : 1280
let kbps = a.count > 5 ? Int(a[5])! : 900
let posterAt = a.count > 6 ? Double(a[6])! : 1
guard let track = asset.tracks(withMediaType: .video).first else { print("no video track"); exit(1) }
let src = track.naturalSize.applying(track.preferredTransform)
let scale = width / abs(src.width)
let W = Int(width) & ~1, H = Int((abs(src.height) * scale).rounded()) & ~1

// Scale (and cap the frame rate) with a video composition.
let comp = AVMutableVideoComposition()
comp.renderSize = CGSize(width: W, height: H)
comp.frameDuration = CMTime(value: 1, timescale: 30)
let ins = AVMutableVideoCompositionInstruction()
ins.timeRange = CMTimeRange(start: .zero, duration: asset.duration)
let layer = AVMutableVideoCompositionLayerInstruction(assetTrack: track)
layer.setTransform(track.preferredTransform.concatenating(CGAffineTransform(scaleX: scale, y: scale)), at: .zero)
ins.layerInstructions = [layer]
comp.instructions = [ins]

let reader = try! AVAssetReader(asset: asset)
let rout = AVAssetReaderVideoCompositionOutput(videoTracks: [track], videoSettings: [kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA])
rout.videoComposition = comp
reader.add(rout)

try? FileManager.default.removeItem(at: out)
let writer = try! AVAssetWriter(outputURL: out, fileType: .mp4)
writer.shouldOptimizeForNetworkUse = true
let win = AVAssetWriterInput(mediaType: .video, outputSettings: [
    AVVideoCodecKey: AVVideoCodecType.h264, AVVideoWidthKey: W, AVVideoHeightKey: H,
    AVVideoCompressionPropertiesKey: [
        AVVideoAverageBitRateKey: kbps * 1000,
        AVVideoProfileLevelKey: AVVideoProfileLevelH264HighAutoLevel,
        AVVideoMaxKeyFrameIntervalKey: 60,
        AVVideoExpectedSourceFrameRateKey: 30,
    ],
])
writer.add(win)
reader.startReading()
writer.startWriting()
writer.startSession(atSourceTime: .zero)
let q = DispatchQueue(label: "encode")
let done = DispatchSemaphore(value: 0)
win.requestMediaDataWhenReady(on: q) {
    while win.isReadyForMoreMediaData {
        if let s = rout.copyNextSampleBuffer() { win.append(s) } else {
            win.markAsFinished(); writer.finishWriting { done.signal() }; return
        }
    }
}
done.wait()
guard writer.status == .completed else { print("failed: \(String(describing: writer.error))"); exit(1) }

let gen = AVAssetImageGenerator(asset: AVURLAsset(url: out))
gen.requestedTimeToleranceBefore = .zero; gen.requestedTimeToleranceAfter = .zero
let img = try! gen.copyCGImage(at: CMTime(seconds: posterAt, preferredTimescale: 600), actualTime: nil)
try! NSBitmapImageRep(cgImage: img).representation(using: .jpeg, properties: [.compressionFactor: 0.82])!.write(to: URL(fileURLWithPath: a[3]))
let size = (try! FileManager.default.attributesOfItem(atPath: out.path)[.size] as! Int)
print(String(format: "%dx%d, %.1f s, %.1f MB → %@", W, H, CMTimeGetSeconds(asset.duration), Double(size) / 1_048_576, out.path))
