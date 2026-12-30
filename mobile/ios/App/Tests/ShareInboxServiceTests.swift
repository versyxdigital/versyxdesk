import XCTest
@testable import VersyxDesk

final class ShareInboxServiceTests: XCTestCase {
    private var tempRoot: URL!
    private var service: ShareInboxService!

    override func setUpWithError() throws {
        try super.setUpWithError()
        tempRoot = FileManager.default.temporaryDirectory
            .appendingPathComponent("versyxdesk-share-tests-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: tempRoot, withIntermediateDirectories: true)
        let root = tempRoot!
        service = ShareInboxService(baseInboxDirectoryProvider: { root })
    }

    override func tearDownWithError() throws {
        if let root = tempRoot {
            try? FileManager.default.removeItem(at: root)
        }
        try super.tearDownWithError()
    }

    func testLoadsValidBatchAndRejectsTraversalAndSymlinks() throws {
        let batchId = "batch-demo-01"
        let batchDir = tempRoot.appendingPathComponent(batchId, isDirectory: true)
        try FileManager.default.createDirectory(at: batchDir, withIntermediateDirectories: true)

        let validFile = batchDir.appendingPathComponent("00_report.txt")
        try Data("hello versyx".utf8).write(to: validFile)

        // Create a symlink inside batchDir pointing outside (must be rejected)
        let outsideFile = tempRoot.appendingPathComponent("secret-outside.txt")
        try Data("outside".utf8).write(to: outsideFile)
        let symlinkFile = batchDir.appendingPathComponent("01_link.txt")
        try FileManager.default.createSymbolicLink(at: symlinkFile, withDestinationURL: outsideFile)

        let manifest = ShareInboxService.StagedBatchManifest(
            batchId: batchId,
            createdAtUnix: Int64(Date().timeIntervalSince1970),
            items: [
                ShareInboxService.StagedItem(originalName: "report.txt", storedName: "00_report.txt", byteCount: 12),
                ShareInboxService.StagedItem(originalName: "link.txt", storedName: "01_link.txt", byteCount: 7),
                ShareInboxService.StagedItem(originalName: "escape.txt", storedName: "../secret-outside.txt", byteCount: 7)
            ]
        )
        let manifestData = try JSONEncoder().encode(manifest)
        try manifestData.write(to: batchDir.appendingPathComponent("manifest.json"))

        let loaded = service.loadBatch(batchId: batchId)
        XCTAssertEqual(loaded.count, 1)
        XCTAssertEqual(loaded.first?.filename, "report.txt")
        XCTAssertEqual(loaded.first?.byteCount, 12)

        // Traversal batch ID must fail closed
        XCTAssertTrue(service.loadBatch(batchId: "../escape").isEmpty)

        // Cleanup removes batch directory completely
        service.cleanupBatch(batchId: batchId)
        XCTAssertFalse(FileManager.default.fileExists(atPath: batchDir.path))
    }

    func testDecodesExactShareViewControllerManifestJsonZeroByteFilesAndListsPendingBatches() throws {
        let batchId = "a1b2c3d4-e5f6-7890-abcd-ef1234567890"
        let batchDir = tempRoot.appendingPathComponent(batchId, isDirectory: true)
        try FileManager.default.createDirectory(at: batchDir, withIntermediateDirectories: true)

        let emptyMarker = batchDir.appendingPathComponent("00_empty.txt")
        try Data().write(to: emptyMarker)

        // Exact raw JSON emitted by ShareViewController.StagedBatchManifest / StagedItem
        let rawJson = """
        {"batchId":"\(batchId)","createdAtUnix":1767050000,"items":[{"originalName":"empty.txt","storedName":"00_empty.txt","byteCount":0}]}
        """
        try Data(rawJson.utf8).write(to: batchDir.appendingPathComponent("manifest.json"))

        let pending = service.listPendingBatchIds()
        XCTAssertEqual(pending, [batchId])

        let loaded = service.loadBatch(batchId: batchId)
        XCTAssertEqual(loaded.count, 1)
        XCTAssertEqual(loaded.first?.filename, "empty.txt")
        XCTAssertEqual(loaded.first?.byteCount, 0)
    }
}
