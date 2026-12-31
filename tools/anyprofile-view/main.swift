// SPDX-License-Identifier: AGPL-3.0-or-later

import AppKit
import AVFoundation
import CoreGraphics
import CoreImage
import Darwin
import Foundation
import ImageIO
import Metal
import QuartzCore

// Zero-copy Metal native viewport for AnyProfile's Avo VMM.
// Maps triple-buffered 16 KiB-aligned POSIX shared memory (/avo.<pid>.0.<gen>)
// directly into a Metal buffer (MTLDevice.makeBuffer(bytesNoCopy:)) and blits/samples
// onto a Retina CAMetalLayer at 60/120 Hz, paired with desktop input, drag-and-drop,
// and a slim MuMu-style control rail.

@_silgen_name("shm_open")
func c_shm_open(_ name: UnsafePointer<CChar>, _ oflag: Int32, _ mode: mode_t) -> Int32

private let kToolbarWidth: CGFloat = 36

private let kMetalShaderSource = """
#include <metal_stdlib>
using namespace metal;

struct VSOut {
    float4 position [[position]];
    float2 uv;
};

vertex VSOut fullscreen_vs(uint vid [[vertex_id]]) {
    float2 pos[3] = { float2(-1.0, -1.0), float2(3.0, -1.0), float2(-1.0, 3.0) };
    float2 uv[3]  = { float2(0.0, 1.0),   float2(2.0, 1.0),   float2(0.0, -1.0) };
    VSOut out;
    out.position = float4(pos[vid], 0.0, 1.0);
    out.uv = uv[vid];
    return out;
}

fragment float4 fullscreen_fs(VSOut in [[stage_in]],
                              texture2d<float, access::sample> tex [[texture(0)]],
                              constant uint &rot [[buffer(0)]]) {
    constexpr sampler s(mag_filter::linear, min_filter::linear, address::clamp_to_edge);
    float2 uv = in.uv;
    if (rot == 1u) uv = float2(1.0 - in.uv.y, in.uv.x);
    if (rot == 2u) uv = 1.0 - in.uv;
    if (rot == 3u) uv = float2(in.uv.y, 1.0 - in.uv.x);
    float4 c = tex.sample(s, uv);
    return float4(c.rgb, 1.0);
}
"""

final class ControlClient {
    private let path: String
    private var fd: Int32 = -1
    private let queue = DispatchQueue(label: "anyprofile.view.control", qos: .userInteractive)

    init(path: String) { self.path = path }

    func send(_ cmd: String) {
        queue.async { [self] in
            self.sendSync(cmd)
        }
    }

    func sendBatch(_ cmds: [String]) {
        guard !cmds.isEmpty else { return }
        queue.async { [self] in
            for cmd in cmds {
                self.sendSync(cmd)
            }
        }
    }

    func sendSyncNow(_ cmd: String) {
        queue.sync { [self] in
            self.sendSync(cmd)
        }
    }

    private func sendSync(_ cmd: String) {
        if self.fd < 0 { self.fd = connectUnix(self.path) }
        guard self.fd >= 0 else { return }
        let line = cmd.hasSuffix("\n") ? cmd : cmd + "\n"
        let bytes = Array(line.utf8)
        let sent = bytes.withUnsafeBytes { Darwin.write(self.fd, $0.baseAddress, $0.count) }
        if sent <= 0 {
            Darwin.close(self.fd)
            self.fd = -1
            return
        }
        var buf = [UInt8](repeating: 0, count: 256)
        _ = Darwin.read(self.fd, &buf, buf.count)
    }
}

final class ViewIPCClient {
    private let path: String
    private let onCommand: ([String: Any]) -> Void
    private let writeQueue = DispatchQueue(label: "anyprofile.view.ipc.write", qos: .userInteractive)
    private let lock = NSLock()
    private var fd: Int32 = -1

    init(path: String, onCommand: @escaping ([String: Any]) -> Void) {
        self.path = path
        self.onCommand = onCommand
    }

    func start() {
        guard !path.isEmpty else { return }
        DispatchQueue.global(qos: .userInteractive).async { [weak self] in
            guard let self else { return }
            let sock = connectUnix(self.path)
            guard sock >= 0 else { return }
            self.lock.lock()
            self.fd = sock
            self.lock.unlock()

            var buf = Data()
            var tmp = [UInt8](repeating: 0, count: 4096)
            while true {
                let n = Darwin.read(sock, &tmp, tmp.count)
                if n <= 0 { break }
                buf.append(tmp, count: n)
                while let nl = buf.firstIndex(of: 0x0A) {
                    let lineData = buf.subdata(in: 0..<nl)
                    buf.removeSubrange(0...nl)
                    if let obj = try? JSONSerialization.jsonObject(with: lineData) as? [String: Any] {
                        DispatchQueue.main.async { self.onCommand(obj) }
                    }
                }
            }
            self.lock.lock()
            if self.fd == sock { self.fd = -1 }
            self.lock.unlock()
            Darwin.close(sock)
        }
    }

    func sendEvent(_ dict: [String: Any]) {
        guard !path.isEmpty else { return }
        writeQueue.async { [weak self] in
            self?.writeEventNow(dict)
        }
    }

    func sendEventSync(_ dict: [String: Any]) {
        guard !path.isEmpty else { return }
        writeQueue.sync {
            self.writeEventNow(dict)
        }
    }

    private func writeEventNow(_ dict: [String: Any]) {
        self.lock.lock()
        let sock = self.fd
        self.lock.unlock()
        guard sock >= 0,
              var data = try? JSONSerialization.data(withJSONObject: dict) else { return }
        data.append(0x0A)
        _ = data.withUnsafeBytes { raw in
            guard let base = raw.baseAddress else { return 0 }
            return Darwin.write(sock, base, raw.count)
        }
    }
}

func flagEmoji(for country: String) -> String {
    let code = country.uppercased()
    guard code.count == 2 else { return "" }
    var scalars = String.UnicodeScalarView()
    for scalar in code.unicodeScalars {
        let v = scalar.value
        guard v >= 65 && v <= 90, let flag = UnicodeScalar(127397 + v) else { return "" }
        scalars.append(flag)
    }
    return String(scalars)
}

final class ADBHelper {
    let bin: String
    let serial: String
    private let queue = DispatchQueue(label: "anyprofile.view.adb", qos: .userInitiated)

    init(bin: String, serial: String) {
        self.bin = bin
        self.serial = serial
    }

    var available: Bool { !bin.isEmpty && !serial.isEmpty }

    func run(_ args: [String], completion: ((Bool, String) -> Void)? = nil) {
        guard available else {
            completion?(false, "ADB unavailable")
            return
        }
        queue.async { [bin, serial] in
            let proc = Process()
            proc.executableURL = URL(fileURLWithPath: bin)
            proc.arguments = ["-s", serial] + args
            let pipe = Pipe()
            proc.standardOutput = pipe
            proc.standardError = pipe
            do {
                try proc.run()
                proc.waitUntilExit()
                let data = pipe.fileHandleForReading.readDataToEndOfFile()
                let out = String(data: data, encoding: .utf8)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
                let ok = proc.terminationStatus == 0
                if let completion {
                    DispatchQueue.main.async { completion(ok, out) }
                }
            } catch {
                if let completion {
                    DispatchQueue.main.async { completion(false, error.localizedDescription) }
                }
            }
        }
    }
}

func connectUnix(_ path: String) -> Int32 {
    let fd = Darwin.socket(AF_UNIX, SOCK_STREAM, 0)
    guard fd >= 0 else { return -1 }
    var noSigPipe: Int32 = 1
    _ = setsockopt(fd, SOL_SOCKET, SO_NOSIGPIPE, &noSigPipe, socklen_t(MemoryLayout<Int32>.size))
    var addr = sockaddr_un()
    addr.sun_family = sa_family_t(AF_UNIX)
    let maxLen = MemoryLayout.size(ofValue: addr.sun_path)
    let utf8 = Array(path.utf8CString)
    guard utf8.count <= maxLen else {
        Darwin.close(fd)
        return -1
    }
    withUnsafeMutablePointer(to: &addr.sun_path) { ptr in
        ptr.withMemoryRebound(to: CChar.self, capacity: maxLen) { dst in
            for (i, ch) in utf8.enumerated() { dst[i] = ch }
        }
    }
    let len = socklen_t(MemoryLayout<sockaddr_un>.size)
    let res = withUnsafePointer(to: &addr) { ptr in
        ptr.withMemoryRebound(to: sockaddr.self, capacity: 1) { sa in
            Darwin.connect(fd, sa, len)
        }
    }
    if res != 0 {
        Darwin.close(fd)
        return -1
    }
    return fd
}

// Streams frames from the Mac's laptop camera into avo-vmm's virtio-media
// `camera feed` socket whenever Android opens a front or back camera.
final class CameraFeeder: NSObject, AVCaptureVideoDataOutputSampleBufferDelegate {
    private struct Slot {
        let width: Int
        let height: Int
        let fps: Int
    }

    private let controlPath: String
    private let metalDevice: MTLDevice?
    private let onToast: (String) -> Void
    private let queue = DispatchQueue(label: "anyprofile.view.camera", qos: .userInteractive)
    private lazy var ciContext: CIContext = metalDevice.map { CIContext(mtlDevice: $0) } ?? CIContext()
    private let colorSpace = CGColorSpaceCreateDeviceRGB()

    private var slots: [Int: Slot] = [:]
    private var lastSent: [Int: CFTimeInterval] = [:]
    private var session: AVCaptureSession?
    private var feedFd: Int32 = -1
    private var stopped = false
    private var authPending = false
    private var warnedDenied = false

    init(controlPath: String, metalDevice: MTLDevice?, onToast: @escaping (String) -> Void) {
        self.controlPath = controlPath
        self.metalDevice = metalDevice
        self.onToast = onToast
        super.init()
    }

    func setActive(index: Int, width: Int, height: Int, fps: Int) {
        guard index >= 0, index < 2, width > 0, height > 0 else { return }
        queue.async { [self] in
            guard !self.stopped else { return }
            self.slots[index] = Slot(width: width, height: height, fps: max(1, fps))
            self.lastSent[index] = nil
            self.ensureStartedLocked()
        }
    }

    func setInactive(index: Int) {
        queue.async { [self] in
            self.slots.removeValue(forKey: index)
            self.lastSent.removeValue(forKey: index)
            if self.slots.isEmpty {
                self.stopSessionLocked()
            }
        }
    }

    func stopAll() {
        queue.sync { [self] in
            self.stopped = true
            self.slots.removeAll()
            self.lastSent.removeAll()
            self.stopSessionLocked()
        }
    }

    private func desiredPresetLocked(_ session: AVCaptureSession) -> AVCaptureSession.Preset {
        let maxW = slots.values.map(\.width).max() ?? 1280
        if maxW >= 1920, session.canSetSessionPreset(.hd1920x1080) {
            return .hd1920x1080
        }
        if session.canSetSessionPreset(.hd1280x720) {
            return .hd1280x720
        }
        return .high
    }

    private func ensureStartedLocked() {
        guard !stopped, !slots.isEmpty else { return }
        if let s = session {
            let preset = desiredPresetLocked(s)
            if s.sessionPreset != preset {
                s.beginConfiguration()
                s.sessionPreset = preset
                s.commitConfiguration()
            }
            if !s.isRunning { s.startRunning() }
            return
        }
        switch AVCaptureDevice.authorizationStatus(for: .video) {
        case .authorized:
            startSessionLocked()
        case .notDetermined:
            guard !authPending else { return }
            authPending = true
            AVCaptureDevice.requestAccess(for: .video) { [weak self] granted in
                guard let self else { return }
                self.queue.async {
                    self.authPending = false
                    guard !self.stopped, !self.slots.isEmpty else { return }
                    if granted {
                        self.startSessionLocked()
                    } else if !self.warnedDenied {
                        self.warnedDenied = true
                        self.onToast("Camera denied — enable AnyProfile in System Settings > Privacy > Camera")
                    }
                }
            }
        case .denied, .restricted:
            if !warnedDenied {
                warnedDenied = true
                onToast("Camera denied — enable AnyProfile in System Settings > Privacy > Camera")
            }
        @unknown default:
            break
        }
    }

    private func startSessionLocked() {
        guard session == nil else { return }
        guard let device = AVCaptureDevice.default(for: .video) else {
            onToast("No Mac camera found")
            return
        }
        do {
            let input = try AVCaptureDeviceInput(device: device)
            let s = AVCaptureSession()
            s.beginConfiguration()
            s.sessionPreset = desiredPresetLocked(s)
            guard s.canAddInput(input) else {
                s.commitConfiguration()
                return
            }
            s.addInput(input)

            let output = AVCaptureVideoDataOutput()
            output.videoSettings = [
                kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA,
            ]
            output.alwaysDiscardsLateVideoFrames = true
            output.setSampleBufferDelegate(self, queue: queue)
            guard s.canAddOutput(output) else {
                s.commitConfiguration()
                return
            }
            s.addOutput(output)
            s.commitConfiguration()
            self.session = s
            s.startRunning()
        } catch {
            onToast("Camera open failed")
        }
    }

    private func stopSessionLocked() {
        if let s = session {
            if s.isRunning { s.stopRunning() }
            session = nil
        }
        closeFeedLocked()
    }

    private func closeFeedLocked() {
        if feedFd >= 0 {
            Darwin.close(feedFd)
            feedFd = -1
        }
    }

    private func ensureFeedSocketLocked() -> Int32 {
        if feedFd >= 0 { return feedFd }
        let fd = connectUnix(controlPath)
        guard fd >= 0 else { return -1 }
        let cmd = Array("camera feed\n".utf8)
        guard writeAll(fd, cmd) else {
            Darwin.close(fd)
            return -1
        }
        // Read handshake reply ("ok\n") before sending binary frame packets.
        var reply = [UInt8]()
        var ch: UInt8 = 0
        while reply.count < 64 {
            let n = Darwin.read(fd, &ch, 1)
            if n <= 0 {
                Darwin.close(fd)
                return -1
            }
            if ch == 0x0A { break }
            reply.append(ch)
        }
        guard String(bytes: reply, encoding: .utf8)?.hasPrefix("ok") == true else {
            Darwin.close(fd)
            return -1
        }
        feedFd = fd
        return fd
    }

    private func writeAll(_ fd: Int32, _ bytes: [UInt8]) -> Bool {
        return bytes.withUnsafeBytes { raw in
            guard let base = raw.baseAddress else { return true }
            return writeAllRaw(fd, base, raw.count)
        }
    }

    private func writeAllRaw(_ fd: Int32, _ base: UnsafeRawPointer, _ count: Int) -> Bool {
        var sent = 0
        while sent < count {
            let n = Darwin.write(fd, base.advanced(by: sent), count - sent)
            if n <= 0 {
                if n < 0 && errno == EINTR { continue }
                return false
            }
            sent += n
        }
        return true
    }

    private func encodeJPEG(_ image: CIImage, maxBytes: Int) -> Data? {
        for quality in [0.80, 0.50] {
            let opts: [CIImageRepresentationOption: Any] = [
                CIImageRepresentationOption(rawValue: kCGImageDestinationLossyCompressionQuality as String): quality,
            ]
            if let data = ciContext.jpegRepresentation(of: image, colorSpace: colorSpace, options: opts),
               data.count <= maxBytes {
                return data
            }
        }
        return nil
    }

    func captureOutput(_ output: AVCaptureOutput, didOutput sampleBuffer: CMSampleBuffer, from connection: AVCaptureConnection) {
        guard !stopped, !slots.isEmpty,
              let pixelBuffer = CMSampleBufferGetImageBuffer(sampleBuffer) else { return }
        let now = CACurrentMediaTime()
        let src = CIImage(cvPixelBuffer: pixelBuffer)
        let srcExtent = src.extent
        guard srcExtent.width > 0, srcExtent.height > 0 else { return }

        for (index, spec) in slots {
            if let prev = lastSent[index], now - prev < (0.85 / Double(spec.fps)) {
                continue
            }
            let fd = ensureFeedSocketLocked()
            guard fd >= 0 else { return }

            let dstW = CGFloat(spec.width)
            let dstH = CGFloat(spec.height)
            let scale = max(dstW / srcExtent.width, dstH / srcExtent.height)
            let scaled = src.transformed(
                by: CGAffineTransform(translationX: -srcExtent.origin.x, y: -srcExtent.origin.y)
                    .concatenating(CGAffineTransform(scaleX: scale, y: scale))
            )
            let cropX = ((scaled.extent.width - dstW) / 2.0).rounded()
            let cropY = ((scaled.extent.height - dstH) / 2.0).rounded()
            let cropped = scaled
                .cropped(to: CGRect(x: cropX, y: cropY, width: dstW, height: dstH))
                .transformed(by: CGAffineTransform(translationX: -cropX, y: -cropY))

            guard let jpeg = encodeJPEG(cropped, maxBytes: spec.width * spec.height * 3 / 2) else {
                continue
            }

            var header = [UInt8](repeating: 0, count: 16)
            let words: [UInt32] = [
                UInt32(index).littleEndian,
                UInt32(spec.width).littleEndian,
                UInt32(spec.height).littleEndian,
                UInt32(jpeg.count).littleEndian,
            ]
            words.withUnsafeBytes { srcBytes in
                header.withUnsafeMutableBytes { dstBytes in
                    dstBytes.copyMemory(from: srcBytes)
                }
            }
            let wroteHeader = writeAll(fd, header)
            let wroteBody = wroteHeader && jpeg.withUnsafeBytes { raw in
                guard let base = raw.baseAddress else { return true }
                return writeAllRaw(fd, base, raw.count)
            }
            if !wroteBody {
                closeFeedLocked()
                return
            }
            lastSent[index] = now
        }
    }
}

final class MetalRenderer {
    let device: MTLDevice
    let commandQueue: MTLCommandQueue
    let pipeline: MTLRenderPipelineState
    private var texture: MTLTexture?
    private var texW: Int = 0
    private var texH: Int = 0
    private var texFmt: MTLPixelFormat = .rgba8Unorm
    private var lastCmdBuf: MTLCommandBuffer?

    func waitIdle() {
        lastCmdBuf?.waitUntilCompleted()
        lastCmdBuf = nil
    }

    init?() {
        guard let dev = MTLCreateSystemDefaultDevice(),
              let q = dev.makeCommandQueue(),
              let lib = try? dev.makeLibrary(source: kMetalShaderSource, options: nil),
              let vs = lib.makeFunction(name: "fullscreen_vs"),
              let fs = lib.makeFunction(name: "fullscreen_fs") else {
            return nil
        }
        let desc = MTLRenderPipelineDescriptor()
        desc.vertexFunction = vs
        desc.fragmentFunction = fs
        desc.colorAttachments[0].pixelFormat = .bgra8Unorm
        guard let pso = try? dev.makeRenderPipelineState(descriptor: desc) else { return nil }
        self.device = dev
        self.commandQueue = q
        self.pipeline = pso
    }

    func ensureTexture(width: Int, height: Int, format: UInt32) -> MTLTexture? {
        let fmt: MTLPixelFormat = (format == 0) ? .bgra8Unorm : .rgba8Unorm
        if let t = texture, texW == width, texH == height, texFmt == fmt {
            return t
        }
        let td = MTLTextureDescriptor.texture2DDescriptor(pixelFormat: fmt, width: width, height: height, mipmapped: false)
        td.usage = [.shaderRead]
        td.storageMode = .private
        guard let t = device.makeTexture(descriptor: td) else { return nil }
        texture = t
        texW = width
        texH = height
        texFmt = fmt
        return t
    }

    func render(fromShmBuffer shmBuf: MTLBuffer?, rawPtr: UnsafeRawPointer, offset: Int,
                width: Int, height: Int, stride: Int, bufSize: Int, format: UInt32,
                rotation: Int, to layer: CAMetalLayer) -> Bool {
        guard let drawable = layer.nextDrawable(),
              let cmdBuf = commandQueue.makeCommandBuffer() else { return false }

        let targetTex: MTLTexture
        if let shmBuf, let privTex = ensureTexture(width: width, height: height, format: format),
           let blit = cmdBuf.makeBlitCommandEncoder() {
            blit.copy(from: shmBuf,
                      sourceOffset: offset,
                      sourceBytesPerRow: stride,
                      sourceBytesPerImage: bufSize,
                      sourceSize: MTLSize(width: width, height: height, depth: 1),
                      to: privTex,
                      destinationSlice: 0,
                      destinationLevel: 0,
                      destinationOrigin: MTLOrigin(x: 0, y: 0, z: 0))
            blit.endEncoding()
            targetTex = privTex
        } else {
            // Fallback when bytesNoCopy is unavailable: shared texture replace (still zero Swift Data/CGImage copy).
            let fmt: MTLPixelFormat = (format == 0) ? .bgra8Unorm : .rgba8Unorm
            let td = MTLTextureDescriptor.texture2DDescriptor(pixelFormat: fmt, width: width, height: height, mipmapped: false)
            td.usage = [.shaderRead]
            td.storageMode = .shared
            guard let sharedTex = device.makeTexture(descriptor: td) else { return false }
            sharedTex.replace(region: MTLRegionMake2D(0, 0, width, height),
                              mipmapLevel: 0,
                              withBytes: rawPtr.advanced(by: offset),
                              bytesPerRow: stride)
            targetTex = sharedTex
        }

        let rp = MTLRenderPassDescriptor()
        rp.colorAttachments[0].texture = drawable.texture
        rp.colorAttachments[0].loadAction = .dontCare
        rp.colorAttachments[0].storeAction = .store
        guard let enc = cmdBuf.makeRenderCommandEncoder(descriptor: rp) else { return false }
        enc.setRenderPipelineState(pipeline)
        enc.setFragmentTexture(targetTex, index: 0)
        var rot = UInt32(rotation)
        enc.setFragmentBytes(&rot, length: MemoryLayout<UInt32>.size, index: 0)
        enc.drawPrimitives(type: .triangle, vertexStart: 0, vertexCount: 3)
        enc.endEncoding()

        cmdBuf.present(drawable)
        cmdBuf.commit()
        lastCmdBuf = cmdBuf
        return true
    }
}

final class ShmSurface {
    private let lock = NSLock()
    private var ptr: UnsafeMutableRawPointer?
    private var mapLen: Int = 0
    private var shmBuffer: MTLBuffer?
    private(set) var width: Int = 0
    private(set) var height: Int = 0
    private var stride: Int = 0
    private var format: UInt32 = 1
    private var bufOffset: Int = 16384
    private var bufSize: Int = 0
    private var lastSeq: UInt64 = 0
    private let colorSpace = CGColorSpaceCreateDeviceRGB()

    deinit { unmapLocked() }

    private func unmapLocked() {
        shmBuffer = nil
        if let p = ptr {
            Darwin.munmap(p, mapLen)
            ptr = nil
            mapLen = 0
        }
        lastSeq = 0
    }

    func open(name: String, width: Int, height: Int, stride: Int, format: UInt32, device: MTLDevice?) -> Bool {
        lock.lock()
        defer { lock.unlock() }
        unmapLocked()
        let fd = name.withCString { c_shm_open($0, O_RDONLY, 0) }
        guard fd >= 0 else { return false }
        defer { Darwin.close(fd) }
        var st = Darwin.stat()
        guard Darwin.fstat(fd, &st) == 0, st.st_size >= 16384 else { return false }
        let len = Int(st.st_size)
        let mapped = Darwin.mmap(nil, len, PROT_READ, MAP_SHARED, fd, 0)
        guard mapped != MAP_FAILED, let base = mapped else { return false }
        self.ptr = base
        self.mapLen = len
        self.width = width
        self.height = height
        self.stride = stride
        self.format = format
        self.bufOffset = Int(base.loadUnaligned(fromByteOffset: 32, as: UInt32.self))
        self.bufSize = Int(base.loadUnaligned(fromByteOffset: 36, as: UInt32.self))
        if let device {
            // Apple Silicon SHM is 16 KiB page-aligned (frames.rs), enabling zero-copy Metal import.
            self.shmBuffer = device.makeBuffer(bytesNoCopy: base, length: len, options: .storageModeShared, deallocator: nil)
        }
        return true
    }

    func renderLatestMetal(renderer: MetalRenderer, layer: CAMetalLayer, rotation: Int, force: Bool = false) -> Bool {
        lock.lock()
        defer { lock.unlock() }
        guard let base = ptr, width > 0, height > 0, bufSize > 0 else { return false }
        OSMemoryBarrier()
        let seq1 = base.loadUnaligned(fromByteOffset: 48, as: UInt64.self)
        guard seq1 > 0, (force || seq1 != lastSeq) else { return false }
        let idx = Int(base.loadUnaligned(fromByteOffset: 40, as: UInt32.self))
        guard idx >= 0 && idx < 3 else { return false }
        let off = bufOffset + idx * bufSize
        let bytesNeeded = stride * height
        guard off + bytesNeeded <= mapLen else { return false }

        let ok = renderer.render(fromShmBuffer: shmBuffer, rawPtr: base, offset: off,
                                 width: width, height: height, stride: stride, bufSize: bufSize,
                                 format: format, rotation: rotation, to: layer)
        OSMemoryBarrier()
        let seq2 = base.loadUnaligned(fromByteOffset: 48, as: UInt64.self)
        if ok && seq2 <= seq1 + 1 {
            lastSeq = seq1
            return true
        }
        return false
    }

    func latestCGImage(ignoreSeq: Bool = false) -> CGImage? {
        lock.lock()
        defer { lock.unlock() }
        guard let base = ptr, width > 0, height > 0, bufSize > 0 else { return nil }
        OSMemoryBarrier()
        let seq1 = base.loadUnaligned(fromByteOffset: 48, as: UInt64.self)
        guard seq1 > 0, (ignoreSeq || seq1 != lastSeq) else { return nil }
        let idx = Int(base.loadUnaligned(fromByteOffset: 40, as: UInt32.self))
        guard idx >= 0 && idx < 3 else { return nil }
        let off = bufOffset + idx * bufSize
        let bytesNeeded = stride * height
        guard off + bytesNeeded <= mapLen else { return nil }

        let data = Data(bytes: base.advanced(by: off), count: bytesNeeded)
        OSMemoryBarrier()
        let seq2 = base.loadUnaligned(fromByteOffset: 48, as: UInt64.self)
        if !ignoreSeq && seq2 > seq1 + 1 { return nil }
        if !ignoreSeq { lastSeq = seq1 }

        guard let provider = CGDataProvider(data: data as CFData) else { return nil }
        let info: CGBitmapInfo = (format == 0)
            ? CGBitmapInfo(rawValue: CGImageAlphaInfo.noneSkipFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue)
            : CGBitmapInfo(rawValue: CGImageAlphaInfo.noneSkipLast.rawValue | CGBitmapInfo.byteOrder32Big.rawValue)

        return CGImage(
            width: width,
            height: height,
            bitsPerComponent: 8,
            bitsPerPixel: 32,
            bytesPerRow: stride,
            space: colorSpace,
            bitmapInfo: info,
            provider: provider,
            decode: nil,
            shouldInterpolate: true,
            intent: .defaultIntent
        )
    }
}

private extension CGImage {
    static let orientationContext = CIContext()

    func oriented(_ rotation: Int) -> CGImage {
        guard rotation != 0 else { return self }
        let direction: CGImagePropertyOrientation = rotation == 1 ? .left : rotation == 2 ? .down : .right
        let image = CIImage(cgImage: self).oriented(direction)
        return CGImage.orientationContext.createCGImage(image, from: image.extent) ?? self
    }
}

final class ViewportView: NSView {
    private let client: ControlClient
    private let adb: ADBHelper
    private let onToast: (String) -> Void
    private let onShortcut: (String) -> Void
    var onMasterEvent: (([String: Any]) -> Void)?
    var syncMaster = false
    var rotation = 0
    let metalLayer: CAMetalLayer?
    private var touching = false
    private var wheelTimer: DispatchWorkItem?
    private var wheelX: Int = 16384
    private var wheelY: Int = 16384
    private var wheelActive = false

    init(frame: NSRect, client: ControlClient, adb: ADBHelper, metalDevice: MTLDevice?,
         onToast: @escaping (String) -> Void, onShortcut: @escaping (String) -> Void) {
        self.client = client
        self.adb = adb
        self.onToast = onToast
        self.onShortcut = onShortcut
        if let dev = metalDevice {
            let ml = CAMetalLayer()
            ml.device = dev
            ml.pixelFormat = .bgra8Unorm
            ml.framebufferOnly = true
            ml.displaySyncEnabled = true
            ml.maximumDrawableCount = 3
            ml.backgroundColor = NSColor.black.cgColor
            self.metalLayer = ml
        } else {
            self.metalLayer = nil
        }
        super.init(frame: frame)
        wantsLayer = true
        if let ml = self.metalLayer {
            self.layer = ml
        } else {
            layer?.backgroundColor = NSColor.black.cgColor
            layer?.contentsGravity = .resizeAspect
        }
        registerForDraggedTypes([.fileURL])
    }

    required init?(coder: NSCoder) { fatalError() }

    override var acceptsFirstResponder: Bool { true }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        updateDrawableSize()
    }

    override func setFrameSize(_ newSize: NSSize) {
        super.setFrameSize(newSize)
        updateDrawableSize()
    }

    override func viewDidChangeBackingProperties() {
        super.viewDidChangeBackingProperties()
        updateDrawableSize()
    }

    func updateDrawableSize() {
        guard let ml = metalLayer else { return }
        let scale = window?.backingScaleFactor ?? NSScreen.main?.backingScaleFactor ?? 2.0
        ml.contentsScale = scale
        let pw = max(1, (bounds.width * scale).rounded())
        let ph = max(1, (bounds.height * scale).rounded())
        if ml.drawableSize.width != pw || ml.drawableSize.height != ph {
            ml.drawableSize = CGSize(width: pw, height: ph)
        }
    }

    private func normalizedCoords(for event: NSEvent) -> (Double, Double) {
        let pt = convert(event.locationInWindow, from: nil)
        let w = max(bounds.width, 1)
        let h = max(bounds.height, 1)
        let lx = max(0.0, min(1.0, Double(pt.x / w)))
        let ly = max(0.0, min(1.0, 1.0 - Double(pt.y / h)))
        switch rotation {
        case 1: return (1.0 - ly, lx)
        case 2: return (1.0 - lx, 1.0 - ly)
        case 3: return (ly, 1.0 - lx)
        default: return (lx, ly)
        }
    }

    override func mouseDown(with event: NSEvent) {
        window?.makeFirstResponder(self)
        touching = true
        let (nx, ny) = normalizedCoords(for: event)
        let (tx, ty) = (Int(nx * 32767.0), Int(ny * 32767.0))
        client.send("touch 0 1:\(tx):\(ty)")
        if syncMaster {
            onMasterEvent?(["ev": "touch", "phase": "down", "rx": nx, "ry": ny])
        }
    }

    override func mouseDragged(with event: NSEvent) {
        guard touching else { return }
        let (nx, ny) = normalizedCoords(for: event)
        let (tx, ty) = (Int(nx * 32767.0), Int(ny * 32767.0))
        client.send("touch 0 1:\(tx):\(ty)")
        if syncMaster {
            onMasterEvent?(["ev": "touch", "phase": "move", "rx": nx, "ry": ny])
        }
    }

    override func mouseUp(with event: NSEvent) {
        guard touching else { return }
        touching = false
        client.send("touch 0")
        if syncMaster {
            let (nx, ny) = normalizedCoords(for: event)
            onMasterEvent?(["ev": "touch", "phase": "up", "rx": nx, "ry": ny])
        }
    }

    override func rightMouseDown(with event: NSEvent) {
        client.sendBatch(["key 158 1", "key 158 0"]) // KEY_BACK
        if syncMaster {
            onMasterEvent?(["ev": "key", "code": 158, "down": true])
        }
    }

    override func scrollWheel(with event: NSEvent) {
        let dy = event.scrollingDeltaY
        if abs(dy) < 0.1 { return }
        let (nx, ny) = normalizedCoords(for: event)
        if !wheelActive {
            wheelActive = true
            wheelX = Int(nx * 32767.0)
            wheelY = Int(ny * 32767.0)
            client.send("touch 0 2:\(wheelX):\(wheelY)")
        }
        let step = Int(dy * (event.hasPreciseScrollingDeltas ? 24.0 : 120.0))
        wheelY = max(0, min(32767, wheelY + step))
        client.send("touch 0 2:\(wheelX):\(wheelY)")
        if syncMaster {
            let dyNorm = Double(step) / 32767.0
            onMasterEvent?(["ev": "scroll", "rx": nx, "ry": ny, "dy": dyNorm])
        }
        wheelTimer?.cancel()
        let work = DispatchWorkItem { [weak self] in
            guard let self = self, self.wheelActive else { return }
            self.wheelActive = false
            self.client.send("touch 0")
        }
        wheelTimer = work
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.12, execute: work)
    }

    override func keyDown(with event: NSEvent) {
        let mods = event.modifierFlags.intersection(.deviceIndependentFlagsMask)
        if mods.contains(.command) {
            switch event.charactersIgnoringModifiers?.lowercased() {
            case "h":
                client.sendBatch(["key 172 1", "key 172 0"]) // KEY_HOMEPAGE -> Android Home
                return
            case "[":
                client.sendBatch(["key 158 1", "key 158 0"]) // KEY_BACK
                return
            case "v":
                pasteClipboard()
                return
            case "s":
                onShortcut("screenshot")
                return
            case "r":
                onShortcut("rotate")
                return
            case "a": sendModifiedKey(mod: 29, code: 30); return // Ctrl+A
            case "c": sendModifiedKey(mod: 29, code: 46); return // Ctrl+C
            case "x": sendModifiedKey(mod: 29, code: 45); return // Ctrl+X
            case "z": sendModifiedKey(mod: 29, code: 44); return // Ctrl+Z
            default:
                return
            }
        }
        if let special = specialKeyCode(event.keyCode) {
            client.sendBatch(["key \(special) 1", "key \(special) 0"])
            if syncMaster {
                onMasterEvent?(["ev": "key", "code": special, "down": true])
            }
            return
        }
        if let chars = event.characters, !chars.isEmpty {
            var batch: [String] = []
            for ch in chars {
                if let (code, shift) = strokeForCharacter(ch) {
                    if shift { batch.append("key 42 1") }
                    batch.append("key \(code) 1")
                    batch.append("key \(code) 0")
                    if shift { batch.append("key 42 0") }
                }
            }
            if !batch.isEmpty {
                client.sendBatch(batch)
                if syncMaster {
                    onMasterEvent?(["ev": "text", "text": chars])
                }
                return
            }
        }
        if let ch = event.charactersIgnoringModifiers?.lowercased().first,
           let (code, _) = strokeForCharacter(ch) {
            let shift = mods.contains(.shift)
            if shift {
                sendModifiedKey(mod: 42, code: code)
            } else {
                client.sendBatch(["key \(code) 1", "key \(code) 0"])
            }
        }
    }

    private func sendModifiedKey(mod: Int, code: Int) {
        client.sendBatch(["key \(mod) 1", "key \(code) 1", "key \(code) 0", "key \(mod) 0"])
    }

    private func pasteClipboard() {
        guard let text = NSPasteboard.general.string(forType: .string), !text.isEmpty else { return }
        // Pure printable ASCII (<= 240 chars): type directly via evdev (instant, works in every app/WebView).
        if text.count <= 240 {
            var batch: [String] = []
            var allASCII = true
            for ch in text {
                if let (code, shift) = strokeForCharacter(ch) {
                    if shift { batch.append("key 42 1") }
                    batch.append("key \(code) 1")
                    batch.append("key \(code) 0")
                    if shift { batch.append("key 42 0") }
                } else {
                    allASCII = false
                    break
                }
            }
            if allASCII && !batch.isEmpty {
                client.sendBatch(batch)
                if syncMaster {
                    onMasterEvent?(["ev": "text", "text": text])
                }
                return
            }
        }
        // Fallback for longer or Unicode/Vietnamese text: adb shell input text (escaped for Android shell).
        guard adb.available else { return }
        let singleLine = text.replacingOccurrences(of: "\r\n", with: " ").replacingOccurrences(of: "\n", with: " ")
        let escaped = singleLine
            .replacingOccurrences(of: "\\", with: "\\\\")
            .replacingOccurrences(of: "'", with: "'\\''")
            .replacingOccurrences(of: " ", with: "%s")
        adb.run(["shell", "input text '\(escaped)'"])
        if syncMaster {
            onMasterEvent?(["ev": "text", "text": singleLine])
        }
    }

    // MARK: - Drag and Drop (APK install & media push)

    override func draggingEntered(_ sender: NSDraggingInfo) -> NSDragOperation {
        return adb.available ? .copy : []
    }

    override func performDragOperation(_ sender: NSDraggingInfo) -> Bool {
        guard adb.available,
              let urls = sender.draggingPasteboard.readObjects(forClasses: [NSURL.self], options: [.urlReadingFileURLsOnly: true]) as? [URL],
              !urls.isEmpty else { return false }

        let mediaExts: Set<String> = ["jpg", "jpeg", "png", "webp", "gif", "mp4", "mov", "mkv", "webm"]
        let bundleExts: Set<String> = ["apks", "xapk", "apkm"]
        for url in urls {
            let ext = url.pathExtension.lowercased()
            let name = url.lastPathComponent
            if ext == "apk" {
                onToast("Installing \(name)...")
                adb.run(["install", "-r", url.path]) { [onToast] ok, out in
                    if ok {
                        onToast("Installed \(name)")
                    } else if out.contains("NO_MATCHING_ABIS") {
                        onToast("\(name) is not made for ARM phones")
                    } else {
                        onToast("Install failed: \(out.prefix(60))")
                    }
                }
            } else if bundleExts.contains(ext) {
                installSplitBundle(url: url, name: name)
            } else if mediaExts.contains(ext) {
                let remote = "/sdcard/DCIM/Camera/\(name)"
                onToast("Sending \(name)...")
                adb.run(["push", url.path, remote]) { [adb, onToast] ok, _ in
                    if ok {
                        let safeRemote = remote.replacingOccurrences(of: "'", with: "'\\''")
                        adb.run(["shell", "am broadcast -a android.intent.action.MEDIA_SCANNER_SCAN_FILE -d 'file://\(safeRemote)'"])
                        onToast("Saved to Gallery: \(name)")
                    } else {
                        onToast("Failed to send \(name)")
                    }
                }
            } else {
                let remote = "/sdcard/Download/\(name)"
                onToast("Sending \(name)...")
                adb.run(["push", url.path, remote]) { [onToast] ok, _ in
                    onToast(ok ? "Saved to Downloads: \(name)" : "Failed to send \(name)")
                }
            }
        }
        return true
    }

    private func installSplitBundle(url: URL, name: String) {
        onToast("Extracting \(name)...")
        DispatchQueue.global(qos: .userInitiated).async { [adb, onToast] in
            let fm = FileManager.default
            let tmp = fm.temporaryDirectory.appendingPathComponent("anyprofile-apks-\(UUID().uuidString)")
            do {
                try fm.createDirectory(at: tmp, withIntermediateDirectories: true)
            } catch {
                DispatchQueue.main.async { onToast("Extract failed: \(name)") }
                return
            }
            let unzip = Process()
            unzip.executableURL = URL(fileURLWithPath: "/usr/bin/unzip")
            unzip.arguments = ["-q", "-o", url.path, "-d", tmp.path]
            unzip.standardOutput = Pipe()
            unzip.standardError = Pipe()
            do {
                try unzip.run()
                unzip.waitUntilExit()
            } catch {
                try? fm.removeItem(at: tmp)
                DispatchQueue.main.async { onToast("Extract failed: \(name)") }
                return
            }
            guard unzip.terminationStatus == 0 else {
                try? fm.removeItem(at: tmp)
                DispatchQueue.main.async { onToast("Corrupted or encrypted bundle: \(name)") }
                return
            }

            var apks: [String] = []
            var hasOBB = false
            if let en = fm.enumerator(at: tmp, includingPropertiesForKeys: [.isRegularFileKey]) {
                for case let f as URL in en {
                    let rel = f.path.replacingOccurrences(of: tmp.path + "/", with: "")
                    if rel.hasPrefix("__MACOSX/") || f.lastPathComponent.hasPrefix(".") { continue }
                    let fext = f.pathExtension.lowercased()
                    if fext == "obb" { hasOBB = true; break }
                    if fext == "apk" { apks.append(f.path) }
                }
            }
            if hasOBB {
                try? fm.removeItem(at: tmp)
                DispatchQueue.main.async { onToast("Bundles with .obb are not supported") }
                return
            }
            apks.sort()
            if apks.isEmpty || apks.count > 64 {
                try? fm.removeItem(at: tmp)
                DispatchQueue.main.async { onToast(apks.isEmpty ? "No .apk files in \(name)" : "Too many split APKs in \(name)") }
                return
            }
            DispatchQueue.main.async { onToast("Installing \(name) (\(apks.count) splits)...") }
            adb.run(["install-multiple", "-r"] + apks) { ok, out in
                try? fm.removeItem(at: tmp)
                if ok {
                    onToast("Installed \(name)")
                } else if out.contains("NO_MATCHING_ABIS") {
                    onToast("\(name) is not made for ARM phones")
                } else {
                    onToast("Install failed: \(out.prefix(60))")
                }
            }
        }
    }
}

func specialKeyCode(_ keyCode: UInt16) -> Int? {
    switch keyCode {
    case 36, 76: return 28  // Return -> KEY_ENTER
    case 51: return 14      // Backspace -> KEY_BACKSPACE
    case 117: return 111    // Forward Delete -> KEY_DELETE
    case 53: return 158     // Escape -> KEY_BACK
    case 48: return 15      // Tab -> KEY_TAB
    case 49: return 57      // Space -> KEY_SPACE
    case 115: return 102    // Home -> KEY_HOME (cursor start)
    case 119: return 107    // End -> KEY_END
    case 116: return 104    // PageUp -> KEY_PAGEUP
    case 121: return 109    // PageDown -> KEY_PAGEDOWN
    case 123: return 105    // Left
    case 124: return 106    // Right
    case 125: return 108    // Down
    case 126: return 103    // Up
    default: return nil
    }
}

func strokeForCharacter(_ ch: Character) -> (Int, Bool)? {
    let lower: [Character: Int] = [
        "a": 30, "b": 48, "c": 46, "d": 32, "e": 18, "f": 33, "g": 34, "h": 35, "i": 23,
        "j": 36, "k": 37, "l": 38, "m": 50, "n": 49, "o": 24, "p": 25, "q": 16, "r": 19,
        "s": 31, "t": 20, "u": 22, "v": 47, "w": 17, "x": 45, "y": 21, "z": 44,
    ]
    if let code = lower[ch] { return (code, false) }
    if let s = String(ch).lowercased().first, ch.isUppercase, let code = lower[s] {
        return (code, true)
    }
    let plain: [Character: Int] = [
        "1": 2, "2": 3, "3": 4, "4": 5, "5": 6, "6": 7, "7": 8, "8": 9, "9": 10, "0": 11,
        "-": 12, "=": 13, "[": 26, "]": 27, ";": 39, "'": 40, "`": 41, "\\": 43,
        ",": 51, ".": 52, "/": 53, " ": 57, "\n": 28, "\t": 15,
    ]
    if let code = plain[ch] { return (code, false) }
    let shifted: [Character: Int] = [
        "!": 2, "@": 3, "#": 4, "$": 5, "%": 6, "^": 7, "&": 8, "*": 9, "(": 10, ")": 11,
        "_": 12, "+": 13, "{": 26, "}": 27, ":": 39, "\"": 40, "~": 41, "|": 43,
        "<": 51, ">": 52, "?": 53,
    ]
    if let code = shifted[ch] { return (code, true) }
    return nil
}

final class RailButton: NSButton {
    private var tracking: NSTrackingArea?
    private var hovered = false
    var activeTint: NSColor? {
        didSet { updateStyle() }
    }

    init(symbol: String, tooltip: String, target: AnyObject, action: Selector) {
        super.init(frame: NSRect(x: 0, y: 0, width: 28, height: 28))
        isBordered = false
        wantsLayer = true
        layer?.cornerRadius = 6
        toolTip = tooltip
        self.target = target
        self.action = action
        setSymbol(symbol)
        updateStyle()
    }

    required init?(coder: NSCoder) { fatalError() }

    func setSymbol(_ name: String) {
        let cfg = NSImage.SymbolConfiguration(pointSize: 13, weight: .medium)
        let img = NSImage(systemSymbolName: name, accessibilityDescription: toolTip)?.withSymbolConfiguration(cfg)
        image = img
        imagePosition = .imageOnly
    }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let t = tracking { removeTrackingArea(t) }
        tracking = NSTrackingArea(rect: bounds, options: [.mouseEnteredAndExited, .activeAlways], owner: self, userInfo: nil)
        addTrackingArea(tracking!)
    }

    override func mouseEntered(with event: NSEvent) { hovered = true; updateStyle() }
    override func mouseExited(with event: NSEvent) { hovered = false; updateStyle() }

    private func updateStyle() {
        if let tint = activeTint {
            contentTintColor = tint
            layer?.backgroundColor = tint.withAlphaComponent(0.18).cgColor
        } else {
            contentTintColor = hovered ? .white : NSColor(white: 0.76, alpha: 1.0)
            layer?.backgroundColor = hovered ? NSColor(white: 1.0, alpha: 0.10).cgColor : NSColor.clear.cgColor
        }
    }
}

final class AppDelegate: NSObject, NSApplicationDelegate, NSWindowDelegate {
    private let controlPath: String
    private let viewSockPath: String
    private let titleText: String
    private let initialRect: NSRect
    private var onTop: Bool
    private var muted: Bool
    private let appMode: Bool
    private let ownerPID: pid_t
    private let noFocus: Bool
    private var minimized: Bool = false
    private var isOccluded: Bool = false
    private var isBossHidden: Bool = false
    private var fgFPS: Int = 0
    private var bgFPS: Int = 15
    private var hiddenFPS: Int = 1
    private var renderSuspended = false
    private var boosts: [String: (fps: Int, expiry: DispatchTime)] = [:]
    private var boostTimer: DispatchWorkItem?
    private var afkMode: Bool = false
    private var keepRunning: Bool = false
    private var closingForAFK: Bool = false
    private var closingFromSignal: Bool = false
    private var termSource: DispatchSourceSignal?
    private let boundsFile: String
    private let adb: ADBHelper
    private let client: ControlClient
    private var viewIPC: ViewIPCClient?
    private let metalRenderer = MetalRenderer()
    private lazy var cameraFeeder = CameraFeeder(controlPath: controlPath, metalDevice: metalRenderer?.device) { [weak self] msg in
        self?.showToast(msg)
    }

    private var toolbarWidth: CGFloat { appMode ? 0 : kToolbarWidth }

    private var window: NSWindow!
    private var viewport: ViewportView!
    private var rail: NSView!
    private var toastLabel: NSTextField!
    private var toastTimer: DispatchWorkItem?
    private var pinBtn: RailButton!
    private var muteBtn: RailButton!
    private var afkBtn: RailButton?
    private var titleMuteBtn: RailButton?
    private var titlePinBtn: RailButton?
    private var titleAfkBtn: RailButton?
    private var badgeContainer: NSView?
    private var badgeDot: NSView?
    private var badgeLabel: NSTextField?
    private var syncBadgeLabel: NSTextField?

    private let surface = ShmSurface()
    private let renderQueue = DispatchQueue(label: "anyprofile.view.render", qos: .userInteractive)
    private var renderRotation = 0
    private let pendingLock = NSLock()
    private var framePending = false
    private var aspectRatio: CGFloat
    private var preferredLongEdge: CGFloat
    private var isAutoTiled = false
    private var guestW: Int = 0
    private var guestH: Int = 0
    private var landscape = false
    private var autoRotate = true
    private var orientTimer: DispatchSourceTimer?
    private var orientPollTick: Int = 0
    private var orientPollBusy = false

    init(controlPath: String, viewSockPath: String, title: String, rect: NSRect, onTop: Bool, muted: Bool, appMode: Bool, keepRunning: Bool, autoTiled: Bool, ownerPID: pid_t, noFocus: Bool, boundsFile: String, adbBin: String, adbSerial: String) {
        self.controlPath = controlPath
        self.viewSockPath = viewSockPath
        self.titleText = title
        self.initialRect = rect
        self.onTop = onTop
        self.muted = muted
        self.appMode = appMode
        self.keepRunning = keepRunning
        self.isAutoTiled = autoTiled
        self.ownerPID = ownerPID
        self.noFocus = noFocus
        self.boundsFile = boundsFile
        self.adb = ADBHelper(bin: adbBin, serial: adbSerial)
        self.client = ControlClient(path: controlPath)
        self.aspectRatio = max(0.3, min(3.0, rect.width / max(rect.height, 1)))
        self.preferredLongEdge = max(rect.width, rect.height)
        self.landscape = rect.width > rect.height
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        let style: NSWindow.StyleMask = [.titled, .closable, .miniaturizable, .resizable]
        let screenH = NSScreen.main?.frame.height ?? 900
        let totalW = initialRect.width + toolbarWidth
        let cocoaRect = NSRect(x: initialRect.origin.x,
                               y: max(0, screenH - initialRect.origin.y - initialRect.height),
                               width: totalW,
                               height: initialRect.height)
        window = NSWindow(contentRect: cocoaRect, styleMask: style, backing: .buffered, defer: false)
        window.title = titleText
        window.delegate = self
        window.backgroundColor = NSColor(red: 0.06, green: 0.07, blue: 0.09, alpha: 1.0)
        window.appearance = NSAppearance(named: .darkAqua)
        window.minSize = landscape
            ? NSSize(width: 320 + toolbarWidth, height: 180)
            : NSSize(width: 200 + toolbarWidth, height: 300)
        applyOnTop()

        let root = NSView(frame: window.contentLayoutRect)
        root.wantsLayer = true
        root.layer?.backgroundColor = NSColor(red: 0.06, green: 0.07, blue: 0.09, alpha: 1.0).cgColor
        window.contentView = root

        viewport = ViewportView(frame: .zero, client: client, adb: adb, metalDevice: metalRenderer?.device,
                                onToast: { [weak self] msg in self?.showToast(msg) },
                                onShortcut: { [weak self] kind in
                                    if kind == "screenshot" { self?.actionScreenshot() }
                                    else if kind == "rotate" { self?.actionRotate() }
                                })
        viewport.onMasterEvent = { [weak self] ev in
            self?.viewIPC?.sendEvent(ev)
        }
        root.addSubview(viewport)
        installTitlebarAccessory()

        rail = buildRail()
        rail.isHidden = appMode
        root.addSubview(rail)

        toastLabel = NSTextField(labelWithString: "")
        toastLabel.font = .systemFont(ofSize: 11, weight: .medium)
        toastLabel.textColor = .white
        toastLabel.alignment = .center
        toastLabel.wantsLayer = true
        toastLabel.layer?.backgroundColor = NSColor(white: 0.08, alpha: 0.88).cgColor
        toastLabel.layer?.cornerRadius = 11
        toastLabel.layer?.borderWidth = 0.5
        toastLabel.layer?.borderColor = NSColor(white: 1.0, alpha: 0.14).cgColor
        toastLabel.isHidden = true
        root.addSubview(toastLabel)

        layoutSubviews()
        // Mirror Web's focus discipline: raise in front only if the user is still in
        // AnyProfile (or launched directly) and --no-focus was not set. If the user
        // already switched to another app while booting, show quietly without stealing focus.
        let frontPID = NSWorkspace.shared.frontmostApplication?.processIdentifier ?? 0
        let selfPID = ProcessInfo.processInfo.processIdentifier
        let shouldFocus = !noFocus && (ownerPID <= 0 || frontPID == ownerPID || frontPID == selfPID)
        if shouldFocus {
            window.makeKeyAndOrderFront(nil)
            window.makeFirstResponder(viewport)
            if #available(macOS 14.0, *) {
                NSApp.activate()
            } else {
                NSApp.activate(ignoringOtherApps: true)
            }
        } else {
            window.orderFront(nil)
        }
        installSignalHandler()
        if !viewSockPath.isEmpty {
            let ipc = ViewIPCClient(path: viewSockPath) { [weak self] obj in
                self?.handleIPCCommand(obj)
            }
            self.viewIPC = ipc
            ipc.start()
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.15) { [weak self] in
                self?.reportWorkArea()
            }
        }
        DistributedNotificationCenter.default().addObserver(
            self, selector: #selector(recordingChanged(_:)),
            name: Notification.Name("world.anytools.AnyScreen.capture.v1"),
            object: "\(getpid()):\(window.windowNumber)", suspensionBehavior: .deliverImmediately
        )
        client.sendBatch(["resume", "fps \(shouldFocus ? fgFPS : bgFPS)"])
        startFrameReader()
        startAutoRotateMonitor()
    }

    private func installTitlebarAccessory() {
        let holder = NSStackView()
        holder.orientation = .horizontal
        holder.alignment = .centerY
        holder.spacing = 5
        holder.edgeInsets = NSEdgeInsets(top: 0, left: 0, bottom: 0, right: 8)

        let syncLbl = NSTextField(labelWithString: "")
        syncLbl.font = .systemFont(ofSize: 10, weight: .semibold)
        syncLbl.textColor = .white
        syncLbl.wantsLayer = true
        syncLbl.layer?.cornerRadius = 4
        syncLbl.layer?.backgroundColor = NSColor.systemBlue.withAlphaComponent(0.75).cgColor
        syncLbl.isHidden = true
        self.syncBadgeLabel = syncLbl
        holder.addArrangedSubview(syncLbl)

        let pill = NSStackView()
        pill.orientation = .horizontal
        pill.alignment = .centerY
        pill.spacing = 4
        pill.edgeInsets = NSEdgeInsets(top: 2, left: 6, bottom: 2, right: 6)
        pill.wantsLayer = true
        pill.layer?.cornerRadius = 8
        pill.layer?.backgroundColor = NSColor(white: 1.0, alpha: 0.08).cgColor
        pill.isHidden = true

        let dot = NSView(frame: NSRect(x: 0, y: 0, width: 7, height: 7))
        dot.wantsLayer = true
        dot.layer?.cornerRadius = 3.5
        dot.layer?.backgroundColor = NSColor.systemGreen.cgColor
        dot.translatesAutoresizingMaskIntoConstraints = false
        NSLayoutConstraint.activate([dot.widthAnchor.constraint(equalToConstant: 7), dot.heightAnchor.constraint(equalToConstant: 7)])

        let lbl = NSTextField(labelWithString: "")
        lbl.font = .systemFont(ofSize: 10.5, weight: .medium)
        lbl.textColor = NSColor(white: 0.92, alpha: 1.0)
        lbl.lineBreakMode = .byTruncatingTail

        pill.addArrangedSubview(dot)
        pill.addArrangedSubview(lbl)
        holder.addArrangedSubview(pill)

        if appMode {
            holder.spacing = 3
            lbl.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
            let addTitleBtn = { (sym: String, tip: String, sel: Selector) -> RailButton in
                let b = RailButton(symbol: sym, tooltip: tip, target: self, action: sel)
                b.translatesAutoresizingMaskIntoConstraints = false
                NSLayoutConstraint.activate([b.widthAnchor.constraint(equalToConstant: 20), b.heightAnchor.constraint(equalToConstant: 20)])
                holder.addArrangedSubview(b)
                return b
            }
            _ = addTitleBtn("rotate.right", "Rotate Screen (Cmd+R)", #selector(actionRotate))
            let tAfk = addTitleBtn("moon.zzz", "Farm in Background (1 FPS · Keep-Alive)", #selector(actionHideToAFK))
            if afkMode || keepRunning { tAfk.activeTint = NSColor.systemTeal }
            self.titleAfkBtn = tAfk
            let tMute = addTitleBtn(muted ? "speaker.slash" : "speaker.wave.2", "Mute / Unmute", #selector(actionToggleMute))
            if muted { tMute.activeTint = NSColor.systemRed }
            self.titleMuteBtn = tMute
            let tPin = addTitleBtn(onTop ? "pin.fill" : "pin", "Always on Top", #selector(actionTogglePin))
            if onTop { tPin.activeTint = NSColor.systemBlue }
            self.titlePinBtn = tPin
        }

        self.badgeContainer = pill
        self.badgeDot = dot
        self.badgeLabel = lbl

        let acc = NSTitlebarAccessoryViewController()
        acc.view = holder
        acc.layoutAttribute = .trailing
        window.addTitlebarAccessoryViewController(acc)
    }

    @objc private func recordingChanged(_ note: Notification) {
        guard let id = note.userInfo?["id"] as? String, UUID(uuidString: id) != nil,
              let fps = note.userInfo?["fps"] as? Int, fps == 0 || (15...60).contains(fps) else { return }
        updateBoost(id, fps: fps)
    }

    private func updateBoost(_ id: String, fps: Int) {
        let old = boosts.values.map(\.fps).max()
        boosts[id] = fps == 0 ? nil : (fps, .now() + .seconds(5))
        refreshBoosts(previous: old)
    }

    private func refreshBoosts(previous: Int?) {
        boostTimer?.cancel()
        let now = DispatchTime.now()
        boosts = boosts.filter { $0.value.expiry > now }
        let current = boosts.values.map(\.fps).max()
        if let expiry = boosts.values.map(\.expiry).min() {
            let work = DispatchWorkItem { [weak self] in self?.refreshBoosts(previous: current) }
            boostTimer = work
            DispatchQueue.main.asyncAfter(deadline: expiry, execute: work)
        }
        if current != previous { applyEffectiveFPS() }
    }

    private func applyEffectiveFPS() {
        let boost = boosts.values.map(\.fps).max()
        let suspended = minimized || isBossHidden || (isOccluded && boost == nil)
        pendingLock.lock()
        let waking = renderSuspended && !suspended
        renderSuspended = suspended
        pendingLock.unlock()
        if suspended {
            client.send("fps \(hiddenFPS)")
        } else if !isOccluded && window?.isKeyWindow == true {
            client.sendBatch(["resume", "fps \(fgFPS)"])
        } else if let boost {
            let target = max(bgFPS, boost)
            client.sendBatch(["resume", "fps \(fgFPS == 0 ? target : min(fgFPS, target))"])
        } else {
            client.send("fps \(bgFPS)")
        }
        if waking { scheduleRender(force: true) }
    }

    private func syncTintButtons() {
        pinBtn?.setSymbol(onTop ? "pin.fill" : "pin")
        pinBtn?.activeTint = onTop ? NSColor.systemBlue : nil
        titlePinBtn?.setSymbol(onTop ? "pin.fill" : "pin")
        titlePinBtn?.activeTint = onTop ? NSColor.systemBlue : nil

        muteBtn?.setSymbol(muted ? "speaker.slash" : "speaker.wave.2")
        muteBtn?.activeTint = muted ? NSColor.systemRed : nil
        titleMuteBtn?.setSymbol(muted ? "speaker.slash" : "speaker.wave.2")
        titleMuteBtn?.activeTint = muted ? NSColor.systemRed : nil

        let afkTint: NSColor? = (afkMode || keepRunning) ? NSColor.systemTeal : nil
        afkBtn?.activeTint = afkTint
        titleAfkBtn?.activeTint = afkTint
    }

    private func handleIPCCommand(_ obj: [String: Any]) {
        guard let cmd = obj["cmd"] as? String else { return }
        switch cmd {
        case "set-frame":
            guard let x = (obj["x"] as? NSNumber)?.doubleValue,
                  let y = (obj["y"] as? NSNumber)?.doubleValue,
                  let w = (obj["w"] as? NSNumber)?.doubleValue,
                  let h = (obj["h"] as? NSNumber)?.doubleValue else { return }
            let auto = (obj["auto"] as? Bool) ?? false
            isAutoTiled = auto
            if guestW == 0 {
                aspectRatio = max(0.3, min(3.0, CGFloat(w) / max(CGFloat(h), 1)))
                landscape = w > h
            }
            let screenH = window.screen?.frame.height ?? NSScreen.main?.frame.height ?? 900
            let content = NSRect(x: x, y: max(0, screenH - y - h), width: w + toolbarWidth, height: h)
            let frameRect = window.frameRect(forContentRect: content)
            window.setFrame(frameRect, display: true, animate: false)
            layoutSubviews()
            scheduleRender(force: true)
            if !auto {
                preferredLongEdge = max(CGFloat(w), CGFloat(h))
                saveBounds()
            }
        case "set-title":
            if let t = obj["title"] as? String, !t.isEmpty {
                window.title = t
            }
        case "set-on-top":
            let on = (obj["on"] as? Bool) ?? false
            onTop = on
            applyOnTop()
            syncTintButtons()
            saveBounds()
        case "set-muted":
            let m = (obj["muted"] as? Bool) ?? false
            muted = m
            syncTintButtons()
            saveBounds()
        case "set-visible":
            let visible = (obj["visible"] as? Bool) ?? true
            isBossHidden = !visible
            if visible {
                window.orderFront(nil)
            } else {
                window.orderOut(nil)
            }
            applyEffectiveFPS()
        case "agent-input":
            updateBoost("agent", fps: 30)
        case "set-fps":
            if let fg = (obj["fg"] as? NSNumber)?.intValue { fgFPS = max(0, fg) }
            if let bg = (obj["bg"] as? NSNumber)?.intValue { bgFPS = max(1, bg) }
            if let hid = (obj["hidden"] as? NSNumber)?.intValue { hiddenFPS = max(1, hid) }
            if let afk = obj["afk"] as? Bool { afkMode = afk }
            if let kr = obj["keepRunning"] as? Bool { keepRunning = kr }
            syncTintButtons()
            applyEffectiveFPS()
        case "rotate":
            actionRotate()
        case "set-orientation":
            let silent = (obj["silent"] as? Bool) ?? false
            if (obj["mode"] as? String) == "auto" {
                autoRotate = true
                if adb.available {
                    adb.run(["shell", "settings put system accelerometer_rotation 1"])
                }
                if !silent { showToast("Auto-rotate") }
                pollAndroidOrientation(force: true)
            } else if let wantLandscape = obj["landscape"] as? Bool {
                autoRotate = false
                lockOrientation(wantLandscape, silent: silent)
            }
        case "afk-hide":
            actionHideToAFK()
        case "badge":
            let country = (obj["country"] as? String) ?? ""
            let status = (obj["status"] as? String) ?? "direct"
            let label = (obj["label"] as? String) ?? ""
            let flag = flagEmoji(for: country)
            let text: String
            if !flag.isEmpty {
                text = "\(flag) \(country.uppercased())"
            } else if !country.isEmpty {
                text = country.uppercased()
            } else if status == "direct" {
                text = "Direct"
            } else {
                text = "Proxy"
            }
            badgeLabel?.stringValue = text
            badgeContainer?.toolTip = label.isEmpty ? text : label
            let color: NSColor
            switch status {
            case "ok": color = .systemGreen
            case "err": color = .systemRed
            default: color = NSColor(white: 0.55, alpha: 1.0)
            }
            badgeDot?.layer?.backgroundColor = color.cgColor
            badgeContainer?.isHidden = false
        case "sync-role":
            let role = (obj["role"] as? String) ?? "none"
            let count = (obj["count"] as? NSNumber)?.intValue ?? 0
            viewport.syncMaster = (role == "master")
            if role == "master" {
                syncBadgeLabel?.stringValue = count > 0 ? " SYNC · \(count) " : " MASTER "
                syncBadgeLabel?.layer?.backgroundColor = NSColor.systemBlue.withAlphaComponent(0.85).cgColor
                syncBadgeLabel?.isHidden = false
            } else if role == "follower" {
                syncBadgeLabel?.stringValue = " SYNC "
                syncBadgeLabel?.layer?.backgroundColor = NSColor(white: 1.0, alpha: 0.16).cgColor
                syncBadgeLabel?.isHidden = false
            } else {
                syncBadgeLabel?.isHidden = true
            }
        default:
            break
        }
    }

    private func installSignalHandler() {
        signal(SIGTERM, SIG_IGN)
        let src = DispatchSource.makeSignalSource(signal: SIGTERM, queue: .main)
        src.setEventHandler { [weak self] in
            guard let self else { NSApp.terminate(nil); return }
            self.closingFromSignal = true
            self.cameraFeeder.stopAll()
            self.passFocusToCurrentDesktop()
            self.saveBounds()
            self.window?.orderOut(nil)
            NSApp.terminate(nil)
        }
        src.resume()
        termSource = src
    }

    // Mirrors internal/launcher/focus_darwin.go passFocus(): when an accessory window
    // closes while focused, activate the topmost visible regular app on the SAME desktop
    // so macOS never jumps to another Space or random background app.
    private func passFocusToCurrentDesktop() {
        let selfPID = ProcessInfo.processInfo.processIdentifier
        let frontPID = NSWorkspace.shared.frontmostApplication?.processIdentifier ?? 0
        guard frontPID == selfPID || window?.isKeyWindow == true else { return }
        guard let list = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] else {
            return
        }
        for w in list {
            guard let layer = w[kCGWindowLayer as String] as? Int, layer == 0 else { continue }
            if let alpha = w[kCGWindowAlpha as String] as? Double, alpha <= 0 { continue }
            guard let pid = w[kCGWindowOwnerPID as String] as? pid_t, pid != selfPID else { continue }
            guard let app = NSRunningApplication(processIdentifier: pid), app.activationPolicy == .regular else { continue }
            app.activate(options: [])
            return
        }
    }

    private func buildRail() -> NSView {
        let v = NSView(frame: .zero)
        v.wantsLayer = true
        v.layer?.backgroundColor = NSColor(red: 0.085, green: 0.095, blue: 0.115, alpha: 1.0).cgColor

        let sep = NSView(frame: .zero)
        sep.wantsLayer = true
        sep.layer?.backgroundColor = NSColor(white: 1.0, alpha: 0.08).cgColor
        sep.translatesAutoresizingMaskIntoConstraints = false
        v.addSubview(sep)
        NSLayoutConstraint.activate([
            sep.leadingAnchor.constraint(equalTo: v.leadingAnchor),
            sep.topAnchor.constraint(equalTo: v.topAnchor),
            sep.bottomAnchor.constraint(equalTo: v.bottomAnchor),
            sep.widthAnchor.constraint(equalToConstant: 1),
        ])

        let stack = NSStackView()
        stack.orientation = .vertical
        stack.alignment = .centerX
        stack.spacing = 6
        stack.translatesAutoresizingMaskIntoConstraints = false
        v.addSubview(stack)
        NSLayoutConstraint.activate([
            stack.topAnchor.constraint(equalTo: v.topAnchor, constant: 10),
            stack.leadingAnchor.constraint(equalTo: v.leadingAnchor, constant: 4),
            stack.trailingAnchor.constraint(equalTo: v.trailingAnchor, constant: -4),
        ])

        let addBtn = { (sym: String, tip: String, sel: Selector) -> RailButton in
            let b = RailButton(symbol: sym, tooltip: tip, target: self, action: sel)
            b.translatesAutoresizingMaskIntoConstraints = false
            NSLayoutConstraint.activate([b.widthAnchor.constraint(equalToConstant: 28), b.heightAnchor.constraint(equalToConstant: 28)])
            stack.addArrangedSubview(b)
            return b
        }

        _ = addBtn("chevron.backward", "Back (Esc / Right-click)", #selector(actionBack))
        _ = addBtn("circle", "Home (Cmd+H)", #selector(actionHome))
        _ = addBtn("square.on.square", "Recent Apps", #selector(actionRecents))

        let div1 = makeDivider()
        stack.addArrangedSubview(div1)

        _ = addBtn("rotate.right", "Rotate Screen (Cmd+R)", #selector(actionRotate))
        afkBtn = addBtn("moon.zzz", "Run in Background (1 FPS · Keep-Alive)", #selector(actionHideToAFK))
        if afkMode || keepRunning { afkBtn?.activeTint = NSColor.systemTeal }
        _ = addBtn("camera", "Screenshot to Desktop (Cmd+S)", #selector(actionScreenshot))

        let div2 = makeDivider()
        stack.addArrangedSubview(div2)

        _ = addBtn("speaker.plus", "Volume Up", #selector(actionVolUp))
        _ = addBtn("speaker.minus", "Volume Down", #selector(actionVolDown))
        muteBtn = addBtn(muted ? "speaker.slash" : "speaker.wave.2", "Mute / Unmute", #selector(actionToggleMute))
        if muted { muteBtn.activeTint = NSColor.systemRed }

        let div3 = makeDivider()
        stack.addArrangedSubview(div3)

        pinBtn = addBtn(onTop ? "pin.fill" : "pin", "Always on Top", #selector(actionTogglePin))
        if onTop { pinBtn.activeTint = NSColor.systemBlue }

        return v
    }

    private func makeDivider() -> NSView {
        let d = NSView()
        d.wantsLayer = true
        d.layer?.backgroundColor = NSColor(white: 1.0, alpha: 0.08).cgColor
        d.translatesAutoresizingMaskIntoConstraints = false
        NSLayoutConstraint.activate([d.widthAnchor.constraint(equalToConstant: 18), d.heightAnchor.constraint(equalToConstant: 1)])
        return d
    }

    private func layoutSubviews() {
        guard let root = window?.contentView else { return }
        let b = root.bounds
        let availW = max(1, b.width - toolbarWidth)
        let availH = max(1, b.height)
        // Always aspect-fit inside the content area so AppKit min-width constraints never stretch pixels.
        let safeAspect = max(0.3, min(3.0, aspectRatio))
        var fitW = availW
        var fitH = (fitW / safeAspect).rounded()
        if fitH > availH {
            fitH = availH
            fitW = (fitH * safeAspect).rounded()
        }
        let vx = ((availW - fitW) / 2).rounded()
        let vy = ((availH - fitH) / 2).rounded()
        viewport.frame = NSRect(x: vx, y: vy, width: max(1, fitW), height: max(1, fitH))
        rail.frame = NSRect(x: availW, y: 0, width: toolbarWidth, height: availH)
        positionToast()
    }

    private func reportWorkArea() {
        guard let screen = window?.screen ?? NSScreen.main else { return }
        let vis = screen.visibleFrame
        let fullH = screen.frame.height
        let x = Int(vis.origin.x.rounded())
        let y = Int(max(0, fullH - (vis.origin.y + vis.size.height)).rounded())
        let w = Int(vis.size.width.rounded())
        let h = Int(vis.size.height.rounded())
        if w >= 400 && h >= 300 {
            viewIPC?.sendEvent(["ev": "work-area", "x": x, "y": y, "w": w, "h": h])
        }
    }

    private func positionToast() {
        guard let toast = toastLabel, !toast.isHidden else { return }
        let sz = toast.fittingSize
        let pw = min(viewport.bounds.width - 24, sz.width + 22)
        let ph: CGFloat = 24
        toast.frame = NSRect(x: (viewport.bounds.width - pw) / 2,
                             y: viewport.bounds.height - ph - 14,
                             width: pw, height: ph)
    }

    private func showToast(_ text: String) {
        DispatchQueue.main.async { [weak self] in
            guard let self else { return }
            self.toastLabel.stringValue = text
            self.toastLabel.isHidden = false
            self.positionToast()
            self.toastTimer?.cancel()
            let work = DispatchWorkItem { [weak self] in
                self?.toastLabel.isHidden = true
            }
            self.toastTimer = work
            DispatchQueue.main.asyncAfter(deadline: .now() + 2.2, execute: work)
        }
    }

    // MARK: - Rail Actions

    @objc private func actionBack()    { client.sendBatch(["key 158 1", "key 158 0"]) }
    @objc private func actionHome()    { client.sendBatch(["key 172 1", "key 172 0"]) }
    @objc private func actionVolUp()   { client.sendBatch(["key 115 1", "key 115 0"]) }
    @objc private func actionVolDown() { client.sendBatch(["key 114 1", "key 114 0"]) }

    @objc private func actionRecents() {
        if adb.available {
            adb.run(["shell", "input keyevent 187"])
        } else {
            client.sendBatch(["key 139 1", "key 139 0"])
        }
    }

    private func startAutoRotateMonitor() {
        guard adb.available else { return }
        let t = DispatchSource.makeTimerSource(queue: .main)
        t.schedule(deadline: .now(), repeating: .milliseconds(800), leeway: .milliseconds(100))
        t.setEventHandler { [weak self] in
            self?.pollAndroidOrientation()
        }
        t.resume()
        orientTimer = t
    }

    private func pollAndroidOrientation(force: Bool = false) {
        guard autoRotate, adb.available, !minimized, !isOccluded, !isBossHidden, !orientPollBusy else { return }
        if !force {
            orientPollTick &+= 1
            // Throttle background/AFK dumpsys polling to cut host adb spawns and system_server lock contention.
            let stride = afkMode ? 8 : (window?.isKeyWindow == true ? 1 : 4)
            if orientPollTick % stride != 0 { return }
        }
        orientPollBusy = true
        // Android 17 no longer reports SurfaceOrientation. user_rotation is only a preference.
        let query = #"""
        rot=$(dumpsys window displays 2>/dev/null | sed -n '/Display: mDisplayId=0 /,/^ *mRotation=/s/^ *mRotation=\([0-3]\) .*/\1/p')
        if [ -n "$rot" ]; then echo "$rot"; else dumpsys input 2>/dev/null | sed -n 's/^ *SurfaceOrientation: *\([0-3]\)$/\1/p' | head -n 1; fi
        """#
        adb.run(["shell", query]) { [weak self] ok, out in
            guard let self else { return }
            self.orientPollBusy = false
            guard ok, self.autoRotate, let rotation = Int(out), (0...3).contains(rotation),
                  rotation != self.viewport.rotation else { return }
            self.applyRotation(rotation)
        }
    }

    @objc private func actionRotate() {
        autoRotate = false
        lockOrientation(!landscape)
    }

    private func lockOrientation(_ wantLandscape: Bool, silent: Bool = false) {
        landscape = wantLandscape
        guard guestW > 0, guestH > 0 else { return }
        let rotation = (guestW > guestH) == wantLandscape ? 0 : 1
        if adb.available {
            adb.run(["shell", "settings put system accelerometer_rotation 0; settings put system user_rotation \(rotation)"])
        }
        applyRotation(rotation)
        if !silent {
            showToast(wantLandscape ? "Landscape" : "Portrait")
        }
    }

    @objc private func actionHideToAFK() {
        closingForAFK = true
        keepRunning = true
        if !muted {
            muted = true
            if adb.available {
                adb.run(["shell", "cmd media_session volume --stream 3 --set 0"])
            }
            viewIPC?.sendEventSync(["ev": "mute-toggle", "muted": true])
        }
        viewIPC?.sendEventSync(["ev": "afk-background"])
        window.close()
    }

    @objc private func actionScreenshot() {
        guard let img = surface.latestCGImage(ignoreSeq: true) else {
            showToast("No frame yet")
            return
        }
        let rep = NSBitmapImageRep(cgImage: img.oriented(viewport.rotation))
        guard let png = rep.representation(using: .png, properties: [:]) else { return }
        let df = DateFormatter()
        df.dateFormat = "yyyyMMdd-HHmmss"
        let safeTitle = titleText.replacingOccurrences(of: "/", with: "-")
        let desktop = FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent("Desktop")
        let outURL = desktop.appendingPathComponent("AnyMobile-\(safeTitle)-\(df.string(from: Date())).png")
        do {
            try png.write(to: outURL)
            showToast("Screenshot saved to Desktop")
        } catch {
            showToast("Screenshot failed")
        }
    }

    private func applyOnTop() {
        window.level = onTop ? .floating : .normal
        window.collectionBehavior = [.moveToActiveSpace]
    }

    @objc private func actionTogglePin() {
        onTop.toggle()
        applyOnTop()
        syncTintButtons()
        saveBounds()
        showToast(onTop ? "Always on top" : "Unpinned")
    }

    @objc private func actionToggleMute() {
        muted.toggle()
        syncTintButtons()
        if adb.available {
            let vol = muted ? "0" : "10"
            adb.run(["shell", "cmd media_session volume --stream 3 --set \(vol)"])
        }
        saveBounds()
        viewIPC?.sendEvent(["ev": "mute-toggle", "muted": muted])
        showToast(muted ? "Muted" : "Unmuted")
    }

    // MARK: - Window Delegate & Aspect Lock

    func windowWillResize(_ sender: NSWindow, to frameSize: NSSize) -> NSSize {
        let chrome = sender.frameRect(forContentRect: .zero)
        let minH: CGFloat = landscape ? 200 : 320
        let contentH = max(minH, frameSize.height - chrome.height)
        let viewW = max(200, (contentH * aspectRatio).rounded())
        return NSSize(width: viewW + toolbarWidth + chrome.width, height: contentH + chrome.height)
    }

    func windowDidResize(_ notification: Notification) {
        layoutSubviews()
        scheduleRender(force: true)
    }

    func windowDidMove(_ notification: Notification) {
        if !isAutoTiled { saveBounds() }
    }
    func windowDidChangeScreen(_ notification: Notification) {
        reportWorkArea()
    }
    func windowDidEndLiveResize(_ notification: Notification) {
        isAutoTiled = false
        let curContent = window.contentRect(forFrameRect: window.frame)
        let curViewW = max(200, curContent.width - toolbarWidth)
        let curViewH = max(180, curContent.height)
        preferredLongEdge = max(curViewW, curViewH)
        saveBounds()
    }
    func windowDidBecomeKey(_ notification: Notification) {
        if minimized {
            minimized = false
            saveBounds()
        }
        viewIPC?.sendEvent(["ev": "focus"])
        applyEffectiveFPS()
        pollAndroidOrientation(force: true)
    }
    func windowDidResignKey(_ notification: Notification) { applyEffectiveFPS() }
    func windowDidMiniaturize(_ notification: Notification) {
        minimized = true
        saveBounds()
        applyEffectiveFPS()
    }
    func windowDidDeminiaturize(_ notification: Notification) {
        minimized = false
        saveBounds()
        applyEffectiveFPS()
    }
    func windowDidChangeOcclusionState(_ notification: Notification) {
        isOccluded = !window.occlusionState.contains(.visible)
        applyEffectiveFPS()
        if !isOccluded {
            scheduleRender(force: true)
            pollAndroidOrientation(force: true)
        }
    }

    private func applyGuestAspect(w: Int, h: Int) {
        guard w > 0, h > 0 else { return }
        guestW = w
        guestH = h
        if autoRotate {
            applyRotation(viewport.rotation)
        } else {
            lockOrientation(landscape, silent: true)
        }
    }

    private func applyRotation(_ rotation: Int) {
        viewport.rotation = rotation
        renderQueue.async { self.renderRotation = rotation }
        guard guestW > 0, guestH > 0 else { return }
        let (w, h) = rotation.isMultiple(of: 2) ? (guestW, guestH) : (guestH, guestW)
        landscape = w > h
        resizeWindowForAspect(w: w, h: h, animate: (aspectRatio > 1) != landscape)
        viewIPC?.sendEvent(["ev": "orientation", "landscape": landscape, "rotation": rotation, "w": w, "h": h])
    }

    private func resizeWindowForAspect(w: Int, h: Int, animate: Bool) {
        guard w > 0, h > 0 else { return }
        let isLandscape = w > h
        aspectRatio = CGFloat(w) / CGFloat(h)
        window.minSize = isLandscape
            ? NSSize(width: 320 + toolbarWidth, height: 180)
            : NSSize(width: 200 + toolbarWidth, height: 300)
        let curContent = window.contentRect(forFrameRect: window.frame)
        let curViewW = max(180, curContent.width - toolbarWidth)
        let curViewH = max(180, curContent.height)
        let longEdge = isAutoTiled ? max(curViewW, curViewH) : max(preferredLongEdge, max(curViewW, curViewH))
        let targetW: CGFloat
        let targetH: CGFloat
        if isLandscape {
            targetW = longEdge
            targetH = (targetW / aspectRatio).rounded()
        } else {
            targetH = longEdge
            targetW = (targetH * aspectRatio).rounded()
        }
        let vis = window.screen?.visibleFrame ?? NSScreen.main?.visibleFrame ?? NSRect(x: 0, y: 0, width: 1440, height: 900)
        let chrome = window.frameRect(forContentRect: .zero)
        let maxW = max(240, vis.width - 32 - toolbarWidth - chrome.width)
        let maxH = max(220, vis.height - 24 - chrome.height)
        let scale = min(1.0, min(maxW / max(targetW, 1), maxH / max(targetH, 1)))
        let finalContentW = (targetW * scale).rounded() + toolbarWidth
        let finalContentH = (targetH * scale).rounded()
        let center = NSPoint(x: window.frame.midX, y: window.frame.midY)
        var newFrame = window.frameRect(forContentRect: NSRect(x: 0, y: 0, width: finalContentW, height: finalContentH))
        newFrame.origin.x = max(vis.minX, min(vis.maxX - newFrame.width, center.x - newFrame.width / 2))
        newFrame.origin.y = max(vis.minY, min(vis.maxY - newFrame.height, center.y - newFrame.height / 2))
        window.setFrame(newFrame, display: true, animate: animate)
        layoutSubviews()
        scheduleRender(force: true)
        if !isAutoTiled {
            saveBounds()
        }
    }

    private func saveBounds() {
        guard !isAutoTiled, !boundsFile.isEmpty, let win = window else { return }
        let content = win.contentRect(forFrameRect: win.frame)
        let screenH = win.screen?.frame.height ?? NSScreen.main?.frame.height ?? 900
        let x = Int(content.origin.x.rounded())
        let y = Int(max(0, screenH - content.origin.y - content.height).rounded())
        let w = Int(max(200, content.width - toolbarWidth).rounded())
        let h = Int(content.height.rounded())
        guard w >= 200, h >= 180 else { return }
        let obj: [String: Any] = ["x": x, "y": y, "w": w, "h": h, "onTop": onTop, "unpinned": !onTop, "muted": muted, "minimized": minimized, "landscape": landscape]
        if let out = try? JSONSerialization.data(withJSONObject: obj) {
            try? out.write(to: URL(fileURLWithPath: boundsFile), options: .atomic)
        }
    }

    func windowWillClose(_ notification: Notification) {
        DistributedNotificationCenter.default().removeObserver(self, name: Notification.Name("world.anytools.AnyScreen.capture.v1"), object: nil)
        boostTimer?.cancel()
        orientTimer?.cancel()
        orientTimer = nil
        minimized = false
        cameraFeeder.stopAll()
        if !closingFromSignal {
            if closingForAFK {
                // Dedicated Background/AFK rail button: keep VM alive at 1 FPS (~0% GPU).
                client.sendSyncNow("resume")
                client.sendSyncNow("fps \(hiddenFPS)")
            } else if appMode && !stopOnClose {
                if afkMode || keepRunning {
                    client.sendSyncNow("resume")
                    client.sendSyncNow("fps \(hiddenFPS)")
                } else {
                    // Standalone APK mode (non-AFK): freeze vCPUs immediately for ~0% idle CPU.
                    client.sendSyncNow("pause")
                }
            } else {
                // Closing a Mobile window shuts down the VM completely (use the Background rail button to keep running).
                viewIPC?.sendEventSync(["ev": "window-close"])
            }
        }
        passFocusToCurrentDesktop()
        saveBounds()
        window?.orderOut(nil)
        NSApp.terminate(nil)
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { true }

    // MARK: - Coalesced Zero-Copy Frame Reader

    private var forceNextFrame = false

    private func scheduleRender(force: Bool = false) {
        pendingLock.lock()
        if !force && renderSuspended {
            pendingLock.unlock()
            return
        }
        if force { forceNextFrame = true }
        if framePending {
            pendingLock.unlock()
            return
        }
        framePending = true
        pendingLock.unlock()

        renderQueue.async { [weak self] in
            guard let self else { return }
            self.pendingLock.lock()
            self.framePending = false
            let forceNow = self.forceNextFrame
            self.forceNextFrame = false
            self.pendingLock.unlock()

            if let renderer = self.metalRenderer, let ml = self.viewport.metalLayer {
                _ = self.surface.renderLatestMetal(renderer: renderer, layer: ml, rotation: self.renderRotation, force: forceNow)
            } else if let img = self.surface.latestCGImage(ignoreSeq: forceNow) {
                DispatchQueue.main.async {
                    CATransaction.begin()
                    CATransaction.setDisableActions(true)
                    self.viewport.layer?.contents = img.oriented(self.viewport.rotation)
                    CATransaction.commit()
                }
            }
        }
    }

    private func startFrameReader() {
        DispatchQueue.global(qos: .userInteractive).async { [weak self] in
            guard let self else { return }
            let fd = connectUnix(self.controlPath)
            guard fd >= 0 else {
                DispatchQueue.main.async { NSApp.terminate(nil) }
                return
            }
            let sub = Array("subscribe\n".utf8)
            _ = sub.withUnsafeBytes { Darwin.write(fd, $0.baseAddress, $0.count) }

            var buf = Data()
            var tmp = [UInt8](repeating: 0, count: 8192)
            while true {
                let n = Darwin.read(fd, &tmp, tmp.count)
                if n <= 0 { break }
                buf.append(tmp, count: n)
                var hasNewFrame = false
                while let nl = buf.firstIndex(of: 0x0A) {
                    let lineData = buf.subdata(in: 0..<nl)
                    buf.removeSubrange(0...nl)
                    guard let line = String(data: lineData, encoding: .utf8) else { continue }
                    let parts = line.split(separator: " ")
                    if parts.first == "frames", parts.count >= 8, parts[1] == "0" {
                        let w = Int(parts[3]) ?? 0
                        let h = Int(parts[4]) ?? 0
                        let stride = Int(parts[5]) ?? 0
                        let fmt = UInt32(parts[6]) ?? 1
                        let shm = String(parts[7].dropFirst(4)) // strip "shm:"
                        self.renderQueue.sync {
                            self.metalRenderer?.waitIdle()
                            _ = self.surface.open(name: shm, width: w, height: h, stride: stride, format: fmt, device: self.metalRenderer?.device)
                        }
                        if w > 0 && h > 0 {
                            DispatchQueue.main.async {
                                self.applyGuestAspect(w: w, h: h)
                            }
                        }
                        hasNewFrame = true
                    } else if parts.first == "frame", parts.count >= 3, parts[1] == "0" {
                        hasNewFrame = true
                    } else if parts.first == "camera", parts.count >= 3, let camIdx = Int(parts[1]) {
                        if parts[2] == "on", parts.count >= 6,
                           let w = Int(parts[3]), let h = Int(parts[4]), let fps = Int(parts[5]) {
                            self.cameraFeeder.setActive(index: camIdx, width: w, height: h, fps: fps)
                        } else if parts[2] == "off" {
                            self.cameraFeeder.setInactive(index: camIdx)
                        }
                    }
                }
                if hasNewFrame {
                    self.scheduleRender()
                }
            }
            Darwin.close(fd)
            self.cameraFeeder.stopAll()
            DispatchQueue.main.async { NSApp.terminate(nil) }
        }
    }
}

var controlPath = ""
var viewSockPath = ""
var title = "AnyProfile Mobile"
var winX: Double = 1040
var winY: Double = 80
var winW: Double = 332
var winH: Double = 720
var onTop = false
var muted = false
var appMode = false
var stopOnClose = false
var keepRunning = false
var autoTiled = false
var ownerPID: pid_t = 0
var noFocus = false
var boundsFile = ""
var adbBin = ""
var adbSerial = ""

var i = 1
let args = CommandLine.arguments
while i < args.count {
    switch args[i] {
    case "--control":      if i + 1 < args.count { controlPath = args[i + 1]; i += 1 }
    case "--view-sock":    if i + 1 < args.count { viewSockPath = args[i + 1]; i += 1 }
    case "--title":        if i + 1 < args.count { title = args[i + 1]; i += 1 }
    case "--x":            if i + 1 < args.count { winX = Double(args[i + 1]) ?? winX; i += 1 }
    case "--y":            if i + 1 < args.count { winY = Double(args[i + 1]) ?? winY; i += 1 }
    case "--w":            if i + 1 < args.count { winW = Double(args[i + 1]) ?? winW; i += 1 }
    case "--h":            if i + 1 < args.count { winH = Double(args[i + 1]) ?? winH; i += 1 }
    case "--bounds-file":  if i + 1 < args.count { boundsFile = args[i + 1]; i += 1 }
    case "--adb-bin":      if i + 1 < args.count { adbBin = args[i + 1]; i += 1 }
    case "--adb-serial":   if i + 1 < args.count { adbSerial = args[i + 1]; i += 1 }
    case "--owner-pid":    if i + 1 < args.count { ownerPID = pid_t(Int32(args[i + 1]) ?? 0); i += 1 }
    case "--on-top":       onTop = true
    case "--muted":        muted = true
    case "--app-mode":     appMode = true
    case "--stop-on-close": stopOnClose = true
    case "--keep-running": keepRunning = true
    case "--auto-tiled":   autoTiled = true
    case "--no-focus":     noFocus = true
    default: break
    }
    i += 1
}

guard !controlPath.isEmpty else {
    fputs("usage: anyprofile-view --control <control.sock> [--title TITLE] [--x X --y Y --w W --h H] [--bounds-file PATH] [--adb-bin PATH --adb-serial SERIAL] [--owner-pid PID] [--on-top] [--muted] [--app-mode] [--stop-on-close] [--keep-running] [--no-focus]\n", stderr)
    exit(2)
}

signal(SIGPIPE, SIG_IGN)
let app = NSApplication.shared
app.setActivationPolicy(.accessory)
let delegate = AppDelegate(controlPath: controlPath, viewSockPath: viewSockPath, title: title,
                           rect: NSRect(x: winX, y: winY, width: winW, height: winH),
                           onTop: onTop, muted: muted, appMode: appMode, keepRunning: keepRunning,
                           autoTiled: autoTiled, ownerPID: ownerPID, noFocus: noFocus, boundsFile: boundsFile,
                           adbBin: adbBin, adbSerial: adbSerial)
app.delegate = delegate
app.run()
