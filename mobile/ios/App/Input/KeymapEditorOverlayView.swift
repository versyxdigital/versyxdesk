import SwiftUI
import UniformTypeIdentifiers
import VersyxDeskLogic

/// Interactive Gaming Keymap layout editor overlay allowing direct drag-to-reposition,
/// tap-to-inspect (opacity, size, sensitivity, binding, delete), adding any of the 6 control types,
/// per-host binding, and `.vxdkeymap` JSON import/export.
struct KeymapEditorOverlayView: View {
    @ObservedObject var viewModel: SessionViewModel
    @ObservedObject var keymapStore: KeymapProfileStore
    @EnvironmentObject private var l10n: LocalizationStore
    @EnvironmentObject private var vault: VaultCoordinator

    @State private var workingProfile: KeymapProfileModel
    @State private var selectedControlId: String?
    @State private var inspectorControl: KeymapControlModel?
    @State private var showAddPalette: Bool = false
    @State private var showImporter: Bool = false
    @State private var exportDoc: VxdKeymapDocument?
    @State private var showExporter: Bool = false
    @State private var editorMessage: String?

    init(viewModel: SessionViewModel, keymapStore: KeymapProfileStore, profile: KeymapProfileModel) {
        self.viewModel = viewModel
        self.keymapStore = keymapStore
        self._workingProfile = State(initialValue: profile)
    }

    var body: some View {
        GeometryReader { geo in
            ZStack {
                Color.black.opacity(0.45)
                    .ignoresSafeArea()
                    .onTapGesture { selectedControlId = nil }

                ForEach(workingProfile.controls) { control in
                    editorControlNode(control, containerSize: geo.size)
                }

                VStack {
                    editorToolbar
                        .padding(.top, 12)
                        .padding(.horizontal, 12)
                    if let msg = editorMessage {
                        Text(msg)
                            .font(VersyxTheme.mono(11))
                            .foregroundStyle(VersyxTheme.warningAmber)
                            .padding(.horizontal, 10)
                            .padding(.vertical, 4)
                            .background(Capsule().fill(VersyxTheme.elevated))
                    }
                    Spacer()
                }
            }
        }
        .sheet(item: $inspectorControl) { editingControl in
            KeymapControlInspectorSheet(
                control: editingControl,
                onSave: { updated in
                    if let idx = workingProfile.controls.firstIndex(where: { $0.id == updated.id }) {
                        workingProfile.controls[idx] = updated
                    }
                    inspectorControl = nil
                },
                onDelete: {
                    let targetId = editingControl.id
                    workingProfile.controls.removeAll { $0.id == targetId }
                    if selectedControlId == targetId { selectedControlId = nil }
                    inspectorControl = nil
                }
            )
            .environmentObject(l10n)
            .environmentObject(vault)
            .environment(\.locale, l10n.swiftUILocale)
        }
        .confirmationDialog(
            l10n.tr(.keymapAddControl, fallback: "Add Control"),
            isPresented: $showAddPalette,
            titleVisibility: .visible
        ) {
            Button(l10n.tr(.keymapControlWasd, fallback: "WASD Stick")) {
                addControl(.wasdStick(upKey: "w", downKey: "s", leftKey: "a", rightKey: "d", sprintKey: "shift", deadzone: 0.2))
            }
            Button(l10n.tr(.keymapControlAnalogStick, fallback: "Analog Stick")) {
                addControl(.analogStick(side: .left, deadzone: 0.12, clickButton: true))
            }
            Button(l10n.tr(.keymapControlDpad, fallback: "D-Pad")) {
                addControl(.dPad(
                    up: .keyChord(keys: ["up"]),
                    down: .keyChord(keys: ["down"]),
                    left: .keyChord(keys: ["left"]),
                    right: .keyChord(keys: ["right"])
                ))
            }
            Button(l10n.tr(.keymapControlKeyButton, fallback: "Key Button")) {
                addControl(.keyButton(label: "Space", shape: .circle, action: .keyChord(keys: ["space"]), toggleHold: false))
            }
            Button(l10n.tr(.keymapControlRadialMenu, fallback: "Radial Menu")) {
                addControl(.radialMenu(label: "Wheel", slices: [
                    KeymapRadialSliceModel(label: "1", action: .keyChord(keys: ["1"])),
                    KeymapRadialSliceModel(label: "2", action: .keyChord(keys: ["2"])),
                    KeymapRadialSliceModel(label: "3", action: .keyChord(keys: ["3"])),
                    KeymapRadialSliceModel(label: "4", action: .keyChord(keys: ["4"]))
                ]))
            }
            Button(l10n.tr(.keymapControlTouchLook, fallback: "Touch-Look Pad")) {
                addControl(.touchLookPad(width: 0.35, height: 0.45, sensitivity: 1.0, invertY: false))
            }
            Button(l10n.common(.cancel, fallback: "Cancel"), role: .cancel) {}
        }
        .fileImporter(isPresented: $showImporter, allowedContentTypes: [.vxdKeymap, .json]) { result in
            switch result {
            case .success(let url):
                let scoped = url.startAccessingSecurityScopedResource()
                defer { if scoped { url.stopAccessingSecurityScopedResource() } }
                if let data = try? Data(contentsOf: url),
                   let json = String(data: data, encoding: .utf8) {
                    do {
                        let imported = try keymapStore.importProfileJson(json)
                        workingProfile = imported
                        editorMessage = l10n.trFmt(.keymapImportedName, fallback: "Imported {name}", args: [("name", imported.name)])
                    } catch {
                        editorMessage = error.localizedDescription
                    }
                }
            case .failure(let err):
                editorMessage = err.localizedDescription
            }
        }
        .fileExporter(
            isPresented: $showExporter,
            document: exportDoc ?? VxdKeymapDocument(),
            contentType: .vxdKeymap,
            defaultFilename: "\(workingProfile.id).vxdkeymap"
        ) { result in
            if case .failure(let err) = result {
                editorMessage = err.localizedDescription
            }
        }
    }

    private var editorToolbar: some View {
        HStack(spacing: 8) {
            Menu {
                ForEach(keymapStore.profiles) { p in
                    Button {
                        workingProfile = p
                        keymapStore.selectProfile(p.id)
                    } label: {
                        HStack {
                            Text(p.name)
                            if p.id == workingProfile.id { Image(systemName: "checkmark") }
                        }
                    }
                }
                Divider()
                Button(l10n.tr(.keymapNewProfile, fallback: "New Profile")) {
                    if let blank = try? keymapStore.createBlankProfile(name: "Custom \(keymapStore.profiles.count + 1)") {
                        workingProfile = blank
                    }
                }
                Button(
                    workingProfile.hostId == viewModel.host.id
                        ? l10n.tr(.keymapUnbindHost, fallback: "Unbind from Host")
                        : l10n.tr(.keymapBindHost, fallback: "Bind to This Host")
                ) {
                    let nextHostId: String? = workingProfile.hostId == viewModel.host.id ? nil : viewModel.host.id
                    workingProfile.hostId = nextHostId
                    try? keymapStore.bindProfile(workingProfile.id, toHostId: nextHostId)
                }
                Divider()
                Button(l10n.tr(.keymapImportProfile, fallback: "Import JSON")) { showImporter = true }
                Button(l10n.tr(.keymapExportProfile, fallback: "Export JSON")) {
                    do {
                        let json = try keymapStore.exportUnsavedProfileJson(workingProfile)
                        exportDoc = VxdKeymapDocument(jsonString: json)
                        showExporter = true
                    } catch {
                        editorMessage = error.localizedDescription
                    }
                }
            } label: {
                HStack(spacing: 4) {
                    Image(systemName: "gamecontroller")
                    Text(workingProfile.name).lineLimit(1)
                    Image(systemName: "chevron.down").font(.system(size: 10))
                }
                .font(VersyxTheme.ui(12, weight: .medium))
                .foregroundStyle(VersyxTheme.textPrimary)
                .padding(.horizontal, 10)
                .padding(.vertical, 7)
                .background(RoundedRectangle(cornerRadius: 8).fill(VersyxTheme.elevated))
                .overlay(RoundedRectangle(cornerRadius: 8).stroke(VersyxTheme.hairlineStrong, lineWidth: 1))
            }

            Button {
                showAddPalette = true
            } label: {
                Label(l10n.tr(.keymapAddControl, fallback: "Add Control"), systemImage: "plus")
                    .font(VersyxTheme.ui(12, weight: .medium))
                    .foregroundStyle(VersyxTheme.textPrimary)
                    .padding(.horizontal, 10)
                    .padding(.vertical, 7)
                    .background(RoundedRectangle(cornerRadius: 8).fill(VersyxTheme.elevated))
                    .overlay(RoundedRectangle(cornerRadius: 8).stroke(VersyxTheme.hairlineStrong, lineWidth: 1))
            }

            Spacer()

            Button {
                saveAndExit()
            } label: {
                Text(l10n.tr(.keymapDoneEditing, fallback: "Done"))
                    .font(VersyxTheme.ui(12, weight: .semibold))
                    .foregroundStyle(VersyxTheme.stage)
                    .padding(.horizontal, 12)
                    .padding(.vertical, 7)
                    .background(RoundedRectangle(cornerRadius: 8).fill(VersyxTheme.textPrimary))
            }
        }
    }

    private func editorControlNode(_ control: KeymapControlModel, containerSize: CGSize) -> some View {
        let isSelected = selectedControlId == control.id
        let baseDim = max(48, min(containerSize.width, containerSize.height) * CGFloat(control.size))
        let nodeSize: CGSize
        switch control.kind {
        case .touchLookPad(let w, let h, _, _):
            nodeSize = CGSize(width: max(80, CGFloat(w) * containerSize.width), height: max(80, CGFloat(h) * containerSize.height))
        case .keyButton(_, .pill, _, _):
            nodeSize = CGSize(width: baseDim * 1.45, height: max(38, baseDim * 0.68))
        default:
            nodeSize = CGSize(width: baseDim, height: baseDim)
        }

        return ZStack {
            RoundedRectangle(cornerRadius: 12)
                .fill(VersyxTheme.elevated.opacity(Double(control.opacity)))
                .overlay(
                    RoundedRectangle(cornerRadius: 12)
                        .stroke(isSelected ? VersyxTheme.liveGreen : VersyxTheme.textPrimary, lineWidth: isSelected ? 2 : 1)
                )
            VStack(spacing: 2) {
                Text(control.kind.displayTitle)
                    .font(VersyxTheme.mono(10, weight: .semibold))
                    .foregroundStyle(VersyxTheme.textPrimary)
                    .lineLimit(1)
                Text(l10n.tr(.commonTapToEdit, fallback: "Tap to edit"))
                    .font(VersyxTheme.ui(9))
                    .foregroundStyle(VersyxTheme.textSecondary)
            }
            .padding(4)
        }
        .frame(width: nodeSize.width, height: nodeSize.height)
        .position(
            x: CGFloat(control.x) * containerSize.width,
            y: CGFloat(control.y) * containerSize.height
        )
        .onTapGesture {
            selectedControlId = control.id
            inspectorControl = control
        }
        .gesture(
            DragGesture()
                .onChanged { value in
                    selectedControlId = control.id
                    guard let idx = workingProfile.controls.firstIndex(where: { $0.id == control.id }),
                          containerSize.width > 1, containerSize.height > 1 else { return }
                    let nx = Float(max(0.04, min(0.96, value.location.x / containerSize.width)))
                    let ny = Float(max(0.06, min(0.94, value.location.y / containerSize.height)))
                    workingProfile.controls[idx].x = nx
                    workingProfile.controls[idx].y = ny
                }
        )
    }

    private func addControl(_ kind: KeymapControlKindModel) {
        guard workingProfile.controls.count < KeymapProfileModel.maxControls else {
            editorMessage = l10n.trFmt(
                .keymapMaxControls,
                fallback: "Maximum {max} controls per profile.",
                args: [("max", String(KeymapProfileModel.maxControls))]
            )
            return
        }
        let ctrl = KeymapControlModel(
            id: "ctrl-\(UUID().uuidString.prefix(8).lowercased())",
            x: 0.5,
            y: 0.55,
            size: 0.16,
            opacity: 0.72,
            kind: kind
        )
        workingProfile.controls.append(ctrl)
        selectedControlId = ctrl.id
        inspectorControl = ctrl
    }

    private func saveAndExit() {
        do {
            try keymapStore.upsertProfile(workingProfile)
            keymapStore.selectProfile(workingProfile.id)
            viewModel.setKeymapEditMode(false)
        } catch {
            editorMessage = error.localizedDescription
        }
    }
}
