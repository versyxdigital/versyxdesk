import SwiftUI
import UniformTypeIdentifiers
import VersyxDeskLogic

/// Opt-in Owner-only Remote Windows File Browser sheet (`browseRemoteRoots` / `browseRemoteDir` /
/// `createRemoteDir` / `renameRemoteEntry` / `deleteRemoteEntry` + chunked upload & download).
struct RemoteFileBrowserSheet: View {
    @ObservedObject var viewModel: SessionViewModel
    @Environment(\.dismiss) private var dismiss
    @EnvironmentObject private var l10n: LocalizationStore
    @EnvironmentObject private var vault: VaultCoordinator

    @State private var showNewFolderAlert: Bool = false
    @State private var newFolderName: String = ""
    @State private var renamingEntry: FileBrowserEntryModel?
    @State private var renameDraft: String = ""
    @State private var deletingEntry: FileBrowserEntryModel?
    @State private var showUploadImporter: Bool = false

    var body: some View {
        NavigationStack {
            VStack(spacing: 0) {
                if let currentPath = viewModel.fileBrowserState?.currentPath {
                    HStack(spacing: 8) {
                        Button {
                            if let parent = viewModel.fileBrowserState?.parentPath, !parent.isEmpty {
                                Task { await viewModel.browseRemoteDir(path: parent) }
                            } else {
                                Task { await viewModel.browseRemoteRoots() }
                            }
                        } label: {
                            Image(systemName: "arrow.up.left")
                                .foregroundStyle(VersyxTheme.textPrimary)
                        }
                        Text(currentPath)
                            .font(VersyxTheme.mono(11))
                            .foregroundStyle(VersyxTheme.textSecondary)
                            .lineLimit(1)
                            .truncationMode(.middle)
                        Spacer()
                    }
                    .padding(.horizontal, 14)
                    .padding(.vertical, 8)
                    .background(VersyxTheme.elevated)
                    HairlineDivider()
                }

                List {
                    if let resp = viewModel.fileBrowserState {
                        if !resp.allowed {
                            Text(resp.error ?? l10n.tr(.sessionBrowserUnavailable, fallback: "Remote file browsing isn't available for this connection. Enable it in VersyxDesk Host settings using an Owner access token."))
                                .font(VersyxTheme.ui(12))
                                .foregroundStyle(VersyxTheme.warningAmber)
                                .listRowBackground(VersyxTheme.surface)
                        } else {
                            if let err = resp.error, !err.isEmpty {
                                Label {
                                    Text(err)
                                        .font(VersyxTheme.ui(12))
                                        .foregroundStyle(VersyxTheme.errorRed)
                                } icon: {
                                    Image(systemName: "exclamationmark.triangle.fill")
                                        .foregroundStyle(VersyxTheme.errorRed)
                                }
                                .listRowBackground(VersyxTheme.surface)
                            }
                            if resp.currentPath == nil {
                                ForEach(resp.roots) { root in
                                    Button {
                                        Task { await viewModel.browseRemoteDir(path: root.path) }
                                    } label: {
                                        HStack {
                                            Image(systemName: "internaldrive")
                                                .foregroundStyle(VersyxTheme.textSecondary)
                                            VStack(alignment: .leading, spacing: 2) {
                                                Text(root.label)
                                                    .font(VersyxTheme.ui(14, weight: .medium))
                                                    .foregroundStyle(VersyxTheme.textPrimary)
                                                Text(root.path)
                                                    .font(VersyxTheme.mono(11))
                                                    .foregroundStyle(VersyxTheme.textMuted)
                                            }
                                        }
                                    }
                                    .listRowBackground(VersyxTheme.surface)
                                }
                            } else {
                                ForEach(resp.entries) { entry in
                                    HStack {
                                        Image(systemName: entry.isDir ? "folder.fill" : "doc")
                                            .foregroundStyle(entry.isDir ? VersyxTheme.textPrimary : VersyxTheme.textSecondary)
                                        VStack(alignment: .leading, spacing: 2) {
                                            Text(entry.name)
                                                .font(VersyxTheme.ui(13, weight: .medium))
                                                .foregroundStyle(VersyxTheme.textPrimary)
                                                .lineLimit(1)
                                            if !entry.isDir {
                                                Text(ByteCountFormatter.string(fromByteCount: Int64(min(entry.size, UInt64(Int64.max))), countStyle: .file))
                                                    .font(VersyxTheme.mono(10))
                                                    .foregroundStyle(VersyxTheme.textMuted)
                                            }
                                        }
                                        Spacer()
                                        if entry.isDir {
                                            Image(systemName: "chevron.right")
                                                .font(.system(size: 11))
                                                .foregroundStyle(VersyxTheme.textDim)
                                        }
                                    }
                                    .contentShape(Rectangle())
                                    .onTapGesture {
                                        let fullPath = joinWindowsPath(dir: resp.currentPath ?? "", name: entry.name)
                                        if entry.isDir {
                                            Task { await viewModel.browseRemoteDir(path: fullPath) }
                                        } else {
                                            viewModel.downloadRemoteFile(remoteFilename: entry.name, remoteDir: resp.currentPath)
                                            viewModel.requestSheetTransition(to: .fileTransfers)
                                        }
                                    }
                                    .swipeActions(edge: .trailing) {
                                        if !entry.readonly {
                                            Button(role: .destructive) {
                                                deletingEntry = entry
                                            } label: {
                                                Label(l10n.common(.delete, fallback: "Delete"), systemImage: "trash")
                                            }
                                            Button {
                                                renameDraft = entry.name
                                                renamingEntry = entry
                                            } label: {
                                                Label(l10n.common(.rename, fallback: "Rename"), systemImage: "pencil")
                                            }
                                            .tint(VersyxTheme.hover)
                                        }
                                    }
                                    .listRowBackground(VersyxTheme.surface)
                                }
                            }
                        }
                    } else if viewModel.fileBrowserLoading {
                        ProgressView().tint(VersyxTheme.textPrimary)
                            .listRowBackground(VersyxTheme.surface)
                    }
                }
                .listStyle(.insetGrouped)
                .scrollContentBackground(.hidden)
                .background(VersyxTheme.stage)
            }
            .background(VersyxTheme.stage)
            .navigationTitle(l10n.tr(.sessionFilesAndBrowser, fallback: "Remote Files"))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .topBarLeading) {
                    if viewModel.fileBrowserState?.currentPath != nil {
                        HStack(spacing: 12) {
                            Button {
                                newFolderName = ""
                                showNewFolderAlert = true
                            } label: {
                                Image(systemName: "folder.badge.plus")
                            }
                            Button {
                                showUploadImporter = true
                            } label: {
                                Image(systemName: "arrow.up.doc")
                            }
                        }
                    }
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button(l10n.common(.done, fallback: "Done")) { dismiss() }
                }
            }
        }
        .preferredColorScheme(.dark)
        .task {
            await viewModel.browseRemoteRoots()
        }
        .fileImporter(isPresented: $showUploadImporter, allowedContentTypes: [.item]) { result in
            if case .success(let url) = result {
                viewModel.uploadLocalFile(
                    url: url,
                    remoteDir: viewModel.fileBrowserState?.currentPath,
                    refreshBrowserOnComplete: true
                )
            }
        }
        .alert(l10n.tr(.sessionBrowserNewFolder, fallback: "New Folder"), isPresented: $showNewFolderAlert) {
            TextField(l10n.tr(.sessionBrowserFolderName, fallback: "Folder name"), text: $newFolderName)
            Button(l10n.common(.create, fallback: "Create")) {
                Task { await viewModel.createRemoteFolder(name: newFolderName) }
            }
            Button(l10n.common(.cancel, fallback: "Cancel"), role: .cancel) {}
        }
        .alert(
            l10n.tr(.sessionBrowserRenameTitle, fallback: "Rename Entry"),
            isPresented: Binding(get: { renamingEntry != nil }, set: { if !$0 { renamingEntry = nil } }),
            presenting: renamingEntry
        ) { entry in
            TextField(l10n.tr(.sessionBrowserNewName, fallback: "New name"), text: $renameDraft)
            Button(l10n.common(.rename, fallback: "Rename")) {
                let full = joinWindowsPath(dir: viewModel.fileBrowserState?.currentPath ?? "", name: entry.name)
                Task { await viewModel.renameRemoteEntry(fullPath: full, newName: renameDraft) }
                renamingEntry = nil
            }
            Button(l10n.common(.cancel, fallback: "Cancel"), role: .cancel) { renamingEntry = nil }
        }
        .alert(
            l10n.tr(.sessionBrowserDeleteTitle, fallback: "Delete Remote Entry?"),
            isPresented: Binding(get: { deletingEntry != nil }, set: { if !$0 { deletingEntry = nil } }),
            presenting: deletingEntry
        ) { entry in
            Button(l10n.common(.delete, fallback: "Delete"), role: .destructive) {
                let full = joinWindowsPath(dir: viewModel.fileBrowserState?.currentPath ?? "", name: entry.name)
                Task { await viewModel.deleteRemoteEntry(fullPath: full) }
                deletingEntry = nil
            }
            Button(l10n.common(.cancel, fallback: "Cancel"), role: .cancel) { deletingEntry = nil }
        } message: { entry in
            Text(
                l10n.trFmt(
                    .sessionBrowserDeleteMessage,
                    fallback: "Permanently remove {name} on {host}?",
                    args: [("name", entry.name), ("host", viewModel.host.name)]
                )
            )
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

    private func joinWindowsPath(dir: String, name: String) -> String {
        if dir.hasSuffix("\\") || dir.hasSuffix("/") {
            return dir + name
        }
        return dir + "\\" + name
    }
}
