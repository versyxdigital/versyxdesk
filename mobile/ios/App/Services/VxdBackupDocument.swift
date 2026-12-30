import Foundation
import SwiftUI
import UniformTypeIdentifiers

extension UTType {
    /// Custom exported UTType matching `App/Info.plist` (`digital.versyx.versyxdesk.backup`).
    static let vxdBackup = UTType(exportedAs: "digital.versyx.versyxdesk.backup")
}

/// SwiftUI `FileDocument` wrapper for exporting encrypted `.vxdbackup` archives via `.fileExporter`.
struct VxdBackupDocument: FileDocument {
    static var readableContentTypes: [UTType] { [.vxdBackup, .json] }
    static var writableContentTypes: [UTType] { [.vxdBackup] }

    var data: Data

    init(data: Data = Data()) {
        self.data = data
    }

    init(configuration: ReadConfiguration) throws {
        guard let contents = configuration.file.regularFileContents else {
            throw CocoaError(.fileReadCorruptFile)
        }
        self.data = contents
    }

    func fileWrapper(configuration: WriteConfiguration) throws -> FileWrapper {
        FileWrapper(regularFileWithContents: data)
    }
}
