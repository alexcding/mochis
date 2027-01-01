// The display as HEVC video, for another Mac of the user's that shows this one's screen (Mochis). Written for
// Mochis, not from Alma.
//
// ScreenCaptureKit gives a frame only when the screen changed. VideoToolbox encodes it in hardware, in real time,
// with no frames reordered, so each frame can be shown as soon as it arrives. Frames go to a Unix socket that
// Mochis listens on, each as a 4-byte length, a JSON header and the NAL units with 4-byte lengths; a keyframe
// starts with the parameter sets. Mochis writes back one JSON line per message: {"ack": n} when frame n was shown
// on the other Mac, {"key": true} for a keyframe. At most WINDOW frames are on the way: a frame captured while the
// window is full waits, and only the newest one, so a still screen ends on its last picture.
import CoreMedia
import Foundation
import ScreenCaptureKit
import VideoToolbox

final class VideoStream: NSObject, SCStreamOutput, SCStreamDelegate {
    static let lock = NSLock()
    static var current: VideoStream?

    /// Frames sent and not yet shown.
    private static let window = 4

    private let socket: Int32
    private let fps: Int
    private var stream: SCStream?
    private var session: VTCompressionSession?
    private let queue = DispatchQueue(label: "mochis.video")
    private let writes = DispatchQueue(label: "mochis.video.write")
    // On `queue`.
    private var seq: UInt64 = 0
    private var acked: UInt64 = 0
    private var waiting: CVPixelBuffer?
    /// The last frame encoded, to encode again as a keyframe when asked while nothing on the screen changes.
    private var last: CVPixelBuffer?
    private var wantsKey = true
    private var stopped = false
    let width: Int
    let height: Int

    private init(socket: Int32, width: Int, height: Int, fps: Int) {
        self.socket = socket
        self.width = width
        self.height = height
        self.fps = fps
    }

    /// Starts sending the display to the socket at `path`, in place of a stream that was running.
    static func start(path: String, maxWidth: Int, fps: Int, showsCursor: Bool) async throws -> VideoStream {
        stop()
        let content = try await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: true)
        guard let display = content.displays.first(where: { $0.displayID == CGMainDisplayID() }) ?? content.displays.first else {
            throw NSError(domain: "mochis.video", code: 1, userInfo: [NSLocalizedDescriptionKey: "No display to show"])
        }
        // The size asked for, in even pixels, never larger than the display's own.
        // The display's real pixels: on Retina, twice its points or more.
        let pixelsWide = CGDisplayCopyDisplayMode(display.displayID)?.pixelWidth ?? display.width
        let scale = CGFloat(pixelsWide) / CGFloat(max(display.width, 1))
        let native = CGSize(width: CGFloat(display.width) * scale, height: CGFloat(display.height) * scale)
        let fit = min(1, CGFloat(max(maxWidth, 320)) / native.width)
        let width = Int(native.width * fit) & ~1
        let height = Int(native.height * fit) & ~1
        let fd = try connect(path)
        let video = VideoStream(socket: fd, width: width, height: height, fps: max(1, min(fps, 60)))
        do {
            try video.makeEncoder()
            let config = SCStreamConfiguration()
            config.width = width
            config.height = height
            config.minimumFrameInterval = CMTime(value: 1, timescale: CMTimeScale(video.fps))
            config.pixelFormat = kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange
            config.showsCursor = showsCursor
            config.queueDepth = 6
            let filter = SCContentFilter(display: display, excludingWindows: [])
            let stream = SCStream(filter: filter, configuration: config, delegate: video)
            try stream.addStreamOutput(video, type: .screen, sampleHandlerQueue: video.queue)
            try await stream.startCapture()
            video.stream = stream
        } catch {
            close(fd)
            throw error
        }
        install(video)
        video.listen()
        return video
    }

    private static func install(_ video: VideoStream) {
        lock.lock()
        let old = current
        current = video
        lock.unlock()
        // Another start that raced this one: its stream ends, rather than running on unseen.
        if let old, old !== video { old.end() }
    }

    /// Ends the stream, or only this one if it is still the current one: checked and taken in one go, so a stream
    /// that started meanwhile goes on.
    static func stop(only mine: VideoStream? = nil) {
        lock.lock()
        let old = current
        if let mine, old !== mine {
            lock.unlock()
            return
        }
        current = nil
        lock.unlock()
        old?.end()
    }

    private func end() {
        queue.sync {
            if stopped { return }
            stopped = true
            waiting = nil
            last = nil
        }
        stream?.stopCapture { _ in }
        if let session {
            VTCompressionSessionInvalidate(session)
        }
        writes.sync { _ = shutdown(socket, SHUT_RDWR) }
        close(socket)
    }

    private static func connect(_ path: String) throws -> Int32 {
        let fd = Darwin.socket(AF_UNIX, SOCK_STREAM, 0)
        guard fd >= 0 else { throw NSError(domain: NSPOSIXErrorDomain, code: Int(errno)) }
        var address = sockaddr_un()
        address.sun_family = sa_family_t(AF_UNIX)
        let bytes = Array(path.utf8)
        guard bytes.count < MemoryLayout.size(ofValue: address.sun_path) else {
            close(fd)
            throw NSError(domain: "mochis.video", code: 2, userInfo: [NSLocalizedDescriptionKey: "The socket's path is too long"])
        }
        withUnsafeMutableBytes(of: &address.sun_path) { raw in
            raw.copyBytes(from: bytes)
            raw[bytes.count] = 0
        }
        let done = withUnsafePointer(to: &address) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { Darwin.connect(fd, $0, socklen_t(MemoryLayout<sockaddr_un>.size)) }
        }
        guard done == 0 else {
            let code = errno
            close(fd)
            throw NSError(domain: NSPOSIXErrorDomain, code: Int(code))
        }
        var one: Int32 = 1
        setsockopt(fd, SOL_SOCKET, SO_NOSIGPIPE, &one, socklen_t(MemoryLayout<Int32>.size))
        return fd
    }

    private func makeEncoder() throws {
        var made: VTCompressionSession?
        // Low-latency rate control where the Mac has it, as a call does; the plain real-time encoder otherwise.
        let quick = [kVTVideoEncoderSpecification_EnableLowLatencyRateControl: kCFBooleanTrue] as CFDictionary
        var status = VTCompressionSessionCreate(allocator: nil, width: Int32(width), height: Int32(height), codecType: kCMVideoCodecType_HEVC,
                                                encoderSpecification: quick, imageBufferAttributes: nil, compressedDataAllocator: nil,
                                                outputCallback: nil, refcon: nil, compressionSessionOut: &made)
        if status != noErr {
            status = VTCompressionSessionCreate(allocator: nil, width: Int32(width), height: Int32(height), codecType: kCMVideoCodecType_HEVC,
                                                encoderSpecification: nil, imageBufferAttributes: nil, compressedDataAllocator: nil,
                                                outputCallback: nil, refcon: nil, compressionSessionOut: &made)
        }
        guard status == noErr, let session = made else {
            throw NSError(domain: "mochis.video", code: Int(status), userInfo: [NSLocalizedDescriptionKey: "This Mac can't encode HEVC (\(status))"])
        }
        let set = { (key: CFString, value: CFTypeRef) in _ = VTSessionSetProperty(session, key: key, value: value) }
        set(kVTCompressionPropertyKey_RealTime, kCFBooleanTrue)
        set(kVTCompressionPropertyKey_AllowFrameReordering, kCFBooleanFalse)
        // Each frame comes out before the next goes in, rather than the encoder holding some back.
        set(kVTCompressionPropertyKey_MaxFrameDelayCount, 1 as CFNumber)
        set(kVTCompressionPropertyKey_PrioritizeEncodingSpeedOverQuality, kCFBooleanTrue)
        set(kVTCompressionPropertyKey_ProfileLevel, kVTProfileLevel_HEVC_Main_AutoLevel)
        set(kVTCompressionPropertyKey_ExpectedFrameRate, fps as CFNumber)
        set(kVTCompressionPropertyKey_MaxKeyFrameInterval, 600 as CFNumber)
        // About 3 bits a pixel each second at 60 frames: 2 Mbit/s for a small picture, 12 for a large one.
        let rate = min(max(width * height * 3, 2_000_000), 12_000_000)
        set(kVTCompressionPropertyKey_AverageBitRate, rate as CFNumber)
        VTCompressionSessionPrepareToEncodeFrames(session)
        self.session = session
    }

    /// Reads Mochis's acknowledgements, until the socket closes.
    private func listen() {
        let fd = socket
        Thread.detachNewThread { [weak self] in
            var line = Data()
            var buffer = [UInt8](repeating: 0, count: 4096)
            while true {
                let count = read(fd, &buffer, buffer.count)
                if count <= 0 { break }
                line.append(contentsOf: buffer[0..<count])
                while let end = line.firstIndex(of: 10) {
                    let one = line[line.startIndex..<end]
                    line.removeSubrange(line.startIndex...end)
                    guard let said = try? JSONSerialization.jsonObject(with: one) as? [String: Any] else { continue }
                    self?.heard(said)
                }
            }
            // Mochis went: so does the stream, if it is still this one.
            if let self { VideoStream.stop(only: self) }
        }
    }

    private func heard(_ said: [String: Any]) {
        queue.async { [self] in
            if let n = (said["ack"] as? NSNumber)?.uint64Value, n > acked, n <= seq {
                acked = n
            }
            if said["key"] as? Bool == true {
                wantsKey = true
            }
            if let next = waiting, seq - acked < UInt64(Self.window) {
                waiting = nil
                encode(next)
            } else if said["key"] as? Bool == true, waiting == nil, let again = last, seq - acked < UInt64(Self.window) {
                encode(again)
            }
        }
    }

    // SCStreamOutput, on `queue`.
    func stream(_ stream: SCStream, didOutputSampleBuffer sample: CMSampleBuffer, of type: SCStreamOutputType) {
        guard type == .screen, !stopped, let pixels = CMSampleBufferGetImageBuffer(sample) else { return }
        // Only a frame whose picture changed: an idle one repeats the last.
        if let infos = CMSampleBufferGetSampleAttachmentsArray(sample, createIfNecessary: false) as? [[SCStreamFrameInfo: Any]],
           let raw = infos.first?[.status] as? Int, let status = SCFrameStatus(rawValue: raw), status != .complete {
            return
        }
        if seq - acked >= UInt64(Self.window) {
            waiting = pixels
            return
        }
        encode(pixels)
    }

    func stream(_ stream: SCStream, didStopWithError error: Error) {
        VideoStream.stop(only: self)
    }

    // On `queue`.
    private func encode(_ pixels: CVPixelBuffer) {
        guard let session, !stopped else { return }
        last = pixels
        seq += 1
        let number = seq
        let key = wantsKey
        wantsKey = false
        let options = key ? [kVTEncodeFrameOptionKey_ForceKeyFrame: kCFBooleanTrue] as CFDictionary : nil
        let time = CMTime(value: CMTimeValue(number), timescale: CMTimeScale(fps))
        let cursor = ActionCursor.normalized(in: CGDisplayBounds(CGMainDisplayID()))
        let status = VTCompressionSessionEncodeFrame(session, imageBuffer: pixels, presentationTimeStamp: time, duration: .invalid,
                                                     frameProperties: options, infoFlagsOut: nil) { [weak self] status, _, sample in
            guard let self, status == noErr, let sample else { return }
            self.send(sample, number: number, cursor: cursor)
        }
        if status != noErr {
            // Not sent, so not waited for: the next keyframe starts over.
            seq -= 1
            wantsKey = true
        }
    }

    private func send(_ sample: CMSampleBuffer, number: UInt64, cursor: (x: Double, y: Double)?) {
        guard let block = CMSampleBufferGetDataBuffer(sample) else { return }
        let attachments = CMSampleBufferGetSampleAttachmentsArray(sample, createIfNecessary: false) as? [[CFString: Any]]
        let key = !(attachments?.first?[kCMSampleAttachmentKey_NotSync] as? Bool ?? false)
        var body = Data()
        var sets = 0
        if key, let format = CMSampleBufferGetFormatDescription(sample) {
            var count = 0
            CMVideoFormatDescriptionGetHEVCParameterSetAtIndex(format, parameterSetIndex: 0, parameterSetPointerOut: nil, parameterSetSizeOut: nil,
                                                               parameterSetCountOut: &count, nalUnitHeaderLengthOut: nil)
            for i in 0..<count {
                var pointer: UnsafePointer<UInt8>?
                var size = 0
                guard CMVideoFormatDescriptionGetHEVCParameterSetAtIndex(format, parameterSetIndex: i, parameterSetPointerOut: &pointer,
                                                                         parameterSetSizeOut: &size, parameterSetCountOut: nil,
                                                                         nalUnitHeaderLengthOut: nil) == noErr, let pointer else { continue }
                body.append(contentsOf: UInt32(size).bigEndianBytes)
                body.append(pointer, count: size)
                sets += 1
            }
        }
        // The frame's own NAL units already have 4-byte lengths.
        var length = 0
        var pointer: UnsafeMutablePointer<CChar>?
        guard CMBlockBufferGetDataPointer(block, atOffset: 0, lengthAtOffsetOut: nil, totalLengthOut: &length, dataPointerOut: &pointer) == noErr else { return }
        if let pointer, CMBlockBufferIsRangeContiguous(block, atOffset: 0, length: length) {
            body.append(UnsafeRawPointer(pointer).assumingMemoryBound(to: UInt8.self), count: length)
        } else {
            var copy = Data(count: length)
            let copied = copy.withUnsafeMutableBytes { CMBlockBufferCopyDataBytes(block, atOffset: 0, dataLength: length, destination: $0.baseAddress!) }
            guard copied == noErr else { return }
            body.append(copy)
        }
        var header: [String: Any] = ["seq": number, "key": key, "sets": sets, "width": width, "height": height]
        if let cursor { header["cursor"] = ["x": cursor.x, "y": cursor.y] }
        guard let head = try? JSONSerialization.data(withJSONObject: header) else { return }
        var message = Data()
        message.append(contentsOf: UInt32(4 + head.count + body.count).bigEndianBytes)
        message.append(contentsOf: UInt32(head.count).bigEndianBytes)
        message.append(head)
        message.append(body)
        let fd = socket
        writes.async {
            message.withUnsafeBytes { raw in
                var at = 0
                while at < raw.count {
                    let n = write(fd, raw.baseAddress! + at, raw.count - at)
                    if n <= 0 { return }
                    at += n
                }
            }
        }
    }
}

private extension UInt32 {
    var bigEndianBytes: [UInt8] {
        withUnsafeBytes(of: self.bigEndian) { Array($0) }
    }
}
