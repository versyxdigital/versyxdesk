import SwiftUI
import VersyxDeskLogic

/// Native iOS Settings-style About & Open-Source Licenses sheet bundling and displaying
/// VersyxDesk's `LICENSE`, `NOTICE`, and `THIRD_PARTY_LICENSES_MOBILE.txt` attribution files
/// (satisfying Apache-2.0 §4(d), MPL-2.0 §3.2(a), BSD-3-Clause, ISC, and SIL OFL 1.1 notices).
struct AboutLicensesSheet: View {
    @Environment(\.dismiss) private var dismiss
    @EnvironmentObject private var l10n: LocalizationStore
    @EnvironmentObject private var vault: VaultCoordinator

    private var appVersion: String {
        (Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String) ?? "0.3.0"
    }

    private var buildNumber: String {
        (Bundle.main.infoDictionary?["CFBundleVersion"] as? String) ?? ""
    }

    private var versionSummary: String {
        buildNumber.isEmpty ? appVersion : "\(appVersion) (\(buildNumber))"
    }

    var body: some View {
        NavigationStack {
            List {
                Section {
                    VStack(spacing: 8) {
                        Image(systemName: "desktopcomputer")
                            .font(.system(size: 34, weight: .regular))
                            .foregroundStyle(.primary)
                        Text("VersyxDesk")
                            .font(.title3.weight(.semibold))
                            .foregroundStyle(.primary)
                        Text(versionSummary)
                            .font(VersyxTheme.mono(12))
                            .foregroundStyle(.secondary)
                    }
                    .frame(maxWidth: .infinity)
                    .padding(.vertical, 10)
                    .listRowBackground(Color.clear)
                }

                Section {
                    LabeledContent(
                        l10n.tr("help.lic.versyx_license", fallback: "VersyxDesk License"),
                        value: l10n.tr("help.lic.versyx_license_val", fallback: "Apache-2.0 (Versyx Digital)")
                    )
                    .frame(minHeight: 34)

                    if let repoUrl = URL(string: "https://github.com/versyxdigital/versyxdesk") {
                        Link(destination: repoUrl) {
                            HStack {
                                Label(
                                    l10n.tr("help.about.github_repo", fallback: "GitHub Repo"),
                                    systemImage: "chevron.left.forwardslash.chevron.right"
                                )
                                .foregroundStyle(.primary)
                                Spacer()
                                Image(systemName: "arrow.up.right")
                                    .font(.caption.weight(.semibold))
                                    .foregroundStyle(.tertiary)
                            }
                        }
                        .frame(minHeight: 34)
                    }

                    if let siteUrl = URL(string: "https://versyx.digital/versyxdesk") {
                        Link(destination: siteUrl) {
                            HStack {
                                Label("versyx.digital", systemImage: "globe")
                                    .foregroundStyle(.primary)
                                Spacer()
                                Image(systemName: "arrow.up.right")
                                    .font(.caption.weight(.semibold))
                                    .foregroundStyle(.tertiary)
                            }
                        }
                        .frame(minHeight: 34)
                    }
                } header: {
                    sectionTitle(l10n.tr("help.tab.about", fallback: "About"))
                }
                .listRowBackground(VersyxTheme.groupedBackground)

                Section {
                    NavigationLink {
                        BundledLicenseDocumentView(
                            title: l10n.tr("help.about.open_source_licenses", fallback: "Open Source Licenses"),
                            resourceName: "THIRD_PARTY_LICENSES_MOBILE",
                            resourceExtension: "txt"
                        )
                    } label: {
                        Text(l10n.tr("help.about.open_source_licenses", fallback: "Open Source Licenses"))
                    }
                    .frame(minHeight: 34)

                    NavigationLink {
                        BundledLicenseDocumentView(
                            title: "NOTICE",
                            resourceName: "NOTICE",
                            resourceExtension: nil
                        )
                    } label: {
                        Text("NOTICE")
                    }
                    .frame(minHeight: 34)

                    NavigationLink {
                        BundledLicenseDocumentView(
                            title: "Apache-2.0 LICENSE",
                            resourceName: "LICENSE",
                            resourceExtension: nil
                        )
                    } label: {
                        Text("Apache-2.0 LICENSE")
                    }
                    .frame(minHeight: 34)
                } header: {
                    sectionTitle(l10n.tr("help.tab.licenses", fallback: "Licenses"))
                }
                .listRowBackground(VersyxTheme.groupedBackground)
            }
            .listStyle(.insetGrouped)
            .scrollContentBackground(.hidden)
            .background(VersyxTheme.stage)
            .navigationTitle(l10n.tr("help.tab.about", fallback: "About"))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button(l10n.common(.done, fallback: "Done")) { dismiss() }
                }
            }
        }
        .preferredColorScheme(.dark)
        .onChange(of: vault.isLocked) { _, locked in
            if locked { dismiss() }
        }
        .overlay {
            if vault.isLocked || vault.isAppPrivacyVeilActive {
                VersyxTheme.stage.ignoresSafeArea()
            }
        }
    }

    private func sectionTitle(_ title: String) -> some View {
        Text(title)
            .font(VersyxTheme.sectionHeaderFont)
            .foregroundStyle(.secondary)
            .textCase(nil)
    }
}

private struct BundledLicenseDocumentView: View {
    let title: String
    let resourceName: String
    let resourceExtension: String?

    @State private var text: String?

    var body: some View {
        Group {
            if let text {
                ScrollView {
                    Text(text)
                        .font(VersyxTheme.mono(11))
                        .foregroundStyle(.secondary)
                        .textSelection(.enabled)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(16)
                }
            } else {
                ProgressView()
                    .tint(.primary)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .background(VersyxTheme.stage)
        .navigationTitle(title)
        .navigationBarTitleDisplayMode(.inline)
        .task {
            let name = resourceName
            let ext = resourceExtension
            let loaded = await Task.detached(priority: .userInitiated) {
                guard let url = Bundle.main.url(forResource: name, withExtension: ext),
                      let content = try? String(contentsOf: url, encoding: .utf8)
                else {
                    return "License document unavailable in bundle. Full open-source notices are published at https://github.com/versyxdigital/versyxdesk."
                }
                return content
            }.value
            text = loaded
        }
    }
}
