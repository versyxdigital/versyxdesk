import SwiftUI
import VersyxDeskLogic

struct ActiveSessionLaunch: Identifiable {
    let id = UUID()
    let spec: HostConnectionSpec
}

struct EditorSheetContext: Identifiable {
    let id = UUID()
    let editingHost: SavedHostMetadata?
    let pairingDraft: ParsedHostPairing?
}

/// Native iOS Settings-style Mission Control screen using `.listStyle(.insetGrouped)`,
/// native `.searchable(...)`, swipe-left Edit/Remove actions, QR pairing, Vault, and Language Picker.
struct MissionControlView: View {
    @ObservedObject var store: MissionControlStore
    let coreBridge: VersyxCoreBridgeProtocol
    @Binding var activeSession: ActiveSessionLaunch?
    let shareInbox: ShareInboxService
    let onOpenQRScanner: () -> Void

    @EnvironmentObject private var l10n: LocalizationStore
    @EnvironmentObject private var vault: VaultCoordinator

    @State private var editorContext: EditorSheetContext?
    @State private var showVaultSheet: Bool = false
    @State private var showBackupSheet: Bool = false
    @State private var showLanguagePicker: Bool = false
    @State private var showAboutSheet: Bool = false
    @State private var pendingDeleteHost: SavedHostMetadata?

    var body: some View {
        NavigationStack {
            ZStack(alignment: .bottom) {
                VersyxTheme.stage.ignoresSafeArea()

                if store.hosts.isEmpty && store.pendingShareBatchId == nil {
                    emptyStateView
                } else {
                    hostsList
                }

                if let toast = store.toast {
                    VersyxToastBanner(toast: toast) {
                        store.dismissToast()
                    }
                    .padding(.horizontal, 16)
                    .padding(.bottom, 16)
                    .transition(.move(edge: .bottom).combined(with: .opacity))
                }
            }
            .navigationTitle("VersyxDesk")
            .navigationBarTitleDisplayMode(.large)
            .searchable(text: $store.searchQuery, prompt: l10n.tr(.hostsSearchPlaceholder, fallback: "Search computers"))
            .toolbar {
                ToolbarItem(placement: .topBarTrailing) {
                    HStack(spacing: 14) {
                        Button(action: onOpenQRScanner) {
                            Image(systemName: "qrcode.viewfinder")
                        }
                        .accessibilityLabel(l10n.tr(.qrScanQr, fallback: "Scan QR code"))

                        Menu {
                            Button {
                                Task { await store.refreshReachability() }
                            } label: {
                                Label(l10n.tr(.hostsRefreshStatus, fallback: "Refresh Status"), systemImage: "arrow.clockwise")
                            }

                            if !store.allTagsWithCounts.isEmpty {
                                Toggle(isOn: $store.groupByTag) {
                                    Label(l10n.tr(.hostsGroupByTag, fallback: "Group by Tag"), systemImage: "rectangle.3.group")
                                }

                                Menu {
                                    Button {
                                        store.selectedTag = nil
                                    } label: {
                                        if store.selectedTag == nil {
                                            Label(l10n.tr(.hostsAllComputers, fallback: "All Computers"), systemImage: "checkmark")
                                        } else {
                                            Text(l10n.tr(.hostsAllComputers, fallback: "All Computers"))
                                        }
                                    }
                                    ForEach(store.allTagsWithCounts, id: \.tag) { item in
                                        let active = store.selectedTag?.caseInsensitiveCompare(item.tag) == .orderedSame
                                        Button {
                                            store.selectedTag = active ? nil : item.tag
                                        } label: {
                                            if active {
                                                Label("#\(item.tag) (\(item.count))", systemImage: "checkmark")
                                            } else {
                                                Text("#\(item.tag) (\(item.count))")
                                            }
                                        }
                                    }
                                } label: {
                                    Label(
                                        store.selectedTag.map {
                                            l10n.trFmt(.hostsTagFilterActive, fallback: "Tag: #{tag}", args: [("tag", $0)])
                                        } ?? l10n.tr(.hostsFilterByTag, fallback: "Filter by Tag"),
                                        systemImage: "tag"
                                    )
                                }
                            }

                            Divider()

                            Button {
                                showVaultSheet = true
                            } label: {
                                Label(
                                    l10n.tr(.hostsSecurityVault, fallback: "Security Vault"),
                                    systemImage: store.vault.biometricLockEnabled ? "lock.shield.fill" : "lock.shield"
                                )
                            }

                            Button {
                                showBackupSheet = true
                            } label: {
                                Label(l10n.tr(.hostsBackupRestore, fallback: "Backup & Restore"), systemImage: "archivebox")
                            }

                            Button {
                                showLanguagePicker = true
                            } label: {
                                Label(l10n.tr(.navLanguage, fallback: "Language"), systemImage: "globe")
                            }

                            Button {
                                showAboutSheet = true
                            } label: {
                                Label(
                                    l10n.tr("help.tab.about", fallback: "About"),
                                    systemImage: "info.circle"
                                )
                            }
                        } label: {
                            Image(systemName: "ellipsis.circle")
                        }
                        .accessibilityLabel(l10n.tr(.commonMoreOptions, fallback: "More options"))

                        Button {
                            editorContext = EditorSheetContext(editingHost: nil, pairingDraft: nil)
                        } label: {
                            Image(systemName: "plus")
                                .fontWeight(.semibold)
                        }
                        .accessibilityLabel(l10n.tr(.hostsAddWindowsPc, fallback: "Add Windows PC"))
                    }
                }
            }
        }
        .sheet(item: $editorContext) { ctx in
            HostEditorSheet(
                store: store,
                coreBridge: coreBridge,
                editingHost: ctx.editingHost,
                pairingDraft: ctx.pairingDraft
            )
            .environmentObject(l10n)
            .environment(\.locale, l10n.swiftUILocale)
        }
        .sheet(isPresented: $showVaultSheet) {
            SecurityVaultSheet(store: store, vault: store.vault)
                .environmentObject(l10n)
                .environment(\.locale, l10n.swiftUILocale)
        }
        .sheet(isPresented: $showBackupSheet) {
            BackupAndRestoreSheet(store: store, vault: store.vault)
                .environmentObject(l10n)
                .environment(\.locale, l10n.swiftUILocale)
        }
        .sheet(isPresented: $showLanguagePicker) {
            LanguagePickerSheet(store: store)
                .environmentObject(l10n)
                .environmentObject(vault)
                .environment(\.locale, l10n.swiftUILocale)
        }
        .sheet(isPresented: $showAboutSheet) {
            AboutLicensesSheet()
                .environmentObject(l10n)
                .environmentObject(vault)
                .environment(\.locale, l10n.swiftUILocale)
        }
        .alert(
            l10n.tr(.hostsRemoveTitle, fallback: "Remove PC?"),
            isPresented: Binding(
                get: { pendingDeleteHost != nil },
                set: { if !$0 { pendingDeleteHost = nil } }
            ),
            presenting: pendingDeleteHost
        ) { target in
            Button(l10n.tr(.commonRemove, fallback: "Remove"), role: .destructive) {
                do {
                    try store.deleteHost(id: target.id)
                } catch {
                    store.showToast(
                        l10n.trFmt(
                            .hostsRemoveFailed,
                            fallback: "Couldn't remove {name}: {error}",
                            args: [("name", target.name), ("error", error.localizedDescription)]
                        ),
                        tone: .error
                    )
                }
                pendingDeleteHost = nil
            }
            Button(l10n.common(.cancel, fallback: "Cancel"), role: .cancel) {
                pendingDeleteHost = nil
            }
        } message: { target in
            Text(
                l10n.trFmt(
                    .hostsRemoveMessage,
                    fallback: "This removes {name} and its saved credentials from this device.",
                    args: [("name", target.name)]
                )
            )
        }
        .onChange(of: store.pendingHostPairing) { _, _ in
            consumePendingPairingIfReady()
        }
        .onChange(of: store.vault.isLocked) { _, locked in
            if locked {
                editorContext = nil
                showVaultSheet = false
                showBackupSheet = false
                showLanguagePicker = false
                showAboutSheet = false
                pendingDeleteHost = nil
            } else {
                consumePendingPairingIfReady()
            }
        }
        .task {
            consumePendingPairingIfReady()
            if !store.hosts.isEmpty {
                await store.refreshReachability()
            }
        }
    }

    private var hostsList: some View {
        List {
            if let batchId = store.pendingShareBatchId {
                shareQueueSection(batchId: batchId)
            }

            if let activeTag = store.selectedTag {
                Section {
                    HStack {
                        Label(
                            l10n.trFmt(.hostsFilteredByTag, fallback: "Filtered by #{tag}", args: [("tag", activeTag)]),
                            systemImage: "tag"
                        )
                            .font(.subheadline)
                            .foregroundStyle(.secondary)
                        Spacer()
                        Button(l10n.common(.clear, fallback: "Clear")) {
                            store.selectedTag = nil
                        }
                        .font(.subheadline)
                    }
                }
                .listRowBackground(VersyxTheme.groupedBackground)
            }

            if store.groupedHosts.isEmpty {
                Section {
                    VStack(spacing: 10) {
                        Text(l10n.tr(.hostsNoMatchingTitle, fallback: "No matching computers"))
                            .font(.headline)
                            .foregroundStyle(.primary)
                        Text(l10n.tr(.hostsNoMatchingSubtitle, fallback: "Try clearing your search or tag filter."))
                            .font(.subheadline)
                            .foregroundStyle(.secondary)
                        Button(l10n.tr(.hostsResetFilters, fallback: "Reset Filters")) {
                            store.searchQuery = ""
                            store.selectedTag = nil
                        }
                        .buttonStyle(.bordered)
                        .padding(.top, 4)
                    }
                    .frame(maxWidth: .infinity)
                    .padding(.vertical, 20)
                }
                .listRowBackground(Color.clear)
            } else {
                ForEach(store.groupedHosts) { group in
                    Section {
                        ForEach(group.hosts) { host in
                            HostCardView(
                                host: host,
                                reachability: store.reachability(for: host.id),
                                onConnect: { launchSession(for: host) },
                                onWake: { store.wakeHost(host) },
                                onEdit: {
                                    editorContext = EditorSheetContext(editingHost: host, pairingDraft: nil)
                                },
                                onDelete: { pendingDeleteHost = host }
                            )
                            .swipeActions(edge: .trailing, allowsFullSwipe: false) {
                                Button {
                                    pendingDeleteHost = host
                                } label: {
                                    Label(l10n.tr(.commonRemove, fallback: "Remove"), systemImage: "trash")
                                }
                                .tint(VersyxTheme.errorRed)

                                Button {
                                    editorContext = EditorSheetContext(editingHost: host, pairingDraft: nil)
                                } label: {
                                    Label(l10n.tr(.commonEdit, fallback: "Edit"), systemImage: "gearshape")
                                }
                                .tint(Color(uiColor: .systemGray2))
                            }
                        }
                    } header: {
                        if store.groupByTag {
                            Text(group.tag == nil ? l10n.common(.untagged, fallback: "Untagged") : group.title)
                                .font(VersyxTheme.sectionHeaderFont)
                                .foregroundStyle(.secondary)
                                .textCase(nil)
                        } else {
                            Text(l10n.tr(.hostsSectionComputers, fallback: "Computers"))
                                .font(VersyxTheme.sectionHeaderFont)
                                .foregroundStyle(.secondary)
                                .textCase(nil)
                        }
                    }
                    .listRowBackground(VersyxTheme.groupedBackground)
                }
            }
        }
        .listStyle(.insetGrouped)
        .scrollContentBackground(.hidden)
        .background(VersyxTheme.stage)
        .refreshable {
            await store.refreshReachability()
        }
    }

    private func shareQueueSection(batchId: String) -> some View {
        let files = shareInbox.loadBatch(batchId: batchId)
        return Section {
            HStack(spacing: 12) {
                Image(systemName: "arrow.up.doc.fill")
                    .font(.title3)
                    .foregroundStyle(VersyxTheme.liveGreen)
                VStack(alignment: .leading, spacing: 2) {
                    Text(
                        l10n.trPlural(
                            .sessionShareQueueReady,
                            count: UInt64(max(1, files.count)),
                            fallbackSingular: "{count} shared file ready to upload",
                            fallbackPlural: "{count} shared files ready to upload"
                        )
                    )
                    .font(.subheadline.weight(.semibold))
                    .foregroundStyle(.primary)
                    Text(l10n.tr(.hostsShareQueueHint, fallback: "Connect to any Windows PC below to send automatically."))
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                }
                Spacer()
                Button {
                    shareInbox.cleanupBatch(batchId: batchId)
                    store.pendingShareBatchId = nil
                } label: {
                    Image(systemName: "xmark.circle.fill")
                        .foregroundStyle(.tertiary)
                }
                .buttonStyle(.plain)
            }
            .padding(.vertical, 4)
        }
        .listRowBackground(VersyxTheme.groupedBackground)
    }

    private var emptyStateView: some View {
        VStack(spacing: 18) {
            Spacer()

            Image(systemName: "desktopcomputer")
                .font(.system(size: 48, weight: .light))
                .foregroundStyle(.secondary)

            VStack(spacing: 6) {
                Text(l10n.tr(.hostsEmptyTitle, fallback: "No Windows PCs Yet"))
                    .font(.title3.weight(.semibold))
                    .foregroundStyle(.primary)

                Text(l10n.tr(.hostsEmptySubtitle, fallback: "Scan the QR code in VersyxDesk Host for quick setup, or add a Windows PC manually."))
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
                    .multilineTextAlignment(.center)
                    .padding(.horizontal, 28)
            }

            VStack(spacing: 10) {
                Button(action: onOpenQRScanner) {
                    HStack(spacing: 8) {
                        Image(systemName: "qrcode.viewfinder")
                        Text(l10n.tr(.qrScanQr, fallback: "Scan QR Code"))
                            .lineLimit(1)
                    }
                    .foregroundStyle(.white)
                    .frame(maxWidth: .infinity)
                }
                .buttonStyle(.borderedProminent)
                .controlSize(.large)

                Button {
                    editorContext = EditorSheetContext(editingHost: nil, pairingDraft: nil)
                } label: {
                    HStack(spacing: 8) {
                        Image(systemName: "plus")
                        Text(l10n.tr(.hostsAddPc, fallback: "Add PC"))
                            .lineLimit(1)
                    }
                    .frame(maxWidth: .infinity)
                }
                .buttonStyle(.bordered)
                .controlSize(.large)
            }
            .frame(maxWidth: 280)
            .padding(.top, 6)

            Spacer()
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    private func consumePendingPairingIfReady() {
        guard !store.vault.isLocked, let draft = store.pendingHostPairing else { return }
        store.pendingHostPairing = nil
        let existingMatch = store.matchingExistingHost(for: draft)
        editorContext = EditorSheetContext(editingHost: existingMatch, pairingDraft: draft)
    }

    private func launchSession(for host: SavedHostMetadata) {
        do {
            let spec = try store.buildConnectionSpec(for: host)
            activeSession = ActiveSessionLaunch(spec: spec)
        } catch {
            store.showToast(error.localizedDescription, tone: .error)
        }
    }
}
