# VersyxDesk Title Bar & Session Tabs (v1.0) — Implementation Plan

## Goal Description

Redesign the Windows desktop client workbench chrome (`crates/versyxdesk-app`) from the current ad-hoc 70 px layout (`40 px` TopBar + conditional `30 px` TabBar, `1080 × 620` minimum window width) into the **VersyxDesk Design Specification v1.0** two-row, **76 logical px** shared window chrome:

- **Row 1 — 36 px Title Bar (`#0E0F10`):** Versyx cube (+ optional `"VersyxDesk"` wordmark), Connection Status health trigger, contiguous `WindowControlArea::Drag` spacer (`96 px` preferred / `48 px` floor), Control Mode selector (`Human | Co-Pilot | Auto | Watch` or collapsed dropdown), high-priority live actions (Agent input owner + `Take over · Esc`, active recording tabular `00:00:00` / `REC` indicator, pending approvals / Privacy Curtain / background Home alerts), `Input ▾` (`Win`, `Run`, `CAD`, `Clipboard`), `Scaling ▾` (`Fit | Fill | 1:1` + remote monitors/display controls), `More (···)` (`Capture`, `Overlays`, and dynamically overflowed items), `Ctrl + K` Command Palette trigger, `Help (?)`, and native Windows 11 caption buttons (`Min / Max / Close`).
- **Row 2 — 40 px Session Row (`#151617`):** Pinned `Home` tab, source-ordered host session tabs (content-sized `96–184 px`, smart prefix…suffix disambiguation, raised `#353739` active surface + bottom indicator, right-click context menu, active-work close confirmation, right→left→Home close selection), counted `"N more ▾"` searchable overflow picker, `+` New Session connection picker, and fixed right-anchored panel controls (`Audio`, `Chat`, `Shell`, `Files`, `Agent`, `Full screen`).
- **Measured GPUI Layout & Architecture:** Decompose the 6,766-line `topbar.rs` monolith into a modular `crates/versyxdesk-app/src/topbar/` subsystem backed by a pure-Rust measured layout resolver (using GPUI 0.3 `window.text_system().shape_line(...)` with font/DPI caching and `12 px` expansion hysteresis), a shared Command Registry with 100% `Ctrl+K` Command Palette parity, strict per-session view isolation, full keyboard/focus/High-Contrast support, a lowered `480 × 420` minimum window size, and an upgraded full-screen revealable control strip.

> [!NOTE]
> Per **Section 11** of the specification, **Toolbar Customisation** (pin/unpin, drag-reorder, per-user persisted order) and a user-facing **Layout Switch** (tabs-in-titlebar toggle) are explicitly deferred from this initial release so the default arrangement and overflow rules ship as one predictable layout. The `CommandId` registry and layout solver are structured so customisation can layer on cleanly later without refactoring.

---

## User Review Required

> [!IMPORTANT]
> **Behavioral & UX Changes to Confirm Before Implementation:**
> 1. **Persistent 76 px Chrome (including Home with 0 open sessions):** Keeping the `40 px` session row rendered even when `sessions.is_empty()` (`Home` selected + `+` on the left; `Agent` + `Full screen` on the right) ensures remote/launcher content always starts at `y = 76` with zero vertical jump when the first session opens and satisfies Acceptance Criterion 01 (`"The windowed rows total 76 logical px"`).
> 2. **Global `Esc` Priority During Active Agent Runs (Sections 06 & 08):** Today `handle_global_escape()` dismisses topbar/sidebar popovers *before* stopping an active agent run. Per Section 06 (*"During an active run, handle Esc locally before menus or remote forwarding"*) and Section 08 (*"Active-run takeover always has priority"*), this plan moves active-session agent takeover **ahead** of popover/menu dismissal (while still keeping the Vault Lock Screen and an in-flight self-update installation protected).
> 3. **Lowered Minimum Window Size (`1080 × 620` → `480 × 420`):** Required to support Acceptance Criteria widths down to `640 px` and `480 px`. When `show_sidebar` is open below `760 px`, the sidebar will automatically clamp/switch to a compact right-anchored overlay drawer so the remote viewport never collapses to zero width.
> 4. **Active-Work Tab Close Confirmation (Section 05):** Closing a tab with an active video recording, live agent run, active playbook recording, or live Remote Shell session will prompt a lightweight inline confirmation popover anchored to the tab instead of immediately terminating active work. Closing an idle tab disconnects immediately and activates the right neighbor → left neighbor → Home.
> 5. **Per-Session View State Isolation (Section 10 & AC 05):** `scale_mode`, `show_grid`, `show_overlays`, `support_chat_open`, and `shell_drawer_open` will transition from single global booleans on `VersyxDeskWorkbench` to per-session `SessionViewState` records restored whenever switching tabs.

---

## Open Questions

> [!WARNING]
> Please confirm your preference on these four specific details (defaults marked **(Recommended)** will be used if you approve as-is):
>
> 1. **Audio trigger in the Session Row (Section 03 vs. Page 13 mocks):**
>    - *(Recommended)* **Single compact speaker icon button (`28 × 28 px`) matching the PDF mocks**: left-click toggles mute/unmute (or opens the Audio popover when audio is blocked/unavailable), **right-click** opens the Audio volume slider & preset popover, and **`More → Audio options`** also opens it for keyboard/discoverability parity.
>    - *Alternative:* Compact split button (`[🔊 | ▾]`, ~`40 px` wide) on the session row so volume options have a visible chevron at rest.
> 2. **`+` New Session Connection Picker when a saved host already has a live session (Section 05):**
>    - *(Recommended)* Show all saved hosts in the searchable `+` Connection Picker popover. Hosts with an existing open session display a `LIVE` chip: clicking the row **creates a new session tab** (matching *"Reuse an existing session only when the user chooses it"*), while an inline **`Switch`** pill on that row switches to the existing open tab.
>    - *Alternative:* Clicking the row switches to the existing live session and an inline **`+ New`** pill spawns a second session.
> 3. **Degraded Connection Quality Thresholds (Section 07):**
>    - *(Recommended)* Reuse existing `topbar.rs` RTT severity for Versyx Native (`>= 120 ms` → Degraded `"High latency"`) plus active video decode fallback/error or sustained QUIC loss rate delta (`>= 5` newly lost packets within a 5s window → Degraded `"Packet loss"`), while keeping Direct RDP/VNC (which do not expose RTT) as `Connected` unless `reconnect` is active or disconnected.
> 4. **Typography Face (Section 09):**
>    - *(Recommended)* Keep VersyxDesk's bundled **`Geist`** (`UI_FONT`) and **`Geist Mono`** (`MONO_FONT`, inherently tabular digits) at the spec's exact `12 px` medium/semibold and `11–12 px` tabular sizes.
>    - *Alternative:* Switch `UI_FONT` to `"Segoe UI Variable"` on Windows.

---

## Architecture Overview

```mermaid
flowchart TD
    WF["Window Frame (main.rs)\nviewport_size().width (logical, read once)\nscale_factor, caption bounds (130 px), window_title"] --> LR
    SM["Session Model (state.rs)\nChromeSessionSnapshot (immutable per-frame)\nsessions, active_id, MRU focus, coop leases,\nactive runs, approvals, recording, capabilities"] --> LR
    CR["Command Registry (topbar/commands.rs)\nStable ActionId, label, icon, shortcut,\nCommandAvailability + disabled_reason"] --> LR
    CR --> CP["Ctrl+K Command Palette\n(command_palette.rs)\nShared availability & handlers"]
    LR["Measured Layout Resolver (topbar/layout.rs)\nGPUI TextSystem cache + 12 px hysteresis\nTitlebar stages + SessionRow tab overflow +\nPrefix...Suffix similar-name disambiguation"] --> TB["Title Bar (topbar/titlebar.rs · 36 px)\nCube, Health, Drag, Mode, Live Actions,\nInput, Scaling, More, Palette, Help, Captions"]
    LR --> SR["Session Row (topbar/session_row.rs · 40 px)\nHome, Tabs, N more, +, Audio, Chat,\nShell, Files, Agent, Fullscreen"]
    LR --> POP["Popovers & Menus (topbar/popovers.rs)\nWindow-clamped, edge-flipping, keyboard nav,\n.occlude() click-consuming backdrop"]
```

### Layout Resolution Pipeline & Hysteresis (`topbar/layout.rs`)

1. **Read logical width once:** `let client_w: f32 = window.viewport_size().width.into();` — never multiply or divide by `window.scale_factor()`.
2. **Text measurement cache:** Measure every candidate label using `window.text_system().shape_line(text, px(font_size), &[run], None).width` cached by `(FontKind, FontWeight, font_size_tenths, text)` (invalidated on scale/DPI/font change). In headless `#[cfg(test)]`, accept a pluggable `TextMeasurer` trait so unit tests run deterministically with realistic Geist/Segoe character metrics without needing a Win32 HWND.
3. **Title Bar Stage Ladder (36 px):**
   - Always reserve: `caption_w` (`130 px` windowed / `0 px` fullscreen), `outer_insets` (`16 px`), `brand_cube` (`28 px`), `drag_floor` (`48 px`, `96 px` preferred), `more_btn` (`28 px`), and when on a session: `connection_health`, `mode_control`, plus any active **live actions** (`owner + Take over`, `recording`, `pending approvals`, `curtain`).
   - Progressive reduction stages (measured after every step, **collapsing immediately** on overflow, **promoting only with `>= 12.0 px` spare hysteresis**):
     - `T0 Full`: Cube + `"VersyxDesk"`, transport + latency (`QUIC 3 ms`), 4-mode strip, `Input ▾`, `Fit ▾`, `···`, `🔍 Ctrl + K`, `?`, standard gaps (`4 / 8 px`).
     - `T1 CompactSpacing`: Tighten gaps (`2 / 6 px`), keep wordmark if measured fit allows.
     - `T2 NoWordmark`: Drop `"VersyxDesk"` wordmark, keep transport + latency & 4 modes.
     - `T3 CompactStatusPalette`: Connection status → signal + latency (`3 ms`), palette → icon-only `🔍`.
     - `T4 CompactInputHelp`: Input → keyboard icon only, move `Help (?)` into `More` (and `🔍` into `More` if needed, matching the 800 px mock on Page 13).
     - `T5 ModeDropdown`: Collapse 4-mode strip → single labelled `[Mode ▾]` dropdown (note: also triggers automatically at wide widths like `1,240 px` whenever live Take over + Recording need space, matching Page 6!).
     - `T6 TightLive`: Shrink recording timer `00:00:00` → `REC`, compact Take over to `■` + short owner cue (`>= 32 px` target), drop `Fit` label (monitor icon only).
     - `T7 OverflowMenus`: Move `Input` into `More`, then `Scaling` into `More`.
   - **Centering + Contiguous Drag:** Compute `left_w`, `center_w` (mode + live actions), and `right_w` (menus + caption). When `left_w + drag_min + center_w + right_w <= client_w`, try centering the mode selector (`desired_center_x = (client_w - caption_w) * 0.5`) while guaranteeing the primary blank `WindowControlArea::Drag` region stays contiguous and `>= 48 px` (absorbing extra width up to `96 px+` first before shifting).
4. **Session Row Stage Ladder (40 px — independent of Title Bar, published together):**
   - First reserve right-anchored panels (`Audio`, `Chat`, `Shell`, `Files`, `Agent`, `Fullscreen`) + `8 px` right inset so tab additions/removals never shift panel buttons.
   - Panel density stages (with `12 px` hysteresis):
     - `P0 AllLabels`: `Audio` (icon), `Chat`, `Shell`, `Files`, `Agent` (icon + label), `Fullscreen` (icon).
     - `P1 AgentLabelOnly`: Icons for `Audio`, `Chat`, `Shell`, `Files`, `Fullscreen`; keep `Agent` labelled (matches 1,024 px mock!).
     - `P2 AllIcons`: Icons for all panels + compact icon-only `Home` (matches 800 px & 640 px mocks!).
     - `P3 FoldPanelsToMore`: Only when active tab minimum width (`116 px`) + `Home` + `+` still cannot fit — progressively fold `Files`, `Shell`, `Chat`, `Audio` into `More → Panels`, always keeping `Home`, active tab, `+`, `Agent`, and `Fullscreen` visible.
   - **Tab width & overflow solver:**
     - Compute smart disambiguated display labels across all open sessions (`BUILD-…-01`, `BUILD-…-02`, plus stable `#N` alias if full names collide).
     - Start tabs at measured content width clamped to `96..=184 px` (active tab floor `116 px`, inactive floor `84 px`).
     - If all tabs fit at content width → render all, hide `"N more ▾"`.
     - Else shrink inactive tabs proportionally down to `84 px`.
     - If still overflowing → reserve `"N more ▾"` width (`measured("99 more") + chevron + pad`) and evict inactive tabs one-by-one ordered by **furthest index distance from active tab**, tie-broken by **oldest `last_focused_seq`** (least recently focused). Preserve source order for all remaining visible tabs.

---

## Proposed Changes

### Core Engine (Minor Deterministic Ordering & Preemption Helper)

#### [MODIFY] [session_manager.rs](../../../crates/versyxdesk-core/src/desktop/session_manager.rs)
- In `SessionManager::list_sessions()`, add `.then_with(|| a.id.cmp(&b.id))` tie-breaker to `list.sort_by(...)` so sessions created within the same millisecond maintain strictly deterministic source order across renders.
- Add a lightweight `SessionManager::list_coop_lease_holders(&self) -> HashMap<String, ActiveInputLease>` helper (reading each session's lock-free/brief-mutex `coop().lease_snapshot()`) so the UI can inspect live input ownership across **all** open sessions (not only the currently attached one) for background Home/tab takeover alerts without blocking `render()`.

---

### Theme Tokens, Icons & Windows High-Contrast Support

#### [MODIFY] [theme.rs](../../../crates/versyxdesk-app/src/theme.rs)
- Add `pub const RADIUS_LG: f32 = 8.0;` (for v1.0 popover menus per Section 09).
- Add dedicated v1.0 chrome tokens matching Section 09 (≥4.5:1 text contrast, ≥3:1 icon/focus contrast), plus a lightweight `HighContrastPalette` runtime struct populated from Win32 `SystemParametersInfoW(SPI_GETHIGHCONTRAST)` / `GetSysColor` and `SPI_GETCLIENTAREAANIMATION` (reduced motion) so chrome surfaces, dividers, text, and focus rings switch cleanly to system colors when Windows High Contrast is enabled:
  - `chrome_title_bg()` → `#0E0F10`
  - `chrome_row_bg()` → `#151617`
  - `chrome_selection_bg()` → `#353739`
  - `chrome_divider()` → `#303234`
  - `chrome_text_primary()` → `#F3F4F5`
  - `chrome_text_secondary()` → `#A5A9B0`
  - `chrome_status_positive()` → `#72E2AC`
  - `chrome_status_warning()` → `#FFD28B`
  - `chrome_status_stop()` → `#FF928A`
  - `chrome_focus_ring()` → `#F3F4F5` (2 px inset focus border)

#### [MODIFY] [assets.rs](../../../crates/versyxdesk-app/src/assets.rs)
- Bundle the missing Lucide 24×24 `stroke="currentColor"` SVG icons in `crates/versyxdesk-app/assets/icons/` (copied verbatim from `gpui-kit-assets` / Lucide 16 px grid) and add enum variants to `VersyxIcon` (with unit test coverage in `assets::tests`):
  - `House` (Home tab)
  - `Signal` (Connected health glyph)
  - `Monitor` (Scaling & Display trigger)
  - `Square` / `CircleStop` (Take over stop glyph)
  - `Camera` (Save PNG)
  - `Video` (Session recording)
  - `Crosshair` (Laser pointer / Annotations)
  - `Layers` (Overlays section / Regions & Zones)
  - `Maximize2` / `Minimize2` (Full screen enter/exit)
  - `WifiOff` / `Unplug` (Offline connection glyph)

---

### Modular TopBar & Session Row Subsystem

#### [DELETE] [topbar.rs](../../../crates/versyxdesk-app/src/topbar.rs)
Replaced cleanly by the modular `crates/versyxdesk-app/src/topbar/` directory below (preserving every existing helper function & unit test).

#### [NEW] [mod.rs](../../../crates/versyxdesk-app/src/topbar/mod.rs)
- Exports `TITLEBAR_HEIGHT = 36.0`, `SESSION_ROW_HEIGHT = 40.0`, `TOTAL_CHROME_HEIGHT = 76.0`, `CTRL_HEIGHT = 28.0`, `TAB_HEIGHT = 28.0`, `TAKEOVER_MIN_TARGET = 32.0`.
- Re-exports `render_titlebar`, `render_session_row`, `render_topbar_popovers`, plus existing public/tested helpers (`audio_ui_status`, `audio_popover_controls_enabled`, `audio_topbar_button_presentation`, `rtt_tone`, `format_bandwidth`, `format_fps`, `format_ram_gb`, `format_clipboard_bytes`, `format_telemetry_strip`, `format_recording_hms`).
- Defines `ChromeSessionSnapshot` (immutable snapshot built once per frame in `main.rs::render`) and `ConnectionHealthKind` (`Connected`, `Degraded { reason }`, `Reconnecting { attempt, max_attempts }`, `Offline`).

#### [NEW] [layout.rs](../../../crates/versyxdesk-app/src/topbar/layout.rs)
- Implements `TextMeasurer` trait + `GpuiTextMeasurer` (wrapping `window.text_system().shape_line(...)` with a `RefCell<HashMap<MeasureKey, f32>>` cache invalidated on DPI/font changes) + `DeterministicTestMeasurer` for unit tests.
- Implements `ChromeLayoutResolver`:
  - `resolve(&mut self, input: &ChromeLayoutInput, measurer: &mut dyn TextMeasurer) -> ResolvedChromeLayout`
  - Width-band seed (`>= 1400`, `1100..1399`, `900..1099`, `700..899`, `< 700`) refined by exact measured widths.
  - Hysteresis state (`prev_title_stage`, `prev_panel_stage`) requiring `+12.0 px` headroom before promoting back up a stage, collapsing immediately on overflow.
  - `disambiguate_tab_labels(sessions: &[TabSpec]) -> Vec<DisambiguatedTabLabel>` implementing smart prefix…suffix truncation (`BUILD-…-01` vs `BUILD-…-02`) and stable `#N` alias generation for identical host names.
  - Tab overflow visibility algorithm preserving source order, pinning active tab, shrinking inactive tabs (`96..184 px` → `84 px`), then evicting furthest-from-active tabs (LRU focus tie-breaker) and reserving `"N more ▾"`.
  - Computes measured minimum client width (`>= 480 px`) and drag region bounds (`48 px` floor, `96 px` preferred, centering mode selector when space permits).
- **Extensive unit test suite** inside `layout.rs` testing:
  - All spec widths (`1920, 1440, 1366, 1280, 1093, 1024, 900, 768, 700, 640, 480`) and every breakpoint at `±1 px`.
  - Zero oscillation across slow/rapid resize sweeps (hysteresis verification).
  - 1, 3, 8, and 15 open hosts (right-side panel inset invariance, active tab guaranteed visible, exact hidden count `visible + hidden == total`).
  - Long similar host names (`BUILD-WIN11-NODE-01`, `BUILD-WIN11-NODE-02`, duplicate `HOMESERVER`) unambiguous disambiguation.
  - Live ownership + active recording + degraded status at 1,240 px, 800 px, and 640 px (mode collapses before Take over or active host are sacrificed).

#### [NEW] [commands.rs](../../../crates/versyxdesk-app/src/topbar/commands.rs)
- Defines `ChromeCommandId` (stable IDs used for focus preservation across layout changes, keyboard activation, menu items, and future customisation) and `CommandAvailability { visible: bool, enabled: bool, active: bool, disabled_reason: Option<String>, badge: Option<String> }`.
- Single source of truth for capability/permission checks across:
  - `Input`: `Win`, `Run`, `Ctrl + Alt + Del` (shows reason `"Ctrl+Alt+Del requires Direct RDP"` on Native, `"View-only (Watch mode)"` in Watch, `"Session disconnected"` when offline), `Clipboard`.
  - `Scaling`: `Fit`, `Fill`, `1:1`, `Display & Monitors`, `Match Viewport Resolution`, `Relative Mouse Lock`.
  - `Capture`: `Save PNG`, `Grab All Keys`, `Start / Stop Recording` (distinct disabled reasons for non-Native / host `< v0.1.17` / disconnected / busy).
  - `Overlays`: `Coordinate Grid`, `Regions & Zones`, `Laser / Annotations`, `Clear Annotations`.
  - `Panels`: `Audio`, `Host Chat`, `Remote Shell` (explicit disabled reasons for non-Native / host opt-in disabled / non-Owner token), `Remote Files`, `Agent Sidebar`, `Full screen`.
  - `Modes` & `Takeover` & `Utility`: `Human`, `Co-Pilot`, `Auto`, `Watch`, `Take Over`, `Command Palette`, `Help`, `Privacy Curtain`, `Lock Vault`, `Reconnect`.
- Safe `dispatch_command(wb, cmd, expected_session_id, window, cx)`: verifies `expected_session_id == wb.active_session_id` before executing so stale clicks across host switches are impossible.

#### [NEW] [titlebar.rs](../../../crates/versyxdesk-app/src/topbar/titlebar.rs)
- Renders the `36 px` edge-to-edge title bar (`#0E0F10`, `1 px` `#303234` bottom divider):
  - Left: Brand cube (`20 px` inside `28 px` target, clicking returns to Home) + optional `"VersyxDesk"` wordmark; when on a session, Connection Status health button (green signal / amber warning / red retrying + optional transport + tabular latency + `▾`); when on Home with active background work (background agent run/lease, active recording, or pending approval), renders a compact **Background Alert pill** showing the host name + direct **Take over** / **Open** action!
  - Contiguous `WindowControlArea::Drag` blank spacer(s) (strictly never wrapping interactive controls; supports native OS drag, double-click maximize/restore, right-click system menu, Aero Snap).
  - Center: Mode selector (`Human | Co-Pilot | Auto | Watch` segmented `6 px` radius group, or single labelled dropdown `[Mode ▾]` when resolved; `Watch` displays `IconName::Eye`), plus live high-priority items:
    - Agent input ownership badge (`Agent 1` / `2 Agents`) + red **`■ Take over · Esc`** button (`>= 32 px` target, pending `"Stopping…"` state, `"Retry"` on timeout).
    - Pending Co-Pilot / MCP approvals amber pill (`N Pending`) when awaiting approval.
    - Active Recording pill (`● 00:12:38` fixed-width tabular mono, `● REC` in tight mode, `Starting…`, `Finishing…`, or distinct `⚠ Recording failed` cue) — clicking opens Recording Controls popover.
    - Active Privacy Curtain amber pill (when enabled, 1-click disable).
  - Right: `Input ▾`, `Scaling ▾`, `More (···)` (with subtle active indicator dot when an overflowed/hidden tool like Grab/Grid/Zones/Laser/Curtain is active), `Ctrl + K` (pill or `🔍`), `Help (?)` (with update dot), and flush-right Windows 11 caption buttons (`Min / Max / Close`).
  - Keyboard focus ring (`2 px` inset) rendered cleanly on whichever `ChromeFocusTarget` currently holds focus.

#### [NEW] [session_row.rs](../../../crates/versyxdesk-app/src/topbar/session_row.rs)
- Renders the `40 px` edge-to-edge session row (`#151617`, `1 px` `#303234` bottom divider):
  - Left tab cluster:
    - **Home** (`28 px` high, `House` icon + `"Home"` or compact icon-only; active raised `#353739` + `2 px` bottom indicator when on Home).
    - **Visible Host Tabs** (`28 px` high, resolved width `84–184 px`, raised `#353739` + `2 px` bottom indicator when active, connection dot, disambiguated single-line label, subtle background recording `●` / agent / approval / unread cue, `12 px` close `×` inside `20 px` hit target).
      - Pointer-release cancellation guard: stores `pressed_tab_id` on mouse-down; if pointer releases over a different tab, cancels activation!
      - Right-click (or `Shift+F10` / ContextMenu key when focused) opens the **Tab Context Menu** anchored to that tab.
      - Hover tooltip / accessible focus label exposes the complete host name, address, protocol, and status.
    - **`"N more ▾"`** overflow button (shown ONLY when `hidden_tabs.len() > 0`, opening the searchable Session Overflow Picker).
    - **`+`** New Session button immediately following the tabs / `"N more"` group (opens the searchable Connection Picker popover; cancelling restores focus to the current host).
  - Right panel cluster (always anchored to the same `8 px` right inset):
    - **Audio** (`Volume2` / `VolumeX` + live/warn indicator dot; left-click mute/unmute, right-click opens Audio options popover).
    - **Chat** (`MessageSquare` + optional `"Chat"` label + unread count badge; disabled with reason tooltip when unavailable).
    - **Shell** (`SquareTerminal` + optional `"Shell"` label + live shell-tab count badge; disabled with reason tooltip when unavailable/opt-in off).
    - **Files** (`Folder` + optional `"Files"` label; disabled with reason tooltip when unavailable/opt-in off).
    - **Agent** (`Bot` + optional `"Agent"` label; highlighted with persistent active surface while `wb.show_sidebar` is true).
    - **Full screen** (`Maximize2` / `Minimize2`, far right; toggles fullscreen and updates tooltip/accessible label).

#### [NEW] [popovers.rs](../../../crates/versyxdesk-app/src/topbar/popovers.rs)
- Shared `.occlude()` click-consuming backdrop starting at `top(px(TOTAL_CHROME_HEIGHT))` (or `top(px(TITLEBAR_HEIGHT))` for titlebar popovers, ensuring any click outside dismisses the popover AND never leaks to the remote desktop!).
- Anchor-clamping helper `clamp_popover_x(anchor_x, popover_w, client_w)` so every `240–320 px` popover opens cleanly below its trigger, flips alignment near the right edge, and scrolls internally (`max_h`) when vertical space is tight.
- Popovers & Menus (all with `8 px` radius, keyboard `↑/↓`/`Enter`/`Esc` navigation, and focus restoration to opener):
  1. **Connection Diagnostics Popover** (replaces old Telemetry popover): Host name + status badge at top, Remote display, Session (`Native / QUIC`, etc.), Latency & FPS, Transfer rate (+ video/audio & QUIC lost/CWND), Video (`HEVC / Hardware`), Host CPU/RAM bars, Scoped Token details if non-Owner, and **Reconnect** / **Cancel Retry** button when offline/reconnecting. Stays open during live metric updates; closes on host switch.
  2. **Mode Dropdown Popover** (when mode selector is collapsed): `Human`, `Co-Pilot`, `Auto`, `Watch` (with Eye icon & checkmark on active mode + disabled reasons for view-only tokens).
  3. **Input Popover**: Exact spec order — `Win` (`Win`), `Run` (`Win + R`), `Ctrl + Alt + Del`, `Clipboard…` (opens existing Clipboard Sync popover) — each showing disabled reasons in Watch/disconnected/Native-CAD states.
  4. **Scaling & Display Popover**: Clearly separated top section for Scaling (`Fit`, `Fill`, `1:1` with checkmark), horizontal divider, and the full existing **Remote Monitors & Display** controls (Monitor selector, Side-by-Side, Pop-out window, Match Viewport / Resize, RDP layout presets, Relative Mouse, Pinch Zoom, Auto-Grab & Escape Chord).
  5. **More (`···`) Popover**:
     - **Capture** section: `Save PNG`, `Grab All Keys` (with live badge/escape chord), `Start / Stop recording` (with format/state).
     - **Overlays** section: `Grid overlay…` (opens Grid/Color Picker), `Regions & Zones…` (opens Zones popover), `Laser pointer & Annotations` (preserves active marks).
     - **Dynamic Overflow** sections (only populated when width moved controls here): `Input`, `Scaling & Display`, `Panels` (`Audio`, `Chat`, `Shell`, `Files`), `Command Palette (Ctrl+K)`, `Help & Updates`, `Lock Vault`, `Privacy Curtain`.
  6. **Recording Controls Popover** (clicking active `00:12:38` / `REC` timer): Host name, elapsed time, format (`MP4`/`MKV`), codec, frame count, file size, and explicit red **Stop recording** button.
  7. **Session Overflow Picker (`"N more ▾"`)**: Dedicated search input (`session_picker_input`), lists **all** open sessions (active highlighted, connection dot, full name, recording `●`, agent owner/run badge, pending approval badge, unread chat badge), click selects & focuses that session, per-row `×` closes that specific session (with active-work confirm if needed).
  8. **New Session Connection Picker (`+`)**: Dedicated search input, lists saved targets (with reachability dot & `LIVE` chip if already open) + `+ Add Windows PC` button at top. Cancelling keeps current host & keyboard focus.
  9. **Tab Context Menu** (right-click or Menu key on any tab): Full host name & endpoint header, `Connection details` (switches/opens Diagnostics), `Reconnect` (if disconnected), `Disconnect` (closes that session).
  10. **Tab Close Confirmation Popover** (inline anchored confirm when closing a tab with active recording, live agent run, or live remote shell).
  11. **Preserved Existing Popovers** (adapted to `clamp_popover_x` & `8 px` radius): `Clipboard Sync`, `Grid & Color Picker` (`color_picker.rs`), `Regions & Zones`, `System Audio`, `Help & Updates`.

---

### Workbench State, Keyboard Routing & Lifecycle Integration

#### [MODIFY] [state.rs](../../../crates/versyxdesk-app/src/state.rs)
- **Per-session view state (`SessionViewState`):** Add `session_view_states: HashMap<String, SessionViewState>` storing per-session `scale_mode`, `show_grid`, `show_overlays`, `support_chat_open`, `shell_drawer_open`, and `last_focused_seq: u64` (updated in `attach_session`, saved on `detach_session`/switch, pruned on `end_session` and external session close).
- **Unified active popover enum (`ActiveChromePopover`):** Replace the 8 scattered `*_popover_open: bool` flags with a clean `active_chrome_popover: Option<ActiveChromePopover>` enum (covering `ConnectionDiagnostics`, `ModeMenu`, `InputMenu`, `ScalingMenu`, `MoreMenu`, `RecordingControls`, `SessionOverflowPicker`, `NewSessionPicker`, `TabContextMenu { session_id }`, `TabCloseConfirm { session_id }`, `Clipboard`, `Grid`, `Zones`, `Audio`, `Help`) + `popover_anchor_x: Option<f32>` + `popover_selected_idx: usize` + `popover_opener_focus: Option<ChromeFocusTarget>`. This makes it impossible for two popovers to collide, guarantees clean dismissal on host switch, and supports uniform keyboard navigation & focus restoration!
- **Layout resolver & cache fields:** Store `chrome_layout_resolver: topbar::layout::ChromeLayoutResolver`, `last_chrome_layout: Option<topbar::layout::ResolvedChromeLayout>`, `chrome_focus: FocusHandle`, `chrome_focus_target: Option<ChromeFocusTarget>`, `session_picker_input: Entity<InputState>`, `new_session_picker_input: Entity<InputState>`, `all_session_leases: HashMap<String, ActiveInputLease>`.
- **Takeover & Recording lifecycle state:**
  - `taking_over_sessions: HashMap<String, TakeoverUiState>` (`Pending { started_at }`, `Failed { message }`) updated in `take_over_session(session_id, cx)` and cleared as soon as runtime confirms no live runs & no active agent lease remain on `session_id` (or transitioned to `Failed` after 3s with visible **Retry**!).
  - `recording_ui_phase: HashMap<String, RecordingUiPhase>` (`Starting`, `Finishing`, `Failed { host_name, reason }`) so Starting / Finishing / Failed are clearly distinct from confirmed active `Recording` (and errors never leave an elapsed timer running).
- **Window title synchronization:** Update `window.set_window_title(...)` whenever `active_session_id` or active host name changes (`"{host_name} — VersyxDesk"` when attached, `"VersyxDesk — Versyx Digital"` on Home) so taskbar, Alt+Tab switcher, and accessibility always have the full host name.
- **Tab closing neighbor policy (`close_session_tab`):**
  - If the tab has active work (`is_recording || has_live_agent || has_live_shell || is_playbook_recording`) and not yet confirmed, open `ActiveChromePopover::TabCloseConfirm { session_id }`.
  - On confirmed close of the **active** tab, compute the replacement target BEFORE removing the session: **right neighbor → left neighbor → Home** (`detach_session`). Closing a **background** tab leaves the currently attached session untouched!
- **Global `Esc` & Chrome keyboard navigation (`intercept_keystrokes` & `handle_global_escape`):**
  - Reorder `handle_global_escape` so active-session agent takeover runs **first** (before topbar/sidebar popovers, while respecting Vault lock & Update installing).
  - Add keyboard handlers when `active_chrome_popover.is_some()` (`Up`/`Down` navigate items, `Enter`/`Space` invoke, `Esc` dismisses and restores focus to `popover_opener_focus` or its `More` fallback).
  - Add keyboard handlers when `chrome_focus.is_focused(window)`: `Tab`/`Shift+Tab` move between groups, `Left`/`Right` move within Mode group or Tab group without invoking remote commands, `Enter`/`Space` activate focused item, `Shift+F10`/`Menu` open Tab Context Menu on focused tab.
  - Keep `Ctrl+K`, `Ctrl+\``, `F11`, `Ctrl+Tab`, `Ctrl+1..9` working seamlessly.

---

### Root Window, Sidebar Narrow-Width Guard & Full-Screen Strip

#### [MODIFY] [main.rs](../../../crates/versyxdesk-app/src/main.rs)
- Update `window_min_size` from `size(px(1080.), px(620.))` to `size(px(480.), px(420.))` (matching the measured minimum client width so `640 px` and `480 px` acceptance widths work natively).
- Render `topbar::render_titlebar(...)` (`36 px`) and `topbar::render_session_row(...)` (`40 px`) unconditionally in windowed mode (hidden only in fullscreen when attached to a session), totaling exactly `76 logical px` across the full window width (spanning above the open Agent sidebar too, per Section 02!).
- Adjust `hud_toast` top offset to `topbar::TOTAL_CHROME_HEIGHT + 10.0` in windowed mode.
- At narrow widths (`vp_w < 760 px`) when `self.show_sidebar` is open, clamp `resizable_panel` sidebar width (or render sidebar as a right-anchored `.occlude()` overlay drawer below `640 px`) so the remote desktop viewport never squishes below a usable width or causes horizontal overflow.

#### [MODIFY] [viewport.rs](../../../crates/versyxdesk-app/src/viewport.rs)
- Upgrade the **Full-Screen Control Strip** (Section 08 & AC 10):
  - Always keep a compact, low-profile top-center bar visible **without hover** whenever in fullscreen (or always showing compact `Host · [Warning] · [Owner + Take over · Esc] · [● REC/Timer] · Exit`, expanding on hover or keyboard focus to reveal `Grab`, `Rel Mouse`, `Display`, `Scale`, `Agent`, `Pin`), positioned at top-center (`y = 8`) so it never covers the bottom-right Pending Approvals banner or Ghost Action Previews.
  - Ensure `Exit` and `Take over` are reachable via keyboard (`F11`, `Esc`, or focused strip controls) without requiring a pointer.

#### [MODIFY] [command_palette.rs](../../../crates/versyxdesk-app/src/command_palette.rs)
- Wire `build_palette_items` to consult `topbar::commands::evaluate_command(...)` for all session/control actions (including `Win`, `Run`, `Ctrl + Alt + Del`, `Clipboard Sync`, `Save PNG`, `Regions & Zones`, `Fit` / `Fill` / `1:1` direct scale selections, `Take Over`, `Disconnect`, and `Audio Options`) so toolbar buttons, overflow menus, and `Ctrl+K` Command Palette share the exact same availability rules and disabled reasons!

#### [MODIFY] [color_picker.rs](../../../crates/versyxdesk-app/src/color_picker.rs)
- Accept dynamic anchored `right` / clamped `left` position and `8 px` menu radius (`theme::RADIUS_LG`) from `topbar::popovers` so the Grid & Color Picker popover aligns cleanly under `More` and stays clamped inside narrow (`480–768 px`) windows.

---

### Documentation & Roadmap Sync

#### [MODIFY] [UI-GUIDE.md](../../../docs/UI-GUIDE.md)
- Document the v1.0 two-row 76 px chrome geometry, measured layout resolver + 12 px hysteresis, shared Command Registry, session tab overflow rules, and updated fullscreen control strip.

#### [MODIFY] [ROADMAP.md](../../../docs/ROADMAP.md)
- Track the Title Bar & Session Tabs v1.0 redesign item (`[~]` during implementation → `[x]` on ship).

---

## Verification Plan

### Automated Tests

Run from the repository root (`<repo-root>`):

```powershell
# 1. Typecheck entire workspace
cargo check --locked --workspace

# 2. Run all unit & integration tests (including new topbar/layout.rs, topbar/commands.rs, assets.rs, command_palette.rs tests)
cargo test --locked --workspace

# 3. Strict clippy lint (must pass with 0 warnings)
cargo clippy --locked --workspace --all-targets -- -D warnings
```

**New unit tests to add:**
- `topbar::layout::tests`:
  - Width sweep across `1920, 1440, 1366, 1280, 1093, 1024, 900, 768, 700, 640, 480` px and every breakpoint at `±1 px`: verify `titlebar_used <= client_w`, `session_row_used <= client_w`, contiguous `drag_w >= 48.0`, zero overlap, zero horizontal scroll.
  - Hysteresis stability test: sweep width down 1 px at a time then up 1 px at a time across every transition boundary and assert zero oscillation (promotion strictly waits for `>= 12 px` headroom).
  - Multi-host tab overflow test for 1, 3, 8, and 15 sessions: verify right panel inset never moves, active tab is always visible, `visible.len() + hidden.len() == total`, furthest-from-active + LRU eviction order, and source-order preservation.
  - Similar-name disambiguation test: `BUILD-WIN11-01` vs `BUILD-WIN11-02` preserves distinguishing prefix & suffix; duplicate `HOMESERVER` tabs get stable distinct aliases.
  - Live ownership + active recording priority test: at `1240 px`, `800 px`, and `640 px`, mode collapses to dropdown before Take over, recording indicator, or active host label are sacrificed.
  - DPI scaling sanity test: confirms resolver consumes logical width once (`1366 @ 125% -> 1093`, `1920 @ 150% -> 1280`).
- `topbar::commands::tests`:
  - Availability & disabled-reason parity matrix across Connected Native (Owner / View-Only / Guest / opt-in disabled), Reconnecting, Offline, Watch mode, Direct RDP, Direct VNC, and Sandbox.
  - Cross-check against `command_palette::build_palette_items` to verify parity.
- `state::tests` (pure helper unit tests):
  - Tab close next-selection logic (right neighbor → left neighbor → Home; background close preserves active target).
  - `Esc` priority ordering (active run takeover preempts menus/popovers; idle `Esc` closes topmost local surface first).
  - Recording lifecycle state transitions (`Idle → Starting → Recording → Finishing → Idle` and `Failed` never leaves elapsed timer active).

### Manual & Visual Verification (Isolated Windows Client Acceptance Matrix)

Launch `versyxdesk` in an isolated temp data directory (`$env:VERSYXDESK_DATA_DIR = "$env:TEMP\versyxdesk-v1-qa"`, `$env:VERSYXDESK_PORT = "4691"`) paired with built-in Windows 11 Sandbox and an isolated loopback `versyxdesk-host` (`--bind 127.0.0.1 --port 14685 --data-dir "$env:TEMP\versyxdesk-host-qa"`), and verify all 10 Acceptance Criteria from Section 12:

1. **AC 01 (Resize slowly & rapidly):** Resize across `1920, 1440, 1366, 1280, 1093, 1024, 900, 768, 700, 640, 480` px and `±1 px` around each breakpoint; confirm 76 logical px total height, zero clipping/overlap/wrapping/oscillation.
2. **AC 02 (Multi-DPI & native chrome):** Move window across monitors (or test 100%, 125%, 150%, 200% Windows scaling); verify drag, double-click maximize/restore, right-click system menu, Aero Snap, Snap Layouts, and caption hit targets.
3. **AC 03 (1, 3, and 15 hosts):** Open 1, 3, and 15 sessions (using Sandbox + loopback hosts); confirm right panel buttons stay anchored, active tab stays visible, `"N more ▾"` count and live search results are exact.
4. **AC 04 (Long, similar host names):** Verify `BUILD-…-01` / `BUILD-…-02` clarity, full-name tooltips/focus labels, and selecting/closing hidden tabs from the picker.
5. **AC 05 (Host switch with menu open):** Open Input/Scaling/More/Diagnostics popover, switch tabs (`Ctrl+Tab` or click); confirm old popover closes immediately, zero commands leak to new host, and per-host scale/grid/overlays/chat/shell/draft state returns with each host.
6. **AC 06 (Agent owns input during recording):** Start session video recording + live agent run on `HOMESERVER`; verify Host, Agent owner, `Take over · Esc`, and `00:12:38` remain visible together, `Esc` stops locally and waits for confirmation.
7. **AC 07 (Background run, Home & reconnect):** Detach to Home during an active agent run & recording; confirm title bar surfaces background host name + direct Take over; simulate disconnect/reconnect and confirm remote actions disable and Watch mode never silently escalates.
8. **AC 08 (Live telemetry & recording stability):** Vary RTT/FPS/duration/counts; confirm neighboring buttons never shift horizontally (tabular digits), stale values show `—`, and recording vs error states look unmistakably different.
9. **AC 09 (Command reachability & palette parity):** Reach every original command (`Win`, `Run`, `CAD`, `Clip`, `Fit`/`Fill`/`1:1`, `Display`, `PNG`, `Grab`, `Rec`, `Grid`, `Zones`, `Laser`, `Audio`, `Chat`, `Shell`, `Files`, `Agent`, `Fullscreen`, `Ctrl+K`, `Help`) across primary, overflow, and `Ctrl+K` palette; verify disabled reasons match.
10. **AC 10 (Keyboard, High Contrast & Full screen):** Navigate groups with `Tab`/`Arrows`/`Enter`/`Space`, verify `2 px` inset focus ring, confirm zero remote click-through on outside menu dismiss, test Windows High Contrast theme, and verify Fullscreen control strip keeps Host, Owner, Recording, Warning, Take over, and Exit reachable without pointer hover.
11. **Capture release evidence:** Capture clean borderless screenshots (`capture-docs-screenshots` skill) across all 5 width bands (`1440`, `1180`, `1024`, `800`, `640` px) + active takeover/recording state for the final walkthrough artifact.
