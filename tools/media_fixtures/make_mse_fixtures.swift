// Writes the fragmented-MP4 fixtures MSE (MEDIA-AVF Milestone 2, docs/design/MEDIA_AVF.md
// §4 and §5.2) tests and pins use, with AVAssetWriter's CMAF segment output: the OS's
// own encoders and muxer, no third-party tool.
//
// Every rendition is 4 s long, cut into 1 s segments (seg1.m4s .. seg4.m4s, segment n
// covering [n-1, n) s) after an initialization segment (init.mp4). Video is 10 fps, every
// frame a sync frame except in the b* renditions, frame n a solid colour from COLOURS (index n % 10), as in
// color-steps.mp4, so one pixel names the frame. Audio is AAC-LC, 44.1 kHz mono, a
// 440 Hz sine at -12 dBFS.
//
//   fixtures/media/mse/av/      64x48 H.264 + AAC in one stream (one SourceBuffer; Apple
//                               HLS fMP4 profile, CMAF allows one track)
//   fixtures/media/mse/v64/     64x48 H.264, video only
//   fixtures/media/mse/v128/    128x96 H.264, video only (the quality switch)
//   fixtures/media/mse/b1080/, b2160/
//                               1920x1080 and 3840x2160 H.264 with B-frames, video only, a
//                               sync frame only where a segment starts; the first two
//                               segments are committed
//   fixtures/media/mse/m128/    128x96 H.264 with B-frames, a sync frame only where a segment
//                               starts, video only: a pattern that moves instead of the
//                               colours, so that a frame decoded without the one it refers
//                               to is not the picture that was drawn; the first three segments
//                               are committed
//   fixtures/media/mse/a/       AAC, audio only (YouTube's split: one buffer each)
//   fixtures/media/mse/a22s/    AAC, audio only, 22.05 kHz stereo (an audio quality switch:
//                               another sample rate and channel count than a/)
//
// usage: swift tools/media_fixtures/make_mse_fixtures.swift fixtures/media/mse [dir]
// With [dir] (av, v64, v128, b1080, b2160, m128, a, a22s) only that rendition is written.
// The files are committed; rerun only to change them (bytes differ run to run, the
// decoded frames, sizes and segment times do not).
import AVFoundation
import CoreMedia
import CoreVideo
import Foundation
import UniformTypeIdentifiers

let COLOURS: [(UInt8, UInt8, UInt8)] = [
    (255, 0, 0), (0, 255, 0), (0, 0, 255), (255, 255, 0), (0, 255, 255),
    (255, 0, 255), (255, 255, 255), (0, 0, 0), (255, 128, 0), (128, 0, 255),
]
let SECONDS = 4
let FPS: Int32 = 10

/// The m128 rendition's frame `n`: a pattern that moves 3 pixels right and 1 down a frame.
func pattern(_ x: Int, _ y: Int, _ n: Int) -> (UInt8, UInt8, UInt8) {
    let v = 128 + 100 * sin(Double(x - 3 * n) / 5) * cos(Double(y - n) / 4)
    return (UInt8(v), UInt8(255 - v), 128)
}

func pixelBuffer(_ w: Int, _ h: Int, _ colour: (Int, Int) -> (UInt8, UInt8, UInt8)) -> CVPixelBuffer {
    var pb: CVPixelBuffer?
    let attrs = [kCVPixelBufferCGImageCompatibilityKey: true, kCVPixelBufferCGBitmapContextCompatibilityKey: true] as CFDictionary
    CVPixelBufferCreate(kCFAllocatorDefault, w, h, kCVPixelFormatType_32BGRA, attrs, &pb)
    let buf = pb!
    CVPixelBufferLockBaseAddress(buf, [])
    let base = CVPixelBufferGetBaseAddress(buf)!.assumingMemoryBound(to: UInt8.self)
    let stride = CVPixelBufferGetBytesPerRow(buf)
    for y in 0..<h {
        for x in 0..<w {
            let p = base + y * stride + x * 4
            let c = colour(x, y)
            p[0] = c.2; p[1] = c.1; p[2] = c.0; p[3] = 255
        }
    }
    CVPixelBufferUnlockBaseAddress(buf, [])
    return buf
}

func audioSample(start: Int, count: Int, rate: Double) -> CMSampleBuffer {
    var asbd = AudioStreamBasicDescription(
        mSampleRate: rate, mFormatID: kAudioFormatLinearPCM,
        mFormatFlags: kLinearPCMFormatFlagIsSignedInteger | kLinearPCMFormatFlagIsPacked,
        mBytesPerPacket: 2, mFramesPerPacket: 1, mBytesPerFrame: 2, mChannelsPerFrame: 1,
        mBitsPerChannel: 16, mReserved: 0)
    var format: CMAudioFormatDescription?
    CMAudioFormatDescriptionCreate(allocator: kCFAllocatorDefault, asbd: &asbd, layoutSize: 0, layout: nil,
                                   magicCookieSize: 0, magicCookie: nil, extensions: nil, formatDescriptionOut: &format)
    var samples = [Int16](repeating: 0, count: count)
    for i in 0..<count {
        let t = Double(start + i) / rate
        samples[i] = Int16(sin(2 * Double.pi * 440 * t) * 0.25 * 32767)
    }
    var block: CMBlockBuffer?
    let bytes = count * 2
    CMBlockBufferCreateWithMemoryBlock(allocator: kCFAllocatorDefault, memoryBlock: nil, blockLength: bytes,
                                       blockAllocator: kCFAllocatorDefault, customBlockSource: nil, offsetToData: 0,
                                       dataLength: bytes, flags: 0, blockBufferOut: &block)
    samples.withUnsafeBytes { raw in
        _ = CMBlockBufferReplaceDataBytes(with: raw.baseAddress!, blockBuffer: block!, offsetIntoDestination: 0, dataLength: bytes)
    }
    var sample: CMSampleBuffer?
    CMAudioSampleBufferCreateReadyWithPacketDescriptions(
        allocator: kCFAllocatorDefault, dataBuffer: block!, formatDescription: format!, sampleCount: count,
        presentationTimeStamp: CMTime(value: CMTimeValue(start), timescale: CMTimeScale(rate)),
        packetDescriptions: nil, sampleBufferOut: &sample)
    return sample!
}

/// Collects the writer's segments: the initialization segment, then each media segment.
final class Segments: NSObject, AVAssetWriterDelegate {
    var initSegment: Data?
    var media: [Data] = []
    func assetWriter(_ writer: AVAssetWriter, didOutputSegmentData segmentData: Data,
                     segmentType: AVAssetSegmentType, segmentReport: AVAssetSegmentReport?) {
        switch segmentType {
        case .initialization: initSegment = segmentData
        case .separable: media.append(segmentData)
        @unknown default: fatalError("unknown segment type")
        }
    }
}

func write(_ dir: URL, video size: (Int, Int)?, audio: Bool, audioRate: Int = 44100, channels: Int = 1, reordered: Bool = false, moving: Bool = false) {
    let writer = AVAssetWriter(contentType: UTType(AVFileType.mp4.rawValue)!)
    // CMAF allows one track; the muxed rendition uses Apple's HLS fMP4 profile (the
    // same moof/mdat boxes, both tracks in each fragment).
    writer.outputFileTypeProfile = (size != nil && audio) ? .mpeg4AppleHLS : .mpeg4CMAFCompliant
    writer.preferredOutputSegmentInterval = CMTime(value: 1, timescale: 1)
    writer.initialSegmentStartTime = .zero
    let segments = Segments()
    writer.delegate = segments
    var videoInput: AVAssetWriterInput?
    var adaptor: AVAssetWriterInputPixelBufferAdaptor?
    if let (w, h) = size {
        let v = AVAssetWriterInput(mediaType: .video, outputSettings: [
            AVVideoCodecKey: AVVideoCodecType.h264, AVVideoWidthKey: w, AVVideoHeightKey: h,
            AVVideoCompressionPropertiesKey: reordered
                ? [AVVideoProfileLevelKey: AVVideoProfileLevelH264HighAutoLevel,
                   AVVideoMaxKeyFrameIntervalKey: SECONDS * Int(FPS), AVVideoAllowFrameReorderingKey: true]
                : [AVVideoProfileLevelKey: AVVideoProfileLevelH264BaselineAutoLevel,
                   AVVideoMaxKeyFrameIntervalKey: 1],
        ])
        v.expectsMediaDataInRealTime = false
        adaptor = AVAssetWriterInputPixelBufferAdaptor(assetWriterInput: v, sourcePixelBufferAttributes: nil)
        writer.add(v)
        videoInput = v
    }
    var audioInput: AVAssetWriterInput?
    if audio {
        let a = AVAssetWriterInput(mediaType: .audio, outputSettings: [
            AVFormatIDKey: kAudioFormatMPEG4AAC, AVSampleRateKey: audioRate, AVNumberOfChannelsKey: channels, AVEncoderBitRateKey: 64000,
        ])
        a.expectsMediaDataInRealTime = false
        writer.add(a)
        audioInput = a
    }
    writer.startWriting()
    writer.startSession(atSourceTime: .zero)
    let frames = SECONDS * Int(FPS)
    let rate = 44100.0, chunk = 4410
    let total = SECONDS * 44100
    var n = 0, at = 0
    var videoDone = videoInput == nil, audioDone = audioInput == nil
    while !videoDone || !audioDone {
        var progressed = false
        if let v = videoInput, !videoDone && v.isReadyForMoreMediaData {
            let (w, h) = size!
            let at = n
            let picture = pixelBuffer(w, h) { x, y in moving ? pattern(x, y, at) : COLOURS[at % COLOURS.count] }
            adaptor!.append(picture, withPresentationTime: CMTime(value: CMTimeValue(n), timescale: FPS))
            n += 1
            progressed = true
            if n == frames { v.markAsFinished(); videoDone = true }
        }
        if let a = audioInput, !audioDone && a.isReadyForMoreMediaData {
            a.append(audioSample(start: at, count: min(chunk, total - at), rate: rate))
            at += chunk
            progressed = true
            if at >= total { a.markAsFinished(); audioDone = true }
        }
        if !progressed { usleep(1000) }
    }
    writer.endSession(atSourceTime: CMTime(value: CMTimeValue(SECONDS), timescale: 1))
    let done = DispatchSemaphore(value: 0)
    writer.finishWriting { done.signal() }
    done.wait()
    if writer.status != .completed {
        fatalError("\(dir.lastPathComponent): \(String(describing: writer.error))")
    }
    try! FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    try! segments.initSegment!.write(to: dir.appendingPathComponent("init.mp4"))
    for (i, data) in segments.media.enumerated() {
        try! data.write(to: dir.appendingPathComponent("seg\(i + 1).m4s"))
    }
    print("wrote \(dir.path): init + \(segments.media.count) segments")
}

let out = URL(fileURLWithPath: CommandLine.arguments.count > 1 ? CommandLine.arguments[1] : "fixtures/media/mse")
let only = CommandLine.arguments.count > 2 ? CommandLine.arguments[2] : nil
let all: [(String, () -> Void)] = [
    ("av", { write(out.appendingPathComponent("av"), video: (64, 48), audio: true) }),
    ("v64", { write(out.appendingPathComponent("v64"), video: (64, 48), audio: false) }),
    ("v128", { write(out.appendingPathComponent("v128"), video: (128, 96), audio: false) }),
    ("b1080", { write(out.appendingPathComponent("b1080"), video: (1920, 1080), audio: false, reordered: true) }),
    ("b2160", { write(out.appendingPathComponent("b2160"), video: (3840, 2160), audio: false, reordered: true) }),
    ("m128", { write(out.appendingPathComponent("m128"), video: (128, 96), audio: false, reordered: true, moving: true) }),
    ("a", { write(out.appendingPathComponent("a"), video: nil, audio: true) }),
    ("a22s", { write(out.appendingPathComponent("a22s"), video: nil, audio: true, audioRate: 22050, channels: 2) }),
]
for (name, make) in all where only == nil || only == name { make() }
