import Foundation
import SwiftUI
import UniformTypeIdentifiers

extension UTType {
    static let vxdKeymap = UTType(exportedAs: "digital.versyx.versyxdesk.keymap", conformingTo: .json)
}

/// SwiftUI `FileDocument` wrapper for `.vxdkeymap` profile JSON export via `.fileExporter`.
struct VxdKeymapDocument: FileDocument {
    static var readableContentTypes: [UTType] { [.vxdKeymap, .json] }

    var jsonString: String

    init(jsonString: String = "{}") {
        self.jsonString = jsonString
    }

    init(configuration: ReadConfiguration) throws {
        guard let data = configuration.file.regularFileContents,
              let text = String(data: data, encoding: .utf8) else {
            throw CocoaError(.fileReadCorruptFile)
        }
        self.jsonString = text
    }

    func fileWrapper(configuration: WriteConfiguration) throws -> FileWrapper {
        FileWrapper(regularFileWithContents: Data(jsonString.utf8))
    }
}
