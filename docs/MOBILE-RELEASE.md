# Mobile Build, Signing, CI & Store Distribution Guide

This guide explains how VersyxDesk builds, tests, signs, and distributes the native **iOS / iPadOS** and **Android** apps alongside Windows desktop releases.

For day-to-day local mobile builds and simulator setup, see [mobile/ios/README.md](../mobile/ios/README.md) and [mobile/android/README.md](../mobile/android/README.md).

---

## 1. Release Channels at a Glance

| Platform & Channel | Workflow | Trigger | Output |
| :--- | :--- | :--- | :--- |
| **Android Direct APKs** (GitHub Releases) | `.github/workflows/release.yml` | Push / merge to `main`, `workflow_dispatch` | `VersyxDesk-Android-{universal,arm64-v8a,x86_64}.apk`, `THIRD_PARTY_LICENSES_MOBILE.txt`, unified `SHA256SUMS.txt` |
| **iOS TestFlight / App Store** | `.github/workflows/mobile-release.yml` (`ios-testflight`) | `workflow_dispatch` (from any branch), `mobile-v*`, or `mobile-ios-v*` tag | Signed `VersyxDesk.ipa` artifact + optional TestFlight upload |
| **Android Google Play** | `.github/workflows/mobile-release.yml` (`android-play-store`) | `workflow_dispatch`, `mobile-v*`, or `mobile-android-v*` tag | Signed `.aab` + R8 `mapping.txt` + optional Play Console draft upload |

All signing jobs fail safe when repository secrets are absent. Forks and unconfigured repositories still run unsigned release verification and never break Windows desktop releases.

---

## 2. iOS App Store & TestFlight (`mobile-release.yml`)

### Required GitHub Secrets

Configure these repository or environment secrets before enabling signed iOS archives and TestFlight uploads. Never commit Team IDs, certificates, profiles, or `.p8` keys into the repository.

| Secret | Purpose |
| :--- | :--- |
| `APPLE_TEAM_ID` | 10-character Apple Developer Team ID (for example `ABCDE12345`) |
| `APPLE_DISTRIBUTION_CERT_P12_BASE64` | Base64-encoded Apple Distribution `.p12` certificate and private key |
| `APPLE_DISTRIBUTION_CERT_PASSWORD` | Password used to export the `.p12` file |
| `APPLE_APP_PROVISIONING_PROFILE_BASE64` | Base64-encoded App Store profile for `digital.versyx.versyxdesk` |
| `APPLE_SHARE_EXT_PROVISIONING_PROFILE_BASE64` | Base64-encoded App Store profile for `digital.versyx.versyxdesk.share` |
| `APP_STORE_CONNECT_API_KEY_ID` | App Store Connect API Key ID (alphanumeric, used with `.p8` auth — never an Apple ID password) |
| `APP_STORE_CONNECT_ISSUER_ID` | App Store Connect API Issuer UUID |
| `APP_STORE_CONNECT_API_PRIVATE_KEY_P8` | Raw PEM or Base64-encoded App Store Connect `.p8` private key |

> [!TIP]
> **Exporting `.p12` on OpenSSL 3:** macOS `security import` rejects modern OpenSSL 3 PKCS#12 ciphers by default. Export your certificate with `openssl pkcs12 -legacy -export ...` before Base64-encoding it. Both release workflows strip spaces and Windows line endings (`tr -d '[:space:]'`) automatically before decoding Base64 secrets.

### Multi-Target Manual Signing

VersyxDesk ships two signed iOS bundles sharing App Group `group.digital.versyx.versyxdesk`:

- Main app: `digital.versyx.versyxdesk` (`VersyxDesk`)
- Share Extension: `digital.versyx.versyxdesk.share` (`VersyxShareExtension`)

To keep both targets signed cleanly during `xcodebuild archive`, `mobile/ios/project.yml` binds each target to its own build setting (`VERSYX_APP_PROVISIONING_PROFILE` and `VERSYX_SHARE_EXT_PROVISIONING_PROFILE`) instead of accepting a global `PROVISIONING_PROFILE_SPECIFIER` command-line override.

At release time, `ios-testflight`:

1. Creates an isolated temporary Keychain (`$RUNNER_TEMP/versyx-signing.keychain-db`), sets it as the user default Keychain, and imports the `.p12` certificate.
2. Verifies each provisioning profile's `application-identifier` matches `<APPLE_TEAM_ID>.<bundle_id>` exactly, then installs both profiles by UUID.
3. Generates an ephemeral `$RUNNER_TEMP/signing.xcconfig` and populates `$RUNNER_TEMP/ExportOptions.plist` from [mobile/ios/ExportOptions-AppStore.plist](../mobile/ios/ExportOptions-AppStore.plist) with `signingCertificate = Apple Distribution` and both bundle mappings.
4. Archives and exports `VersyxDesk.ipa`, then writes `~/.appstoreconnect/private_keys/AuthKey_<KEY_ID>.p8` (`chmod 600`) and uploads with `xcrun altool --upload-app` when `upload_testflight` is enabled.
5. Removes the temporary Keychain, `.p12`, installed profiles, `.xcconfig`, and `.p8` key unconditionally in `if: always()`.

### Build Numbers, Branches & Store Compliance

- **Unsigned PR CI vs. Manual Release:** Pull requests and `develop` pushes run `mobile-ci.yml` (`ios-ci` on `xcode-27` / iOS 27 SDK) with zero Apple signing secrets. Simulator tests use ad-hoc signing (`CODE_SIGN_IDENTITY="-"`) so Keychain XCTests pass without `-34018`, while arm64 device builds run with `CODE_SIGNING_ALLOWED=NO`. Signed releases run `ios-testflight` on `xcode-27` (iOS 27 SDK).
- **Monotonic Build Numbers:** `mobile-release.yml` sets `CURRENT_PROJECT_VERSION` on both `VersyxDesk` and `VersyxShareExtension` to `base_version_code * 1000 + github.run_number` (where `base_version_code = MAJOR * 10000 + MINOR * 100 + PATCH`, for example `300001`), or uses the optional `build_number_override` input. This prevents TestFlight from rejecting repeat uploads from `develop` or `main`.
- **Triggering Releases:** Run **Mobile Store Release** manually via `workflow_dispatch` on any branch (select `platform: ios`, `upload_testflight: true`), or push a tag matching `Cargo.toml`'s `[workspace.package].version`: `mobile-ios-vX.Y.Z` (iOS only), `mobile-android-vX.Y.Z` (Android only), or `mobile-vX.Y.Z` (both platforms; optional `-dev.N` / `-rc.N` suffixes supported).
- **App Store Metadata Included in Repo:**
  - Bluetooth/Camera/Face ID/Local Network usage strings in [mobile/ios/App/Info.plist](../mobile/ios/App/Info.plist) (foreground audio only; `UIBackgroundModes` omitted to comply with Guideline 2.5.4). `ITSAppUsesNonExemptEncryption` is intentionally omitted because `versyxdesk-mobile-core` statically bundles standard third-party open-source cryptography (`rustls`, `ring`, `quinn`, `russh`, `chacha20poly1305`, `argon2`): publicly available open-source standard crypto is outside U.S. EAR under 15 CFR § 742.15(b)(1), and in App Store Connect select *"Standard encryption algorithms instead of, or in addition to, Apple's OS"* (file the French ANSSI declaration if distributing in France, then optionally add `ITSAppUsesNonExemptEncryption: true` and `ITSEncryptionExportComplianceCode`).
  - Privacy manifests in both [mobile/ios/App/PrivacyInfo.xcprivacy](../mobile/ios/App/PrivacyInfo.xcprivacy) (`CA92.1`, `C617.1`, `3B52.1`, `35F9.1`) and [mobile/ios/ShareExtension/PrivacyInfo.xcprivacy](../mobile/ios/ShareExtension/PrivacyInfo.xcprivacy) (`C617.1`, `3B52.1`) declaring `NSPrivacyTracking: false` and zero collected data types.
  - Bundled `LICENSE`, `NOTICE`, and `THIRD_PARTY_LICENSES_MOBILE.txt` viewable in-app under **About → Licenses**, plus opaque 1024×1024 RGB app icon (`AppIcon-1024.png`, zero alpha channel) in [mobile/ios/App/Resources/Assets.xcassets/AppIcon.appiconset/Contents.json](../mobile/ios/App/Resources/Assets.xcassets/AppIcon.appiconset/Contents.json).

### Automated 12-Locale App Store Screenshots (Zero-Mac Workflow)

Run **Actions → iOS App Store Screenshots → Run workflow** (`.github/workflows/ios-screenshots.yml`) on `xcode-27` to generate sanitized screenshots across all 12 supported locales (`en-GB`/`en-US`, `fr-FR`, `de-DE`, `es-ES`, `it`, `pl`, `pt-BR`, `ru`, `uk`, `ja`, `zh-Hans`, `ko`):

- **How it works:** Builds Debug `VersyxDesk.app` for `iphonesimulator` with simulator-only `XCFramework` (`scripts/build-ios-xcframework.sh --profile debug --sim-only`), boots a 6.9" iPhone Pro Max (and optionally 13" iPad Pro) Simulator with Apple's clean `9:41` status bar, and drives the `#if DEBUG`-only `--versyx-screenshot-mode` showcase ([mobile/ios/App/Debug/ScreenshotShowcaseView.swift](../mobile/ios/App/Debug/ScreenshotShowcaseView.swift) — completely stripped from Release/TestFlight builds) via [scripts/capture-ios-screenshots.py](../scripts/capture-ios-screenshots.py).
- **Monochrome framing & preview gallery:** [scripts/frame-appstore-screenshots.py](../scripts/frame-appstore-screenshots.py) wraps raw PNGs into exact App Store Connect RGB PNGs (`1320×2868` / `2064×2752`) with localized headlines and generates `preview.html`. Download the workflow artifact ZIP and open `preview.html` locally to review both `framed/` and `raw/` sets across every locale.
- **Optional direct App Store Connect upload:** Set `upload_to_app_store_connect: true` (using your existing `APP_STORE_CONNECT_API_*` secrets) or run [scripts/upload-appstore-screenshots.py](../scripts/upload-appstore-screenshots.py) locally to upload and order screenshots directly on the editable App Store version for all matching localizations.

---

## 3. Android Direct APKs & Google Play (`.aab`)

### Required GitHub Secrets

| Secret | Used By | Purpose |
| :--- | :--- | :--- |
| `VERSYX_ANDROID_KEYSTORE_BASE64` | `release.yml`, `mobile-release.yml` | Base64-encoded PKCS#12 or JKS signing keystore |
| `VERSYX_ANDROID_KEYSTORE_PASSWORD` | `release.yml`, `mobile-release.yml` | Keystore password |
| `VERSYX_ANDROID_KEY_ALIAS` | `release.yml`, `mobile-release.yml` | Signing key alias |
| `VERSYX_ANDROID_KEY_PASSWORD` | `release.yml`, `mobile-release.yml` | Signing key password |
| `GOOGLE_PLAY_SERVICE_ACCOUNT_JSON` | `mobile-release.yml` | Raw or Base64-encoded Google Play Developer API service account JSON |

Both workflows decode secrets with `chmod 600` inside `$RUNNER_TEMP` and shred them unconditionally in `if: always()`.

### Signed GitHub Releases APKs (`release.yml`)

When `develop` merges into `main` and the 4 `VERSYX_ANDROID_KEYSTORE_*` secrets are configured, `release.yml` builds Windows x64 EXEs and signed Android APKs in parallel:

- `VersyxDesk-Android-universal.apk`
- `VersyxDesk-Android-arm64-v8a.apk`
- `VersyxDesk-Android-x86_64.apk`

Before attaching APKs to the release, the job verifies every APK with Android Build Tools `apksigner verify --verbose --print-certs` and runs [scripts/verify-android-16kb-alignment.sh](../scripts/verify-android-16kb-alignment.sh). `publish-release` then hashes all Windows EXEs, signed APKs, `LICENSE`, `NOTICE`, `THIRD_PARTY_LICENSES.txt`, and `THIRD_PARTY_LICENSES_MOBILE.txt` into a single `SHA256SUMS.txt` before atomically publishing the GitHub Release. If signing secrets are absent, the Android APK job skips cleanly so desktop releases still succeed.

### Google Play App Bundle (`.aab`) & 16 KB Compliance

Running `mobile-release.yml` (`android-play-store`) builds the Play Store App Bundle with `-PversyxBundle=true` (switching from ABI APK splits to `ndk.abiFilters`), checks 16 KB alignment, verifies the `.aab` signature via `jarsigner -verify` (asserting `jar verified.` and rejecting unsigned archives), uploads both the `.aab` and R8 `mapping.txt` as workflow artifacts, and optionally submits a `draft` release to Google Play (`internal`, `alpha`, or `beta`) when `GOOGLE_PLAY_SERVICE_ACCOUNT_JSON` is configured.

- **Android 15+ 16 KB Page-Size Alignment:** Every Android native build uses NDK `27.2.12479018`, passes `-C link-arg=-Wl,-z,max-page-size=16384` for `aarch64-linux-android` and `x86_64-linux-android`, sets `-DANDROID_SUPPORT_FLEXIBLE_PAGE_SIZES=ON` for Oboe CMake, and ships JNA `5.17.0` (`libjnidispatch.so` 16 KB-aligned). `scripts/verify-android-16kb-alignment.sh` verifies `PT_LOAD` alignment (`>= 0x4000`), presence of `libversyxdesk_mobile_core.so`, `libversyx_oboe.so`, and `libjnidispatch.so`, and 16 KB ZIP payload alignment on APKs.
- **Google Play Data Safety:** Import [mobile/android/store/play-data-safety.csv](../mobile/android/store/play-data-safety.csv) in Play Console (declares zero collected or shared user data, zero Play Services/ML Kit, TLS 1.3 in transit, and hardware-backed local vault storage).

---

## 4. Mobile CI Matrix, Soak Suite & License Audits

Every pull request and push to `develop` runs `.github/workflows/mobile-ci.yml`:

| Job | Runner | What It Verifies |
| :--- | :--- | :--- |
| `mobile-rust-soak` | `windows-latest` | Cross-platform `versyxdesk-core --no-default-features`, `versyxdesk-mobile-core` (default + `--features cli`), unit/integration tests, loopback soak suite (`crates/versyxdesk-mobile-core/tests/soak_tests.rs`), and license audit |
| `ios-ci` | `xcode-27` | Pure-Swift `swift test`, single-language Swift UniFFI bindings (`--swift-only`), static `XCFramework` build (`scripts/build-ios-xcframework.sh`), `xcodegen`, ad-hoc signed Simulator XCTests, unsigned arm64 `iphoneos` build (including Share Extension), and macOS license audit |
| `android-ci` | `ubuntu-latest` | Linux license audit, Kotlin UniFFI bindings (`--kotlin-only`), 16 KB `cargo-ndk` build, Gradle `8.11.1` JVM/Robolectric unit tests, debug APK splits + `androidTest` APK, R8 release `.aab`, and 16 KB ELF alignment verification |
| `android-instrumented` | `ubuntu-latest` | KVM-accelerated Android API 34 (`x86_64`) emulator running `scripts/run-android-instrumented.sh` against the prebuilt APKs to verify native Rust/Oboe JNI loading, Keystore encryption, and Compose UI launch |

### Regenerating Bindings & Auditing Licenses

```powershell
# Generate both Swift and Kotlin UniFFI bindings (or pass -SwiftOnly / -KotlinOnly)
pwsh -File scripts/generate-mobile-bindings.ps1

# Audit desktop EXEs, multi-target mobile Rust SDK (Windows/iOS/Android), Swift, and Android Gradle
pwsh -File scripts/audit-licenses.ps1 -Check
```

On macOS or Linux, run `bash scripts/generate-mobile-bindings.sh [--swift-only|--kotlin-only]` and `pwsh -File scripts/audit-licenses.ps1 -Check`.

- `THIRD_PARTY_LICENSES.txt` covers the Windows desktop binaries (`VersyxDesk.exe`, `VersyxDesk-Host.exe`, `VersyxDesk-Server.exe`).
- `THIRD_PARTY_LICENSES_MOBILE.txt` is the standalone mobile attribution file covering iOS, iPadOS, Android runtime libraries (strictly Apache-2.0 / MIT / BSD; zero Google Play Services or ML Kit), bundled Geist fonts (OFL-1.1), Mozilla UniFFI (MPL-2.0 §3.2/§3.3), and the shared `versyxdesk-mobile-core` Rust crate inventory.
