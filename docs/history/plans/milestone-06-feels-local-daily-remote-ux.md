# Milestone #6 Plan (`v0.1.14` Target): "Feels Local" Daily Remote UX

This plan covers Milestone #6 from [docs/ROADMAP.md](../../../docs/ROADMAP.md), split into **four self-contained phases** on `develop`. Every phase ends with an independent read-only `review-versyxdesk-pr` subagent audit — and **all blockers, warnings, suggestions, and nits are resolved and re-verified before moving to the next phase**.

> [!NOTE]
> `[workspace.package].version` in `Cargo.toml` stays `0.1.13` and `docs/ROADMAP.md` marks Milestone #6 items `[~]` *(In Progress)* until you invoke `/release-versyxdesk`.
> Zero new crates are added to `Cargo.lock` — all Win32 cursor, `WH_KEYBOARD_LL`, and `raw-window-handle` bindings are already locked in the workspace.

---

## Architecture & Design Decisions

### 1. Native Remote Cursor Shape Sync (`versyxdesk-core` + `versyxdesk-host` + `versyxdesk-app`)
- **Backward-compatible wire negotiation (`NATIVE_PROTOCOL_VERSION = 2`):**
  - `ClientAuthPayload.cursor_shape_capable: bool` (`#[serde(default)]`) ↔ `AuthResultPayload.cursor_shape_supported: bool`.
  - Legacy `<= v0.1.13` hosts/clients keep current behavior seamlessly; hosts never emit unknown tags to legacy clients.
- **Compact `0x1C CursorShapeUpdate` wire packet (`native_proto.rs`):**
  - Carries `shape_id: u64` (dedupe revision hash), `visible: bool`, `standard: StandardCursorKind` (`u8`: `Arrow`, `IBeam`, `PointingHand`, `Crosshair`, `ResizeWe`, `ResizeNs`, `ResizeNwse`, `ResizeNesw`, `ResizeAll`, `NotAllowed`, `Wait`, `AppStarting`, `Help`, `UpArrow`, `Hidden`, `Custom`), plus an **optional** bounded LZ4-compressed RGBA bitmap (`width <= 128`, `height <= 128`, `hotspot_x < width`, `hotspot_y < height`, hard wire cap `128 KiB`).
  - **O(1) zero-bitmap fast path for common cursors:** Host checks `GetCursorInfo().hCursor` against cached system `LoadImageW(IDC_*)` handles. Standard cursors GPUI maps natively on Windows (`Arrow`, `IBeam`, `PointingHand`, `Crosshair`, `ResizeWe`, `ResizeNs`, `NotAllowed`) transmit in ~18 bytes with **zero pixel payload**.
  - **DXGI + GDI full coverage (`capture.rs`):**
    - `DxgiCapturer` inspects `frame_info.PointerShapeBufferSize` and `frame_info.LastMouseUpdateTime` *before* skipping pixel-unchanged frames, calls `GetFramePointerShape`, and converts `MONOCHROME` (AND/XOR mask with crisp contrast outline on XOR-invert pixels), `COLOR` (BGRA→RGBA), and `MASKED_COLOR` into bounded RGBA (`<= 128×128`).
    - `GdiCapturer` extracts cursor changes via `GetCursorInfo` + `GetIconInfo` / `GetDIBits` only when `HCURSOR` changes.
    - Deduplicates by hash (`shape_id`) so static cursors emit 0 bytes; suppresses updates while host `pause_screen` is active.
- **Hybrid zero-latency client rendering (`viewport.rs` + isolated `RemoteCursorView` entity):**
  - **Native 7 OS cursors:** Applied directly via GPUI `CursorStyle::...` → real Windows hardware cursor at monitor refresh rate (zero lag, zero double cursor).
  - **Hidden remote cursor (`visible == false`):** Applies `CursorStyle::None` while hovering the remote canvas (restores normal cursor immediately outside the canvas or in Draw Mode / modals / Watch mode).
  - **Extended & custom cursors (`NWSE`, `NESW`, `SizeAll`, `Wait`, app/IDE/CAD custom cursors):** Applies `CursorStyle::None` on the canvas and paints the remote cursor `RenderImage` at the **client's own live local pointer position (`mouse_pos - scaled_hotspot`)** inside an isolated `RemoteCursorView` entity — zero network round-trip cursor lag, zero Workbench/TopBar/Sidebar repaints, and strict `window.drop_image(prev)` VRAM hygiene!
  - User-toggleable in Display popover (`UiPreferences.remote_cursor_sync`, default `true`).

### 2. "Grab All Keys" Fullscreen Mode & Auto-Hiding Floating Pill (`versyxdesk-core` + `versyxdesk-app`)
- **Non-blocking Win32 `WH_KEYBOARD_LL` engine (`crates/versyxdesk-app/src/keyboard_grab.rs`):**
  - Spawns a dedicated background hook thread (`SetWindowsHookExW(WH_KEYBOARD_LL)` + `GetMessageW` pump) **only while Grab is active**, tearing down cleanly via `PostThreadMessageW(WM_QUIT)` + `UnhookWindowsHookEx` on disable or exit (0% idle overhead).
  - **Strict lock-free callback & foreground safety:** Callback never acquires any `Mutex`; checks `grab_armed: AtomicBool` and verifies `GetForegroundWindow() == active_target_hwnd` (supports both main window and focused pop-out monitor windows!) before swallowing anything. Automatically disarms on window blur, modal/popover open, sidebar input focus, or disconnect.
  - **Selective OS-chord interception (zero IME/layout regression):**
    - Checks the configurable **Escape Chord** first (`Ctrl+Alt+G` default, with `Ctrl+Alt+Home`, `Ctrl+Alt+F12`, `ScrollLock` presets persisted in `UiPreferences`) → swallows chord, releases remote held keys, disarms grab, and reveals the floating pill so the user is **never trapped**.
    - Intercepts OS-reserved shortcuts (`LWin`/`RWin`, `Apps`, `Alt+Tab`, `Alt+Shift+Tab`, `Alt+Esc`, `Ctrl+Esc`, `Ctrl+Shift+Esc`, `Alt+F4`, `Alt+Space`, `PrintScreen`, and any key pressed while `Win` is held — `Win+D`, `Win+E`, `Win+R`, `Win+L`, `Win+1..9`, `Win+Shift+S`, `Win+Arrows`), tracking swallowed VKs in a fixed `[bool; 256]` hook table so key-ups match 1:1 with zero stuck keys.
    - Forwards intercepted keys over a lock-free `tokio::sync::mpsc::unbounded_channel` drained on the GPUI main thread for strictly ordered delivery alongside normal layout/IME-aware typing!
- **Edge-to-edge Fullscreen & Auto-Hiding Top-Center Floating Pill:**
  - Entering Fullscreen (`F11` or TopBar Fullscreen button) collapses the `40px` TopBar and Session Tab strip so the remote PC fills 100% of the screen, and optionally auto-engages Keyboard Grab (`UiPreferences.auto_grab_in_fullscreen`, default `true`).
  - Minimal monochrome top-center floating pill reveals on fullscreen entry (~2.5s), on Escape Chord pause, when pinned, or when the pointer hits a `6px × 360px` top-center hotzone — auto-hiding ~1.2s after pointer exit so remote browser tabs and titlebars stay unobstructed.
  - Pill controls: status dot + host name, **Grab Keys** status/toggle (with escape chord badge), quick **Monitor** switcher (when `>1` monitor), **Fit / Fill** toggle, **Sidebar** toggle, **Pin** toggle, and **Exit Fullscreen**.

### 3. Multi-Session Tabs, Mission Control Previews & Multi-Monitor Simultaneous View (`core` + `host` + `app`)
- **Backward-compatible Single-TLS Multi-Monitor Multiplexing (`native_proto.rs`, `direct_native.rs`, `session_manager.rs`, `versyxdesk-host/src/main.rs`):**
  - Reuses the existing `NativeFrameUpdate.monitor_index: u32` field already on the wire!
  - Negotiated via `ClientAuthPayload.multi_monitor_capable` ↔ `AuthResultPayload.multi_monitor_supported`.
  - New client-to-host tags:
    - `0x2B SubscribeMonitors` (JSON `Vec<u32>`, deduplicated, capped at `MAX_SUBSCRIBED_MONITORS = 4`, max 256 bytes).
    - `0x2C MonitorMouseEvent` (17-byte binary `[monitor_index: u32, x: i32, y: i32, button_mask: u8, wheel_y: i16, wheel_x: i16]`) for atomic per-monitor input routing without races.
  - **Zero single-monitor overhead:** When `subscribed.len() <= 1`, the host runs its existing single capture thread unchanged. When `>1` monitors are subscribed, the host spawns companion capture threads per extra monitor on the same TLS connection — preserving `MAX_AUTHENTICATED_CLIENTS`, avoiding duplicate audio/clipboard/telemetry channels, and reconnecting all monitors automatically across reboots!
  - `DesktopSession` tracks per-monitor `watch::Sender<Arc<RgbaFrame>>` channels and per-monitor input helpers (`send_human_mouse_on_monitor`, `send_human_wheel_on_monitor`), freeing secondary buffers immediately on unsubscribe.
- **Compact Multi-Session Tab Bar & Live Mission Control Thumbnails (`topbar.rs`, `launcher.rs`, `state.rs`):**
  - Sleek `30px` monochrome tab strip below TopBar (hidden in fullscreen) with a Home (`Mission Control`) icon, 1 compact tab per live `DesktopSession` (live status dot, host name, active audio / multi-monitor indicator, `×` close button), `+` new session button, and `Ctrl+Tab` / `Ctrl+Shift+Tab` cycling when not grabbed.
  - Live `320×180` off-thread thumbnail previews on Mission Control's Active Persistent Session cards (refreshed every ~2s **only** while Mission Control is visible, with strict `window.drop_image` cleanup on leave/close).
- **Side-by-Side AND Pop-Out Multi-Monitor GPUI Windows (`viewport.rs`, `monitor_window.rs`, `topbar.rs`):**
  - **Side-by-Side Mode:** Toggle `All Monitors` (or select 2–4 monitors) in the Display popover to render multiple remote displays simultaneously inside the main viewport ordered by their actual Windows virtual-desktop `(x, y)` coordinates, each with its own isolated `DesktopFrameView`, hover highlight, and per-monitor mouse mapping.
  - **Pop-Out Secondary Monitor Windows (`monitor_window.rs`):** Click **`Pop Out` (`↗`)** on any monitor row in the Display popover to open a dedicated native GPUI window (`VersyxDesk — <Host> · Display N`) streaming that display at 60 FPS with its own `DesktopFrameView`, `RemoteCursorView`, full mouse/wheel/keyboard/Grab support, `Fit`/`Fill`/`1:1`, and fullscreen floating pill — ready to drag straight onto a local 2nd monitor! Closing the pop-out or ending/detaching the session automatically unsubscribes the secondary stream and drops GPU textures.

---

## Phased Execution Plan

```mermaid
flowchart LR
  P1["Phase 1: Native Remote Cursor Sync"] --> R1["Review Gate 1"]
  R1 --> P2["Phase 2: Grab All Keys & Fullscreen Pill"]
  P2 --> R2["Review Gate 2"]
  R2 --> P3["Phase 3: Session Tabs & Multi-Monitor View"]
  P3 --> R3["Review Gate 3"]
  R3 --> P4["Phase 4: Docs, Security Audit & Live QA"]
```

### Phase 1 — Native Remote Cursor Shape Sync (`core` + `host` + `app`)
- **Files:**
  - `crates/versyxdesk-core/src/desktop/native_proto.rs` (`TAG_CURSOR_SHAPE_UPDATE = 0x1C`, `StandardCursorKind`, `NativeCursorShapeUpdate`, capability flags, `decode_dxgi_pointer_shape_to_rgba`, size bounds & round-trip tests)
  - `crates/versyxdesk-core/src/types.rs` & `store/config.rs` (`SessionInfo.cursor_shape_supported`, `UiPreferences.remote_cursor_sync`)
  - `crates/versyxdesk-core/src/desktop/direct_native.rs` & `session_manager.rs` (cursor event + `watch` channel on `DesktopSession`, zero impact on `SessionInfo` polling)
  - `crates/versyxdesk-host/src/capture.rs` & `main.rs` (DXGI `GetFramePointerShape` + `GetCursorInfo` classifier + GDI cursor capture + dedupe + legacy-client gating)
  - `crates/versyxdesk-app/src/state.rs`, `viewport.rs`, `topbar.rs` (isolated `RemoteCursorView` entity, hybrid native OS cursor + local-tracked custom GPU cursor with `window.drop_image`, Display popover toggle)
  - `crates/versyxdesk-core/tests/engine_tests.rs` (wire round-trip, bounds rejection, DXGI Monochrome/Color/MaskedColor decoder tests, legacy negotiation test)
- **Verification & Review Gate #1:** `cargo check`, `cargo clippy --all-targets -- -D warnings`, `cargo test` + independent `review-versyxdesk-pr` subagent → fix **all** blockers, warnings, suggestions, and nits before Phase 2.

### Phase 2 — "Grab All Keys" Fullscreen Mode & Auto-Hiding Floating Pill (`core` + `app`)
- **Files:**
  - `crates/versyxdesk-core/src/types.rs` & `store/config.rs` (`KeyboardGrabEscapeChord`, `auto_grab_in_fullscreen`, `fullscreen_pill_pinned`, config setters & tests)
  - `crates/versyxdesk-app/Cargo.toml` (enable `raw-window-handle` + Win32 `Foundation`, `UI_WindowsAndMessaging`, `UI_Input_KeyboardAndMouse`, `System_Threading` — all already in `Cargo.lock`)
  - `crates/versyxdesk-app/src/keyboard_grab.rs` *(new)* — non-blocking `WH_KEYBOARD_LL` thread + lock-free callback + `GrabDecisionEngine` state machine + unit tests
  - `crates/versyxdesk-app/src/main.rs`, `state.rs`, `topbar.rs`, `viewport.rs` (fullscreen topbar collapse, `F11` toggle, auto-hiding top-center floating pill with `6px` hotzone & pin/auto-hide timers, TopBar Grab button, Display popover Grab & Escape Chord controls)
- **Verification & Review Gate #2:** `cargo check`, `cargo clippy --all-targets -- -D warnings`, `cargo test` + independent `review-versyxdesk-pr` subagent → fix **all** blockers, warnings, suggestions, and nits before Phase 3.

### Phase 3 — Multi-Session Tabs, Mission Control Previews & Multi-Monitor Simultaneous View (`core` + `host` + `app`)
- **Files:**
  - `crates/versyxdesk-core/src/desktop/native_proto.rs`, `direct_native.rs`, `session_manager.rs`, `types.rs` (`0x2B SubscribeMonitors`, `0x2C MonitorMouseEvent`, `multi_monitor_capable`/`multi_monitor_supported`, per-monitor frame buffers & `watch` channels, per-monitor mouse routing)
  - `crates/versyxdesk-host/src/main.rs` (companion capture threads for extra subscribed monitors up to 4, clean teardown on unsubscribe/disconnect/desktop-switch, atomic `MonitorMouseEvent` dispatch)
  - `crates/versyxdesk-app/src/monitor_window.rs` *(new)* — secondary pop-out GPUI monitor window entity (`DesktopFrameView`, `RemoteCursorView`, full input + Grab + Fullscreen pill + VRAM cleanup on close)
  - `crates/versyxdesk-app/src/topbar.rs`, `launcher.rs`, `viewport.rs`, `state.rs`, `main.rs` (compact `30px` Session Tab bar + `Ctrl+Tab` switching, Mission Control live `320×180` session thumbnails with `window.drop_image`, Side-by-Side multi-monitor viewport layout, Display popover `All Monitors` & per-monitor `Pop Out` actions)
  - `crates/versyxdesk-core/tests/engine_tests.rs` (multi-monitor wire round-trip, `MAX_SUBSCRIBED_MONITORS` cap & dedupe, `MonitorMouseEvent` routing, legacy host fallback)
- **Verification & Review Gate #3:** `cargo check`, `cargo clippy --all-targets -- -D warnings`, `cargo test` + independent `review-versyxdesk-pr` subagent → fix **all** blockers, warnings, suggestions, and nits before Phase 4.

### Phase 4 — Docs, Security Audit & Isolated Live Windows QA
- Update `docs/NATIVE-PROTOCOL.md`, `docs/ARCHITECTURE.md`, `docs/UI-GUIDE.md`, and `docs/ROADMAP.md` (`[~]` → ready for release).
- Run full-diff `review-versyxdesk-pr` + `security-audit-versyxdesk` pass across `main...HEAD`.
- Isolated live Windows QA (`$env:VERSYXDESK_DATA_DIR`, isolated loopback `versyxdesk-host` on free port + Windows 11 Sandbox):
  - Verify cursor shape transitions (Arrow / I-beam / Hand / Resize / Custom) with zero double-cursor lag and flat VRAM.
  - Verify Fullscreen edge-to-edge layout, auto-hiding floating pill hover/pin/auto-hide, `Alt+Tab` / `Win+D` / `Win+R` forwarding in Grab mode, and Escape Chord release without trapping or stuck keys.
  - Verify Multi-Session tab switching, Mission Control live thumbnails, and Multi-Monitor Side-by-Side + Pop-Out GPUI window creation & clean close.

---

## Verification Plan
- **Automated:** `cargo check --locked --workspace`, `cargo clippy --locked --workspace --all-targets -- -D warnings`, `cargo test --locked --workspace` after every phase.
- **Independent Review:** Fresh read-only `review-versyxdesk-pr` subagent after Phase 1, Phase 2, Phase 3, and full `main...HEAD` in Phase 4 — resolving 100% of blockers, warnings, suggestions, and nits before progressing.
- **Manual/Live QA:** Isolated loopback host + Windows 11 Sandbox smoke test covering all three features, `Fit`/`Fill`/`1:1`, fullscreen grab/un-grab, pop-out window teardown, and zero RefCell/VRAM errors.
