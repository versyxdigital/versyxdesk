import XCTest
@testable import VersyxDesk
@testable import VersyxDeskLogic

private final class SpyOpusDecoder: OpusDecoderDriverProtocol, @unchecked Sendable {
    private let lock = NSLock()
    private(set) var decodedFrames: Int = 0
    private(set) var plcFrames: Int = 0
    private(set) var resetCount: Int = 0

    func decodeFrame(opusPayload: Data) throws -> [Float] {
        lock.lock()
        decodedFrames += 1
        lock.unlock()
        return [Float](repeating: 0.25, count: AudioRingBuffer.opusFrameSamples)
    }

    func decodePlc() throws -> [Float] {
        lock.lock()
        plcFrames += 1
        lock.unlock()
        return [Float](repeating: 0.1, count: AudioRingBuffer.opusFrameSamples)
    }

    func reset() throws {
        lock.lock()
        resetCount += 1
        lock.unlock()
    }

    var sampleRate: UInt32 { 48_000 }
    var channels: UInt8 { 2 }
}

final class MobileAudioPlayerTests: XCTestCase {
    func testOpusSequenceGapTriggersPlcAndLargeGapTriggersReset() {
        let spy = SpyOpusDecoder()
        let ring = AudioRingBuffer(capacitySamples: 65_536, prerollSamples: 0)
        let player = MobileAudioPlayer(opusDecoder: spy, ringBuffer: ring)

        // seq 1 -> normal decode
        player.enqueue(.opus(seq: 1, payload: Data([0xFC, 0x01])))
        // seq 1 duplicate -> dropped
        player.enqueue(.opus(seq: 1, payload: Data([0xFC, 0x01])))
        // seq 4 (gap of 2 missing frames: 2, 3) -> 2 PLC frames + 1 decode
        player.enqueue(.opus(seq: 4, payload: Data([0xFC, 0x02])))
        // seq 20 (gap > 3) -> decoder reset + 1 decode
        player.enqueue(.opus(seq: 20, payload: Data([0xFC, 0x03])))

        let exp = expectation(description: "Drain audio decode queue")
        DispatchQueue.global().asyncAfter(deadline: .now() + 0.15) {
            exp.fulfill()
        }
        wait(for: [exp], timeout: 1.0)

        XCTAssertEqual(spy.decodedFrames, 3)
        XCTAssertEqual(spy.plcFrames, 2)
        XCTAssertEqual(spy.resetCount, 1)
        XCTAssertEqual(ring.availableToRead, 5 * AudioRingBuffer.opusFrameSamples)

        player.stop()
        player.flushPendingLifecycleForTesting()
        // stop() must drain/reset ring buffer cleanly once the render thread is stopped.
        XCTAssertEqual(ring.availableToRead, 0)
    }

    func testStartWhileMutedThenUnmuteTransitionsCleanly() {
        let spy = SpyOpusDecoder()
        // Keep preroll above 1 frame so an active CoreAudio HAL render callback on the iOS Simulator
        // cannot race-drain the single decoded packet before we assert buffered count and mute reset.
        let ring = AudioRingBuffer(capacitySamples: 65_536, prerollSamples: AudioRingBuffer.opusFrameSamples * 2)
        let player = MobileAudioPlayer(opusDecoder: spy, ringBuffer: ring)

        player.setMuted(true)
        player.start()
        // Enqueue while muted must be ignored
        player.enqueue(.opus(seq: 1, payload: Data([0xFC, 0x01])))
        // Unmuting after muted-start must resume accepting & decoding packets
        player.setMuted(false)
        player.flushPendingLifecycleForTesting()
        player.enqueue(.opus(seq: 2, payload: Data([0xFC, 0x02])))

        let exp = expectation(description: "Drain unmuted audio packet")
        DispatchQueue.global().asyncAfter(deadline: .now() + 0.15) {
            exp.fulfill()
        }
        wait(for: [exp], timeout: 1.0)

        XCTAssertEqual(spy.decodedFrames, 1)
        XCTAssertEqual(ring.availableToRead, AudioRingBuffer.opusFrameSamples)

        player.setMuted(true)
        player.flushPendingLifecycleForTesting()
        XCTAssertEqual(ring.availableToRead, 0)
        player.stop()
        player.flushPendingLifecycleForTesting()
    }

    func testPauseForBackgroundDropsPacketsAndResumeRestoresDecoding() {
        let spy = SpyOpusDecoder()
        let ring = AudioRingBuffer(capacitySamples: 65_536, prerollSamples: AudioRingBuffer.opusFrameSamples * 2)
        let player = MobileAudioPlayer(opusDecoder: spy, ringBuffer: ring)

        player.start()
        player.flushPendingLifecycleForTesting()

        player.pauseForBackground()
        player.flushPendingLifecycleForTesting()
        // Packets arriving while backgrounded must be dropped cleanly (zero queue growth).
        player.enqueue(.opus(seq: 1, payload: Data([0xFC, 0x01])))

        let bgExp = expectation(description: "Drain backgrounded audio queue")
        DispatchQueue.global().asyncAfter(deadline: .now() + 0.1) { bgExp.fulfill() }
        wait(for: [bgExp], timeout: 1.0)
        XCTAssertEqual(spy.decodedFrames, 0)
        XCTAssertEqual(ring.availableToRead, 0)

        // Foreground return resumes playback cleanly.
        player.resumeIfNeeded()
        player.flushPendingLifecycleForTesting()
        player.enqueue(.opus(seq: 2, payload: Data([0xFC, 0x02])))

        let fgExp = expectation(description: "Drain foreground audio queue")
        DispatchQueue.global().asyncAfter(deadline: .now() + 0.15) { fgExp.fulfill() }
        wait(for: [fgExp], timeout: 1.0)
        XCTAssertEqual(spy.decodedFrames, 1)
        XCTAssertEqual(ring.availableToRead, AudioRingBuffer.opusFrameSamples)

        player.stop()
        player.flushPendingLifecycleForTesting()
    }
}
