---
name: smoke-test-versyxdesk
description: >-
  Runs isolated end-to-end smoke tests for VersyxDesk (GPUI workbench, headless
  REST/MCP server, Windows 11 Sandbox, and loopback Host Card) without
  polluting user config or live ports. Use after UI, GPUI layout, Sandbox, MCP,
  REST API, or Host Card changes.
---

# Smoke Test VersyxDesk (Isolated QA Runbook)

Follow this runbook to verify VersyxDesk end-to-end without touching `%LOCALAPPDATA%\VersyxDesk`, `%LOCALAPPDATA%\VersyxDesk-Host`, or live port `4685` / `4680`.

## 1. Automated Baseline First

Always run workspace checks before spinning up live processes:

```powershell
cargo check --locked --workspace
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
```

## 2. Isolated REST + MCP Smoke Test (Against Built-in Windows 11 Sandbox)

Launch `versyxdesk-server` (or `versyxdesk`) against a fresh temp directory and dev port (`4690`):

```powershell
cargo build --locked -p versyxdesk-core --bin versyxdesk-server

$tmpData = Join-Path $env:TEMP ("versyxdesk-smoke-" + [guid]::NewGuid().ToString("N").Substring(0, 8))
$env:VERSYXDESK_DATA_DIR = $tmpData
$env:VERSYXDESK_PORT     = "4690"

$proc = Start-Process -FilePath "target\debug\versyxdesk-server.exe" `
  -ArgumentList "--host 127.0.0.1 --port 4690" `
  -PassThru -NoNewWindow
```

Once listening, verify `/api/health`, Sandbox session creation, and Streamable HTTP JSON-RPC 2.0 `/mcp`:

```powershell
$base = "http://127.0.0.1:4690"

# 1. Health check
Invoke-RestMethod "$base/api/health"

# 2. Launch built-in Windows 11 Sandbox session
$sess = Invoke-RestMethod -Method Post -Uri "$base/api/sessions" `
  -ContentType "application/json" -Body '{"hostId":"sandbox-win11"}'
$sid = $sess.session.id

# 3. MCP initialize + tools/list (expect 25 desktop, cooperative & multi-host tools)
Invoke-RestMethod -Method Post -Uri "$base/mcp" -ContentType "application/json" `
  -Body '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"smoke","version":"0.1"}}}'

$tools = Invoke-RestMethod -Method Post -Uri "$base/mcp" -ContentType "application/json" `
  -Body '{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}'
Write-Host "MCP tool count: $($tools.result.tools.Count)"

# 4. MCP desktop_info + desktop_screenshot against the Sandbox session
Invoke-RestMethod -Method Post -Uri "$base/mcp" -ContentType "application/json" `
  -Headers @{ "x-versyxdesk-session" = $sid } `
  -Body '{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"desktop_info","arguments":{}}}'

Invoke-RestMethod -Method Post -Uri "$base/mcp" -ContentType "application/json" `
  -Headers @{ "x-versyxdesk-session" = $sid } `
  -Body '{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"desktop_screenshot","arguments":{"withGrid":true}}}'

# 5. Dispose session
Invoke-RestMethod -Method Delete -Uri "$base/api/sessions/$sid"
```

Verify:
- `tools.Count` equals `25`.
- `desktop_screenshot` succeeds even with zero GUI/WebSocket clients attached (confirms `watch::Sender::send_replace()` invariant).
- Cross-origin `Origin: https://evil.example` or non-loopback `Host:` header is rejected by `security_guard_middleware`.

## 3. Isolated GPUI Workbench & Host Card Visual QA

When touching `crates/versyxdesk-app` or `crates/versyxdesk-host`:

```powershell
# Isolated desktop client
$env:VERSYXDESK_DATA_DIR = "$env:TEMP\versyxdesk-qa-app"
$env:VERSYXDESK_PORT     = "4691"
cargo run --locked -p versyxdesk-app --bin versyxdesk

# Isolated loopback Host Card (never collides with port 4685 or running SYSTEM service)
cargo run --locked -p versyxdesk-host --bin versyxdesk-host -- `
  --bind 127.0.0.1 --port 14685 --data-dir "$env:TEMP\versyxdesk-qa-host"
```

Check manually or via clean borderless screenshots (use the `capture-docs-screenshots` skill):
- **Client workbench:** `Fit` / `Fill` / `1:1` scaling (sidebar must not collapse in `Fill` mode), click coordinate accuracy, keyboard focus reclaim after clicking canvas, Markdown table/code horizontal scroll, Mermaid rendering, and zero flashing console windows (`CREATE_NO_WINDOW`).
- **Host Card:** Live permission tiles, token reveal/copy/rotate, `Transfers Folder`, `Host Log` (opens log or shows toast — never silent failure), `Hide to Tray` / restore, and zero GPUI `RefCell already borrowed` errors in `host.log`.

## 4. Clean Up

Always stop test processes, remove temp data directories, and clear debug build artifacts once verification is complete so disk space is not consumed by stale `target\debug\` builds:

```powershell
if ($proc -and -not $proc.HasExited) { taskkill /PID $proc.Id /T /F | Out-Null }
Remove-Item -Recurse -Force $tmpData -ErrorAction SilentlyContinue

# Reclaim disk space when finished iterating
cargo clean --profile dev
```
