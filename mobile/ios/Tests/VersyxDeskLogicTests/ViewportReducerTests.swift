import XCTest
@testable import VersyxDeskLogic

final class ViewportReducerTests: XCTestCase {
    func testScaleModesPinchAnchorAndKeyboardSafePanRestore() {
        var reducer = ViewportStateReducer(
            viewportW: 390,
            viewportH: 844,
            desktopW: 1920,
            desktopH: 1080,
            scaleMode: .fit
        )

        let fitLayout = reducer.layout()
        XCTAssertEqual(fitLayout.renderedW, 390, accuracy: 0.5)
        XCTAssertGreaterThan(fitLayout.offsetY, 0) // letterboxed in portrait Fit

        // Pinch zoom around center preserves anchored desktop pixel
        let centerBefore = reducer.desktopPoint(viewX: 195, viewY: 422)
        reducer.applyPinch(targetZoom: 2.5, focusX: 195, focusY: 422)
        let centerAfter = reducer.desktopPoint(viewX: 195, viewY: 422)
        XCTAssertLessThanOrEqual(abs(centerBefore.x - centerAfter.x), 2)
        XCTAssertLessThanOrEqual(abs(centerBefore.y - centerAfter.y), 2)

        // Keyboard occlusion near bottom of desktop pans viewport upward, then restores on close
        reducer.setScaleMode(.fill)
        let panBeforeKb = reducer.panY
        reducer.updateKeyboardOcclusion(
            keyboardInsetH: 320,
            toolbarH: 80,
            cursorDesktopX: 960,
            cursorDesktopY: 1040
        )
        XCTAssertLessThan(reducer.panY, panBeforeKb)

        reducer.updateKeyboardOcclusion(
            keyboardInsetH: 0,
            toolbarH: 0,
            cursorDesktopX: 960,
            cursorDesktopY: 1040
        )
        XCTAssertEqual(reducer.panY, panBeforeKb, accuracy: 0.5)

        // 1:1 mode prefers crisp nearest filtering
        reducer.setScaleMode(.oneToOne)
        XCTAssertTrue(reducer.prefersNearestFiltering())
    }
}
