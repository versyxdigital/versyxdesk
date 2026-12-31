import PhotosUI
import SwiftUI
import UniformTypeIdentifiers
import VersyxDeskLogic

/// Zero-RAM-spike `Transferable` file wrapper for `PhotosPicker` images and videos.
/// Streams the picked asset to a unique temporary file preserving its exact filename extension
/// (`.mov`, `.mp4`, `.heic`, `.png`, `.jpg`, etc.) so `SessionViewModel` can chunk-upload and
/// delete the staged temp file cleanly on completion or failure.
private struct PickedMediaFile: Transferable {
    let fileUrl: URL

    static var transferRepresentation: some TransferRepresentation {
        FileRepresentation(importedContentType: .item) { received in
            let originalExt = received.file.pathExtension
            let ext = originalExt.isEmpty ? "bin" : originalExt
            let baseName = received.file.deletingPathExtension().lastPathComponent
            let cleanBase = baseName.isEmpty ? "media" : String(baseName.prefix(48))
            let dest = FileManager.default.temporaryDirectory
                .appendingPathComponent("\(cleanBase)-\(UUID().uuidString.prefix(8)).\(ext)")
            try FileManager.default.copyItem(at: received.file, to: dest)
            return PickedMediaFile(fileUrl: dest)
        }
    }
}

/// Streaming Chunked File Transfer (`<= 2 GiB`) and Clipboard Photo Sender sheet.
/// Supports iOS Files `.fileImporter`, `PhotosPicker` (streamed file upload + PNG clipboard),
/// progress bars, SHA-256 verification status, and transfer cancellation.
struct FileTransferSheet: View {
    @ObservedObject var viewModel: SessionViewModel
    @Environment(\.dismiss) private var dismiss
    @EnvironmentObject private var l10n: LocalizationStore
    @EnvironmentObject private var vault: VaultCoordinator

    @State private var showFileImporter: Bool = false
    @State private var selectedPhotoForUpload: PhotosPickerItem?
    @State private var selectedPhotoForClipboard: PhotosPickerItem?

    var body: some View {
        NavigationStack {
            List {
                Section(l10n.trFmt(.sessionFilesSendTo, fallback: "Send to {host}", args: [("host", viewModel.host.name)])) {
                    Button {
                        showFileImporter = true
                    } label: {
                        Label(
                            l10n.tr(.sessionUploadFromDevice, fallback: "Upload from Files"),
                            systemImage: "doc.badge.arrow.up"
                        )
                        .foregroundStyle(VersyxTheme.textPrimary)
                    }
                    .disabled(!viewModel.capabilities.filesAllowed)
                    .listRowBackground(VersyxTheme.surface)

                    PhotosPicker(selection: $selectedPhotoForUpload, matching: .any(of: [.images, .videos])) {
                        Label(l10n.tr(.sessionFilesUploadMedia, fallback: "Upload Photo / Video"), systemImage: "photo.on.rectangle.angled")
                            .foregroundStyle(VersyxTheme.textPrimary)
                    }
                    .disabled(!viewModel.capabilities.filesAllowed)
                    .listRowBackground(VersyxTheme.surface)

                    if viewModel.capabilities.clipboardAllowed && viewModel.capabilities.clipboardImageSupported {
                        PhotosPicker(selection: $selectedPhotoForClipboard, matching: .images) {
                            Label(
                                l10n.tr(.sessionClipboardSendPhoto, fallback: "Send Photo to Clipboard"),
                                systemImage: "doc.on.clipboard"
                            )
                            .foregroundStyle(VersyxTheme.textPrimary)
                        }
                        .listRowBackground(VersyxTheme.surface)
                    }

                    if viewModel.capabilities.fileBrowserAllowed && viewModel.capabilities.isOwnerScope {
                        Button {
                            viewModel.requestSheetTransition(to: .remoteFileBrowser)
                        } label: {
                            Label(l10n.tr(.sessionFilesOpenBrowser, fallback: "Open Remote File Browser"), systemImage: "folder")
                                .foregroundStyle(VersyxTheme.liveGreen)
                        }
                        .listRowBackground(VersyxTheme.surface)
                    }
                }

                Section(l10n.tr(.sessionFilesTransfers, fallback: "Transfers")) {
                    if viewModel.activeTransfers.isEmpty {
                        Text(l10n.tr(.sessionFilesEmpty, fallback: "No transfers yet. You can send or download files up to 2 GB, verified automatically."))
                            .font(VersyxTheme.ui(12))
                            .foregroundStyle(VersyxTheme.textMuted)
                            .listRowBackground(VersyxTheme.surface)
                    } else {
                        ForEach(viewModel.activeTransfers) { item in
                            VStack(alignment: .leading, spacing: 6) {
                                HStack {
                                    Image(systemName: item.isUpload ? "arrow.up.circle" : "arrow.down.circle")
                                        .foregroundStyle(item.completed ? VersyxTheme.liveGreen : VersyxTheme.textSecondary)
                                    Text(item.filename)
                                        .font(VersyxTheme.ui(13, weight: .medium))
                                        .foregroundStyle(VersyxTheme.textPrimary)
                                        .lineLimit(1)
                                    Spacer()
                                    if !item.completed && item.failedMessage == nil {
                                        Button(l10n.common(.cancel, fallback: "Cancel")) {
                                            viewModel.cancelTransfer(id: item.id)
                                        }
                                        .font(VersyxTheme.mono(11))
                                        .foregroundStyle(VersyxTheme.errorRed)
                                    }
                                }

                                if let err = item.failedMessage {
                                    Text(err)
                                        .font(VersyxTheme.mono(11))
                                        .foregroundStyle(VersyxTheme.errorRed)
                                } else if item.completed {
                                    HStack(spacing: 6) {
                                        Text(
                                            l10n.trFmt(
                                                .sessionFilesCompletedSize,
                                                fallback: "Completed · {size}",
                                                args: [("size", Self.formatBytes(item.bytesTransferred))]
                                            )
                                        )
                                            .font(VersyxTheme.mono(10))
                                            .foregroundStyle(VersyxTheme.liveGreen)
                                        if item.sha256Hex != nil {
                                            Text(l10n.tr(.sessionFilesVerified, fallback: "· Verified"))
                                                .font(VersyxTheme.mono(10))
                                                .foregroundStyle(VersyxTheme.textDim)
                                        }
                                    }
                                } else {
                                    ProgressView(value: item.progress)
                                        .tint(VersyxTheme.textPrimary)
                                    Text("\(Self.formatBytes(item.bytesTransferred)) / \(Self.formatBytes(item.totalBytes))")
                                        .font(VersyxTheme.mono(10))
                                        .foregroundStyle(VersyxTheme.textMuted)
                                }
                            }
                            .padding(.vertical, 4)
                            .listRowBackground(VersyxTheme.surface)
                        }
                    }
                }
            }
            .listStyle(.insetGrouped)
            .scrollContentBackground(.hidden)
            .background(VersyxTheme.stage)
            .navigationTitle(l10n.tr(.sessionFilesAndBrowser, fallback: "Files"))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button(l10n.common(.done, fallback: "Done")) { dismiss() }
                }
            }
        }
        .preferredColorScheme(.dark)
        .fileImporter(isPresented: $showFileImporter, allowedContentTypes: [.item], allowsMultipleSelection: true) { result in
            if case .success(let urls) = result {
                for url in urls {
                    viewModel.uploadLocalFile(url: url, remoteDir: nil)
                }
            }
        }
        .onChange(of: selectedPhotoForUpload) { _, item in
            guard let item else { return }
            selectedPhotoForUpload = nil
            Task {
                if let picked = try? await item.loadTransferable(type: PickedMediaFile.self) {
                    if viewModel.uploadLocalFile(url: picked.fileUrl, remoteDir: nil, deleteTempAfterTransfer: true) == nil {
                        try? FileManager.default.removeItem(at: picked.fileUrl)
                    }
                }
            }
        }
        .onChange(of: selectedPhotoForClipboard) { _, item in
            guard let item else { return }
            selectedPhotoForClipboard = nil
            Task {
                if let data = try? await item.loadTransferable(type: Data.self) {
                    viewModel.sendClipboardPhotoData(data)
                }
            }
        }
        .onChange(of: vault.isLocked) { _, locked in
            if locked { dismiss() }
        }
        .overlay {
            if vault.isLocked || vault.isAppPrivacyVeilActive {
                VersyxTheme.stage.ignoresSafeArea()
            }
        }
    }

    private static func formatBytes(_ bytes: UInt64) -> String {
        ByteCountFormatter.string(fromByteCount: Int64(min(bytes, UInt64(Int64.max))), countStyle: .file)
    }
}
