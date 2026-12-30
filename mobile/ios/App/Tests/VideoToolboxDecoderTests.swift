import CoreMedia
import XCTest
@testable import VersyxDesk
@testable import VersyxDeskLogic

final class VideoToolboxDecoderTests: XCTestCase {
    func testCreateH264FormatDescriptionFromValidBaselineParameterSets() {
        // Minimal valid H.264 Baseline 1920x1080 SPS & PPS (without Annex-B start codes)
        let sps = Data([
            0x67, 0x42, 0xC0, 0x28, 0xD9, 0x00, 0x78, 0x02,
            0x27, 0xE5, 0xC0, 0x44, 0x00, 0x00, 0x03, 0x00,
            0x04, 0x00, 0x00, 0x03, 0x00, 0xF0, 0x3C, 0x60,
            0xC6, 0x58
        ])
        let pps = Data([0x68, 0xCE, 0x38, 0x80])

        let desc = VideoToolboxDecoder.createFormatDescription(
            codec: .h264,
            vps: [],
            sps: [sps],
            pps: [pps]
        )
        XCTAssertNotNil(desc)
        if let desc {
            let dims = CMVideoFormatDescriptionGetDimensions(desc)
            XCTAssertEqual(dims.width, 1920)
            XCTAssertEqual(dims.height, 1080)
        }
    }

    func testCreateFormatDescriptionRejectsMissingParameterSets() {
        XCTAssertNil(VideoToolboxDecoder.createFormatDescription(codec: .h264, vps: [], sps: [], pps: []))
        XCTAssertNil(VideoToolboxDecoder.createFormatDescription(codec: .hevc, vps: [], sps: [Data([0x42])], pps: [Data([0x44])]))
        XCTAssertNil(VideoToolboxDecoder.createFormatDescription(codec: .tiles, vps: [], sps: [Data([0x67])], pps: [Data([0x68])]))
    }
}
