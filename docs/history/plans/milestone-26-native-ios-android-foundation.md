# Milestone 26 Implementation Plan — Native iOS & Android Client Foundation, Hardware Media & Ergonomic Input

**Roadmap Reference:** [docs/ROADMAP.md](../../ROADMAP.md) — **Section 26: Native iOS & Android Client Foundation, Hardware Media & Ergonomic Input**  
**Target Branch:** `develop` (post-`v0.2.1` Milestone 25 foundation)  
**Target Scope:** `versyxdesk-core`, `versyxdesk-mobile-core`, `scripts/generate-mobile-bindings.{ps1,sh}`, `mobile/ios/`, `mobile/android/`

---

## 1. Goals & Scope Boundaries

### In Scope
1. **Shared Rust Mobile Foundation Extensions (`versyxdesk-core` & `versyxdesk-mobile-core`):**
   - Extract stateless pure-in-memory `.vxdbackup` encryption (`encrypt_backup_payload_stateless`) in [backup.rs](../../../crates/versyxdesk-core/src/store/backup.rs) shared directly by desktop `export_backup_bytes` so iOS, Android, and Windows `.vxdbackup` archives are 100% Argon2id + XChaCha20-Poly1305 wire-compatible with zero temporary files on mobile.
   - Export full `.vxdbackup` import/export parity (`decrypt_backup_archive`, `create_encrypted_backup_archive`), a pure-Rust Annex-B H.264/HEVC NAL parser & AVCC/HVCC/CSD converter (`parse_annex_b_access_unit`), shared viewport scaling/pinch-zoom/keyboard-safe panning math (`compute_viewport_layout`, `apply_pinch_zoom`, `compute_pinch_zoom_pan`, `viewport_point_to_desktop`, `compute_keyboard_safe_pan`), bounded host reachability probing (`probe_hosts_reachability`), and default/validated Custom Key Deck helpers (`default_mobile_key_deck`, `validate_key_deck_entry`) from [versyxdesk-mobile-core](../../../crates/versyxdesk-mobile-core/src/lib.rs).
   - Provide deterministic UniFFI Swift & Kotlin binding generator scripts (`scripts/generate-mobile-bindings.ps1` and `scripts/generate-mobile-bindings.sh`) and gitignore volatile generated bindings (`mobile/ios/Generated/`, `mobile/android/app/src/main/java/uniffi/`) and prebuilt mobile binary artifacts (`mobile/ios/Frameworks/*.xcframework/`, `mobile/android/app/src/main/jniLibs/`).
2. **Native iOS & iPadOS Client (`mobile/ios/`, Swift 5.9, iOS 17+, Dual SPM + XcodeGen):**
   - Pure-Swift `VersyxDeskLogic` SPM package + `VersyxDeskLogicTests` (`swift test` on macOS CI with zero simulator boot or XCFramework required) paired with `project.yml` XcodeGen iOS app target (`VersyxDesk` + `VersyxDeskTests`).
   - Monochrome Versyx design system (`#060606` stage, `#0E0E0E` surfaces, `#111111` cards, `#222222` hairlines, bundled SIL OFL 1.1 `Geist` + `Geist Mono`), Mission Control (search, tags, reachability dots, 1-click WoL, `NWBrowser` Bonjour + Tailscale `100.64.0.0/10` presets, Native v2/RDP/VNC + SSH jump host with Probe & Pin), Camera QR Scanner (`AVCaptureSession`) + `versyxdesk://pair` deep links (advisory role & expiry warnings), and hardware-backed iOS Keychain (`kSecAttrAccessibleWhenUnlockedThisDeviceOnly`, non-sync) + Face ID / Touch ID Biometric Vault & `.vxdbackup` import/export.
   - Off-main-thread zero-copy `VideoToolbox` H.264/HEVC decode to `IOSurface` NV12 + `Metal` viewport renderer (`CVMetalTextureCache`, BT.709/601 shader, lossless LZ4 dirty-tile overlay compositing, `0x1C` remote cursor), lock-free SPSC `AVAudioEngine` + `AVAudioSourceNode` Opus/PCM playback, `NWPathMonitor` Wi-Fi ↔ cellular handoff, and ergonomic input (switchable Trackpad & 10-finger Direct Touch `0x3F`, Floating Virtual Mouse + right-edge scroll strip, 3-mode Keyboard Bar with European/CJK IME proxy & cursor-safe panning).
3. **Native Android Client (`mobile/android/`, Kotlin 2.1, Jetpack Compose, minSdk 26 / targetSdk 35):**
   - Strictly Apache-2.0 / MIT / BSD dependency graph (zero Google Play Services / ML Kit), NDK 27 (16 KB ELF page-size ready), dual APK (`arm64-v8a`, `x86_64`, universal) + Play Store `.aab` (`-PversyxBundle=true`) Gradle setup, and headless Robolectric + Compose JVM test suites.
   - Monochrome `VersyxTheme` (bundled `Geist` + `Geist Mono`), Mission Control (`NsdManager` + `MulticastLock` + Tailscale presets, reachability dots, WoL, Native v2/RDP/VNC + SSH jump host), CameraX + ZXing QR scanner + `versyxdesk://pair` deep links, `AndroidKeyStore` AES-256-GCM + `BiometricPrompt` Vault (`FLAG_SECURE`, auto-lock RAM wipe, `KeyPermanentlyInvalidatedException` recovery) & SAF `.vxdbackup` import/export.
   - Zero-copy `MediaCodec` H.264/HEVC hardware decode directly to `SurfaceView` + pixel-locked transparent Compose `OverlayCompositor` (LZ4 dirty tiles, `MoveRect`, `0x1C` cursor), native C++ Oboe low-latency SPSC ring-buffer audio engine (with `AudioTrack` fallback & audio focus/becoming-noisy handling), `ConnectivityManager` network handoff, and ergonomic input (Trackpad, 10-finger Direct Touch `0x3F`, Floating Virtual Mouse + scroll strip, 3-mode Keyboard Bar with composition-safe IME diff engine & cursor-safe panning).

### Strictly Preserved Boundaries (Unchanged)
- Keep `crates/versyxdesk-core/src/i18n/keys.rs` and all 12 `locales/*.json` untouched in Milestone 26 (2,755 keys); mobile apps route shared concepts through `i18n_t`/`i18n_t_fmt`/`i18n_t_plural` via a single `L10n` adapter while deferring new mobile-specific catalog keys to Milestone 27 Item 3.
- Keep `versyxdesk-core --no-default-features` and `versyxdesk-mobile-core` strictly pure-Rust (`rustls` over `ring`, zero OpenSSL/CMake/`aws-lc-rs`/Windows APIs).
- Enforce redacted `Debug` / `toString()` on all secret-bearing records, `Zeroizing` passphrases, `1 MiB` SSH PEM ceiling, `16 MiB` `.vxdbackup` ceiling, and strict exclusion of `companion_bridge` and `sandbox-win11` from `.vxdbackup`.
- Keep all M27 seams (Monitor/Display Resize, Clipboard, File Browser, ConPTY Shell, Privacy Curtain, Annotations/Chat, Power, Gaming Keymap/Gamepad/Stylus, AI Co-Pilot Companion tab, 12-locale picker) and M28 CI/signing hooks clean and non-breaking.

---

## 2. Phased Execution Plan

### Phase 1 — `versyxdesk-mobile-core` Foundation Extensions, Plan Archive & UniFFI Binding Scripts
- **Scope:**
  - Archive this plan in [docs/history/plans/](README.md).
  - Extract `encrypt_backup_payload_stateless` in [backup.rs](../../../crates/versyxdesk-core/src/store/backup.rs).
  - Add `.vxdbackup` import/export parity, `video.rs` Annex-B H.264/HEVC parser & AVCC/HVCC/CSD converter, `viewport.rs` scaling/pinch/keyboard-safe panning helpers, `probe_hosts_reachability`, and Key Deck defaults/validation in [versyxdesk-mobile-core](../../../crates/versyxdesk-mobile-core/src/lib.rs).
  - Add comprehensive unit/integration tests in [mobile_core_tests.rs](../../../crates/versyxdesk-mobile-core/tests/mobile_core_tests.rs).
  - Add deterministic `scripts/generate-mobile-bindings.ps1` & `scripts/generate-mobile-bindings.sh` plus `.gitignore` rules.
- **Verification & Review:** Full workspace `cargo check` (including `--no-default-features`), `cargo clippy -D warnings`, `cargo test --locked --workspace`, `scripts/audit-licenses.ps1 -Check`, binding generation smoke test, and read-only review loop.

### Phase 2 — Native iOS (`mobile/ios/`) & Native Android (`mobile/android/`) Parallel Foundation Implementation
- **Part A (iOS — `mobile/ios/`):** Implement dual SPM (`VersyxDeskLogic` + `VersyxDeskLogicTests`) + XcodeGen (`project.yml`, `VersyxDesk`, `VersyxDeskTests`) project, monochrome theme & fonts, Mission Control, QR scanner, Keychain + Biometric Vault, `.vxdbackup`, `VideoToolbox` + `Metal` renderer, `AVAudioEngine` + SPSC ring buffer, `NWPathMonitor`, Trackpad/Direct Touch/Virtual Mouse/3-Mode Keyboard Bar, and XCTest suites.
- **Part B (Android — `mobile/android/`):** Implement Gradle + NDK/Oboe project, monochrome Compose theme & fonts, Mission Control, CameraX + ZXing QR scanner, `AndroidKeyStore` + `BiometricPrompt` Vault, SAF `.vxdbackup`, `MediaCodec` `SurfaceView` + `OverlayCompositor`, Oboe C++ JNI engine + `AudioTrack` fallback, `ConnectivityManager` monitor, Trackpad/Direct Touch/Virtual Mouse/3-Mode Keyboard Bar, and 10 JVM/Robolectric/Compose test suites.
- **Verification & Review:** Cross-check every live Swift/Kotlin FFI call against real `uniffi-bindgen` generated output, run security/architecture/correctness read-only review loops across both `mobile/ios/` and `mobile/android/`.

### Phase 3 — Documentation Sync, Holistic Verification & Disk Hygiene
- **Scope:** Synchronize [docs/ROADMAP.md](../../ROADMAP.md), [docs/ARCHITECTURE.md](../../ARCHITECTURE.md), [AGENTS.md](../../../AGENTS.md), and mobile `README.md` guides; re-run full workspace Cargo + license + binding checks; clean temporary artifacts and `cargo clean --profile dev`; final holistic read-only review before commit.
