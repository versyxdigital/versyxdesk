# Fix Antigravity CLI (`agy`) Local Harness Integration

## Goal Description

Fix the Antigravity CLI (`agy`) Local Harness integration in [harness.rs](../../../crates/versyxdesk-core/src/agent/providers/harness.rs) so running a VersyxDesk agent with the `Antigravity` harness preset works reliably across all autonomy modes (`Ask`, `Confirm`, and `Autonomous`).

### Root Cause Analysis (Empirically Verified Against `agy.exe` v1.5.18)

In [harness.rs](../../../crates/versyxdesk-core/src/agent/providers/harness.rs#L1331-L1364), `run_harness_mcp_task_with_coop` currently builds the `agy` invocation as:

```rust
args.extend([
    "-p".into(),
    "--output-format".into(),
    "text".into(),
    "--disable-slash-commands".into(),
    "--sandbox".into(),
]);
if ask_only {
    args.extend(["--mode".into(), "plan".into()]);
} else {
    args.push("--dangerously-skip-permissions".into());
}
```

and pipes `mcp_prompt` over `stdin`. Probing the installed `agy.exe` (v1.5.18) and official Antigravity CLI headless docs revealed **four concrete issues**:

1. **Primary Crash (Exit Code `2` — exact error in screenshot):** Unlike Claude Code's boolean `-p`, `agy`'s `-p` / `--print` flag takes a **string prompt value** and does **not** read `stdin` (even `-p ""` fails with `Error: empty prompt`). Passing `-p` immediately before `--output-format text` causes `agy` to consume `"--output-format"` as the prompt string and abort with:
   > `Error: -p took "--output-format" as its prompt, so the intended prompt was left as an argument and ignored. Attach the prompt to the flag (-p='your prompt') and move --output-format elsewhere on the command line.`
2. **Why `stdin` NDJSON (`stream-json`) is strictly better than `-p=<prompt>` in `argv`:**
   - **Secret Playbook Hygiene:** `mcp_prompt` carries `execution_goal`, which may include interpolated secret playbook parameters (`has_secret_goal`). Passing prompts in `argv` leaks secrets to same-user process inspection (`Win32_Process.CommandLine`, Task Manager, Sysmon/EDR).
   - **Windows CLI Limits:** `mcp_prompt` is multi-line and can grow large with `conversation_context` and cooperative multi-agent instructions. Windows `CreateProcessW` caps command lines at 32,767 characters, and `.cmd`/`.bat` wrapper validation (`validate_windows_batch_args`) blocks newlines and shell metacharacters.
   - **Native `agy` Stdin Protocol:** `agy --input-format stream-json --output-format stream-json` reads one NDJSON turn (`{"event":"user","message":{"content": ...}}\n`) from `stdin`, streams structured `init` / `step_update` / `result` events on `stdout`, and exits `0` cleanly when `stdin` reaches EOF.
3. **Ask Mode Broken & Overly Broad Local Permissions:**
   - Passing `--mode plan` alongside `--disable-slash-commands` emits `warning: --mode plan has no effect while slash command expansion is disabled` and leaves MCP tools in `request-review` mode, where headless `agy` **auto-denies every `versyxdesk` MCP tool call** (`permission check failed for mcp "versyxdesk/...": user denied permission`) and exits `0` with an empty response and non-empty `denied_actions`.
   - Meanwhile, non-Ask mode used `--dangerously-skip-permissions`, auto-approving *all* local tools (shell commands, file writes, web tools, and unrelated user MCP servers) rather than scoping permissions to `versyxdesk` like Claude (`--allowedTools mcp__versyxdesk__*`) and Codex (`--sandbox read-only` + `default_tools_approval_mode="approve"`).
   - Passing an ephemeral owner-ACL `--settings <ws_dir>/session-settings.json` with `trustedWorkspaces: [ws_dir]`, `toolPermission: "request-review"`, and `permissions: { allow: ["mcp(versyxdesk/*)"] }` was empirically verified to allow both lazy schema `read_file` (under `~/.gemini/antigravity-cli/mcp/versyxdesk/`) and `call_mcp_tool` on `versyxdesk/*` while keeping local shell/file-write/other-MCP actions restricted — and VersyxDesk's `/mcp/agent` server already enforces `Ask` read-only filtering and `Confirm` Co-Pilot approvals server-side.
4. **Duplicate MCP Connections Per Run:**
   - `prepare_antigravity_ephemeral_workspace_with_grant` currently writes the identical `versyxdesk` server entry into **both** `.agents/plugins/versyxdesk-session/mcp_config.json` and `.agents/mcp_config.json`, causing `agy` to initialize and connect to `/mcp/agent` **twice** on every run. Writing only the canonical `.agents/mcp_config.json` connects cleanly once.

```mermaid
sequenceDiagram
    participant Runner as "AgentRunner (versyxdesk-core)"
    participant Harness as "harness.rs"
    participant Agy as "agy.exe (stream-json)"
    participant Mcp as "VersyxDesk /mcp/agent"

    Runner->>Harness: "run_harness_mcp_task_with_coop(...)"
    Harness->>Harness: "Create owner-ACL agy-ws-<uuid> (.agents/mcp_config.json + session-settings.json)"
    Harness->>Agy: "spawn --input-format stream-json --output-format stream-json --disable-slash-commands --sandbox --settings ..."
    Harness->>Agy: "stdin: {\"event\":\"user\",\"message\":{\"content\": mcp_prompt}}\\n + EOF"
    Agy->>Mcp: "Single MCP handshake (X-VersyxDesk-Agent-Grant + optional Bearer)"
    loop "Agent Turn"
        Agy->>Mcp: "tools/call (Ask/Confirm/Autonomous enforced server-side)"
        Mcp-->>Agy: "Tool result"
        Agy-->>Harness: "stdout NDJSON step_update (parsed live into concise HUD lines)"
    end
    Agy-->>Harness: "stdout NDJSON result (status, response, error, denied_actions)"
    Harness-->>Runner: "Scrubbed final response or structured Err"
```

---

## User Review Required

> [!IMPORTANT]
> **Least-Privilege Permissions via `--settings` (Replacing `--dangerously-skip-permissions` & `--mode plan`):**
> Under this plan, VersyxDesk stops passing `--dangerously-skip-permissions` (and `--mode plan`) to `agy` by default, and instead passes an ephemeral `--settings <ws_dir>/session-settings.json` with `toolPermission: "request-review"` and `permissions.allow: ["mcp(versyxdesk/*)"]`.
> - **Benefit:** Fixes `Ask` mode (which was previously auto-denying all `versyxdesk` MCP calls), removes the `--mode plan` stderr warning, and protects your local controller PC from unintended local shell/file/other-MCP actions (matching Claude Code's `--allowedTools mcp__versyxdesk__*` and Codex's `--sandbox read-only`).
> - **Escape Hatch:** If you ever want `agy` to also run local commands/edits on the controller PC during a VersyxDesk run, you can still add `--dangerously-skip-permissions` in **Providers -> Local Harness -> Extra CLI Args**.

> [!NOTE]
> **Conflicting `Extra CLI Args` Guard:**
> Because `agy`'s `--input-format stream-json` mode strictly requires `--output-format stream-json` and forbids `-p` / `--print` / `--prompt` (and overriding `--settings` would drop the `mcp(versyxdesk/*)` allow rule), the plan validates `extra_args` for the Antigravity preset and returns a clear error if any of `-p`, `--print`, `--prompt`, `--input-format`, `--output-format`, or `--settings` is specified there. Flags like `--effort high`, `--print-timeout 10m`, `--agent <name>`, `--add-dir <path>`, or `--dangerously-skip-permissions` continue to pass through cleanly.

---

## Proposed Changes

### Local CLI Harness Engine (`crates/versyxdesk-core`)

#### [MODIFY] [harness.rs](../../../crates/versyxdesk-core/src/agent/providers/harness.rs)

1. **Deduplicate ephemeral workspace & write ephemeral `session-settings.json`** in `prepare_antigravity_ephemeral_workspace_with_grant`:
   - Add `pub const ANTIGRAVITY_SESSION_SETTINGS_FILE: &str = "session-settings.json";`.
   - Keep the existing `restrict_path_to_owner(&ws_dir)` owner-only ACL check *before* writing any config files.
   - Write **only** `<ws_dir>/.agents/mcp_config.json` (removing the duplicate `.agents/plugins/versyxdesk-session/{plugin.json, mcp_config.json}` directory that caused double MCP handshakes).
   - Write `<ws_dir>/session-settings.json`:
     ```rust
     let session_settings = json!({
         "trustedWorkspaces": [ws_dir.to_string_lossy().as_ref()],
         "toolPermission": "request-review",
         "permissions": {
             "allow": ["mcp(versyxdesk/*)"]
         }
     });
     std::fs::write(
         ws_dir.join(ANTIGRAVITY_SESSION_SETTINGS_FILE),
         serde_json::to_vec_pretty(&session_settings)
             .map_err(|e| format!("Failed serializing Antigravity session settings: {e}"))?,
     )
     .map_err(|e| format!("Failed writing ephemeral session-settings.json: {e}"))?;
     ```
   - `TempDirGuard` continues cleaning up `ws_dir` (and both files inside it) immediately on drop.

2. **Add pure, unit-testable Antigravity invocation helpers:**
   - `validate_antigravity_extra_args(extra: &[String]) -> Result<(), String>`: rejects `-p`, `--print`, `--prompt`, `--input-format`, `--output-format`, `--settings` (exact match or `flag=...` prefix) with an actionable error message.
   - `build_antigravity_mcp_args(settings_path: &Path, validated_model: Option<&str>, extra: &[String]) -> Result<Vec<String>, String>`:
     ```rust
     validate_antigravity_extra_args(extra)?;
     let mut args = vec![
         "--input-format".into(),
         "stream-json".into(),
         "--output-format".into(),
         "stream-json".into(),
         "--disable-slash-commands".into(),
         "--sandbox".into(),
         "--settings".into(),
         settings_path.to_string_lossy().to_string(),
     ];
     if let Some(m) = validated_model {
         args.extend(["--model".into(), m.to_string()]);
     }
     args.extend(extra.iter().cloned());
     Ok(args)
     ```
   - `build_antigravity_stream_input(prompt: &str) -> Result<String, String>`:
     ```rust
     let mut line = serde_json::to_string(&json!({
         "event": "user",
         "message": { "content": prompt }
     }))
     .map_err(|e| format!("Failed serializing Antigravity stream-json prompt: {e}"))?;
     line.push('\n');
     Ok(line)
     ```

3. **Split `stdout` / `stderr` streaming callbacks & live NDJSON stream parser:**
   - Refactor `run_child_with_streaming` into a thin wrapper over `run_child_with_split_streaming(cmd, stdin_prompt, timeout_ms, on_stdout, on_stderr, abort_rx)` so all existing harness presets keep identical behavior while `HarnessPreset::Antigravity` parses `stdout` NDJSON independently from plain-text `stderr`.
   - Introduce `AntigravityStreamState` (held behind `Arc<std::sync::Mutex<...>>` during the run so every full `stdout` line is parsed *before* `BoundedTail` can truncate large base64 screenshot tool outputs):
     - Tracks `saw_json_event: bool`, `accumulated_text: String` (bounded at `MAX_CAPTURE_BYTES`), `pending_hud_line: String`, and `terminal_result: Option<AntigravityStreamResult>` (`status`, `response`, `error`, `denied_actions`).
     - `ingest_line(&mut self, line: &str) -> Vec<String>` parses each `stdout` NDJSON line and returns concise, human-readable HUD updates (never raw JSON):
       - `event == "step_update"` & `step_type == "tool"` & `state == "ACTIVE"`: emits `MCP: <ToolName>` (for `call_mcp_tool` when `tool_info.parameters.ToolName` is present) or `Tool: <tool_name>`.
       - `event == "step_update"` & `step_type == "tool"` & `state == "ERROR"`: emits `Tool error (<tool_name>): <message>` (bounded).
       - `event == "step_update"` & `step_type == "agent_response"`: appends `text_delta` to `accumulated_text` and emits trimmed complete lines (or flushes on `DONE`) to the HUD.
       - `event == "result"`: captures `status`, `response`, `error`, `denied_actions`; emits `Error: <error>` if `status != "SUCCESS"`.
       - `event == "init"` / `checkpoint` / `user_input`: records `saw_json_event = true` without cluttering the HUD.
   - Add `finalize_antigravity_stream_result(code: i32, state: &AntigravityStreamState, stdout: &str, stderr: &str) -> Result<String, String>`:
     - If `terminal_result` is present and `status != "SUCCESS"`: returns `Err(...)` with `result.error` (falling back to `stderr` / status name) — fixes the existing `if code != 0 && stdout.trim().is_empty()` blind spot where JSON errors on `stdout` were previously returned as `Ok(...)`.
     - If `terminal_result` is present and `status == "SUCCESS"`:
       - Extracts `response` (falling back to `accumulated_text`).
       - If `response` is empty and `!denied_actions.is_empty()`: returns `Err(...)` naming the denied permissions + `stderr` detail instead of silently succeeding.
       - If `response` is empty and `code != 0`: returns `Err(...)` with exit code + `stderr`.
       - Returns `Ok(response)` (or `"Harness (agy) finished cleanly."` if `code == 0` and no denials).
     - If no `terminal_result` was received (e.g., process crash, auth failure, invalid CLI flags):
       - If `code != 0`: returns `Err(format!("Harness exited with code {code}: {detail}"))` preferring `stderr` and falling back to `stdout`.
       - If `code == 0`: falls back to `accumulated_text`, non-JSON `stdout`, or `"Harness (agy) finished cleanly."`.
   - Scrub all HUD output, `stdout`, `stderr`, final `Ok` response, and `Err` messages through `scrub_harness_secrets(..., clean_grant, api_tok)` as before.

4. **Update & expand unit tests in `harness.rs`:**
   - Update `antigravity_ephemeral_workspace_writes_plugin_and_cleans_up_on_drop` (renamed to `antigravity_ephemeral_workspace_writes_mcp_and_settings_and_cleans_up_on_drop`) to assert `.agents/mcp_config.json`, `session-settings.json` (`trustedWorkspaces`, `toolPermission`, `permissions.allow`), absence of duplicate `.agents/plugins/versyxdesk-session`, header values, and cleanup on drop.
   - Add unit tests covering:
     - `build_antigravity_mcp_args` (exact flags, `--model`, valid `extra_args` like `--effort high`, rejection of conflicting flags `-p`/`--print`/`--output-format`/`--input-format`/`--settings`, Windows `.cmd` arg validation).
     - `build_antigravity_stream_input` (valid single-line NDJSON escaping multiline prompts, quotes, backslashes, and Unicode).
     - `AntigravityStreamState` + `finalize_antigravity_stream_result`:
       - Successful multi-step stream (`init` -> `read_file` -> `call_mcp_tool` -> `agent_response` -> `result`) with concise HUD lines and clean final text.
       - Huge `step_update` payload (> `MAX_CAPTURE_BYTES`) still captures terminal `result.response`.
       - Non-zero exit with JSON `ERROR` envelope returns `Err` containing `result.error`.
       - Exit `0` with empty `response` and `denied_actions` returns `Err`.
       - Secret scrubbing of `result.response`, `result.error`, and streamed HUD events.

---

### Documentation (`docs/`)

#### [MODIFY] [ARCHITECTURE.md](../../../docs/ARCHITECTURE.md)

- Update the `agent::providers::*` table entry (line 82) so `harness.rs` accurately describes Antigravity CLI `agy`'s ephemeral `.agents/mcp_config.json` + scoped `--settings` workspace and `stream-json` stdin/stdout transport.

---

## Verification Plan

### Automated Tests

Run from repository root after implementation:

```powershell
cargo check --locked --workspace
cargo test --locked --workspace
cargo clippy --locked --workspace --all-targets -- -D warnings
```

Additionally, run a targeted `versyxdesk-core` integration/smoke check executing `harness::run_harness_mcp_task_with_coop` (or launching isolated `versyxdesk-server` + Sandbox session with `LocalHarness` set to `Antigravity` in a temporary `VERSYXDESK_DATA_DIR` and free `VERSYXDESK_PORT`) against the real installed `agy.exe` to verify end-to-end execution across `Ask` and `Autonomous` modes without touching user config.

### Manual Verification

1. Open **VersyxDesk** -> **Providers** -> **Local Harness** -> select **Antigravity CLI (`agy`)** and a model such as `gemini-4-neon-high` (or leave default).
2. Connect to the built-in Windows 11 Sandbox (or a test host).
3. Run an **Ask** mode prompt (e.g., *"Describe what is currently on the desktop"*) and verify:
   - No `-p` / `--output-format` error occurs.
   - Live HUD shows concise tool status (e.g., `MCP: desktop_screenshot` / `MCP: desktop_inspect_ui`), not raw JSON.
   - Agent reads the desktop via VersyxDesk MCP and returns a clean plain-text answer.
4. Run a **Confirm** or **Autonomous** mode prompt (e.g., *"Open Notepad and type hello"*) and verify:
   - Mutating actions trigger Co-Pilot approval cards in `Confirm` mode and execute cleanly on the remote desktop.
   - Stopping a run mid-flight terminates `agy.exe` cleanly and removes the ephemeral `agy-ws-*` temp folder.
