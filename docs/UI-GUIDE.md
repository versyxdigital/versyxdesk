# VersyxDesk UI & GPUI Engineering Guide

This guide documents the **Versyx Digital** monochrome design system and the **GPUI + `gpui-component`** engineering patterns used across `crates/versyxdesk-app` and `crates/versyxdesk-host`.

---

## 1. Visual Language & Design System (`crates/versyxdesk-app/src/theme.rs`)

VersyxDesk follows Versyx Digital's monochrome dark desktop aesthetic (**"Light is the accent."**) combined with a flat, compact, Zed/JetBrains-style native command bar.

### Surface & Text Palette

| Role | Hex | Helper (`theme.rs`) |
| :--- | :--- | :--- |
| App canvas & viewport stage | `#060606` | `bg_app()`, `bg_stage()` |
| Tab bar & inputs | `#0A0A0A` | `bg_tabbar()`, `bg_input()` |
| Composer bar | `#0C0C0C` | `bg_composer()` |
| Top command bar | `#0E0E0E` | `bg_topbar()` |
| Cards | `#111111` | `bg_card()` |
| Elevated popovers & modals | `#141414` | `bg_elevated()` |
| Hover surfaces & dark-chrome CTAs | `#171717` / `#212121` | `bg_card_hover()`, `bg_pill()`, `bg_pill_hover()` |
| Active selected segment | `#1E1E1E` | `bg_tab_active()` |
| Hairline borders | `#1B1B1B` / `#2F2F2F` | Soft & primary chrome separators |
| Primary / secondary / supporting text | `#ECECEC` / `#BDBDBD` / `#9A9A9A` | High-contrast monochrome hierarchy |
| Functional accents (sparingly) | Emerald `#4ADE80` · Sky `#38BDF8` · Muted Amber `#D9A85C` | Connected/Auto/Live status · Saved Regions & DVR click badges · Protected Zones/Guardrails/CAD/Co-Pilot |

### Typography (`Geist` & `Geist Mono`, Bundled in Binary)

Fonts are embedded at compile time (`crates/versyxdesk-app/assets/fonts/`) and registered via `theme.rs`:

- `UI_FONT = "Geist"`, `MONO_FONT = "Geist Mono"`
- **Multi-script DirectWrite `FontFallbacks` (`theme::ui_font_for_locale`):**
  - Bundled `Geist` and `Geist Mono` cover Western Latin diacritics (`fr`, `it`, `de`, `es`, `pt-BR`), Polish (`ąćęłńóśźż`), and Russian/Ukrainian Cyrillic (`ёЁ`, `іїєґІЇЄҐ`).
  - Root views (`main.rs`, `vault_modal.rs`, `monitor_window.rs`, and `versyxdesk-host/src/ui.rs`) apply `.font(ui_font_for_locale(locale))` so DirectWrite fallbacks inherit through child `.font_family(MONO_FONT)` spans without Han-unification drift (`Ja` → `Yu Gothic UI`/`Meiryo`, `ZhCn` → `Microsoft YaHei UI`, `Ko` → `Malgun Gothic`).
  - Individual Language Picker and Command Palette locale rows also apply `.font(ui_font_for_locale(row_locale))` so Japanese, Simplified Chinese, and Korean names shape with accurate regional fonts even when English is active.
- **Locale-keyed chrome measurement & `gpui-component` sync:**
  - `ChromeMeasureCache` (`topbar/layout.rs`) keys cached DirectWrite advance widths by `(scale_key, locale)` and attaches `font_fallbacks_for_locale(locale)` to each `TextRun`.
  - Live language switches invalidate both `ChromeMeasureCache` and `ChromeLayoutResolver` hysteresis alongside `gpui_component::set_locale(locale.gpui_component_tag())`.
- Disciplined size scale across 1080p, 1440p (2K), and 4K:
  - `TEXT_2XS = 11.0` — Micro uppercase mono badges (`DIRECT`, `VISION`, `MCP`, `LIVE`)
  - `TEXT_XS = 12.0` — Captions, mono metadata, eyebrows, toolbar controls, timestamps
  - `TEXT_SM = 13.0` — Standard UI body, tabs, form labels, buttons, inputs
  - `TEXT_BASE = 14.0` — Card titles, prominent labels
  - `TEXT_LG = 16.0` — Modal titles, Sandbox title
  - `TEXT_DISPLAY = 32.0` — Mission Control hero heading

### Flat Native Toolbar & Control Principles

- **Borderless at rest:** Toolbar buttons stay transparent at rest and show a subtle hover fill rather than surrounding every button with rounded borders.
- **Vertical hairlines separate groups:** Use `1px` vertical separators between functional toolbar groups instead of nested pill containers.
- **Sharp desktop radii (`3–4px`):** Reserve filled backgrounds for active/selected states (`Fit`, `Auto`, active control mode) and use a flush `2px` underline for secondary sidebar tabs (`Agent`, `DVR`, `Controls`, `Providers`).
- **Dark-chrome primary CTAs:** Primary action buttons (`Launch Sandbox`, `Connect`, `Run Agent`, `Save & Use`) use restrained dark-chrome styling rather than glaring solid white fills.
- **Sentence case:** Use `Fit`, `Fill`, `Run`, `Win` (keeping genuine acronyms like `CAD`, `PNG`, `DVR`, `MCP`, `AI` uppercase).

---

## 2. GPUI & Taffy Layout Cookbook (Hard-Won Rules)

### 2.1 Never Use `Display::Block` Around `h_resizable` or Scroll Containers
Taffy 0.9.0 can produce a false-positive `PerformLayout` cache hit on `Block` wrappers during `Fill` scaling, vertically collapsing the sidebar.
- **Always** chain `.flex().flex_col().overflow_hidden()` on every `.flex_1().min_h(px(0.))` container wrapping `h_resizable(...)` or `overflow_y_scrollbar()`.

### 2.2 Paint Video & DVR Frames Directly with `window.paint_image(...)`
Never render live desktop frames or DVR preview thumbnails using `gpui::Img`. `gpui::Img::request_layout` enforces intrinsic aspect-ratio sizing, causing vertical overflow in `Fill` mode and mouse Y-coordinate drift.
- Use custom `gpui::canvas` painting via `window.paint_image(bounds, Corners::default(), render_image, 0, false)` (`viewport.rs` and `sidebar/dvr_tab.rs`).
- Compute exact inverse viewport-to-desktop coordinates using the same rendered `Bounds<Pixels>` across `ScaleMode::Fit`, `ScaleMode::Fill`, and `ScaleMode::Native` (`1:1`).

### 2.3 Zero-Leak `RenderImage` GPU Texture Lifecycle
Every `Arc<gpui::RenderImage>` uploads a Direct3D texture to the GPU.
- Swizzle `RGBA → BGRA` off the UI thread (`background_executor` / `spawn_blocking`).
- **Always** release the previous image via `window.drop_image(prev_img)` whenever replacing a frame or tearing down `DesktopFrameView`. Failing to call `drop_image` leaks gigabytes of VRAM during multi-hour 60 FPS sessions.
- Keep 60 FPS frame swaps inside the isolated `DesktopFrameView` entity so `TopBar`, `Sidebar`, and `Markdown` views do zero work per frame.

### 2.4 `gpui-component 0.5.1` Input & Grid Rules
- **Multi-line textareas:** Always use `.multi_line(true).soft_wrap(true)` wrapped with `theme::styled_textarea(...)` (double `overflow_hidden()` + inner `.appearance(false).h_full().py(px(0.))`). Never use `.auto_grow()` inside a fixed-height container (`InputState::render` only clips horizontally).
- **Single-line inputs:** Use `<Input as gpui::Styled>::h(...)` (inherent `Input::h` is multi-line only), and never chain `.border_color(...)` directly on `Input` (it runs inside `refine_style` and overwrites `focused_border(cx)`).
- **Bi-directional synced inputs (e.g. Color Picker HSV/RGB/Hex):** `InputState::set_value(...)` fires `InputEvent::Change` asynchronously on the next observer flush. Always guard feedback loops with a stored fixed-point last-synced string comparison — never a transient synchronous `bool` flag.
- **CSS Grid cards:** Never put `.overflow_hidden()` on auto-height `grid_cols(...)` cards (it can clip text or shadows), and always pair `.truncate()` with `.w_full()` inside `flex_col()`.

### 2.5 Windows 11 Custom Integrated Title Bar (`topbar.rs`)
The window opens with `TitlebarOptions { appears_transparent: true, .. }`:
- Attach `WindowControlArea::Drag` **only** to empty flexible spacer siblings — never wrap interactive toolbar buttons in a drag region, or clicks are intercepted as `HTCAPTION`.
- Attach `WindowControlArea::Min`, `WindowControlArea::Max`, and `WindowControlArea::Close` to the flush-right caption buttons so Windows 11 Aero Snap and Snap Layouts work natively.

### 2.6 Keyboard Shortcuts & Focus Isolation
- Clicking the remote desktop canvas reclaims keyboard focus from sidebar inputs so keystrokes route straight to the remote Windows host.
- In the AI Agent Chat composer (`sidebar/agent/chat_view.rs`), **`Ctrl+Enter`** submits the prompt (or steers a targeted `@Agent`) via `intercept_keystrokes` + `InputEvent::PressEnter { secondary: true }`, plain `Enter` inserts a newline, **`Ctrl+Shift+N`** starts a new thread, **`/`** opens the Playbook picker, **`@`** addresses a live co-agent (or spawns a new one), and **`Esc`** dismisses active popovers/inline rename/reply chip first before stopping active agent runs.

### 2.7 Markdown Tables & Native Mermaid Diagrams (`markdown.rs`, `mermaid.rs`)
- Agent responses and compact Activity trace drawers render GFM Markdown via `TextView::markdown(...)` with wrapped fenced code blocks (1-click Copy), one-click Copy response buttons, and full cell-level mouse text selection.
- Tables wider than their container render a `12 px` dark-themed horizontal scrollbar rail directly below the table via `TextView::table_actions` (coupled to `gpui-base`'s keyed `("table-scroll", span.start)` `ScrollHandle`). The rail's `Scrollbar` supports thumb drag and track clicks while `ScrollableMask` keeps `Shift + Wheel` and trackpad horizontal swipes working over the table; when a table fits, the rail collapses to `0 px` (scheduling overflow updates from `prepaint` via `window.request_animation_frame()`, since `window.refresh()` is ignored while drawing) while preserving vertical scrolling and cell text selection.
- Fenced ```` ```mermaid ```` blocks render natively in pure Rust via `mermaid.rs` (Flowcharts/Graphs, Sequence diagrams with `alt`/`else`/`opt`/`loop`/notes, State diagrams, Pie charts, and Class/ER diagrams) with per-diagram `Source` / `Diagram` toggle, `Copy`, and horizontal scrollbar containers.

### 2.8 Host Tray Card (`versyxdesk-host/src/ui.rs`, `audit.rs`, `update_ui.rs`, `assets.rs` & `tray.rs`)
- **Flat native layout (`408 × 712`):** Mirrors the desktop client's monochrome system (`4px` control radii, `6px` popover/modal radii, `1px` inset hairline dividers, selective `Geist Mono` for IPs/tokens/fingerprints/timers only, and compact clickable toggle rows instead of nested dashboard tiles). A compact segmented **`Overview | Access | Activity`** bar right below the custom title bar switches between live controls, the **Access** multi-token manager (inline scoped token / expiring guest link creator, live TTL countdown, 1-click Copy Link, Revoke, and per-client Kick), and the scrollable **Session Activity** audit log (tagged with token identity, Copy Audit Summary, and a two-click auto-expiring Clear History button). In Overview, amber **Incoming Connection** Knock-to-Connect cards (auto-restoring/flashing the card with **Approve / Deny** + live countdown), a live **Privacy Curtain active** banner (with 1-click **Disable**), and a **Headless / Virtual Display (VDD)** quick-setup row appear cleanly when applicable. Secondary/lifecycle actions (`Auto-check updates`, `Allow remote updates`, `LAN discovery (mDNS)`, `Remote power actions`, `Dynamic display resize`, `Privacy Curtain mode`, `Require approval to connect`, `Install`/`Start`/`Uninstall SYSTEM service`, `Close Host Card`/`Quit VersyxDesk Host`) and update/release shortcuts live in anchored pure-GPUI footer popovers (`⚙` Settings and `?` Help).
- **Never** invoke Win32 modal dialogs, tray callbacks, or `ShellExecuteW`/`ShellExecuteExW` synchronously inside a GPUI `cx.update(...)` or `Window` borrow — doing so triggers `RefCell already borrowed` panics on Windows. Route tray and OS shell events through channels or dedicated COM STA background threads (`SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI`).
- Keep `versyxdesk-host` UI updates event-driven (signal repaint only when connection count, token, or live permission toggles actually change) so the tray app stays at `0.0%` CPU while idle.

### 2.9 Multi-Window Pop-Outs (`monitor_window.rs`), Session Tabs, Remote Cursors & `WH_KEYBOARD_LL` Grab
- **Zero circular entity leases across windows (GPUI 0.2.2):** Never call `Entity::read(cx)` or re-enter `parent_wb.update(cx, ...)` while either `VersyxDeskWorkbench` or `MonitorWindowView` is already leased on the current stack. Cache cross-window state lock-free (`window_hwnd: isize`, `grab_slot: usize`, `grab_enabled: Arc<AtomicBool>`) in `OpenMonitorWindowEntry`, pass `notify_parent: bool` into `cleanup_before_close`, and return status flags from `handle_grab_event` so parent hook teardown runs *after* the child entity lease ends.
- **Scope process-global keystroke interceptors to the owning window:** `App::intercept_keystrokes` fires across *all* open GPUI windows in the process. Main-window interceptors in `state.rs` must immediately return when `window.window_handle() != main_win_handle` so pop-out monitor windows receive clean keystrokes.
- **Occlude overlays and re-render pop-out status transitions:** Always place `.occlude()` (plus click/scroll stop-propagation) on disconnected/reconnecting/unplugged overlays and floating pills so clicks never bleed through to the remote canvas behind them. Track `(connected, reconnecting, control_mode, mon_dims)` in `MonitorWindowView::poll_tick` so reconnecting at the same resolution always triggers `cx.notify()` and clears the overlay immediately.
- **Session Tab Bar layout stability:** Render the compact `30 px` Session Tab Bar whenever `!wb.sessions.is_empty()` (hidden cleanly in Fullscreen) so opening a second session never shifts vertical viewport bounds, and place the `+` launcher button outside the `.overflow_hidden()` tab strip so it never clips under many open tabs.
- **VRAM discipline across thumbnails, Side-by-Side tiles & pop-outs:** Every `RenderImage` created for Mission Control `320 × 180` session thumbnails, Side-by-Side `secondary_frame_views`, `RemoteCursorView`, and pop-out `DesktopFrameView`s must be explicitly freed with `window.drop_image(prev)` on replacement, session detach, and window close (`on_window_should_close`).

### 2.10 Ghost Action Preview Overlays (`viewport.rs`) & Modular 4-View Agent Sidebar (`sidebar/agent/`)
- **Viewport-aligned Ghost Action Preview:** Spatial pending actions (`Click`, `DoubleClick`, `RightClick`, `MoveMouse`, `Drag`, `Scroll`) render directly on the live desktop `frame_box` (and on the Side-by-Side primary display tile) using the exact same `desktop_to_viewport` coordinate transform as mouse routing. Clamped desktop coordinates prevent out-of-bounds reticles, pill badges clamp inside `frame_box` edges, and guardrail violations shift the preview accent to rose. Non-spatial pending actions (`TypeText`, `PressKey`, `Hotkey`, `ClipboardSet`) mount a compact preview card directly above the bottom-right **Approve / Deny** banner rather than obscuring the center of the remote screen.
- **4-View Secondary Navigation (`Chat | Activity | Board | Playbooks`):** Top `32 px` Context Header (`● HOST` + live co-agent pill + anchored `🛡 MCP Auto ▾` popover), cross-view pinned Emergency Stop & scrollable Pending Approvals strip (`agent_approvals_scroll`), active view body, and fixed `42 px` bottom secondary nav (`2 px` flush top emerald indicator). Each view owns an independent `ScrollHandle` (`agent_feed_scroll`, `agent_activity_scroll`, `agent_board_scroll`, `agent_playbooks_scroll`) wrapped in `.flex().flex_col().overflow_hidden()` + `.vertical_scrollbar(...)` so MCP tool calls in **Activity** never shift **Chat**'s scroll position.
- **Chronological Conversation Threads & Sticky-Bottom Scroll (`chat_view.rs`):** Per-host threads (`newest first` in dropdown, `oldest → newest` messages) render right-aligned user bubbles (with clickable quoted replies & inline code spans) and borderless de-carded assistant turns (`Agent N · Model · HH:MM`, Markdown/Mermaid response, clickable `✓ N steps · Xs ›` summary opening **Activity** filtered to `run_id`). Messages mount directly as children of `.track_scroll(&wb.agent_feed_scroll)` (wrapped in `.contain_text_selection("agent-chat-thread")`) so `pending_chat_scroll_item` + `scroll_to_top_of_item(idx)` jumps cleanly to quoted messages without racing `sync_chat_scroll_state`. When scrolled up, incoming responses preserve the reading offset and surface a floating **`↓ New messages`** pill. The anchored unified dark composer box uses `theme::styled_composer_textarea` (double `overflow_hidden()` + `.appearance(false)`), preserves per-thread drafts across switches via fixed-point programmatic sync, and mounts floating thread/settings overlays at `render_agent_tab` level so short (`620 px`) windows never clip them.
- **Independent Operational Views (`activity_view.rs`, `board_view.rs`, `playbooks_view.rs`):** **Activity** merges `McpActivityRecord` and `AgentStepRecord` entries with `All | MCP Tools | Steps | Errors` filters, run-ID scoping, and expandable args/results/reasoning; **Board** houses the `TEAM N / MAX` roster, FIFO input lease & waiters, inline Co-Agent spawner, claims, notes, and anchored `Steer` input; **Playbooks** houses `Host | All` scope filters, Record-to-Playbook review, Fleet Dispatch (mutually exclusive with Mission Control `launcher.rs`), editor, and parameter runner.

### 2.11 Help & Diagnostics Slide-Over Drawer (`help_drawer.rs`) & Power / Transfer Controls (`controls_tab.rs`)
- **Help, Shortcuts, MCP Quick-Setup & Diagnostics Drawer (`560 px` right-anchored slide-over):** Mount a full-window `.occlude()` backdrop with Left/Right/Middle mouse-down and scroll-wheel `stop_propagation()` so input never leaks to the remote canvas behind the drawer. Keep the scrollable tab content inside a Flex wrapper (`.flex_1().min_h(px(0.)).w_full().flex().flex_col().overflow_hidden()`) around `.size_full().overflow_y_scrollbar()` with padding on the inner `.w_full()` child. Cache the generated Diagnostics preview off the render hot path (recomputing only when the drawer opens, `mask_hosts` toggles, or async `ffmpeg` detection updates) and never run `is_ffmpeg_available()` or HTTP probes inside `render()`. External links in the **About → Resources & Updates** card (including **Help Guides**, GitHub Repo, Releases, and Agent & MCP Docs) route through `open_system_url(...)` (`updater::sanitize_external_url` → `cx.open_url`).
- **Two-Step Confirmed Remote Power Card & Bidirectional Transfers (`sidebar/controls_tab.rs`):** Keep `Lock` / `Sleep` / `Restart` strictly behind a two-step inline confirmation bar (6-second auto-expiry, per-session in-flight guard) and surface active chunked uploads/downloads with live progress bars, `Cancel`/`Resume` buttons, and 1-click **Open Folder** for pulled files saved to `Downloads\VersyxDesk`. Completed, cancelled, and failed cards each include a subtle monochrome dismiss (`×`) button, paired with a compact **Clear** / **Clear finished** summary row above the transfer list. Completed uploads also clear automatically after a `5 s` confirmation window so finished uploads never accumulate.

### 2.12 Display Resize, Privacy Curtain, Knock-to-Connect & Adaptive Video Codec UX
- **Controls Sidebar Cards (`sidebar/controls_tab.rs`):**
  - **Display & Resolution:** Surfaces active mode & DPI (`100–200%`), 1-click **Match Viewport**, discrete resolution presets, **Restore Original**, auto-restore-on-disconnect checkbox, and Headless Virtual Display (VDD) detection status.
  - **Privacy Curtain:** Toggleable blackout switch paired with an optional **Lock local keyboard & mouse** checkbox (noting local `Ctrl+Alt+Esc` / `Ctrl+Alt+Del` always escape).
  - **Video Codec:** Per-session (`session_video_configs`) selector for `Auto` / `Tiles` / `H.264` / `HEVC HW` (showing a helpful tooltip when hardware HEVC is unavailable on either endpoint), bitrate ceiling presets (`Auto` / `3M` / `10M` / `25M`), and the **Lossless LZ4 text polish** checkbox.
- **Viewport Overlays & TopBar Indicators (`viewport.rs`, `topbar.rs`):**
  - **15-second Keep/Revert Display Banner:** Floats non-destructively at the top of the viewport with live countdown and **Keep** / **Revert** buttons whenever a remote mode change awaits confirmation.
  - **Knock-to-Connect Approval Overlay:** Renders a centered amber `.occlude()` approval countdown overlay with **Cancel** button while awaiting host-owner approval — taking visual precedence over the Auto-Reconnect overlay whenever `approval_pending` is active.
  - **TopBar Live Badges:** Shows a clickable amber `"Curtain"` pill while Privacy Curtain is active, a compact **`SSH`** badge with jump-host tooltip when tunneled over SSH, non-owner scoped-access pills (`View-Only`, `Guest · 42m`, `AI Agent`), a Vault lock/shield control opening the **Security Vault & Backup** modal (`vault_modal.rs`), and surfaces the active video codec badge (`HEVC HW` / `H.264 HW` / `H.264` / `LZ4`) right in the telemetry strip and detail popover alongside encoder name and ABR target bitrate.

### 2.13 Security Vault, Encrypted Backups & SSH Jump-Host UX (`vault_modal.rs`, `host_modal.rs`)
- **Full-Window Vault Lock Overlay (`vault_modal.rs`):** When Windows Hello or Master Passphrase lock is active on startup or after manual/idle lock, an `.occlude()` overlay covers the workbench while decrypted secrets stay wiped from RAM and `/api/*` + `/mcp` return `423 Locked`. All WinRT `UserConsentVerifier` and Argon2id unlock work runs off the UI thread (`spawn_blocking` / `tokio_rt`) so GPUI never freezes or triggers COM re-entrancy.
- **2-Tab Security Vault & Backup Modal (`Vault Lock | Backup & Restore`):** Uses GPUI's built-in native Windows STA file pickers (`cx.prompt_for_new_path` / `cx.prompt_for_paths`, zero `rfd` COM MTA conflicts) for exporting and selecting `.vxdbackup` archives, requires a dry-run preview before enabling Merge/Replace restore, and scrubs passphrase `InputState`s on close.
- **Collapsible SSH Jump Host / Bastion Section (`host_modal.rs`):** Houses Jump Host/Port, Username, Private Key (with GPUI native `Browse…` picker + optional passphrase) vs Password pills, Pinned Host Key SHA-256 with async **Probe & Pin**, and `~/.ssh/known_hosts` toggle. Scrubs typed SSH secrets on modal close and resets saved-secret carryover whenever `jump_host` is repointed.

### 2.14 Mission Control Scale, Global `Ctrl+K` Command Palette & Attended Support UX (`launcher.rs`, `command_palette.rs`, `viewport.rs`)
- **Mission Control Organization (`launcher.rs`):** Supports instant live filtering across host name, description, hostname/port, protocol, and `#tags` via `mc_search_input`, clickable tag filter pills (`All` + sorted distinct tags with live counts), persistent **Group by tag** sections (sorted alphabetically by primary tag with **Untagged** last), and opt-in bounded TCP **Status** reachability dots (`Online` emerald with latency, `Sleeping` amber highlighting the 1-click **Wake PC** WoL action, `Offline` muted) with manual **Refresh** and zero idle background polling.
- **Global `Ctrl+K` Command Palette (`command_palette.rs`):** Mounted at the root workbench layer with `.occlude()` and full mouse/scroll/keyboard/Tab stop-propagation, gated out whenever the Vault is locked, another modal/popover is open, or `Grab All Keys` is armed. Pure-Rust tokenized fuzzy search spans Open Sessions, Live Session Controls (Video Recording, Laser/Draw/Clear, Support Chat, Privacy Curtain, Grid, Grab, Relative Mouse, Scale, Control Mode, Fullscreen, Audio, Keyframe, Match Resolution, Reconnect), Saved Targets + 1-click WoL, Custom Key Deck Chords, Playbooks, and Workbench actions with `↑↓` / `Ctrl+N,P` / `Enter` / `Esc` keyboard navigation.
- **Attended Support Viewport Isolation (`viewport.rs`):** Local laser/draw feedback renders inside a dedicated `LocalAnnotationOverlayView` mounted outside `show_overlays` on main-window primary and Side-by-Side canvases (pop-out monitor windows remain pure display canvases sharing the 4-slot `PenCanvasTarget::exclude_rects` contract), while `vp-support-chat-drawer` and `vp-annotation-toolbar` are registered in `PenCanvasTarget::exclude_rects` and stop all keyboard/Tab/modifier propagation so remote desktops never receive leaked input while chatting or annotating.

### 2.15 Two-Row 76 px Title Bar & Session Tabs Chrome (`topbar/{mod,layout,commands,titlebar,session_row,popovers}.rs`)
- **Fixed 76 logical px chrome (`36 px` Title Bar `#0E0F10` + `40 px` Session Row `#151617`):** Both rows span the full client width (including above the open Agent sidebar) in windowed mode down to `480 × 420` minimum window size (`window_min_size`), with remote content always starting at `y = 76`. Below `680 px`, an open Agent sidebar switches cleanly to a right-anchored `.occlude()` overlay drawer so `h_resizable` never crushes the viewport.
- **Measured GPUI Layout Resolver + `12 px` Hysteresis (`topbar/layout.rs`):** Reads `window.viewport_size().width` once (never double-scaling by DPI), caches DirectWrite text widths via `window.text_system().shape_line(...)`, collapses immediately on overflow, and requires `+12 px` headroom before promoting back up a density tier. Guarantees a `>= 48 px` contiguous `WindowControlArea::Drag` region (`96 px` preferred), keeps right-anchored panel toggles (`Audio`, `Chat`, `Shell`, `Files`, `Agent`, `Fullscreen`) at a stable `8 px` right inset across 1–16 open tabs, evicts furthest-from-active tabs first (LRU tie-broken) into the searchable `"N more ▾"` picker, and applies smart prefix…suffix disambiguation (`BUILD-…-01`, `BUILD-…-02`) plus `#N`/endpoint aliases for duplicate host names.
- **Shared Command Registry & Palette Parity (`topbar/commands.rs`):** Single source of truth for command eligibility and disabled reasons across toolbar controls, `Input`/`Scaling`/`More` menus, the `?` Help menu, and `Ctrl+K` Command Palette, re-verifying `active_session_id` at dispatch time so stale clicks never leak across host switches. The `?` Help menu's **Help Guides** entry (with trailing `IconName::ExternalLink`) mirrors into `< 900 px` `More (···)` overflow and keyboard navigation via `HELP_MENU_COMMANDS` (`topbar/popovers.rs`).
- **Live Ownership, Recording, Keyboard & Fullscreen (`state.rs`, `viewport.rs`):** Active-run / active-lease `Esc` human takeover takes priority ahead of local menus/popovers and tracks pending/retry acknowledgement; Recording tracks `Starting…` → tabular `HH:MM:SS` / `REC` → `Finishing…` (distinct from error cues); `F6` / `Tab` / `Arrows` / `Enter` / `Shift+F10` provide keyboard chrome navigation with `2 px` inset focus rings and Windows High Contrast system-color adaptation; and Fullscreen keeps a compact non-hover top-center strip with Host, Connection Warning, Agent Owner + `Take over · Esc`, Recording timer, and `Exit (F11)`.

### 2.16 Full UI String Externalization, European Locales & `+35%` Pseudo-Locale Hardening
- **Typed `MsgKey` catalog (`i18n/keys.rs` & `locales/*.json`):** Every human-facing string across `versyxdesk-app`, `versyxdesk-host`, and Core copy (`playbooks.rs`, `updater.rs`, `dvr_export.rs`) resolves through 2,690 compile-time `MsgKey` entries with `t()`, single-pass named `{placeholder}` interpolation (`t_fmt()`), and 4-form CLDR plurals (`t_plural()`). Nine locales are active in production pickers (**English**, **French**, **Italian**, **German**, **Polish**, **Spanish**, **Portuguese (Brazil)**, **Russian**, and **Ukrainian**), loaded lazily via `LazyLock<IndexedCatalog>` and aligned to [docs/LOCALIZATION-GLOSSARY.md](LOCALIZATION-GLOSSARY.md). Avoid concatenating translated sentence fragments so languages with different word orders translate cleanly without Rust edits.
- **Multi-script typography & bilingual search:** Bundled `Geist` and `Geist Mono` natively cover Latin extended characters, Polish diacritics (`ą ć ę ł ń ó ś ź ż`), and Russian/Ukrainian Cyrillic. For built-in widget chrome, `fr`, `es`, `pt-BR`, `ru`, and `uk` pass straight through to `gpui_component::set_locale(...)`, while `de`, `it`, and `pl` fall back safely to `en`. `Ctrl+K` Command Palette items and Agent composer `/` Playbook or `@` Co-Agent menus display localized text while keeping canonical English terms searchable. When the user changes display language, Client (`state.rs`) and Host Card (`versyxdesk-host/src/ui.rs`) refresh open `InputState` placeholders asynchronously via `window.defer(...)` to avoid GPUI `RefCell` re-entrancy.
- **Layout safety under verbose European locales & `+35%` expansion:** Test narrow client windows (`480 × 420`) and the fixed `408 × 712` Host Card under verbose European locales (`de`, `fr`, `pl`, `ru`, `uk`) and `qps-ploc` (`VERSYXDESK_ENABLE_PSEUDO_LOCALE=1`). Keep `.min_w_0()` and `.truncate()` on flexible labels, `.whitespace_nowrap()` on short badges and action pills, and `.flex_wrap()` on button rows so expanded strings never clip or squeeze the `>= 48 px` Title Bar drag spacer.
- **What stays canonical English:** Keep user-authored content (host names, chat threads, LLM output, terminal streams, and remote paths) verbatim. Keep protocol and storage contracts untranslated: the 25 MCP tools, Native v2 wire notices and enums, REST/config JSON keys, persisted `audit-history.json`, and `builtin-*` Playbook IDs. Diagnostics technical bundle keys, MCP setup snippets, and `tracing` logs also stay English. Keep the 5×7 bitmap DVR HUD ASCII-safe while localizing Markdown DVR audit logs in full UTF-8.
