import SwiftUI
import VersyxDeskLogic

/// 12-language monochrome picker sheet (`System Default (<Detected>)` + 12 production locales
/// displayed verbatim as `<Native Name> (<Localized Name>)` from `versyxdesk-mobile-core`).
struct LanguagePickerSheet: View {
    @ObservedObject var store: MissionControlStore
    @EnvironmentObject private var l10n: LocalizationStore
    @EnvironmentObject private var vault: VaultCoordinator
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            List {
                Section {
                    Button {
                        store.setUiLanguage(nil)
                        l10n.applyLanguageSelection(nil)
                        dismiss()
                    } label: {
                        HStack {
                            VStack(alignment: .leading, spacing: 2) {
                                Text(l10n.systemDefaultLabel)
                                    .font(VersyxTheme.ui(14, weight: .medium))
                                    .foregroundStyle(VersyxTheme.textPrimary)
                                Text(l10n.tr(.commonFollowsSystemLanguage, fallback: "Follows iOS system language"))
                                    .font(VersyxTheme.ui(11))
                                    .foregroundStyle(VersyxTheme.textMuted)
                            }
                            Spacer()
                            if l10n.selectedLanguageBcp47 == nil {
                                Image(systemName: "checkmark")
                                    .foregroundStyle(VersyxTheme.liveGreen)
                            }
                        }
                    }
                    .listRowBackground(VersyxTheme.surface)
                }

                Section(l10n.tr(.navLanguage, fallback: "Language")) {
                    ForEach(l10n.supportedLocales) { locale in
                        let selected = l10n.selectedLanguageBcp47?.caseInsensitiveCompare(locale.bcp47) == .orderedSame
                        Button {
                            store.setUiLanguage(locale.bcp47)
                            l10n.applyLanguageSelection(locale.bcp47)
                            dismiss()
                        } label: {
                            HStack {
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(locale.pickerLabel)
                                        .font(VersyxTheme.ui(14, weight: selected ? .semibold : .regular))
                                        .foregroundStyle(VersyxTheme.textPrimary)
                                    Text(locale.bcp47)
                                        .font(VersyxTheme.mono(10))
                                        .foregroundStyle(VersyxTheme.textDim)
                                }
                                Spacer()
                                if selected {
                                    Image(systemName: "checkmark")
                                        .foregroundStyle(VersyxTheme.liveGreen)
                                }
                            }
                        }
                        .listRowBackground(VersyxTheme.surface)
                    }
                }
            }
            .listStyle(.insetGrouped)
            .scrollContentBackground(.hidden)
            .background(VersyxTheme.stage)
            .navigationTitle(l10n.tr(.navLanguagePickerTitle, fallback: "Choose Language"))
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
}
