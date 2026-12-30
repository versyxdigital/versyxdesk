import AVFoundation
import SwiftUI
import UIKit

/// Native `AVCaptureSession` + `AVCaptureMetadataOutput` (`.qr`) camera scanner sheet for
/// scanning `versyxdesk://pair?...` Host Card and `versyxdesk://companion?...` QR codes.
struct QRScannerSheet: View {
    @Environment(\.dismiss) private var dismiss
    let onScanned: (String) -> Void

    @State private var authStatus: AVAuthorizationStatus = AVCaptureDevice.authorizationStatus(for: .video)
    @State private var torchEnabled: Bool = false
    @State private var manualLinkInput: String = ""
    @State private var showManualEntry: Bool = false

    var body: some View {
        NavigationStack {
            ZStack {
                VersyxTheme.stage.ignoresSafeArea()

                switch authStatus {
                case .authorized:
                    ZStack {
                        QRCameraPreviewRepresentable(
                            torchEnabled: torchEnabled,
                            onCodeDetected: { payload in
                                let haptic = UIImpactFeedbackGenerator(style: .medium)
                                haptic.impactOccurred()
                                dismiss()
                                onScanned(payload)
                            }
                        )
                        .ignoresSafeArea()

                        viewfinderOverlay
                    }

                case .notDetermined:
                    VStack(spacing: 14) {
                        ProgressView().tint(VersyxTheme.textPrimary)
                        Text("Requesting Camera Permission…")
                            .font(VersyxTheme.ui(14, weight: .medium))
                            .foregroundStyle(VersyxTheme.textSecondary)
                    }
                    .task {
                        let granted = await AVCaptureDevice.requestAccess(for: .video)
                        authStatus = granted ? .authorized : .denied
                    }

                default:
                    VStack(spacing: 16) {
                        Image(systemName: "camera.fill")
                            .font(.system(size: 34, weight: .light))
                            .foregroundStyle(VersyxTheme.textMuted)
                        Text("Camera Access Required")
                            .font(VersyxTheme.ui(16, weight: .semibold))
                            .foregroundStyle(VersyxTheme.textPrimary)
                        Text("Allow camera access in Settings to scan pairing QR codes from VersyxDesk Host, or paste a `versyxdesk://pair` link manually.")
                            .font(VersyxTheme.ui(13))
                            .foregroundStyle(VersyxTheme.textSecondary)
                            .multilineTextAlignment(.center)
                            .padding(.horizontal, 24)

                        HStack(spacing: 10) {
                            Button("Open Settings") {
                                if let url = URL(string: UIApplication.openSettingsURLString) {
                                    UIApplication.shared.open(url)
                                }
                            }
                            .buttonStyle(VersyxChromeButtonStyle(variant: .primary))

                            Button("Paste Link") {
                                showManualEntry = true
                            }
                            .buttonStyle(VersyxChromeButtonStyle(variant: .secondary))
                        }
                    }
                }
            }
            .navigationTitle("Scan Pairing QR")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .topBarLeading) {
                    Button("Cancel") { dismiss() }
                        .foregroundStyle(VersyxTheme.textSecondary)
                }
                ToolbarItem(placement: .topBarTrailing) {
                    HStack(spacing: 12) {
                        if authStatus == .authorized {
                            Button {
                                torchEnabled.toggle()
                            } label: {
                                Image(systemName: torchEnabled ? "flashlight.on.fill" : "flashlight.off.fill")
                                    .foregroundStyle(torchEnabled ? VersyxTheme.warningAmber : VersyxTheme.textPrimary)
                            }
                        }
                        Button {
                            showManualEntry = true
                        } label: {
                            Image(systemName: "doc.on.clipboard")
                                .foregroundStyle(VersyxTheme.textPrimary)
                        }
                    }
                }
            }
            .alert("Paste Pairing Link", isPresented: $showManualEntry) {
                TextField("versyxdesk://pair?...", text: $manualLinkInput)
                    .autocorrectionDisabled()
                    .textInputAutocapitalization(.never)
                Button("Use Link") {
                    let value = manualLinkInput.trimmingCharacters(in: .whitespacesAndNewlines)
                    manualLinkInput = ""
                    if !value.isEmpty {
                        dismiss()
                        onScanned(value)
                    }
                }
                Button("Cancel", role: .cancel) {
                    manualLinkInput = ""
                }
            } message: {
                Text("Paste a versyxdesk://pair?... URI copied from VersyxDesk Host.")
            }
        }
        .preferredColorScheme(.dark)
    }

    private var viewfinderOverlay: some View {
        VStack(spacing: 20) {
            Spacer()
            RoundedRectangle(cornerRadius: 16, style: .continuous)
                .strokeBorder(VersyxTheme.textPrimary.opacity(0.85), lineWidth: 2)
                .frame(width: 248, height: 248)
                .background(Color.clear)
                .shadow(color: Color.black.opacity(0.5), radius: 12)

            Text("Align the VersyxDesk Host QR code inside the frame")
                .font(VersyxTheme.ui(13, weight: .medium))
                .foregroundStyle(VersyxTheme.textPrimary)
                .padding(.horizontal, 14)
                .padding(.vertical, 8)
                .background(
                    RoundedRectangle(cornerRadius: VersyxTheme.radiusSM, style: .continuous)
                        .fill(VersyxTheme.stage.opacity(0.78))
                )
                .overlay(
                    RoundedRectangle(cornerRadius: VersyxTheme.radiusSM, style: .continuous)
                        .strokeBorder(VersyxTheme.hairline, lineWidth: 1)
                )
            Spacer()
        }
        .padding(.horizontal, 24)
    }
}

private struct QRCameraPreviewRepresentable: UIViewControllerRepresentable {
    let torchEnabled: Bool
    let onCodeDetected: (String) -> Void

    func makeUIViewController(context: Context) -> QRCameraViewController {
        QRCameraViewController(onCodeDetected: onCodeDetected)
    }

    func updateUIViewController(_ uiViewController: QRCameraViewController, context: Context) {
        uiViewController.setTorch(enabled: torchEnabled)
    }
}

private final class QRCameraViewController: UIViewController, AVCaptureMetadataOutputObjectsDelegate {
    private let session = AVCaptureSession()
    private let sessionQueue = DispatchQueue(label: "digital.versyx.qr.capture", qos: .userInitiated)
    private var previewLayer: AVCaptureVideoPreviewLayer?
    private var videoDevice: AVCaptureDevice?
    private var hasEmittedCode = false
    private let onCodeDetected: (String) -> Void

    init(onCodeDetected: @escaping (String) -> Void) {
        self.onCodeDetected = onCodeDetected
        super.init(nibName: nil, bundle: nil)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .black

        let layer = AVCaptureVideoPreviewLayer(session: session)
        layer.videoGravity = .resizeAspectFill
        layer.frame = view.bounds
        view.layer.addSublayer(layer)
        previewLayer = layer

        sessionQueue.async { [weak self] in
            self?.configureAndStartSession()
        }
    }

    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        previewLayer?.frame = view.bounds
    }

    override func viewWillDisappear(_ animated: Bool) {
        super.viewWillDisappear(animated)
        setTorch(enabled: false)
        sessionQueue.async { [weak self] in
            if self?.session.isRunning == true {
                self?.session.stopRunning()
            }
        }
    }

    func setTorch(enabled: Bool) {
        sessionQueue.async { [weak self] in
            guard let device = self?.videoDevice, device.hasTorch else { return }
            do {
                try device.lockForConfiguration()
                device.torchMode = enabled ? .on : .off
                device.unlockForConfiguration()
            } catch {
                // Non-fatal on Simulator or restricted thermal states
            }
        }
    }

    private func configureAndStartSession() {
        guard let device = AVCaptureDevice.default(.builtInWideAngleCamera, for: .video, position: .back)
            ?? AVCaptureDevice.default(for: .video),
              let input = try? AVCaptureDeviceInput(device: device)
        else { return }

        videoDevice = device
        session.beginConfiguration()
        if session.canAddInput(input) {
            session.addInput(input)
        }
        let metadataOutput = AVCaptureMetadataOutput()
        if session.canAddOutput(metadataOutput) {
            session.addOutput(metadataOutput)
            metadataOutput.setMetadataObjectsDelegate(self, queue: .main)
            if metadataOutput.availableMetadataObjectTypes.contains(.qr) {
                metadataOutput.metadataObjectTypes = [.qr]
            }
        }
        session.commitConfiguration()
        session.startRunning()
    }

    func metadataOutput(
        _ output: AVCaptureMetadataOutput,
        didOutput metadataObjects: [AVMetadataObject],
        from connection: AVCaptureConnection
    ) {
        guard !hasEmittedCode else { return }
        for obj in metadataObjects {
            if let qr = obj as? AVMetadataMachineReadableCodeObject,
               qr.type == .qr,
               let value = qr.stringValue,
               !value.isEmpty {
                hasEmittedCode = true
                sessionQueue.async { [weak self] in
                    self?.session.stopRunning()
                }
                onCodeDetected(value)
                return
            }
        }
    }
}
