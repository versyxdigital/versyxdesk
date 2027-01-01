# VersyxDesk for iOS

Native SwiftUI, Metal, VideoToolbox, AVAudioEngine, GameController, and CoreHaptics client for **VersyxDesk** targeting iOS 17.0+ (iPhone & iPad), powered by `crates/versyxdesk-mobile-core` (UniFFI).

## 1. Fast Pure-Swift Unit Tests (macOS, No Simulator Required)

```bash
swift test --package-path mobile/ios
```

`Package.swift` builds and runs all pure-Swift `VersyxAtomics` + `VersyxDeskLogic` test suites (models, Mission Control, Vault coordinator, Keymap engine, peripheral mappers, Companion store, 12-locale localization store, trackpad/direct-touch engines, sticky modifiers, IME commit parser, lock-free SPSC audio ring buffer, and viewport reducer) with zero `UIKit` or `XCFramework` dependencies.

## 2. Full iOS App Build & Simulator Tests (macOS + Xcode 15.4+ + XcodeGen)

1. Install iOS Rust targets and XcodeGen:
   ```bash
   rustup target add aarch64-apple-ios aarch64-apple-ios-sim
   brew install xcodegen
   ```
2. Generate UniFFI Swift bindings (`versyxdesk_mobile_core.swift`, `versyxdesk_mobile_coreFFI.h`, and `versyxdesk_mobile_coreFFI.modulemap`) into `mobile/ios/Generated/`:
   ```bash
   bash scripts/generate-mobile-bindings.sh --profile debug --swift-only
   ```
3. Build the static-library-only `mobile/ios/Frameworks/VersyxDeskMobileCore.xcframework` (no duplicated `module.modulemap` inside XCFramework slices; `project.yml` binds `Generated/versyxdesk_mobile_coreFFI.modulemap` directly):
   ```bash
   bash scripts/build-ios-xcframework.sh --profile debug
   # Add --include-x86-sim on Intel Macs; use --profile release --device-only for App Store archives.
   ```
4. Generate `VersyxDesk.xcodeproj` and run Simulator tests with ad-hoc signing so Keychain (`SecItemAdd`) and App Group entitlements remain active:
   ```bash
   cd mobile/ios
   xcodegen generate
   xcodebuild test \
     -project VersyxDesk.xcodeproj \
     -scheme VersyxDesk \
     -sdk iphonesimulator \
     -destination "platform=iOS Simulator,name=iPhone 16" \
     -parallel-testing-enabled NO \
     CODE_SIGN_IDENTITY="-" \
     CODE_SIGNING_REQUIRED=NO \
     CODE_SIGNING_ALLOWED=YES \
     DEVELOPMENT_TEAM=""
   ```
5. Verify unsigned `iphoneos` arm64 device compilation (including `VersyxShareExtension`):
   ```bash
   xcodebuild build \
     -project VersyxDesk.xcodeproj \
     -scheme VersyxDesk \
     -sdk iphoneos \
     -destination "generic/platform=iOS" \
     CODE_SIGNING_ALLOWED=NO
   ```

## 3. App Store / TestFlight Manual Signing

`project.yml` exposes per-target provisioning profile variables (`VERSYX_APP_PROVISIONING_PROFILE` for `digital.versyx.versyxdesk` and `VERSYX_SHARE_EXT_PROVISIONING_PROFILE` for `digital.versyx.versyxdesk.share`) and keeps `ExportOptions-AppStore.plist` strictly secret-free.

Automated signing & TestFlight upload run via `.github/workflows/mobile-release.yml` when the following GitHub Actions secrets are configured:

- `APPLE_TEAM_ID` — 10-character Apple Developer Team ID
- `APPLE_DISTRIBUTION_CERT_P12_BASE64` / `APPLE_DISTRIBUTION_CERT_PASSWORD` — Apple Distribution `.p12` certificate
- `APPLE_APP_PROVISIONING_PROFILE_BASE64` — App Store provisioning profile for `digital.versyx.versyxdesk` (with App Group `group.digital.versyx.versyxdesk`)
- `APPLE_SHARE_EXT_PROVISIONING_PROFILE_BASE64` — App Store provisioning profile for `digital.versyx.versyxdesk.share` (with App Group `group.digital.versyx.versyxdesk`)
- `APP_STORE_CONNECT_API_KEY_ID`, `APP_STORE_CONNECT_ISSUER_ID`, `APP_STORE_CONNECT_API_PRIVATE_KEY_P8` — App Store Connect API key for `xcrun altool --upload-app`

To avoid TestFlight duplicate-build rejections across repeated uploads for the same `MARKETING_VERSION`, override `CURRENT_PROJECT_VERSION` monotonically via the `build_number_override` workflow input (otherwise CI computes `base_version_code * 1000 + github.run_number` automatically).

## 4. Privacy, Export Compliance & Licensing

- **Privacy Manifests:** `App/PrivacyInfo.xcprivacy` (`CA92.1`, `C617.1`, `3B52.1`, `35F9.1`) and `ShareExtension/PrivacyInfo.xcprivacy` (`C617.1`, `3B52.1`) declare `NSPrivacyTracking = false` and zero collected user data types.
- **Export Compliance:** `App/Info.plist` intentionally omits `ITSAppUsesNonExemptEncryption` because `libversyxdesk_mobile_core.a` statically bundles standard third-party open-source cryptography (`ring`, `rustls`, `quinn`, `russh`, `chacha20poly1305`, `argon2`). Publicly available open-source standard cryptography is outside U.S. EAR under 15 CFR § 742.15(b)(1). In App Store Connect, select *"Standard encryption algorithms instead of, or in addition to, Apple's OS"* (and submit the French ANSSI declaration if distributing in France; once Apple issues an `ITSEncryptionExportComplianceCode`, you can add it alongside `ITSAppUsesNonExemptEncryption = true`).
- **Fonts & Open-Source Attribution:** Bundled `Geist` and `Geist Mono` fonts under `App/Resources/Fonts/` are licensed under the SIL Open Font License 1.1 (`OFL.txt`). `project.yml` bundles `LICENSE`, `NOTICE`, and `THIRD_PARTY_LICENSES_MOBILE.txt` directly into `VersyxDesk.app` and exposes them in-app under **About → Licenses**.
