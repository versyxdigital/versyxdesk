import SwiftUI
import VersyxDeskLogic

/// Monochrome inspector sheet for editing a single Keymap control's opacity, size, label,
/// sensitivity, invert-Y, toggle-hold, or key binding. Passes `control` by value to eliminate
/// SwiftUI array-index binding crashes when deleting the last/only control in a profile.
struct KeymapControlInspectorSheet: View {
    let initialControl: KeymapControlModel
    let onSave: (KeymapControlModel) -> Void
    let onDelete: () -> Void

    @Environment(\.dismiss) private var dismiss
    @EnvironmentObject private var l10n: LocalizationStore
    @EnvironmentObject private var vault: VaultCoordinator

    @State private var draft: KeymapControlModel
    @State private var labelDraft: String = ""
    @State private var keyChordDraft: String = ""
    @State private var toggleHoldDraft: Bool = false
    @State private var sensitivityDraft: Double = 1.0
    @State private var invertYDraft: Bool = false
    @State private var deadzoneDraft: Double = 0.15

    init(
        control: KeymapControlModel,
        onSave: @escaping (KeymapControlModel) -> Void,
        onDelete: @escaping () -> Void
    ) {
        self.initialControl = control
        self.onSave = onSave
        self.onDelete = onDelete
        self._draft = State(initialValue: control)
    }

    var body: some View {
        NavigationStack {
            Form {
                Section(l10n.tr(.keymapSectionAppearance, fallback: "Appearance")) {
                    VStack(alignment: .leading, spacing: 6) {
                        HStack {
                            Text(l10n.tr(.keymapPropSize, fallback: "Size"))
                            Spacer()
                            Text("\(Int((draft.size * 100).rounded()))%")
                                .font(VersyxTheme.mono(12))
                                .foregroundStyle(VersyxTheme.textSecondary)
                        }
                        Slider(value: Binding(
                            get: { Double(draft.size) },
                            set: { draft.size = Float($0) }
                        ), in: 0.06...0.36)
                        .tint(VersyxTheme.textPrimary)
                    }

                    VStack(alignment: .leading, spacing: 6) {
                        HStack {
                            Text(l10n.tr(.keymapPropOpacity, fallback: "Opacity"))
                            Spacer()
                            Text("\(Int((draft.opacity * 100).rounded()))%")
                                .font(VersyxTheme.mono(12))
                                .foregroundStyle(VersyxTheme.textSecondary)
                        }
                        Slider(value: Binding(
                            get: { Double(draft.opacity) },
                            set: { draft.opacity = Float($0) }
                        ), in: 0.15...1.0)
                        .tint(VersyxTheme.textPrimary)
                    }
                }
                .listRowBackground(VersyxTheme.surface)

                kindSpecificSection

                Section {
                    Button(role: .destructive) {
                        dismiss()
                        onDelete()
                    } label: {
                        Label(l10n.tr(.keymapDeleteControl, fallback: "Delete Control"), systemImage: "trash")
                    }
                }
                .listRowBackground(VersyxTheme.surface)
            }
            .scrollContentBackground(.hidden)
            .background(VersyxTheme.stage)
            .versyxKeyboardDismissBar(dismissLabel: l10n.tr(.sessionShellDismissKeyboard, fallback: "Dismiss keyboard"))
            .navigationTitle(draft.kind.displayTitle)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button(l10n.common(.cancel, fallback: "Cancel")) { dismiss() }
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button(l10n.tr(.keymapDoneEditing, fallback: "Done")) {
                        applyDrafts()
                        onSave(draft)
                        dismiss()
                    }
                }
            }
        }
        .preferredColorScheme(.dark)
        .onAppear(perform: loadDrafts)
        .onChange(of: vault.isLocked) { _, locked in
            if locked { dismiss() }
        }
        .overlay {
            if vault.isLocked || vault.isAppPrivacyVeilActive {
                VersyxTheme.stage.ignoresSafeArea()
            }
        }
    }

    @ViewBuilder
    private var kindSpecificSection: some View {
        switch draft.kind {
        case .keyButton:
            Section(l10n.tr(.keymapSectionBinding, fallback: "Binding")) {
                TextField(l10n.tr(.keymapPropLabel, fallback: "Label"), text: $labelDraft)
                TextField(l10n.tr(.keymapKeysPlaceholder, fallback: "Keys (e.g. ctrl+c or space)"), text: $keyChordDraft)
                    .font(VersyxTheme.mono(13))
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                Toggle(l10n.tr(.keymapToggleHold, fallback: "Toggle Hold"), isOn: $toggleHoldDraft)
                    .tint(VersyxTheme.liveGreen)
            }
            .listRowBackground(VersyxTheme.surface)

        case .touchLookPad:
            Section(l10n.tr(.keymapSectionCameraLook, fallback: "Camera Look")) {
                VStack(alignment: .leading, spacing: 6) {
                    HStack {
                        Text(l10n.tr(.keymapPropSensitivity, fallback: "Sensitivity"))
                        Spacer()
                        Text(String(format: "%.2fx", sensitivityDraft))
                            .font(VersyxTheme.mono(12))
                            .foregroundStyle(VersyxTheme.textSecondary)
                    }
                    Slider(value: $sensitivityDraft, in: 0.2...4.0)
                        .tint(VersyxTheme.textPrimary)
                }
                Toggle(l10n.tr(.keymapPropInvertY, fallback: "Invert Y"), isOn: $invertYDraft)
                    .tint(VersyxTheme.liveGreen)
            }
            .listRowBackground(VersyxTheme.surface)

        case .wasdStick, .analogStick:
            Section(l10n.tr(.keymapDeadzone, fallback: "Deadzone")) {
                VStack(alignment: .leading, spacing: 6) {
                    HStack {
                        Text(l10n.tr(.keymapDeadzone, fallback: "Deadzone"))
                        Spacer()
                        Text("\(Int((deadzoneDraft * 100).rounded()))%")
                            .font(VersyxTheme.mono(12))
                            .foregroundStyle(VersyxTheme.textSecondary)
                    }
                    Slider(value: $deadzoneDraft, in: 0.05...0.5)
                        .tint(VersyxTheme.textPrimary)
                }
            }
            .listRowBackground(VersyxTheme.surface)

        default:
            EmptyView()
        }
    }

    private func loadDrafts() {
        switch initialControl.kind {
        case .keyButton(let label, _, let action, let toggleHold):
            labelDraft = label
            toggleHoldDraft = toggleHold
            if case .keyChord(let keys) = action {
                keyChordDraft = keys.joined(separator: "+")
            }
        case .touchLookPad(_, _, let sensitivity, let invertY):
            sensitivityDraft = Double(sensitivity)
            invertYDraft = invertY
        case .wasdStick(_, _, _, _, _, let dz):
            deadzoneDraft = Double(dz)
        case .analogStick(_, let dz, _):
            deadzoneDraft = Double(dz)
        default:
            break
        }
    }

    private func applyDrafts() {
        switch draft.kind {
        case .keyButton(_, let shape, let existingAction, _):
            let cleanLabel = labelDraft.trimmingCharacters(in: .whitespacesAndNewlines)
            let tokens = keyChordDraft
                .split(separator: "+")
                .map { $0.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() }
                .filter { !$0.isEmpty }
            let nextAction: KeymapActionModel = tokens.isEmpty ? existingAction : .keyChord(keys: tokens)
            draft.kind = .keyButton(
                label: cleanLabel.isEmpty ? "Key" : cleanLabel,
                shape: shape,
                action: nextAction,
                toggleHold: toggleHoldDraft
            )
        case .touchLookPad(let w, let h, _, _):
            draft.kind = .touchLookPad(width: w, height: h, sensitivity: Float(sensitivityDraft), invertY: invertYDraft)
        case .wasdStick(let up, let down, let left, let right, let sprint, _):
            draft.kind = .wasdStick(upKey: up, downKey: down, leftKey: left, rightKey: right, sprintKey: sprint, deadzone: Float(deadzoneDraft))
        case .analogStick(let side, _, let click):
            draft.kind = .analogStick(side: side, deadzone: Float(deadzoneDraft), clickButton: click)
        default:
            break
        }
    }
}
