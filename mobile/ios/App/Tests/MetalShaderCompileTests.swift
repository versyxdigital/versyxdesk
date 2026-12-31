import Metal
import XCTest
@testable import VersyxDesk
@testable import VersyxDeskLogic

final class MetalShaderCompileTests: XCTestCase {
    @MainActor
    func testMetalViewportRendererInitializesAndAcceptsRgbaAndTileOverlays() throws {
        guard let device = MTLCreateSystemDefaultDevice() else {
            throw XCTSkip("Metal device unavailable in headless environment")
        }
        let renderer = MetalViewportRenderer(device: device)
        XCTAssertNotNil(renderer, "Expected default.metallib NV12/RGBA pipelines to compile cleanly")

        let rgba = Data(repeating: 0xFF, count: 64 * 64 * 4)
        renderer?.submitRgbaFrame(
            RgbaFrameModel(monitorIndex: 0, width: 64, height: 64, seq: 1, rgba: rgba)
        )

        let patch = TilePatchModel(x: 0, y: 0, width: 16, height: 16, rgba: Data(repeating: 0x80, count: 16 * 16 * 4))
        renderer?.submitTileOverlay(
            TileOverlayModel(
                monitorIndex: 0,
                frameWidth: 64,
                frameHeight: 64,
                seq: 2,
                isFullFrame: false,
                moves: [],
                tiles: [patch]
            )
        )

        renderer?.updateCursorShape(
            CursorShapeModel(
                shapeId: 42,
                visible: true,
                standardKind: "arrow",
                width: 16,
                height: 16,
                hotspotX: 1,
                hotspotY: 1,
                rgba: nil
            )
        )
        renderer?.flushTextureCache()
    }
}
