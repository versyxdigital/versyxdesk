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

/// VersyxDesk iOS Mission Control screen: search, tag filter chips, tag grouping,
/// bounded reachability dots, 1-click Wake-on-LAN, Share Extension upload queue banner,
/// Language Picker, QR scanner, Vault/Backup sheet, and target cards.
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
    @State private var showLanguagePicker: Bool = false
    @State private var pendingDeleteHost: SavedHostMetadata?

    var body: some View {
        NavigationStack {
            ZStack(alignment: .bottom) {
                VersyxTheme.stage.ignoresSafeArea()

                List {
                    if let batchId = store.pendingShareBatchId {
                        shareQueueBanner(batchId: batchId)
                            .listRowInsets(EdgeInsets(top: 6, leading: 16, bottom: 6, trailing: 16))
                            .listRowSeparator(.hidden)
                            .listRowBackground(Color.clear)
                    }

                    searchAndFilterHeader
                        .listRowInsets(EdgeInsets(top: 6, leading: 16, bottom: 6, trailing: 16))
                        .listRowSeparator(.hidden)
                        .listRowBackground(Color.clear)

                    if !store.allTagsWithCounts.isEmpty {
                        tagFilterChips
                            .listRowInsets(EdgeInsets(top: 2, leading: 16, bottom: 8, trailing: 16))
                            .listRowSeparator(.hidden)
                            .listRowBackground(Color.clear)
                    }

                    if store.groupedHosts.isEmpty {
                        emptyStateCard
                            .listRowInsets(EdgeInsets(top: 8, leading: 16, bottom: 16, trailing: 16))
                            .listRowSeparator(.hidden)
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
                                    .listRowInsets(EdgeInsets(top: 5, leading: 16, bottom: 5, trailing: 16))
                                    .listRowSeparator(.hidden)
                                    .listRowBackground(Color.clear)
                                    .swipeActions(edge: .trailing, allowsFullSwipe: false) {
                                        Button {
                                            pendingDeleteHost = host
                                        } label: {
                                            Label("Remove", systemImage: "trash")
                                        }
                                        .tint(VersyxTheme.errorRed)

                                        Button {
                                            editorContext = EditorSheetContext(editingHost: host, pairingDraft: nil)
                                        } label: {
                                            Label("Edit", systemImage: "gearshape")
                                        }
                                        .tint(Color(white: 0.28))
                                    }
                                }
                            } header: {
                                if store.groupByTag {
                                    VersyxSectionHeader(title: group.title, count: group.hosts.count)
                                        .padding(.top, 4)
                                }
                            }
                        }
                    }

                    Color.clear
                        .frame(height: 64)
                        .listRowSeparator(.hidden)
                        .listRowBackground(Color.clear)
                }
                .listStyle(.plain)
                .scrollContentBackground(.hidden)
                .background(VersyxTheme.stage)
                .refreshable {
                    await store.refreshReachability()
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
            .toolbar {
                ToolbarItem(placement: .topBarTrailing) {
                    HStack(spacing: 12) {
                        Button {
                            Task { await store.refreshReachability() }
                        } label: {
                            if store.isProbingReachability {
                                ProgressView().scaleEffect(0.75).tint(VersyxTheme.textSecondary)
                            } else {
                                Image(systemName: "arrow.clockwise")
                                    .foregroundStyle(VersyxTheme.textSecondary)
                            }
                        }
                        .accessibilityLabel("Refresh host reachability")

                        Button(action: onOpenQRScanner) {
                            Image(systemName: "qrcode.viewfinder")
                                .foregroundStyle(VersyxTheme.textPrimary)
                        }
                        .accessibilityLabel(l10n.tr(.qrScanQr, fallback: "Scan pairing QR code"))

                        Button {
                            showLanguagePicker = true
                        } label: {
                            Image(systemName: "globe")
                                .foregroundStyle(VersyxTheme.textSecondary)
                        }
                        .accessibilityLabel(l10n.tr(.navLanguage, fallback: "Language"))

                        Button {
                            showVaultSheet = true
                        } label: {
                            Image(systemName: store.vault.biometricLockEnabled ? "lock.shield.fill" : "lock.shield")
                                .foregroundStyle(store.vault.biometricLockEnabled ? VersyxTheme.liveGreen : VersyxTheme.textSecondary)
                        }
                        .accessibilityLabel("Security Vault and Backup")

                        Button {
                            editorContext = EditorSheetContext(editingHost: nil, pairingDraft: nil)
                        } label: {
                            Image(systemName: "plus")
                                .fontWeight(.semibold)
                                .foregroundStyle(VersyxTheme.textPrimary)
                        }
                        .accessibilityLabel("Add Windows target")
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
        }
        .sheet(isPresented: $showVaultSheet) {
            VaultAndBackupSheet(store: store, vault: store.vault)
        }
        .sheet(isPresented: $showLanguagePicker) {
            LanguagePickerSheet(store: store)
                .environmentObject(l10n)
                .environmentObject(vault)
        }
        .alert(
            "Remove PC?",
            isPresented: Binding(
                get: { pendingDeleteHost != nil },
                set: { if !$0 { pendingDeleteHost = nil } }
            ),
            presenting: pendingDeleteHost
        ) { target in
            Button("Remove", role: .destructive) {
                do {
                    try store.deleteHost(id: target.id)
                } catch {
                    store.showToast("Couldn't remove \(target.name): \(error.localizedDescription)", tone: .error)
                }
                pendingDeleteHost = nil
            }
            Button("Cancel", role: .cancel) {
                pendingDeleteHost = nil
            }
        } message: { target in
            Text("This removes \(target.name) and its saved credentials from this device.")
        }
        .onChange(of: store.pendingHostPairing) { _, _ in
            consumePendingPairingIfReady()
        }
        .onChange(of: store.vault.isLocked) { _, locked in
            if locked {
                editorContext = nil
                showVaultSheet = false
                showLanguagePicker = false
                pendingDeleteHost = nil
            }
        }
        .task {
            consumePendingPairingIfReady()
            if !store.hosts.isEmpty {
                await store.refreshReachability()
            }
        }
    }

    private func shareQueueBanner(batchId: String) -> some View {
        let files = shareInbox.loadBatch(batchId: batchId)
        return HStack(spacing: 10) {
            Image(systemName: "arrow.up.doc.fill")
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
                .font(VersyxTheme.ui(13, weight: .semibold))
                .foregroundStyle(VersyxTheme.textPrimary)
                Text("Connect to any Windows PC below to send automatically.")
                    .font(VersyxTheme.ui(11))
                    .foregroundStyle(VersyxTheme.textSecondary)
            }
            Spacer()
            Button {
                shareInbox.cleanupBatch(batchId: batchId)
                store.pendingShareBatchId = nil
            } label: {
                Image(systemName: "xmark")
                    .font(.system(size: 11, weight: .semibold))
                    .foregroundStyle(VersyxTheme.textMuted)
            }
            .buttonStyle(.plain)
        }
        .padding(12)
        .background(RoundedRectangle(cornerRadius: VersyxTheme.radiusSM).fill(VersyxTheme.card))
        .overlay(RoundedRectangle(cornerRadius: VersyxTheme.radiusSM).strokeBorder(VersyxTheme.liveGreen.opacity(0.55), lineWidth: 1))
    }

    private var searchAndFilterHeader: some View {
        HStack(spacing: 8) {
            HStack(spacing: 8) {
                Image(systemName: "magnifyingglass")
                    .font(.system(size: 13))
                    .foregroundStyle(VersyxTheme.textMuted)
                TextField("Search PCs, addresses, #tags…", text: $store.searchQuery)
                    .textFieldStyle(.plain)
                    .autocorrectionDisabled()
                    .textInputAutocapitalization(.never)
                    .font(VersyxTheme.ui(13))
                    .foregroundStyle(VersyxTheme.textPrimary)
                if !store.searchQuery.isEmpty {
                    Button {
                        store.searchQuery = ""
                    } label: {
                        Image(systemName: "xmark.circle.fill")
                            .font(.system(size: 13))
                            .foregroundStyle(VersyxTheme.textMuted)
                    }
                    .buttonStyle(.plain)
                }
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 9)
            .background(RoundedRectangle(cornerRadius: VersyxTheme.radiusSM).fill(VersyxTheme.input))
            .overlay(RoundedRectangle(cornerRadius: VersyxTheme.radiusSM).strokeBorder(VersyxTheme.hairline, lineWidth: 1))

            Button {
                store.groupByTag.toggle()
            } label: {
                Image(systemName: store.groupByTag ? "rectangle.3.group.fill" : "rectangle.3.group")
                    .font(.system(size: 14))
                    .foregroundStyle(store.groupByTag ? VersyxTheme.textPrimary : VersyxTheme.textMuted)
                    .frame(width: 36, height: 36)
                    .background(RoundedRectangle(cornerRadius: VersyxTheme.radiusSM).fill(store.groupByTag ? VersyxTheme.active : VersyxTheme.surface))
                    .overlay(RoundedRectangle(cornerRadius: VersyxTheme.radiusSM).strokeBorder(store.groupByTag ? VersyxTheme.hairlineStrong : VersyxTheme.hairline, lineWidth: 1))
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Group targets by tag")
        }
    }

    private var tagFilterChips: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 6) {
                chipButton(title: "All", count: store.hosts.count, active: store.selectedTag == nil) {
                    store.selectedTag = nil
                }
                ForEach(store.allTagsWithCounts, id: \.tag) { item in
                    let active = store.selectedTag?.caseInsensitiveCompare(item.tag) == .orderedSame
                    chipButton(title: "#\(item.tag)", count: item.count, active: active) {
                        store.selectedTag = active ? nil : item.tag
                    }
                }
            }
        }
    }

    private func chipButton(title: String, count: Int, active: Bool, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            HStack(spacing: 4) {
                Text(title)
                    .font(VersyxTheme.mono(11, weight: active ? .semibold : .regular))
                Text("\(count)")
                    .font(VersyxTheme.mono(10))
                    .foregroundStyle(VersyxTheme.textDim)
            }
            .foregroundStyle(active ? VersyxTheme.textPrimary : VersyxTheme.textSecondary)
            .padding(.horizontal, 10)
            .padding(.vertical, 5)
            .background(
                RoundedRectangle(cornerRadius: VersyxTheme.radiusXS, style: .continuous)
                    .fill(active ? VersyxTheme.active : VersyxTheme.surface)
            )
            .overlay(
                RoundedRectangle(cornerRadius: VersyxTheme.radiusXS, style: .continuous)
                    .strokeBorder(active ? VersyxTheme.hairlineStrong : VersyxTheme.hairline, lineWidth: 1)
            )
        }
        .buttonStyle(.plain)
    }

    private var emptyStateCard: some View {
        VStack(spacing: 14) {
            Image(systemName: "desktopcomputer")
                .font(.system(size: 34, weight: .light))
                .foregroundStyle(VersyxTheme.textMuted)

            Text(store.hosts.isEmpty ? "No Windows PCs Yet" : "No Matching PCs")
                .font(VersyxTheme.ui(16, weight: .semibold))
                .foregroundStyle(VersyxTheme.textPrimary)

            Text(
                store.hosts.isEmpty
                    ? "Scan the QR code in VersyxDesk Host for quick setup, or add a Windows PC manually."
                    : "Try clearing your search or tag filter."
            )
            .font(VersyxTheme.ui(13))
            .foregroundStyle(VersyxTheme.textSecondary)
            .multilineTextAlignment(.center)

            if store.hosts.isEmpty {
                HStack(spacing: 10) {
                    Button(action: onOpenQRScanner) {
                        Label(l10n.tr(.qrScanQr, fallback: "Scan QR"), systemImage: "qrcode.viewfinder")
                    }
                    .buttonStyle(VersyxChromeButtonStyle(variant: .primary))

                    Button {
                        editorContext = EditorSheetContext(editingHost: nil, pairingDraft: nil)
                    } label: {
                        Label("Add PC", systemImage: "plus")
                    }
                    .buttonStyle(VersyxChromeButtonStyle(variant: .secondary))
                }
                .padding(.top, 4)
            } else {
                Button("Reset Filters") {
                    store.searchQuery = ""
                    store.selectedTag = nil
                }
                .buttonStyle(VersyxChromeButtonStyle(variant: .secondary))
            }
        }
        .padding(28)
        .frame(maxWidth: .infinity)
        .background(RoundedRectangle(cornerRadius: VersyxTheme.radiusMD).fill(VersyxTheme.card))
        .overlay(RoundedRectangle(cornerRadius: VersyxTheme.radiusMD).strokeBorder(VersyxTheme.hairline, lineWidth: 1))
        .padding(.top, 16)
    }

    private func consumePendingPairingIfReady() {
        guard let draft = store.pendingHostPairing else { return }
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
