# Milestone 27 Implementation Plan — Gaming Keymap Editor, Physical Peripherals, Power-User Parity & Mobile AI Co-Pilot

**Roadmap Reference:** [docs/ROADMAP.md](../../ROADMAP.md) — **Section 27: Gaming Keymap Editor, Physical Peripherals, Power-User Parity & Mobile AI Co-Pilot**  
**Target Branch:** `develop` (post-`v0.2.2` Milestone 26 native mobile foundation)  
**Target Scope:** `versyxdesk-core`, `versyxdesk-mobile-core`, `mobile/ios/`, `mobile/android/` (`versyxdesk-host` already implements all required wire opcodes)

---

## 1. Goals & Scope Boundaries

### In Scope
1. **Shared Rust Keymap Schema, Power-User FFI Extensions & Full 12-Locale Mobile Catalog (`versyxdesk-core` & `versyxdesk-mobile-core`):**
   - Introduce [keymap.rs](../../../crates/versyxdesk-mobile-core/src/keymap.rs) defining a pure-Rust portable JSON profile schema (`KEYMAP_SCHEMA_VERSION = 1`, `<= 256 KiB`, `<= 48` controls, `4..=8` radial slices, `<= 6` chord keys, `0xF7FF` XUSB mask, `canonicalize_key_token` validation) with 3 built-in switchable presets (**FPS / Shooter**, **Action / RPG (Controller)**, **3D / CAD / Blender**), `validate_keymap_profile`, `import_keymap_profile_json`, and `export_keymap_profile_json`.
   - Complete `MobileDesktopSession` FFI parity for M27: freehand annotation strokes (`send_annotation_stroke` / `0x39 StrokeSegment`), Remote File Browser mutations & recursive folder walk (`create_remote_dir`, `rename_remote_entry`, `delete_remote_entry`, `walk_remote_folder`), streaming `256 KiB` resumable chunked file transfers up to `2 GiB` (`allocate_transfer_id`, `upload_file_chunked`, `download_file_chunked`, `cancel_file_transfer`, `MobileFileTransferObserver`, SHA-256 verification, `.vxdpart` prefix resume, symlink rejection, zero 2 GiB RAM buffering), and canonical RGBA clipboard image echo-suppression hashing (`hash_clipboard_image_rgba_sha256`).
   - Register **76 focused `mobile.*` `MsgKey` entries** (`2,755 → 2,831` keys) in [keys.rs](../../../crates/versyxdesk-core/src/i18n/keys.rs) and author glossary-compliant native translations across all **12 locales** (`en`, `fr`, `it`, `de`, `pl`, `es`, `pt-BR`, `ru`, `uk`, `ja`, `zh-CN`, `ko`), verified by `validate_locale_quality`, Slavic 4-form plural tests, and placeholder parity tests.
2. **Native iOS & iPadOS (`mobile/ios/`, Swift 5.9, iOS 17+):**
   - Interactive **Virtual Gaming Keymap Editor & Overlay** (WASD / Analog thumbsticks, D-Pad, Circular/Pill key/chord/XInput buttons, 4–8 slice Radial Menus, Touch-Look camera pads) with per-host profiles and JSON import/export; physical **Bluetooth/USB KBM** (`UIKeyboardHIDUsage`, `GCMouse`, `prefersPointerLocked` relative lock), **MFi/Xbox/DualSense controllers** (`GameController` + `CoreHaptics` rumble + keymap fallback), and **Apple Pencil** pressure & tilt (`0x37 PenEvent`).
   - Full **Versyx Native v2 Power-User Parity** touch sheets: Multi-Monitor Switcher & Match Mobile Display (with 15s Keep/Revert banner), bidirectional text + PNG clipboard sync (`UIPasteboard` + SHA-256 echo guard), streaming chunked file transfers (`<= 2 GiB`, Files + `PhotosPicker` + Share Extension / App Group staging + Remote File Browser CRUD), slide-up ConPTY **Remote Shell** drawer (`MobileTerminalEmulator`), Knock countdown HUD, Privacy Curtain toggle, Laser/Draw Annotations + Support Chat, two-step Owner-only Remote Power, and Scoped Token / `ViewOnly` enforcement.
   - Dedicated **AI Co-Pilot Companion** tab (`versyxdesk://companion?...` QR/deep-link, non-sync Keychain isolation, `MobileCompanionClient` live WS + threads/playbooks/runs/Shared Board/Ghost Action Previews/Approve-Deny-TakeOver-StopAll, fail-closed `423 Locked` wipe, `UNUserNotificationCenter` approval & watcher alerts) and full **12-Language Localization** with a monochrome `<Native Name> (<Localized Name>)` picker.
3. **Native Android (`mobile/android/`, Kotlin 2.1, Jetpack Compose, minSdk 26 / targetSdk 35):**
   - Interactive **Virtual Gaming Keymap Editor & Overlay** + SAF JSON import/export; physical **Bluetooth/USB KBM** (`KeyEvent`, `SOURCE_MOUSE`, `View.requestPointerCapture()` → `0x36`), **physical controllers** (`InputDevice` slots `0..=3`, `VibratorManager`/`InputDevice.vibrator` dual-motor rumble, keymap fallback), and **S-Pen / Stylus** pressure & tilt (`0x37 PenEvent`).
   - Full **Versyx Native v2 Power-User Parity** sheets: Multi-Monitor & Dynamic Display Match (15s Keep/Revert banner), bidirectional text + `FileProvider` PNG clipboard sync, streaming chunked transfers (`<= 2 GiB`, SAF picker + `ACTION_SEND`/`ACTION_SEND_MULTIPLE` Share Sheet + Remote File Browser CRUD), slide-up ConPTY **Remote Shell** drawer (`MobileTerminalEmulator`), Knock countdown HUD, Privacy Curtain, Laser/Draw Annotations + Support Chat, two-step Owner-only Remote Power, and Scoped Token / `ViewOnly` enforcement.
   - Dedicated **AI Co-Pilot Companion** root tab (`versyxdesk://companion?...` QR/deep-link, Android Keystore `vault.vxdenc` isolation strictly excluded from `.vxdbackup`, `MobileCompanionClient` live WS + threads/playbooks/runs/Shared Board/Ghost Action Previews/Approve-Deny-TakeOver-StopAll, fail-closed `423 Locked` wipe, `NotificationManagerCompat` approval & watcher channels) and full **12-Language Localization** with a monochrome `<Native Name> (<Localized Name>)` picker.

### Strictly Preserved Boundaries (Unchanged)
- Zero changes to `versyxdesk-host` (already supports every M27 wire opcode & security invariant).
- Zero proprietary Android dependencies (Apache-2.0 / MIT / BSD only; zero Google Play Services / ML Kit).
- Companion Bridge device tokens stay hardware-sealed on device and strictly excluded from `.vxdbackup`.
- All `MobileError` variants keep `detail: String` (never `message`); generated UniFFI bindings remain gitignored and regenerated via `scripts/generate-mobile-bindings.{ps1,sh}`.
- Machine-facing contracts (MCP tools, Native v2 wire enums, REST/config JSON keys, logs) remain strictly canonical English.

---

## 2. Phased Execution Plan

### Phase 1 — `versyxdesk-mobile-core` Keymap/Power-User FFI + 76 Mobile `i18n` Keys Across All 12 Locales
- Archive this plan in [docs/history/plans/](README.md).
- Add 76 `mobile.*` `MsgKey` variants to [keys.rs](../../../crates/versyxdesk-core/src/i18n/keys.rs) and full native translations to all 12 `crates/versyxdesk-core/locales/*.json`.
- Implement [keymap.rs](../../../crates/versyxdesk-mobile-core/src/keymap.rs), `send_annotation_stroke`, Remote File Browser CRUD/`WalkFolder`, streaming `256 KiB` resumable chunked upload/download + cancel, `hash_clipboard_image_rgba_sha256`, and unit/loopback tests.
- Generate fresh Swift & Kotlin bindings for Phase 2 cross-verification; run full workspace Rust + license checks + read-only review loop.

### Phase 2 — Native iOS (`mobile/ios/`) & Native Android (`mobile/android/`) Parallel Implementation
- **Part A (iOS):** Implement Virtual Gaming Keymap Editor/Overlay, physical KBM/Controller/Apple Pencil support, full Native v2 Power-User sheets + Share Extension, AI Co-Pilot Companion tab + local notifications, 12-language `LocalizationStore` + picker, and pure-Swift + Simulator XCTests.
- **Part B (Android):** Implement Virtual Gaming Keymap Editor/Overlay, physical KBM/PointerCapture/Controller/S-Pen support, full Native v2 Power-User sheets + Share Sheet intents, AI Co-Pilot Companion tab + `NotificationManagerCompat`, 12-language `L10n` + picker, and 8 new JUnit/Robolectric Compose test suites.
- Cross-verify every Swift & Kotlin FFI call against regenerated bindings and run dedicated read-only review/fix/re-review loops.

### Phase 3 — Documentation Sync, Holistic Verification & Disk Hygiene
- Synchronize [docs/ROADMAP.md](../../ROADMAP.md), [docs/ARCHITECTURE.md](../../ARCHITECTURE.md), [docs/UI-GUIDE.md](../../UI-GUIDE.md), [AGENTS.md](../../../AGENTS.md), and `.agents/skills/security-audit-versyxdesk/SKILL.md`.
- Clean temp bindings, run all 7 Cargo + license checks (`CARGO_INCREMENTAL=0`), verify hygiene, run `cargo clean --profile dev`, and complete final holistic read-only review.
