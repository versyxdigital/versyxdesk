---
name: capture-docs-screenshots
description: >-
  Captures clean, borderless, sanitized documentation screenshots of VersyxDesk
  and VersyxDesk-Host GPUI windows on Windows 11 without black DWM shadow
  borders. Use when updating docs/assets/ screenshots or capturing visual QA
  evidence for UI changes.
---

# Capture Clean Borderless Documentation Screenshots

Follow this procedure whenever capturing screenshots of `versyxdesk.exe` or `versyxdesk-host.exe` for `docs/assets/` or visual verification.

## 1. Isolate Config, State & Ports

Never run screenshot sessions against your daily user config or live host port `4685`:

```powershell
# Client workbench
$env:VERSYXDESK_DATA_DIR = "$env:TEMP\versyxdesk-shots-app"
$env:VERSYXDESK_PORT     = "4695"
cargo run --locked --release -p versyxdesk-app --bin versyxdesk

# Host status card (loopback + free port)
cargo run --locked --release -p versyxdesk-host --bin versyxdesk-host -- `
  --bind 127.0.0.1 --port 14685 --data-dir "$env:TEMP\versyxdesk-shots-host"
```

## 2. Sanitize All Visible Content

Before capturing, verify no personal or sensitive data appears in the window:
- Use RFC-5737 documentation IPs (`192.0.2.x`, `198.51.100.x`, `203.0.113.x`) and neutral hostnames (`WORKSTATION-01`, `DEV-WIN11`).
- Keep access tokens masked (`VXD-••••-••••-••••-••••`) or use placeholder `VXD-DEMO-...` values.
- Never show real API keys, OAuth accounts, Tailscale/LAN IPs, or personal usernames.

## 3. Capture Without Windows 11 Black DWM Borders

Windows 11 adds an invisible `8px` left/right/bottom DWM resize shadow border (plus a `1px` top frame hairline) to `GetWindowRect`. Capturing with raw `GetWindowRect` + `PrintWindow(..., PW_RENDERFULLCONTENT)` leaves pure-black `RGB(0, 0, 0)` strips along the left, right, and bottom edges.

Always capture the **client area only**:
- Use `GetClientRect` + `PrintWindow(hwnd, hdc, PW_CLIENTONLY | PW_RENDERFULLCONTENT)` (`0x1 | 0x2 = 0x3`), **or**
- Capture `DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS)` and trim any `1px` top DWM hairline if present.

Never use raw `GetWindowRect` without cropping out the invisible DWM frame.

## 4. Validate Edges & Inspect Visually

After saving PNGs, run a quick pixel check on the outer edges (`x = 0`, `x = width - 1`, `y = height - 1`) to confirm there is no `8px` pure-black `(0, 0, 0)` DWM padding (VersyxDesk's app background is `#060606` = `(6, 6, 6)` and topbar is `#0E0E0E` / `#0D0D0D`), then visually inspect every screenshot using `read_file`.

Standard public repository screenshot targets under `docs/assets/`:
- `docs/assets/mission-control.png`
- `docs/assets/workbench-live.png`
- `docs/assets/controls-guardrails.png`
- `docs/assets/grid-color-picker.png`

Clean up temporary screenshot data dirs, stop any test processes, and clear finished build artifacts (`cargo clean`, or `cargo clean --profile dev` / `cargo clean --release`) once finished to keep disk space clean.
