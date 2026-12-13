import CoreGraphics
import CoreMedia
import CoreVideo
import CryptoKit
import Foundation
import ImageIO
import ScreenCaptureKit

struct StreamError: LocalizedError {
    let errorDescription: String?
    init(_ message: String) { errorDescription = message }
}

func emit(_ fields: [String: Any]) {
    let data = try! JSONSerialization.data(withJSONObject: fields, options: [.sortedKeys])
    FileHandle.standardOutput.write(data + Data([10]))
}

final class WindowSamples: NSObject, SCStreamOutput, @unchecked Sendable {
    let queue = DispatchQueue(label: "uqm.window-stream")
    private var samples = 0
    private var complete = 0
    private var invalid = 0
    private let markerImages: URL?

    init(markerImages: URL?) {
        self.markerImages = markerImages
    }

    func stream(_ stream: SCStream, didOutputSampleBuffer sample: CMSampleBuffer,
                of type: SCStreamOutputType) {
        guard type == .screen else { return }
        samples += 1
        let attachments = CMSampleBufferGetSampleAttachmentsArray(sample, createIfNecessary: false)
            as? [[SCStreamFrameInfo: Any]]
        guard let info = attachments?.first,
              let code = info[.status] as? Int,
              let status = SCFrameStatus(rawValue: code) else {
            invalid += 1
            emit(["kind": "invalid", "sample": samples])
            return
        }
        var row: [String: Any] = ["kind": "sample", "sample": samples, "status": code]
        if let displayTime = info[.displayTime] as? UInt64, displayTime > 0 {
            let stamp = CMTimeConvertScale(CMClockMakeHostTimeFromSystemUnits(displayTime),
                                           timescale: 1_000_000_000, method: .default)
            if stamp.isNumeric { row["window_server_ns"] = stamp.value }
        }
        if status == .complete {
            if row["window_server_ns"] != nil, let image = CMSampleBufferGetImageBuffer(sample),
               CVPixelBufferGetPixelFormatType(image) == kCVPixelFormatType_32BGRA,
               CVPixelBufferLockBaseAddress(image, .readOnly) == kCVReturnSuccess {
                defer { CVPixelBufferUnlockBaseAddress(image, .readOnly) }
                guard let base = CVPixelBufferGetBaseAddress(image) else {
                    invalid += 1
                    emit(row)
                    return
                }
                let stride = CVPixelBufferGetBytesPerRow(image)
                let width = CVPixelBufferGetWidth(image), height = CVPixelBufferGetHeight(image)
                row["bgra_sha256"] = Self.digest(base, stride: stride, width: width, height: height)
                complete += 1
                if let directory = markerImages {
                    row["marker_hex"] = Self.marker(base, stride: stride, width: width, height: height) as Any? ?? NSNull()
                    if complete % 256 == 0 {
                        let url = directory.appendingPathComponent("sample-\(samples).png")
                        if !Self.saveImage(base, stride: stride, width: width, height: height, at: url) {
                            invalid += 1
                        }
                    }
                }
            } else {
                invalid += 1
            }
        }
        emit(row)
    }

    private static func digest(_ base: UnsafeRawPointer, stride: Int, width: Int, height: Int) -> String {
        var hash = SHA256()
        for y in 0..<height {
            hash.update(bufferPointer: UnsafeRawBufferPointer(start: base + y * stride, count: width * 4))
        }
        return hash.finalize().map { String(format: "%02x", $0) }.joined()
    }

    private static func marker(_ base: UnsafeRawPointer, stride: Int, width: Int, height: Int) -> String? {
        guard width == 320, height == 240 else { return nil }
        func readRow(_ row: Int, dx: Int, dy: Int) -> UInt8? {
            var byte: UInt8 = 0
            for col in 0..<8 {
                var white = 0, black = 0
                let centerX = 12 + col * 8 + dx
                let centerY = 12 + row * 8 + dy
                for y in (centerY - 1)...(centerY + 1) {
                    for x in (centerX - 1)...(centerX + 1) {
                        let p = (base + y * stride + x * 4).assumingMemoryBound(to: UInt8.self)
                        if min(p[0], p[1], p[2]) >= 200 { white += 1 }
                        if max(p[0], p[1], p[2]) <= 55 { black += 1 }
                    }
                }
                guard white >= 8 || black >= 8 else { return nil }
                byte = (byte << 1) | (white >= 8 ? 1 : 0)
            }
            return byte
        }
        // ScreenCaptureKit includes the title bar on decorated game windows.
        var result: [UInt8]?
        for dy in 0...12 {
            for dx in -1...1 {
                guard readRow(0, dx: dx, dy: dy) == 0xd3,
                      readRow(1, dx: dx, dy: dy) == 0x91,
                      let a = readRow(2, dx: dx, dy: dy), let b = readRow(3, dx: dx, dy: dy),
                      let c = readRow(4, dx: dx, dy: dy), let check = readRow(5, dx: dx, dy: dy),
                      a != 0 || b != 0 || c != 0 else { continue }
                var crc: UInt8 = 0
                for byte in [a, b, c] {
                    crc ^= byte
                    for _ in 0..<8 { crc = (crc << 1) ^ (crc & 0x80 != 0 ? 7 : 0) }
                }
                guard crc == check else { continue }
                let bytes: [UInt8] = [0xd3, 0x91, a, b, c, check]
                if let result, result != bytes { return nil }
                result = bytes
            }
        }
        return result?.map { String(format: "%02x", $0) }.joined()
    }

    private static func saveImage(_ base: UnsafeRawPointer, stride: Int, width: Int, height: Int,
                                  at url: URL) -> Bool {
        let data = Data(bytes: base, count: stride * height)
        let bitmap = CGBitmapInfo.byteOrder32Little.union(
            CGBitmapInfo(rawValue: CGImageAlphaInfo.premultipliedFirst.rawValue))
        guard let provider = CGDataProvider(data: data as CFData),
              let image = CGImage(width: width, height: height, bitsPerComponent: 8, bitsPerPixel: 32,
                                  bytesPerRow: stride, space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: bitmap,
                                  provider: provider, decode: nil, shouldInterpolate: false,
                                  intent: .defaultIntent),
              let output = CGImageDestinationCreateWithURL(url as CFURL, "public.png" as CFString, 1, nil)
        else { return false }
        CGImageDestinationAddImage(output, image, nil)
        return CGImageDestinationFinalize(output)
    }

    func finish() -> Bool {
        queue.sync {
            emit(["kind": "end", "samples": samples, "complete": complete, "invalid": invalid])
            return complete > 0 && invalid == 0
        }
    }
}

@main
struct WindowStream {
    @MainActor
    static func main() async {
        do {
            let args = CommandLine.arguments
            guard (4...5).contains(args.count), let pid = Int32(args[1]), pid > 0,
                  let id = UInt32(args[2]), id > 0,
                  let seconds = Int(args[3]), (1...120).contains(seconds) else {
                throw StreamError("usage: rd2d-window-stream PID WINDOW_ID SECONDS (1...120) [MARKER_IMAGE_DIRECTORY]")
            }
            let markerImages = args.count == 5 ? URL(fileURLWithPath: args[4], isDirectory: true) : nil
            guard CGPreflightScreenCaptureAccess() else {
                throw StreamError("Screen Recording permission is not available")
            }
            let onScreen = CGWindowListCopyWindowInfo(.optionOnScreenOnly, kCGNullWindowID)
                as? [[String: Any]]
            guard onScreen?.contains(where: {
                $0[kCGWindowNumber as String] as? UInt32 == id &&
                $0[kCGWindowOwnerPID as String] as? Int32 == pid
            }) == true else {
                throw StreamError("no on-screen window \(id) owned by PID \(pid)")
            }
            let content = try await SCShareableContent.excludingDesktopWindows(true, onScreenWindowsOnly: false)
            guard let window = content.windows.first(where: { $0.windowID == id }) else {
                throw StreamError("ScreenCaptureKit did not list UQM window \(id) for PID \(pid)")
            }
            if let owner = window.owningApplication, owner.processID != pid {
                throw StreamError("ScreenCaptureKit disagrees with the owner of window \(id)")
            }
            let config = SCStreamConfiguration()
            config.width = 320
            config.height = 240
            config.minimumFrameInterval = CMTime(value: 1, timescale: 60)
            config.pixelFormat = kCVPixelFormatType_32BGRA
            config.showsCursor = false
            config.ignoreShadowsSingleWindow = true
            let samples = WindowSamples(markerImages: markerImages)
            let stream = SCStream(filter: SCContentFilter(desktopIndependentWindow: window),
                                  configuration: config, delegate: nil)
            try stream.addStreamOutput(samples, type: .screen, sampleHandlerQueue: samples.queue)
            signal(SIGINT, SIG_IGN)
            // The handler inherits main-actor isolation from this entry point.
            let interrupt = DispatchSource.makeSignalSource(signal: SIGINT, queue: .main)
            let (stopped, stop) = AsyncStream<Void>.makeStream()
            interrupt.setEventHandler { stop.finish() }
            interrupt.resume()
            defer { interrupt.cancel() }
            var start: [String: Any] = ["kind": "start", "schema": "uqm-window-stream-v1", "pid": pid,
                                        "window_id": id, "width": config.width, "height": config.height, "max_hz": 60]
            if markerImages != nil { start["marker_protocol"] = 1 }
            emit(start)
            try await stream.startCapture()
            let timeout = Task {
                try await Task.sleep(for: .seconds(seconds))
                stop.finish()
            }
            defer { timeout.cancel() }
            for await _ in stopped {}
            try await stream.stopCapture()
            guard samples.finish() else { throw StreamError("missing or invalid complete frames") }
        } catch {
            FileHandle.standardError.write(Data("\(error.localizedDescription)\n".utf8))
            exit(1)
        }
    }
}
