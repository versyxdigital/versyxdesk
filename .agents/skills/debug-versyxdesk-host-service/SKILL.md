---
name: debug-versyxdesk-host-service
description: >-
  Diagnoses VersyxDesk-Host issues on Windows including SYSTEM service mode,
  Session-0/Session-1 worker supervision, Named Pipe IPC, UAC/Lock Screen
  capture transitions, DXGI/GDI fallback, Host Card tray actions, and ACL
  permissions. Use when debugging versyxdesk-host bugs or live host issues.
---

# Debug VersyxDesk-Host & `SYSTEM` Service Mode

Use this non-destructive diagnostic runbook when investigating `crates/versyxdesk-host` issues.

> **Security rules:**
> - Never print, log, or commit the host `accessToken`, `host.json`, or `host-key.der`. Always redact `accessToken` when inspecting IPC output.
> - Never loosen NTFS ACLs on `%ProgramData%\VersyxDesk-Host` — it is intentionally restricted to `NT AUTHORITY\SYSTEM` and `BUILTIN\Administrators` only.

## 1. Inspect Service Topology & Running Host Processes

In `SYSTEM` service mode, expect up to **three** `VersyxDesk-Host.exe` processes:
1. **Session 0 (`SYSTEM`):** SCM supervisor (`--service --data-dir ...`) from `%ProgramFiles%\VersyxDesk\VersyxDesk-Host.exe`.
2. **Active Console Session (e.g. Session 1, `SYSTEM`):** Streaming worker (`--session-worker --data-dir ...`) spawned by the supervisor via `CreateProcessAsUserW` in a `KILL_ON_JOB_CLOSE` Job Object.
3. **Interactive User Session (Standard/Unelevated):** GPUI Host Card tray controller attached to `\\.\pipe\VersyxDeskHostControl`.

```powershell
# Service registration & state
Get-CimInstance Win32_Service -Filter "Name='VersyxDeskHost'" |
  Format-List Name, State, StartMode, StartName, PathName

# Running host processes & sessions
Get-Process -Name "VersyxDesk-Host" -ErrorAction SilentlyContinue |
  Select-Object Id, SessionId, StartTime, Path | Format-Table -AutoSize

# Check if installed binaries match the workspace release build
Get-FileHash "target\release\versyxdesk-host.exe",
  "$env:ProgramFiles\VersyxDesk\VersyxDesk-Host.exe" -ErrorAction SilentlyContinue |
  Format-List Path, Hash
```

If the service binary hash lags behind your local release build, newly added IPC commands (such as `read_log`) won't be handled until the service is upgraded via an elevated `VersyxDesk-Host.exe --install-service`.

## 2. Probe Local IPC Safely (`\\.\pipe\VersyxDeskHostControl`)

The pipe uses a 4-byte big-endian length prefix + UTF-8 JSON body (`crates/versyxdesk-host/src/ipc.rs`) and grants `SYSTEM`, `Administrators`, and local `Interactive Users` (`PIPE_REJECT_REMOTE_CLIENTS`).

```powershell
function Invoke-HostIpc([string]$JsonPayload) {
  $pipe = New-Object System.IO.Pipes.NamedPipeClientStream(".", "VersyxDeskHostControl", [System.IO.Pipes.PipeDirection]::InOut)
  try {
    $pipe.Connect(1500)
    $req = [System.Text.Encoding]::UTF8.GetBytes($JsonPayload)
    $len = [BitConverter]::GetBytes([System.Net.IPAddress]::HostToNetworkOrder($req.Length))
    $pipe.Write($len, 0, 4)
    $pipe.Write($req, 0, $req.Length)
    $pipe.Flush()

    $hdr = New-Object byte[] 4
    $off = 0
    while ($off -lt 4) {
      $n = $pipe.Read($hdr, $off, 4 - $off)
      if ($n -le 0) { throw "Unexpected EOF reading IPC header" }
      $off += $n
    }
    $respLen = [System.Net.IPAddress]::NetworkToHostOrder([BitConverter]::ToInt32($hdr, 0))
    if ($respLen -le 0 -or $respLen -gt 2097152) {
      throw "Invalid IPC response length: $respLen"
    }
    $body = New-Object byte[] $respLen
    $off = 0
    while ($off -lt $respLen) {
      $n = $pipe.Read($body, $off, $respLen - $off)
      if ($n -le 0) { throw "Unexpected EOF reading IPC body" }
      $off += $n
    }
    return ([System.Text.Encoding]::UTF8.GetString($body) | ConvertFrom-Json)
  } finally {
    $pipe.Dispose()
  }
}

# 1. Inspect live snapshot (always redact accessToken!)
$state = Invoke-HostIpc '{"cmd":"get_state"}'
$state.snapshot.accessToken = "<REDACTED>"
$state.snapshot | Format-List hostName, connectIp, listenPort, transfersDir, logPath, runningAsService, activeDesktop, allowInput, allowClipboard, allowFiles, pauseScreen

# 2. Fetch recent host.log tail over IPC (works unelevated even when ProgramData is locked)
$log = Invoke-HostIpc '{"cmd":"read_log","max_bytes":16384}'
if ($log.status -eq "log") { $log.content } else { $log }
```

## 3. Common Failure Areas & Code Map

| Symptom | Where to Inspect | What to Check |
| :--- | :--- | :--- |
| UAC / Lock Screen freezes or pauses | `desktop_switch.rs`, `main.rs` (`run_capture_thread`), `input.rs` | `OpenInputDesktop` + `SetThreadDesktop` switching between `Default` and `Winlogon`; `SoftwareSASGeneration` bit 0 under `HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System` for `Ctrl+Alt+Del`. |
| Black screen or DXGI errors | `capture.rs`, `main.rs` | `DXGI_ERROR_ACCESS_LOST` triggering desktop reattach and GDI fallback, then 5s upgrade back to DXGI once on `Default`. |
| Host Card button does nothing or panics | `ui.rs`, `tray.rs` | Never call Win32 shell/tray APIs synchronously inside GPUI `cx.update(...)` (`RefCell` re-entrancy). Verify COM STA `ShellExecuteExW` (`SEE_MASK_NOASYNC \| SEE_MASK_FLAG_NO_UI`), `AssocQueryStringW` `.log` check, `notepad.exe` fallback, and `IpcRequest::ReadLog` snapshot fallback. |
| Port `4685` bind conflicts | `main.rs` (`main`), `service.rs` | Standalone host and `SYSTEM` service worker both bind `4685`; normal GUI launch should attach via `ipc::probe_service_ipc()` when the service is running. |
| ACL errors in `%ProgramData%\VersyxDesk-Host` | `desktop_switch.rs` (`restrict_service_data_dir`), `main.rs` (`load_or_create_host_config`) | Verify `host.json` and `host-key.der` stay `SYSTEM` + `Administrators` only (`icacls "%ProgramData%\VersyxDesk-Host"`). Do not weaken ACLs to fix unelevated UI reads; route read-only UI access through `ipc.rs`. |

## 4. Safe Isolated Reproduction

When testing host changes locally without touching the live service or port `4685`, always pass `--bind`, `--port`, and `--data-dir`:

```powershell
$tmpHost = Join-Path $env:TEMP ("versyxdesk-host-dbg-" + [guid]::NewGuid().ToString("N").Substring(0, 8))
cargo run --locked -p versyxdesk-host --bin versyxdesk-host -- `
  --bind 127.0.0.1 --port 14685 --data-dir $tmpHost
```

Remember to remove `$tmpHost` after testing.
