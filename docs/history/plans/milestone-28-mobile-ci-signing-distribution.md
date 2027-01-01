# Milestone 28 Implementation Plan — Mobile Store Packaging, Signing, CI Pipelines & Distribution

**Roadmap Reference:** [docs/ROADMAP.md](../../ROADMAP.md) — **Section 28: Mobile Store Packaging, Signing, CI Pipelines & Distribution**  
**Target Branch:** `develop` (post-`v0.2.3` Milestone 27 mobile gaming keymap, peripherals, power-user parity & AI Co-Pilot Companion)  
**Target Scope:** `crates/versyxdesk-mobile-core/tests/`, `scripts/`, `.github/workflows/`, `mobile/ios/`, `mobile/android/`, `THIRD_PARTY_LICENSES_MOBILE.txt`, `README.md`, `AGENTS.md`, `docs/`, `.agents/project-skills/`

---

## 1. Goals & Scope Boundaries

### In Scope
1. **Loopback Soak Suite & Cross-Platform Extended License Audit (Phase 1):**
   - Add [soak_tests.rs](../../../crates/versyxdesk-mobile-core/tests/soak_tests.rs) verifying:
     - `MobileTransportMode::Auto` Happy-Eyeballs QUIC→TCP TLS 1.3 automatic failover, healthy QUIC Media lane + Opus datagram delivery, and fail-closed non-downgrade on TLS certificate pin mismatch.
     - Hardware video decode recovery escalation (`report_video_decode_error`: 4× IDR keyframe requests, 5th step-down `HEVC → H.264 → Tiles` with `report_video_decode_ok` reset and live LZ4 `on_rgba_frame` compositing verification).
     - Multi-cycle high-frequency media soak (600 raw Annex-B video frames, 180 lossless LZ4 tile overlays, 90 cursor updates, 180 Opus packets + interleaved relative-mouse/touch/gamepad inputs across 3 connect/disconnect cycles) proving `Weak::strong_count == 0` for both `MobileDesktopSession` and observer with bounded memory.
     - Auto-reconnect network handoff wakeup (`set_network_changed()` cutting through backoff in `< 2 s`) and clean teardown.
   - Extend [audit-licenses.ps1](../../../scripts/audit-licenses.ps1) to run cross-platform (`windows-latest`, `ubuntu-latest`, `macos-latest`), audit `versyxdesk-mobile-core` across all 3 target triples (`x86_64-pc-windows-msvc`, `aarch64-apple-ios`, `aarch64-linux-android`), statically audit Swift (`mobile/ios/Package.swift`, `mobile/ios/project.yml`, `OFL.txt`, `PrivacyInfo.xcprivacy`) and Gradle (`mobile/android/gradle/libs.versions.toml`, `app/build.gradle.kts`, `settings.gradle.kts`, `OFL.txt`) dependency graphs against an explicit Apache-2.0/MIT/BSD allowlist + deny-list (`com.google.mlkit`, `com.google.android.gms`, `com.google.firebase`), and generate/verify [THIRD_PARTY_LICENSES_MOBILE.txt](../../../THIRD_PARTY_LICENSES_MOBILE.txt) while preserving exact desktop [THIRD_PARTY_LICENSES.txt](../../../THIRD_PARTY_LICENSES.txt) parity.
   - Add `--swift-only` / `--kotlin-only` (`-SwiftOnly` / `-KotlinOnly`) flags to [generate-mobile-bindings.sh](../../../scripts/generate-mobile-bindings.sh) and [generate-mobile-bindings.ps1](../../../scripts/generate-mobile-bindings.ps1).
2. **Automated Mobile CI, Signing & Store Packaging (Phase 2 — iOS & Android in Parallel):**
   - **iOS & TestFlight (`mobile/ios/`, `scripts/build-ios-xcframework.sh`, `.github/workflows/{mobile-ci.yml,mobile-release.yml}`):**
     - Fix Xcode 16 / `macos-latest` pre-flight issues (`VersyxDeskTests` UniFFI & `VersyxAtomics` modulemap/header flags, direct `VersyxAtomics` + `SystemConfiguration`/`CoreFoundation` linkage, `parallelizable: false`, ad-hoc simulator signing preserving Keychain entitlements, `@MainActor` `MetalViewportRenderer`).
     - Complete App Store metadata: `NSBluetoothAlwaysUsageDescription` & `ITSAppUsesNonExemptEncryption: false` in `App/Info.plist`, `ShareExtension/PrivacyInfo.xcprivacy`, opaque 1024×1024 `AppIcon-1024.png`, `ExportOptions-AppStore.plist`, and updated `mobile/ios/README.md`.
     - Add deterministic `scripts/build-ios-xcframework.sh`, `ios-ci` job on `macos-latest` (`swift test`, XCFramework build, `xcodegen`, dynamic Simulator `xcodebuild test`, unsigned `iphoneos` device-slice compile check), and secret-gated `ios-testflight` archive/export/TestFlight upload job in `mobile-release.yml`.
   - **Android, Google Play `.aab` & Signed GitHub Releases APKs (`mobile/android/`, `scripts/verify-android-16kb-alignment.sh`, `.github/workflows/{mobile-ci.yml,mobile-release.yml,release.yml}`):**
     - Fix `CompanionViewModelTest.kt` `PassthroughTestCrypto` override signature, wrap `signingConfigs.create("release")` safely for unsigned CI builds, add JNA R8 fullMode rules in `proguard-rules.pro`, add `androidx-test-runner` & `androidx-test-rules`, and export 16 KB ELF page-size `RUSTFLAGS` (`-Wl,-z,max-page-size=16384`) verified by `scripts/verify-android-16kb-alignment.sh`.
     - Add `VersyxDeskInstrumentedTest.kt` + KVM-accelerated `android-instrumented` emulator job, `mobile/android/store/play-data-safety.csv`, and `mobile/android/README.md`.
     - Update `.github/workflows/release.yml` to build Windows x64 EXEs and signed universal/ABI-split Android APKs (`VersyxDesk-Android-{universal,arm64-v8a,x86_64}.apk`, gracefully skipped when keystore secrets are absent) hashed together into `SHA256SUMS.txt`, and add secret-gated `android-play-store` `.aab` upload job to `.github/workflows/mobile-release.yml`.
3. **Synchronized Documentation, `.agents/project-skills/` Overlays & Live CI Validation (Phase 3):**
   - Update `README.md`, `AGENTS.md`, `docs/ARCHITECTURE.md`, `docs/NATIVE-PROTOCOL.md`, `docs/ROADMAP.md`, create `docs/MOBILE-RELEASE.md`, and update `.agents/project-skills/{config,plan,review,release}.md`.
   - Validate live GitHub Actions runs (`ci.yml` + `mobile-ci.yml`) on `develop` prior to Milestone 28 sign-off.

### Strictly Preserved Boundaries (Unchanged)
- Zero changes to `versyxdesk-app` or `versyxdesk-host` runtime code.
- Desktop `THIRD_PARTY_LICENSES.txt` remains exact 1:1 with Windows EXEs; generated UniFFI bindings (`mobile/ios/Generated/`, `mobile/android/app/src/main/java/uniffi/`) and prebuilt mobile libraries (`mobile/ios/Frameworks/*.xcframework/`, `mobile/android/app/src/main/jniLibs/`) remain strictly gitignored.
- Signing/store jobs fail-safe cleanly when signing secrets are absent so forks and unconfigured repositories never break desktop releases or PR CI.
- Zero proprietary Android dependencies (Apache-2.0 / MIT / BSD runtime graph only; zero Google Play Services / ML Kit).

---

## 2. Phased Execution Plan

### Phase 1 — Soak Suite, Extended Cross-Platform License Audit, Binding Flags & Plan Archive
- Archive this plan in [docs/history/plans/](README.md).
- Implement [soak_tests.rs](../../../crates/versyxdesk-mobile-core/tests/soak_tests.rs).
- Add single-language flags to [generate-mobile-bindings.sh](../../../scripts/generate-mobile-bindings.sh) and [generate-mobile-bindings.ps1](../../../scripts/generate-mobile-bindings.ps1).
- Extend [audit-licenses.ps1](../../../scripts/audit-licenses.ps1) and generate [THIRD_PARTY_LICENSES_MOBILE.txt](../../../THIRD_PARTY_LICENSES_MOBILE.txt).
- Run all 8 verification gates (`CARGO_INCREMENTAL=0`), reclaim debug build space (`cargo clean --profile dev`), and complete read-only review/fix/re-review.

### Phase 2 — iOS & Android CI, Store Packaging, Signing & Release Workflows
- **Part B (iOS):** `project.yml`, `Info.plist`, `ShareExtension/PrivacyInfo.xcprivacy`, `AppIcon-1024.png`, `MetalViewportRenderer.swift`, `ExportOptions-AppStore.plist`, `scripts/build-ios-xcframework.sh`, `mobile/ios/README.md`, and iOS CI/release jobs.
- **Part C (Android):** `CompanionViewModelTest.kt`, `app/build.gradle.kts`, `libs.versions.toml`, `proguard-rules.pro`, `VersyxDeskInstrumentedTest.kt`, `mobile/android/store/play-data-safety.csv`, `mobile/android/README.md`, `scripts/verify-android-16kb-alignment.sh`, and Android CI/release/APK jobs in `mobile-ci.yml`, `mobile-release.yml`, and `release.yml`.
- Verify `audit-licenses.ps1 -Check` passes against updated Swift & Gradle graphs and complete read-only review/fix/re-review.

### Phase 3 — Documentation, `.agents/project-skills/` Overlays & Final Verification
- Create `docs/MOBILE-RELEASE.md` and update `README.md`, `AGENTS.md`, `docs/ARCHITECTURE.md`, `docs/NATIVE-PROTOCOL.md`, `docs/ROADMAP.md`, and `.agents/project-skills/{config,plan,review,release}.md`.
- Run final holistic review, commit on `develop`, and verify live `ci.yml` + `mobile-ci.yml` runs on GitHub Actions.
