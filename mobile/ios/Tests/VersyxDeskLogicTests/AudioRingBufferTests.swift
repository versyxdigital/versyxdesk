import XCTest
@testable import VersyxDeskLogic

final class AudioRingBufferTests: XCTestCase {
    func testPrerollDeinterleavingWrapAroundAndUnderrunFade() {
        let ring = AudioRingBuffer(capacitySamples: 4096, prerollSamples: 8)

        // Below preroll threshold -> outputs silence and preserves buffered samples
        XCTAssertEqual(ring.write([0.5, -0.5, 0.25, -0.25]), 4)
        var left = [Float](repeating: 9.0, count: 4)
        var right = [Float](repeating: 9.0, count: 4)
        let pulledBeforePreroll = left.withUnsafeMutableBufferPointer { lBuf in
            right.withUnsafeMutableBufferPointer { rBuf in
                ring.readDeinterleaved(left: lBuf.baseAddress!, right: rBuf.baseAddress!, frameCount: 4)
            }
        }
        XCTAssertEqual(pulledBeforePreroll, 0)
        XCTAssertEqual(left, [0, 0, 0, 0])
        XCTAssertEqual(right, [0, 0, 0, 0])

        // Reach preroll threshold -> reads exact deinterleaved L/R samples
        XCTAssertEqual(ring.write([0.75, -0.75, 1.0, -1.0]), 4)
        let pulled = left.withUnsafeMutableBufferPointer { lBuf in
            right.withUnsafeMutableBufferPointer { rBuf in
                ring.readDeinterleaved(left: lBuf.baseAddress!, right: rBuf.baseAddress!, frameCount: 4, gain: 0.5)
            }
        }
        XCTAssertEqual(pulled, 4)
        XCTAssertEqual(left[0], 0.25, accuracy: 0.0001)
        XCTAssertEqual(right[0], -0.25, accuracy: 0.0001)
        XCTAssertEqual(left[3], 0.5, accuracy: 0.0001)
        XCTAssertEqual(right[3], -0.5, accuracy: 0.0001)
        XCTAssertEqual(ring.availableToRead, 0)

        // Wrap-around stress across multiple full ring capacities
        let chunk = [Float](repeating: 0.2, count: 1024)
        var drainL = [Float](repeating: 0, count: 512)
        var drainR = [Float](repeating: 0, count: 512)
        for _ in 0..<10 {
            XCTAssertEqual(ring.write(chunk), 1024)
            let readFrames = drainL.withUnsafeMutableBufferPointer { lBuf in
                drainR.withUnsafeMutableBufferPointer { rBuf in
                    ring.readDeinterleaved(left: lBuf.baseAddress!, right: rBuf.baseAddress!, frameCount: 512)
                }
            }
            XCTAssertEqual(readFrames, 512)
            XCTAssertEqual(drainL[511], 0.2, accuracy: 0.0001)
        }

        // Reset clears indices cleanly
        _ = ring.write([0.1, 0.2, 0.3, 0.4])
        ring.reset()
        XCTAssertEqual(ring.availableToRead, 0)
    }
}
