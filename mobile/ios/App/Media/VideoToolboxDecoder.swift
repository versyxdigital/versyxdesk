import CoreMedia
import CoreVideo
import Foundation
import VideoToolbox
import VersyxDeskLogic

/// Hardware H.264 & HEVC VideoToolbox decoder producing zero-copy IOSurface `CVPixelBuffer`s
/// (`kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange` / `FullRange`) for `MetalViewportRenderer`.
///
/// Uses `versyxdesk-mobile-core`'s pure-Rust `parseAnnexBAccessUnit` to extract VPS/SPS/PPS and
/// 4-byte big-endian AVCC/HVCC sample data without duplicated Swift bitstream parsing.
final class VideoToolboxDecoder: @unchecked Sendable {
    typealias FrameOutputHandler = @Sendable (_ pixelBuffer: CVPixelBuffer, _ monitorIndex: UInt32, _ seq: UInt64, _ width: UInt32, _ height: UInt32) -> Void
    typealias DecodeStatusHandler = @Sendable (_ monitorIndex: UInt32, _ isOk: Bool, _ isBackgroundReset: Bool) -> Void

    private let decodeQueue = DispatchQueue(label: "digital.versyx.videotoolbox", qos: .userInteractive)
    private let coreBridge: VersyxCoreBridgeProtocol
    private let onFrameDecoded: FrameOutputHandler
    private let onDecodeStatus: DecodeStatusHandler

    private var session: VTDecompressionSession?
    private var formatDescription: CMVideoFormatDescription?
    private var activeCodec: ActiveVideoCodecModel?
    private var cachedVps: [Data] = []
    private var cachedSps: [Data] = []
    private var cachedPps: [Data] = []
    private var waitingForIdr: Bool = true
    private var hadRecentDecodeError: Bool = false
    private var isInvalidated: Bool = false

    init(
        coreBridge: VersyxCoreBridgeProtocol,
        onFrameDecoded: @escaping FrameOutputHandler,
        onDecodeStatus: @escaping DecodeStatusHandler
    ) {
        self.coreBridge = coreBridge
        self.onFrameDecoded = onFrameDecoded
        self.onDecodeStatus = onDecodeStatus
    }

    deinit {
        tearDownSessionLocked()
    }

    /// Submits an incoming Annex-B H.264/HEVC access unit from Rust's background observer thread.
    func decode(_ frame: VideoFrameModel) {
        decodeQueue.async { [weak self] in
            self?.decodeOnQueue(frame)
        }
    }

    /// Called when the app returns from background or resolution/codec changes so stale sessions
    /// are cleanly rebuilt on the next IDR without counting as a codec step-down failure.
    func resetForForegroundOrReconnect() {
        decodeQueue.async { [weak self] in
            guard let self, !self.isInvalidated else { return }
            self.tearDownSessionLocked()
            self.waitingForIdr = true
        }
    }

    func invalidate() {
        decodeQueue.sync {
            isInvalidated = true
            tearDownSessionLocked()
        }
    }

    // MARK: - Internal Serial Decode Pipeline

    private func decodeOnQueue(_ frame: VideoFrameModel) {
        guard !isInvalidated else { return }
        guard frame.codec == .h264 || frame.codec == .hevc else { return }

        let parsed: ParsedAccessUnitModel
        do {
            parsed = try coreBridge.parseAnnexBAccessUnit(codec: frame.codec, annexB: frame.annexB)
        } catch {
            waitingForIdr = true
            hadRecentDecodeError = true
            onDecodeStatus(frame.monitorIndex, false, false)
            return
        }

        let codecChanged = (activeCodec != parsed.codec)
        if codecChanged {
            tearDownSessionLocked()
            activeCodec = parsed.codec
            waitingForIdr = true
        }

        if parsed.hasParameterSets {
            let paramsChanged = codecChanged
                || parsed.vps != cachedVps
                || parsed.sps != cachedSps
                || parsed.pps != cachedPps
                || formatDescription == nil
            if paramsChanged {
                guard rebuildFormatAndSession(parsed: parsed) else {
                    waitingForIdr = true
                    hadRecentDecodeError = true
                    onDecodeStatus(frame.monitorIndex, false, false)
                    return
                }
            }
        }

        if waitingForIdr {
            guard parsed.isIdr || frame.isKeyframe else {
                return
            }
            guard formatDescription != nil, session != nil else {
                hadRecentDecodeError = true
                onDecodeStatus(frame.monitorIndex, false, false)
                return
            }
            waitingForIdr = false
        }

        guard !parsed.avccSampleData.isEmpty,
              let formatDesc = formatDescription,
              let activeSession = session
        else {
            return
        }

        guard let sampleBuffer = Self.makeSampleBuffer(
            avccData: parsed.avccSampleData,
            formatDescription: formatDesc,
            ptsSeq: frame.seq
        ) else {
            waitingForIdr = true
            hadRecentDecodeError = true
            onDecodeStatus(frame.monitorIndex, false, false)
            return
        }

        let monitorIndex = frame.monitorIndex
        let seq = frame.seq
        let width = frame.width
        let height = frame.height

        // Capture synchronous VideoToolbox callback outcome locally so we NEVER call
        // `VTDecompressionSessionInvalidate` / `WaitForAsynchronousFrames` re-entrantly from
        // inside VideoToolbox's own output handler.
        final class SyncDecodeOutcome: @unchecked Sendable {
            var callbackInvoked: Bool = false
            var status: OSStatus = noErr
            var dropped: Bool = false
            var pixelBuffer: CVPixelBuffer?
        }
        let outcome = SyncDecodeOutcome()

        // Synchronous hardware decode on our dedicated `.userInteractive` serial queue takes ~1–2 ms
        // on Apple Silicon (kVTDecompressionPropertyKey_RealTime = true is already set on the
        // session), guarantees strict FIFO frame ordering, and avoids async callback races.
        let flags: VTDecodeFrameFlags = []
        let submitStatus = VTDecompressionSessionDecodeFrame(
            activeSession,
            sampleBuffer: sampleBuffer,
            flags: flags,
            infoFlagsOut: nil
        ) { status, infoFlags, imageBuffer, _, _ in
            outcome.callbackInvoked = true
            outcome.status = status
            outcome.dropped = infoFlags.contains(.frameDropped)
            outcome.pixelBuffer = imageBuffer
        }

        let effectiveStatus = (outcome.callbackInvoked && outcome.status != noErr) ? outcome.status : submitStatus
        if effectiveStatus != noErr {
            let isInvalidSession = (effectiveStatus == kVTInvalidSessionErr)
            if isInvalidSession {
                tearDownSessionLocked()
            } else {
                hadRecentDecodeError = true
            }
            waitingForIdr = true
            onDecodeStatus(monitorIndex, false, isInvalidSession)
            return
        }

        if outcome.dropped {
            waitingForIdr = true
            onDecodeStatus(monitorIndex, false, true)
            return
        }

        guard let pixelBuffer = outcome.pixelBuffer else { return }
        let cleanW = width > 0 ? width : UInt32(CVPixelBufferGetWidth(pixelBuffer))
        let cleanH = height > 0 ? height : UInt32(CVPixelBufferGetHeight(pixelBuffer))
        onFrameDecoded(pixelBuffer, monitorIndex, seq, cleanW, cleanH)
        if hadRecentDecodeError {
            hadRecentDecodeError = false
            onDecodeStatus(monitorIndex, true, false)
        }
    }

    private func rebuildFormatAndSession(parsed: ParsedAccessUnitModel) -> Bool {
        guard let newDesc = Self.createFormatDescription(
            codec: parsed.codec,
            vps: parsed.vps,
            sps: parsed.sps,
            pps: parsed.pps
        ) else {
            return false
        }

        cachedVps = parsed.vps
        cachedSps = parsed.sps
        cachedPps = parsed.pps
        formatDescription = newDesc

        if let existing = session,
           VTDecompressionSessionCanAcceptFormatDescription(existing, formatDescription: newDesc) {
            return true
        }

        if let existing = session {
            VTDecompressionSessionWaitForAsynchronousFrames(existing)
            VTDecompressionSessionInvalidate(existing)
            session = nil
        }

        let imageAttributes: [CFString: Any] = [
            kCVPixelBufferPixelFormatTypeKey: NSNumber(value: kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange),
            kCVPixelBufferMetalCompatibilityKey: kCFBooleanTrue as Any,
            kCVPixelBufferIOSurfacePropertiesKey: [:] as [CFString: Any]
        ]

        var createdSession: VTDecompressionSession?
        let status = VTDecompressionSessionCreate(
            allocator: kCFAllocatorDefault,
            formatDescription: newDesc,
            decoderSpecification: nil,
            imageBufferAttributes: imageAttributes as CFDictionary,
            outputCallback: nil,
            decompressionSessionOut: &createdSession
        )
        guard status == noErr, let createdSession else {
            return false
        }

        VTSessionSetProperty(createdSession, key: kVTDecompressionPropertyKey_RealTime, value: kCFBooleanTrue)
        session = createdSession
        return true
    }

    private func tearDownSessionLocked() {
        if let existing = session {
            VTDecompressionSessionWaitForAsynchronousFrames(existing)
            VTDecompressionSessionInvalidate(existing)
            session = nil
        }
        formatDescription = nil
        cachedVps.removeAll()
        cachedSps.removeAll()
        cachedPps.removeAll()
    }

    /// Creates a `CMVideoFormatDescription` safely by copying parameter-set NALs into a single
    /// contiguous backing buffer so every pointer remains valid for the duration of the C call.
    static func createFormatDescription(
        codec: ActiveVideoCodecModel,
        vps: [Data],
        sps: [Data],
        pps: [Data]
    ) -> CMVideoFormatDescription? {
        let allSets: [Data]
        switch codec {
        case .h264:
            guard !sps.isEmpty, !pps.isEmpty else { return nil }
            allSets = sps + pps
        case .hevc:
            guard !vps.isEmpty, !sps.isEmpty, !pps.isEmpty else { return nil }
            allSets = vps + sps + pps
        case .tiles:
            return nil
        }

        var flatBytes: [UInt8] = []
        var offsets: [Int] = []
        var sizes: [Int] = []
        offsets.reserveCapacity(allSets.count)
        sizes.reserveCapacity(allSets.count)

        for set in allSets {
            guard !set.isEmpty else { return nil }
            offsets.append(flatBytes.count)
            sizes.append(set.count)
            flatBytes.append(contentsOf: set)
        }

        var desc: CMVideoFormatDescription?
        let status: OSStatus = flatBytes.withUnsafeBufferPointer { flatBuf in
            guard let base = flatBuf.baseAddress else { return kCMFormatDescriptionError_InvalidParameter }
            let pointers = offsets.map { base.advanced(by: $0) }
            switch codec {
            case .h264:
                return CMVideoFormatDescriptionCreateFromH264ParameterSets(
                    allocator: kCFAllocatorDefault,
                    parameterSetCount: pointers.count,
                    parameterSetPointers: pointers,
                    parameterSetSizes: sizes,
                    nalUnitHeaderLength: 4,
                    formatDescriptionOut: &desc
                )
            case .hevc:
                return CMVideoFormatDescriptionCreateFromHEVCParameterSets(
                    allocator: kCFAllocatorDefault,
                    parameterSetCount: pointers.count,
                    parameterSetPointers: pointers,
                    parameterSetSizes: sizes,
                    nalUnitHeaderLength: 4,
                    extensions: nil,
                    formatDescriptionOut: &desc
                )
            case .tiles:
                return kCMFormatDescriptionError_InvalidParameter
            }
        }
        return status == noErr ? desc : nil
    }

    private static func makeSampleBuffer(
        avccData: Data,
        formatDescription: CMVideoFormatDescription,
        ptsSeq: UInt64
    ) -> CMSampleBuffer? {
        let length = avccData.count
        guard length > 4 else { return nil }

        var blockBuffer: CMBlockBuffer?
        let allocStatus = CMBlockBufferCreateWithMemoryBlock(
            allocator: kCFAllocatorDefault,
            memoryBlock: nil,
            blockLength: length,
            blockAllocator: kCFAllocatorDefault,
            customBlockSource: nil,
            offsetToData: 0,
            dataLength: length,
            flags: 0,
            blockBufferOut: &blockBuffer
        )
        guard allocStatus == kCMBlockBufferNoErr, let blockBuffer else {
            return nil
        }

        let copyStatus: OSStatus = avccData.withUnsafeBytes { rawBuf in
            guard let base = rawBuf.baseAddress else { return kCMBlockBufferBadPointerParameterErr }
            return CMBlockBufferReplaceDataBytes(
                with: base,
                blockBuffer: blockBuffer,
                offsetIntoDestination: 0,
                dataLength: length
            )
        }
        guard copyStatus == kCMBlockBufferNoErr else {
            return nil
        }

        var timing = CMSampleTimingInfo(
            duration: .invalid,
            presentationTimeStamp: CMTime(value: Int64(ptsSeq & 0x7FFF_FFFF_FFFF_FFFF), timescale: 1000),
            decodeTimeStamp: .invalid
        )
        var sampleSize = length
        var sampleBuffer: CMSampleBuffer?
        let sbStatus = CMSampleBufferCreateReady(
            allocator: kCFAllocatorDefault,
            dataBuffer: blockBuffer,
            formatDescription: formatDescription,
            sampleCount: 1,
            sampleTimingEntryCount: 1,
            sampleTimingArray: &timing,
            sampleSizeEntryCount: 1,
            sampleSizeArray: &sampleSize,
            sampleBufferOut: &sampleBuffer
        )
        return sbStatus == noErr ? sampleBuffer : nil
    }
}
