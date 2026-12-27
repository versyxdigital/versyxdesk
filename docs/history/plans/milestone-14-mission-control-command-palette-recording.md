# Milestone 14 Implementation Plan — Mission Control Scale, Command Palette & Live Recording (`v0.1.27`)

## Goal Description

Implement all four pillars of **Milestone 14** from [docs/ROADMAP.md](../../../docs/ROADMAP.md) across `versyxdesk-core`, `versyxdesk-host`, and `versyxdesk-app` with **zero new external Cargo dependencies**, strict adherence to VersyxDesk's GPUI, VRAM, threading, and security invariants, and phased fresh-subagent PR reviews (`/review-versyxdesk-pr`) until every finding (blockers, warnings, suggestions, and nits) is verified resolved.

### Execution Architecture & Phase Ordering

Ordering the four pillars so foundational data models and live session capabilities land before the global `Ctrl+K` Command Palette lets the Command Palette immediately wire into Custom Key Deck shortcuts, Live Recording, and Attended Support Tools without retroactive rewrites:

```mermaid
flowchart LR
    P1["Phase 1\nCustomizable Key Deck"] --> R1["Review Loop 1"]
    R1 --> P2["Phase 2\nZero-Re-Encode MP4/MKV Recording"]
    P2 --> R2["Review Loop 2"]
    R2 --> P3["Phase 3\nAttended Support Tools\n(Laser, Draw, Chat)"]
    P3 --> R3["Review Loop 3"]
    R3 --> P4["Phase 4\nMission Control Scale,\nCtrl+K Palette & Docs"]
    P4 --> R4["Review Loop 4"]
    R4 --> RF["Full-Milestone Final Review"]
    RF --> REL["Release v0.1.27\n(PR develop -> main -> CI)"]
    REL --> SITE["versyx.digital Site Sync"]
```

---

## Phase 1: Customizable Windows Key Deck

Allow operators to add, edit, reorder, delete, reset, and persist custom shortcut buttons (`Win+V`, `Ctrl+Shift+P`, app chords) globally or per saved host inside the Controls sidebar Key Deck, backed by atomic config persistence, `.vxdbackup` support, and human-only REST endpoints.

### Core (`crates/versyxdesk-core`)
- #### [MODIFY] [types.rs](../../../crates/versyxdesk-core/src/types.rs)
  - Add `KeyDeckEntry { id: String, label: String, keys: Vec<String>, description: Option<String> }`.
  - Add `key_deck: Option<Vec<KeyDeckEntry>>` to `AppConfig`, `HostConfig`, and `HostPublicConfig`, and resolved `key_deck: Vec<KeyDeckEntry>` to `SanitizedConfig`.
- #### [MODIFY] [keysyms.rs](../../../crates/versyxdesk-core/src/desktop/keysyms.rs)
  - Add `MAX_KEY_DECK_ENTRIES = 32`, `default_global_key_deck()`, `parse_key_deck_chord(&str) -> Result<Vec<String>, String>`, `format_key_deck_combo(&[String]) -> String`, and `sanitize_key_deck_entries(...)` (validates `1..=6` resolvable keysyms, strips control/BiDi chars, enforces unique IDs and length caps).
- #### [MODIFY] [config.rs](../../../crates/versyxdesk-core/src/store/config.rs)
  - Add `get_global_key_deck`, `set_global_key_deck`, `reset_global_key_deck`, `get_host_key_deck`, and `set_host_key_deck` with atomic persistence; sanitize loaded entries cleanly on startup.
- #### [MODIFY] [backup.rs](../../../crates/versyxdesk-core/src/store/backup.rs)
  - Include global `key_deck` in `BackupPayloadV1` under `include_preferences` and preserve/sanitize host-scoped `key_deck` during `.vxdbackup` export and `Merge`/`Replace` import.
- #### [MODIFY] [mod.rs](../../../crates/versyxdesk-core/src/server/mod.rs) & [hosts.rs](../../../crates/versyxdesk-core/src/server/hosts.rs)
  - Add Vault-gated, human-only REST routes: `GET/PUT /api/key-deck` and `GET/PUT /api/hosts/{id}/key-deck` (strictly excluded from MCP).

### Desktop Client (`crates/versyxdesk-app`)
- #### [MODIFY] [state.rs](../../../crates/versyxdesk-app/src/state.rs)
  - Add Key Deck editor UI state (`KeyDeckScope`, `key_deck_edit_open`, `key_deck_editing_id`, `InputState`s for label/chord/description), effective deck resolver (`effective_key_deck_entries` combining active host + global), and CRUD/reorder/reset actions (`save_key_deck_entry`, `move_key_deck_entry`, `delete_key_deck_entry`, `reset_global_key_deck`).
- #### [MODIFY] [controls_tab.rs](../../../crates/versyxdesk-app/src/sidebar/controls_tab.rs)
  - Upgrade the **Windows Key Deck** card with scope switcher (`All` / `Host` / `Global`), `Edit` toggle, inline Add/Edit chord form with live chord parser preview + quick presets (`Win+V`, `Ctrl+Shift+P`, `Win+Shift+S`), up/down reorder buttons, delete button, and `Reset Defaults` for global scope.

---

## Phase 2: Zero-Re-Encode Session Video Recording (MP4 / MKV)

Add 1-click **Record Session** capture that directly muxes incoming H.264 / HEVC Annex-B frames (`0x44 VideoFrame`) and Opus audio (`0x15 AudioFrame`) into local `.mp4` or `.mkv` files in pure Rust at near-zero CPU and O(1) streaming RAM.

### Core (`crates/versyxdesk-core`)
- #### [NEW] [session_recorder.rs](../../../crates/versyxdesk-core/src/desktop/session_recorder.rs)
  - Pure-Rust Annex-B NAL parser supporting H.264 (`SPS`/`PPS` -> `avcC`, 4-byte AVCC sample framing) and HEVC (`VPS`/`SPS`/`PPS` RBSP parsing with emulation-prevention unescaping -> `hvcC`, 4-byte HVCC sample framing).
  - Pure-Rust Opus header builders (`OpusHead` 19 B for Matroska, `dOps` 11 B for ISO BMFF MP4).
  - **Streaming Matroska (`.mkv`) muxer:** EBML header, `Segment`, `Info`, `Tracks` (video + optional Opus audio), keyframe-aligned `Cluster` + `SimpleBlock` streaming, and `Cues` index + duration patching on finalize.
  - **Streaming ISO BMFF (`.mp4`) muxer:** `ftyp`, 64-bit extended `mdat` streaming writer, compact per-sample index (`offset`, `size`, `pts_ms`, `keyframe`), and finalized `moov` (`mvhd`, video `trak` with `avc1`/`hvc1` + `avcC`/`hvcC` + `co64`, optional Opus `trak` with `Opus` + `dOps` + `co64`) supporting variable framerate timestamps and >4 GiB recordings.
  - Dedicated background writer OS thread / `spawn_blocking` consumer draining a bounded `mpsc` channel (`256` packets), automatic safe finalization on `Drop`, resolution/codec-change clean finalization, and collision-safe `%USERPROFILE%\Videos\VersyxDesk` output path validation (checking `validate_dir_chain_no_disallowed_reparse`).
- #### [MODIFY] [direct_native.rs](../../../crates/versyxdesk-core/src/desktop/direct_native.rs) & [session_manager.rs](../../../crates/versyxdesk-core/src/desktop/session_manager.rs)
  - Add lock-minimal, connection-scoped `RecordingTapSlot` (zero allocation/cloning when idle).
  - Tap primary-monitor `NativeMessage::VideoFrame` before decode and `NativeMessage::AudioFrame` alongside `AudioSinkSlot`.
  - Add `start_video_recording`, `stop_video_recording`, `video_recording_status` on `DesktopSession`; automatically send `RequestKeyframe` (and switch from `Tiles` to `Auto` video mode if needed) when recording starts; finalize cleanly on disconnect/dispose.
- #### [MODIFY] [types.rs](../../../crates/versyxdesk-core/src/types.rs) & [sessions.rs](../../../crates/versyxdesk-core/src/server/sessions.rs)
  - Add `SessionRecordingFormat` (`Mp4` | `Mkv`), `SessionRecordingOptions`, `SessionRecordingStatus`, and `SessionStreamEvent::RecordingStatus`.
  - Add human-only REST routes: `GET /api/sessions/{id}/recording`, `POST /api/sessions/{id}/recording/start`, `POST /api/sessions/{id}/recording/stop` (strictly excluded from MCP).

### Desktop Client (`crates/versyxdesk-app`)
- #### [MODIFY] [state.rs](../../../crates/versyxdesk-app/src/state.rs), [topbar.rs](../../../crates/versyxdesk-app/src/topbar.rs), & [controls_tab.rs](../../../crates/versyxdesk-app/src/sidebar/controls_tab.rs)
  - Add TopBar 1-click **Record** toggle pill with live red indicator & elapsed timer (`REC 01:24`) and Session Tab recording badge.
  - Add **Session Video Recording** card in Controls sidebar (`MP4` / `MKV` selector, `Include Opus audio` checkbox, live frame/size/codec/dropped counter, and post-save **Open Folder** action).

---

## Phase 3: Attended Support Tools (Laser Pointer, Annotations & Host ↔ Client Chat)

Build on Attended Knock-to-Connect with click-through fading on-screen laser pointer and freehand annotations on the remote monitor plus a live Host Card ↔ Client text chat channel, working seamlessly in both Standalone and `SYSTEM` Windows Service modes.

### Core Protocol & Session (`crates/versyxdesk-core`)
- #### [MODIFY] [native_proto.rs](../../../crates/versyxdesk-core/src/desktop/native_proto.rs)
  - Add wire message tags:
    - `0x39 AnnotationEvent` (Client → Host, JSON ≤ `4 KiB`): `LaserMove`, `LaserOff`, `StrokePoints`, `ClearAll`
    - `0x3A SupportChatMessage` (Client → Host, JSON ≤ `4 KiB`): sanitized text `<= 1000` chars
    - `0x47 AnnotationStatus` (Host → Client, JSON ≤ `512 B`): `allowed`, `active`, `capturedInVideo`, optional `message`/`error`
    - `0x48 SupportChatEvent` (Host → Client, JSON ≤ `4 KiB`): `id`, `sender` (`host` | `client` | `system`), `senderName`, `text`, `timestampMs`, optional `clientMsgId`
  - Extend `ClientAuthPayload` (`attendedSupportCapable`) and post-auth `AuthResultPayload` (`annotationsSupported`, `annotationsAllowed`, `supportChatSupported`, `supportChatAllowed`).
- #### [MODIFY] [direct_native.rs](../../../crates/versyxdesk-core/src/desktop/direct_native.rs), [session_manager.rs](../../../crates/versyxdesk-core/src/desktop/session_manager.rs), [types.rs](../../../crates/versyxdesk-core/src/types.rs), & [sessions.rs](../../../crates/versyxdesk-core/src/server/sessions.rs)
  - Wire outbound `send_annotation` / `send_support_chat` and inbound `AnnotationStatus` / `SupportChatEvent` into `DesktopSession` with bounded per-session chat history (cap 100), unread tracking, and human-only REST routes (`GET/POST /api/sessions/{id}/chat`, strictly excluded from MCP).

### Windows Host Agent (`crates/versyxdesk-host`)
- #### [NEW] [annotations.rs](../../../crates/versyxdesk-host/src/annotations.rs)
  - Pure-Rust `AnnotationState` (laser fade timer, bounded stroke ring `<= 64`, per-stroke alpha decay, anti-aliased premultiplied BGRA software rasterizer for smooth glowing laser dots and rounded-cap strokes).
  - Win32 click-through topmost per-pixel alpha layered overlay (`WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE`, `UpdateLayeredWindow`, best-effort `WDA_EXCLUDEFROMCAPTURE` so DXGI streams stay bandwidth-clean and zero double-vision occurs).
  - `0.0%` idle CPU when no laser/strokes exist; auto-clears on `Winlogon` Secure Desktop, client disconnect, policy toggle off, or `Drop`.
- #### [MODIFY] [main.rs](../../../crates/versyxdesk-host/src/main.rs), [ipc.rs](../../../crates/versyxdesk-host/src/ipc.rs), & [ui.rs](../../../crates/versyxdesk-host/src/ui.rs)
  - Add `allow_attended_support` live/persisted toggle (CLI `--allow-attended-support` / `--no-attended-support`, default `true`, blocked for `TokenRole::AiAgent`), bounded ephemeral host chat ring (100 entries, never persisted to disk), and chat rate-limiting (`20 msgs / 10s`).
  - Extend Named Pipe IPC (`PermissionKind::AttendedSupport`, `SendSupportChat`, `ClearAnnotations`, `ClearSupportChat`, `HostSnapshot` fields).
  - Update Host Card (`408 × 712`) tab bar to `Overview | Chat | Access | Activity` with live unread badge on `Chat`, inline chat composer/feed, Overview **"Annotations active · Clear"** banner, and Settings popover toggle.

### Desktop Client (`crates/versyxdesk-app`)
- #### [MODIFY] [state.rs](../../../crates/versyxdesk-app/src/state.rs), [topbar.rs](../../../crates/versyxdesk-app/src/topbar.rs), & [viewport.rs](../../../crates/versyxdesk-app/src/viewport.rs)
  - Add TopBar **Annotate / Laser** and **Support Chat** (with unread badge) controls.
  - Add floating viewport Annotation toolbar (`Laser` / `Draw` / 4 color swatches / `Clear` / `Done`) that intercepts pointer input over the canvas without injecting remote clicks, plus crisp 0 ms local fading vector laser & stroke rendering when `!annotations_captured_in_video`.
  - Add occluded bottom-right **Host Support Chat** floating panel on the viewport with live history, unread clearing, `Enter` submit, and `Esc` dismissal.

---

## Phase 4: Mission Control Scale, Global `Ctrl+K` Command Palette & Docs

Surface `HostConfig.tags` as filterable groups and instant search in Mission Control with optional online/sleeping reachability dots + 1-click Wake-on-LAN, add the global `Ctrl+K` Command Palette spanning all workbench actions, and update all documentation.

### Core (`crates/versyxdesk-core`)
- #### [NEW] [reachability.rs](../../../crates/versyxdesk-core/src/desktop/reachability.rs)
  - Lightweight async TCP reachability prober (`900 ms` timeout, bounded semaphore `<= 8`, routes SSH-tunneled hosts to their jump host, treats Sandbox as always `Online`, classifies timed-out WoL-capable hosts as `Sleeping` vs `Offline`).
- #### [MODIFY] [types.rs](../../../crates/versyxdesk-core/src/types.rs), [config.rs](../../../crates/versyxdesk-core/src/store/config.rs), & [hosts.rs](../../../crates/versyxdesk-core/src/server/hosts.rs)
  - Add `HostReachabilityState`, `HostReachabilityInfo`, `UiPreferences.probe_host_reachability` (default `true`), `UiPreferences.mission_control_group_by_tag` (default `false`), tag sanitization (`sanitize_host_tags`), and `POST /api/hosts/reachability` (human-only, Vault-gated).

### Desktop Client (`crates/versyxdesk-app`)
- #### [NEW] [command_palette.rs](../../../crates/versyxdesk-app/src/command_palette.rs)
  - Pure-Rust fuzzy matcher (`score_command_match`) and dynamic action builder aggregating: Open Sessions, Saved Targets (+ WoL Wake), Playbooks, Custom Key Deck chords, Live Session Controls (Record, Laser/Draw, Chat, Curtain, Grid, Grab, Relative Mouse, Scale, Control Mode, Fullscreen, Audio), and Workbench navigation.
  - Keyboard-first `.occlude()` modal overlay (`Ctrl+K`, `Up`/`Down`, `Enter`, `Esc`, auto-scroll `ScrollHandle`, focus restoration).
- #### [MODIFY] [host_modal.rs](../../../crates/versyxdesk-app/src/host_modal.rs), [launcher.rs](../../../crates/versyxdesk-app/src/launcher.rs), [topbar.rs](../../../crates/versyxdesk-app/src/topbar.rs), [state.rs](../../../crates/versyxdesk-app/src/state.rs), & [main.rs](../../../crates/versyxdesk-app/src/main.rs)
  - Add comma-separated **Tags** field to Host Modal.
  - Upgrade Mission Control with instant search bar, clickable tag filter pills, `Group by tag` view toggle, optional reachability toggle + manual refresh, live online/sleeping/offline status dots on host cards (highlighting 1-click `Wake` on sleeping hosts), and `Ctrl+K` button.
  - Wire global `Ctrl+K` in `intercept_keystrokes` (strictly scoped to main window, suppressed during Vault Lock and Keyboard Grab) and mount `command_palette::render_command_palette` in `main.rs`.

### Documentation Updates
- #### [MODIFY] [docs/ROADMAP.md](../../../docs/ROADMAP.md), [docs/NATIVE-PROTOCOL.md](../../../docs/NATIVE-PROTOCOL.md), [docs/AGENT-API.md](../../../docs/AGENT-API.md), [docs/UI-GUIDE.md](../../../docs/UI-GUIDE.md), [AGENTS.md](../../../AGENTS.md), & [README.md](../../../README.md)

---

## Verification Plan

### Automated Tests (Every Phase & Final Release)
```powershell
cargo check --locked --workspace
cargo test --locked --workspace
cargo clippy --locked --workspace --all-targets -- -D warnings
```
New unit & integration test coverage across phases:
- **Phase 1:** Key Deck chord parser/formatter, sanitization bounds, global/host persistence, `.vxdbackup` round-trip, REST endpoints, Vault lock gate.
- **Phase 2:** Annex-B H.264 `avcC` & HEVC `hvcC` RBSP parsing, Opus `OpusHead`/`dOps`, full MP4 (`ftyp`/`mdat`/`moov`/`co64`) and MKV (EBML/`Segment`/`Tracks`/`Cluster`/`Cues`) structural container validation, resolution-change finalization, REST endpoints.
- **Phase 3:** Native v2 wire round-trip & bounds tests (`0x39`, `0x3A`, `0x47`, `0x48`), host `AnnotationState` fade/rasterizer tests, chat ring/rate-limit tests, Named Pipe IPC round-trip tests, `AiAgent` token restriction checks.
- **Phase 4:** Tag normalization, TCP reachability classifier (`Online`/`Sleeping`/`Offline`/Sandbox/SSH jump), Command Palette fuzzy scoring & filtering tests.

### Review & Release Pipeline
1. After each phase: fresh subagent runs `/review-versyxdesk-pr`; fix all Blockers, Warnings, Suggestions, and Nits; re-review until clean.
2. After Phase 4: fresh subagent performs a full-milestone review (`main...HEAD`); fix all findings and verify clean.
3. Execute `/release-versyxdesk` (bump to `0.1.27`, refresh `Cargo.lock`, run full checks + release builds, push `develop`, open PR `develop -> main`, watch CI & code scanning until green, merge to `main`, watch Release workflow until published).
4. Execute `/versyxdesk-site-sync` in the `versyx.digital` repository, verify checks/build, and push to publish.
