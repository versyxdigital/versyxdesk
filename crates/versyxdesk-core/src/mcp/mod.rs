pub mod sse;

use crate::agent::runner::{AGENT_RUNNER, HarnessMcpGrantInfo};
use crate::desktop::coop::{
    LeaseCursorTag, MAX_AGENTS_PER_SESSION_HARD_CAP, PRE_OBSERVE_LEASE_WAIT_MS,
    agent_color_for_label, check_action_workspace_bounds, sanitize_agent_label,
};
use crate::desktop::session_manager::{
    ActionExecError, DesktopSession, MAX_CONCURRENT_SESSIONS, PreparedSemanticAction,
    SESSION_MANAGER, format_action_label, format_action_label_redacted,
    is_action_password_sensitive, redact_action_text_payload,
};
use crate::desktop::ui_tree::{MAX_UI_DEPTH, MAX_UI_NODES};
use crate::desktop::visual_diff::{PartialRegion, normalize_region};
use crate::mcp::sse::{MCP_SSE_REGISTRY, VersyxResourceUri, parse_versyx_resource_uri};
use crate::store::config::{CONFIG_STORE, ConfigStore};
use crate::types::{
    ActionSequenceStepInput, ActionSource, AgentWindowTarget, AutonomyMode, CapturedScreenshot,
    CoopBoardKind, DesktopAction, HostProtocol, MouseButton, NewlineMode, OcrFallbackMode,
    SavedRegion, ScreenRegion, ScreenshotScope, SpawnCoAgentSpec, TypeMethod, UiInspectOptions,
    UiInspectScope, VisualWaitMode, VisualWaitOptions,
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub fn mcp_tool_definitions() -> Value {
    let mut tools = json!([
        {
            "name": "desktop_list_hosts",
            "description": "List all saved Windows hosts configured in VersyxDesk (sanitized — never exposes passwords, access tokens, or credentials) along with active session IDs bound to each host and sandbox availability. Works from a cold start with zero open sessions.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "protocol": {
                        "type": "string",
                        "enum": ["native", "rdp", "vnc", "sandbox"],
                        "description": "Optional protocol filter"
                    }
                }
            }
        },
        {
            "name": "desktop_list_sessions",
            "description": "List all live VersyxDesk remote desktop sessions across connected Windows hosts, including sessionId, hostId, hostName, protocol, connection status, dimensions, monitors, controlMode, mcpApprovalMode, and isActive. Works with zero or many open sessions.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "hostId": {
                        "type": "string",
                        "description": "Optional saved host ID filter"
                    }
                }
            }
        },
        {
            "name": "desktop_connect_host",
            "description": "Connect to an already-saved Windows host in VersyxDesk by hostId or unique hostName (never accepts unsaved hostnames, IPs, ports, or credentials). Reuses an existing live session by default and waits briefly for initial connection and first-frame readiness.",
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "hostId": { "type": "string", "description": "Saved host ID from desktop_list_hosts (preferred)" },
                    "hostName": { "type": "string", "description": "Exact saved host name (case-insensitive; fails if ambiguous)" },
                    "reuseExisting": { "type": "boolean", "description": "Reuse an existing live session for this host if already open (default true)" },
                    "activate": { "type": "boolean", "description": "Set this session as VersyxDesk's default active session for subsequent calls omitting sessionId (default true)" },
                    "waitMs": { "type": "number", "description": "Milliseconds to wait for connection and first frame (0..15000, default 5000)" },
                    "width": { "type": "number", "description": "Optional requested desktop width (640..4096)" },
                    "height": { "type": "number", "description": "Optional requested desktop height (480..2160)" }
                }
            }
        },
        {
            "name": "desktop_info",
            "description": "Inspect the active VersyxDesk remote Windows desktop session, dimensions, control mode, MCP approval mode, saved regions, and recent recorded actions.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "sessionId": { "type": "string", "description": "Optional explicit VersyxDesk session ID" }
                }
            }
        },
        {
            "name": "desktop_screenshot",
            "description": "Capture a live PNG screenshot of the remote Windows desktop (with optional cyan coordinate grid and optional 1:1 cropped region / regionName).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "sessionId": { "type": "string" },
                    "withGrid": { "type": "boolean", "description": "Overlay cyan 100px native coordinate grid (default true)" },
                    "gridStep": { "type": "number", "description": "Grid spacing in desktop pixels (50..400, default 100)" },
                    "maxWidth": { "type": "number", "description": "Optional max pixel width; omit for 1:1 on regions" },
                    "region": {
                        "type": "object",
                        "properties": {
                            "x": { "type": "number" },
                            "y": { "type": "number" },
                            "width": { "type": "number" },
                            "height": { "type": "number" }
                        }
                    },
                    "regionName": { "type": "string", "description": "Saved region name from desktop_regions" }
                }
            }
        },
        {
            "name": "desktop_inspect_ui",
            "description": "Inspect the live Windows UI Automation tree (buttons, inputs, labels, menus, focus, and exact click centers cx/cy) with automatic local offline Windows OCR fallback for RDP/VNC/canvas/DirectX apps. Password field values are always redacted.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "sessionId": { "type": "string" },
                    "scope": { "type": "string", "enum": ["foreground", "desktop", "point"], "description": "UI tree root: active window ('foreground', default), top-level windows ('desktop'), or hit-test at pointX/pointY ('point')" },
                    "maxDepth": { "type": "number", "description": "Maximum tree traversal depth (1..12, default 6)" },
                    "maxNodes": { "type": "number", "description": "Maximum UI nodes returned (1..600, default 250)" },
                    "includeOffscreen": { "type": "boolean", "description": "Include offscreen elements (default false)" },
                    "pointX": { "type": "number", "description": "Desktop X coordinate for scope='point'" },
                    "pointY": { "type": "number", "description": "Desktop Y coordinate for scope='point'" },
                    "region": {
                        "type": "object",
                        "properties": {
                            "x": { "type": "number" },
                            "y": { "type": "number" },
                            "width": { "type": "number" },
                            "height": { "type": "number" }
                        }
                    },
                    "regionName": { "type": "string", "description": "Saved region name from desktop_regions to filter UI nodes & crop OCR" },
                    "ocrFallback": { "type": "string", "enum": ["auto", "always", "off"], "description": "Local Windows OCR mode: 'auto' (default, runs when UIA is unavailable or sparse), 'always', or 'off'" },
                    "ocrIncludeWords": { "type": "boolean", "description": "Include per-word bounding boxes in OCR lines (default false)" },
                    "filterText": { "type": "string", "description": "Optional case-insensitive substring filter applied to UI nodes and OCR lines" },
                    "roles": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Optional list of control roles to keep (e.g. [\"button\", \"edit\", \"menuitem\"])"
                    }
                }
            }
        },
        {
            "name": "desktop_click_element",
            "description": "Atomically resolve a live Windows UI Automation control (or local Windows OCR text fallback) by nodeId or { role, name, automationId } right before clicking — cutting vision tokens and preventing layout-shift misclicks while enforcing Protected Zones and Ghost Action Previews.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "sessionId": { "type": "string" },
                    "nodeId": { "type": "string", "description": "Node ID from a prior desktop_inspect_ui response (re-resolved live before clicking)" },
                    "role": { "type": "string", "description": "Control role (button, edit, menuitem, checkbox, radio, combobox, hyperlink, tabitem, listitem, etc.)" },
                    "name": { "type": "string", "description": "Control name/label or OCR text to match" },
                    "automationId": { "type": "string", "description": "Optional Win32/UIA AutomationId" },
                    "matchMode": { "type": "string", "enum": ["contains", "exact", "starts_with"], "description": "Name matching mode (default 'contains')" },
                    "index": { "type": "number", "description": "0-based match index when multiple controls match (default 0)" },
                    "scope": { "type": "string", "enum": ["foreground", "desktop"], "description": "UI tree scope (default 'foreground')" },
                    "region": {
                        "type": "object",
                        "properties": {
                            "x": { "type": "number" },
                            "y": { "type": "number" },
                            "width": { "type": "number" },
                            "height": { "type": "number" }
                        }
                    },
                    "regionName": { "type": "string", "description": "Optional saved region name to narrow resolution" },
                    "ocrFallback": { "type": "string", "enum": ["auto", "always", "off"], "description": "Local Windows OCR fallback mode (default 'auto')" },
                    "button": { "type": "string", "enum": ["left", "right", "middle"], "description": "Mouse button (default 'left')" },
                    "doubleClick": { "type": "boolean", "description": "Double-click the resolved control (default false)" },
                    "fallbackX": { "type": "number", "description": "Optional fallback desktop X coordinate if semantic resolution fails" },
                    "fallbackY": { "type": "number", "description": "Optional fallback desktop Y coordinate if semantic resolution fails" }
                }
            }
        },
        {
            "name": "desktop_type_element",
            "description": "Atomically resolve a live Windows UI Automation input control by nodeId or { role, name, automationId }, click to focus it, optionally clear existing text, and type or paste text — enforcing Protected Zones, Ghost Action Previews, and password field redaction.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "sessionId": { "type": "string" },
                    "nodeId": { "type": "string", "description": "Node ID from a prior desktop_inspect_ui response" },
                    "role": { "type": "string", "description": "Control role (e.g. 'edit', 'combobox', 'document')" },
                    "name": { "type": "string", "description": "Control label or OCR text to match" },
                    "automationId": { "type": "string", "description": "Optional Win32/UIA AutomationId" },
                    "matchMode": { "type": "string", "enum": ["contains", "exact", "starts_with"] },
                    "index": { "type": "number" },
                    "scope": { "type": "string", "enum": ["foreground", "desktop"] },
                    "region": {
                        "type": "object",
                        "properties": {
                            "x": { "type": "number" },
                            "y": { "type": "number" },
                            "width": { "type": "number" },
                            "height": { "type": "number" }
                        }
                    },
                    "regionName": { "type": "string" },
                    "ocrFallback": { "type": "string", "enum": ["auto", "always", "off"] },
                    "text": { "type": "string", "description": "Text to type or paste into the resolved control" },
                    "clearFirst": { "type": "boolean", "description": "Select all (Ctrl+A) and Backspace before typing (default false)" },
                    "submit": { "type": "boolean", "description": "Press Enter after typing (default false)" },
                    "newlineMode": { "type": "string", "enum": ["shift_enter", "enter"] },
                    "method": { "type": "string", "enum": ["keys", "paste"] },
                    "restoreClipboard": { "type": "boolean" },
                    "fallbackX": { "type": "number" },
                    "fallbackY": { "type": "number" }
                },
                "required": ["text"]
            }
        },
        {
            "name": "desktop_wait_for_change",
            "description": "Wait for pixels in the desktop or a watched region to change (mode: 'change') or change and stabilize (mode: 'change_then_settle'), filtering blinking carets by default.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "sessionId": { "type": "string" },
                    "mode": { "type": "string", "enum": ["change", "change_then_settle"] },
                    "region": { "type": "object" },
                    "regionName": { "type": "string" },
                    "timeoutMs": { "type": "number" },
                    "settleMs": { "type": "number" },
                    "pollIntervalMs": { "type": "number" },
                    "pixelDeltaThreshold": { "type": "number" },
                    "minChangedPixels": { "type": "number" },
                    "minChangePercent": { "type": "number" },
                    "ignoreCaret": { "type": "boolean" },
                    "withGrid": { "type": "boolean" },
                    "screenshotScope": { "type": "string", "enum": ["region", "full"] },
                    "maxWidth": { "type": "number" }
                }
            }
        },
        {
            "name": "desktop_action_sequence",
            "description": "Execute a bounded 1-8 step desktop micro-sequence in a single MCP turn with optional pauseBeforeSubmit (default true), immediate stop on invalid/guardrail-blocked step, and final checkpoint PNG.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "sessionId": { "type": "string" },
                    "steps": {
                        "type": "array",
                        "minItems": 1,
                        "maxItems": 8,
                        "items": { "type": "object" }
                    },
                    "pauseBeforeSubmit": { "type": "boolean", "description": "Stop before submit Enter actions so caller inspects draft first (default true)" },
                    "settleMs": { "type": "number" },
                    "checkpointWithGrid": { "type": "boolean" },
                    "checkpointRegion": { "type": "object" },
                    "checkpointRegionName": { "type": "string" },
                    "checkpointMaxWidth": { "type": "number" }
                },
                "required": ["steps"]
            }
        },
        {
            "name": "desktop_regions",
            "description": "List, save, or delete named screen regions on the active host so screenshot and wait tools can refer to UI areas by name.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "sessionId": { "type": "string" },
                    "action": { "type": "string", "enum": ["list", "save", "delete"] },
                    "name": { "type": "string" },
                    "description": { "type": "string" },
                    "x": { "type": "number" },
                    "y": { "type": "number" },
                    "width": { "type": "number" },
                    "height": { "type": "number" }
                },
                "required": ["action"]
            }
        },
        {
            "name": "desktop_files",
            "description": "List, write, or read files in the host's VersyxDesk shared transfer folder (path traversal blocked, max 25 MB).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "sessionId": { "type": "string" },
                    "action": { "type": "string", "enum": ["list", "write", "read"] },
                    "filename": { "type": "string" },
                    "content": { "type": "string" },
                    "encoding": { "type": "string", "enum": ["utf8", "base64"] }
                },
                "required": ["action"]
            }
        },
        {
            "name": "desktop_click",
            "description": "Click mouse at native desktop coordinates (x, y).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "sessionId": { "type": "string" },
                    "x": { "type": "number" },
                    "y": { "type": "number" },
                    "button": { "type": "string", "enum": ["left", "right", "middle"] }
                },
                "required": ["x", "y"]
            }
        },
        {
            "name": "desktop_double_click",
            "description": "Double-click mouse at native desktop coordinates (x, y).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "sessionId": { "type": "string" },
                    "x": { "type": "number" },
                    "y": { "type": "number" }
                },
                "required": ["x", "y"]
            }
        },
        {
            "name": "desktop_right_click",
            "description": "Right-click mouse at native desktop coordinates (x, y).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "sessionId": { "type": "string" },
                    "x": { "type": "number" },
                    "y": { "type": "number" }
                },
                "required": ["x", "y"]
            }
        },
        {
            "name": "desktop_drag",
            "description": "Drag with left button from (fromX, fromY) to (toX, toY).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "sessionId": { "type": "string" },
                    "fromX": { "type": "number" },
                    "fromY": { "type": "number" },
                    "toX": { "type": "number" },
                    "toY": { "type": "number" }
                },
                "required": ["fromX", "fromY", "toX", "toY"]
            }
        },
        {
            "name": "desktop_scroll",
            "description": "Scroll mouse wheel at (x, y). Negative deltaY scrolls up, positive deltaY scrolls down.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "sessionId": { "type": "string" },
                    "x": { "type": "number" },
                    "y": { "type": "number" },
                    "deltaY": { "type": "number" }
                },
                "required": ["x", "y", "deltaY"]
            }
        },
        {
            "name": "desktop_type",
            "description": "Type text via Shift-aware X11 keysyms (or clipboard paste if method='paste'). Default newlineMode is shift_enter.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "sessionId": { "type": "string" },
                    "text": { "type": "string" },
                    "submit": { "type": "boolean" },
                    "newlineMode": { "type": "string", "enum": ["shift_enter", "enter"] },
                    "method": { "type": "string", "enum": ["keys", "paste"] },
                    "restoreClipboard": { "type": "boolean" }
                },
                "required": ["text"]
            }
        },
        {
            "name": "desktop_paste",
            "description": "Instantly paste multi-line Unicode text into the focused Windows control via VersyxDesk clipboard + Ctrl+V.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "sessionId": { "type": "string" },
                    "text": { "type": "string" },
                    "submit": { "type": "boolean" },
                    "restoreClipboard": { "type": "boolean" }
                },
                "required": ["text"]
            }
        },
        {
            "name": "desktop_press_key",
            "description": "Press a single key by name (Enter, Escape, Tab, Backspace, Delete, Win, F5, Up, Down, Left, Right).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "sessionId": { "type": "string" },
                    "key": { "type": "string" }
                },
                "required": ["key"]
            }
        },
        {
            "name": "desktop_hotkey",
            "description": "Press a Windows hotkey combo such as [\"win\", \"r\"], [\"ctrl\", \"c\"], [\"ctrl\", \"v\"], [\"alt\", \"f4\"]. Blocked by host guardrails (e.g. win+l).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "sessionId": { "type": "string" },
                    "keys": {
                        "type": "array",
                        "items": { "type": "string" }
                    }
                },
                "required": ["keys"]
            }
        },
        {
            "name": "desktop_clipboard",
            "description": "Get or set the remote Windows clipboard text synced through VersyxDesk.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "sessionId": { "type": "string" },
                    "text": { "type": "string", "description": "If omitted, returns the current clipboard contents; if provided, sets the clipboard." }
                }
            }
        }
    ]);
    if let Some(arr) = tools.as_array_mut() {
        arr.extend([
            json!({
                "name": "desktop_list_windows",
                "description": "Read-only: list visible top-level application windows (hwnd, title, processName, bounding rect, focused/minimized flags) on Windows Sandbox or Versyx Native v0.1.24+ hosts, along with current inputEpoch and frameSeq.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "sessionId": { "type": "string" }
                    }
                }
            }),
            json!({
                "name": "desktop_focus_window",
                "description": "Restore and bring a specific top-level window (by hwnd from desktop_list_windows) to the foreground inside the session's FIFO input lease. Subject to MCP Co-Pilot approval and host allow_input permissions.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "sessionId": { "type": "string" },
                        "hwnd": { "type": "integer", "minimum": 1, "description": "Non-zero top-level window handle returned by desktop_list_windows." },
                        "expectedInputEpoch": { "type": "integer", "minimum": 0, "description": "Optional inputEpoch freshness guard." },
                        "agentLabel": { "type": "string", "description": "Optional subagent label for live lease/board attribution." }
                    },
                    "required": ["hwnd"]
                }
            }),
            json!({
                "name": "desktop_coop_board",
                "description": "Read or update this session's ephemeral Shared Coordination Board (notes, target claims, and redacted recent peer actions) so concurrent subagents avoid duplicate work or collisions.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "sessionId": { "type": "string" },
                        "action": { "type": "string", "enum": ["read", "post", "claim", "done"], "description": "Default: \"read\". Use \"post\" with text, \"claim\" with target, or \"done\" with target to release a claim." },
                        "agentLabel": { "type": "string", "description": "Subagent identity label (used for note attribution and claim ownership)." },
                        "target": { "type": "string", "description": "Short target key (max 80 chars; required for \"claim\" and \"done\")." },
                        "text": { "type": "string", "description": "Single-line note text (max 240 chars; required for \"post\", optional for \"claim\"/\"done\")." },
                        "region": {
                            "type": "object",
                            "description": "Optional pixel bounds { x, y, width, height } associated with a claim.",
                            "properties": {
                                "x": { "type": "number" },
                                "y": { "type": "number" },
                                "width": { "type": "number" },
                                "height": { "type": "number" }
                            }
                        }
                    }
                }
            }),
        ]);
    }

    // Attach optional cooperative freshness & subagent identity properties onto all mutating tools.
    const COOP_MUTATING_TOOLS: &[&str] = &[
        "desktop_click",
        "desktop_double_click",
        "desktop_right_click",
        "desktop_drag",
        "desktop_scroll",
        "desktop_type",
        "desktop_paste",
        "desktop_press_key",
        "desktop_hotkey",
        "desktop_clipboard",
        "desktop_click_element",
        "desktop_type_element",
        "desktop_action_sequence",
    ];
    if let Some(arr) = tools.as_array_mut() {
        for tool in arr {
            let is_mut = tool
                .get("name")
                .and_then(|v| v.as_str())
                .is_some_and(|n| COOP_MUTATING_TOOLS.contains(&n));
            if is_mut
                && let Some(props) = tool
                    .get_mut("inputSchema")
                    .and_then(|s| s.get_mut("properties"))
                    .and_then(|p| p.as_object_mut())
            {
                props.insert(
                    "expectedInputEpoch".into(),
                    json!({
                        "type": "number",
                        "description": "Optional inputEpoch from your last desktop_screenshot; if another agent or human mutated the desktop since then, fails cleanly with staleFrame: true instead of acting on stale coordinates."
                    }),
                );
                props.insert(
                    "agentLabel".into(),
                    json!({
                        "type": "string",
                        "description": "Optional subagent label (shown in live cursor reticles and lease telemetry when multiple MCP subagents collaborate)."
                    }),
                );
                props.insert(
                    "workspaceRegion".into(),
                    json!({
                        "type": "object",
                        "description": "Optional pixel bounds { x, y, width, height } scoping this subagent's spatial pointer actions.",
                        "properties": {
                            "x": { "type": "number" },
                            "y": { "type": "number" },
                            "width": { "type": "number" },
                            "height": { "type": "number" }
                        }
                    }),
                );
            }
        }
    }
    tools
}

/// Returns the MCP tool list for a request:
/// - External `/mcp` clients (`grant == None`) receive the standard 25 tools (never `desktop_spawn_agents`).
/// - Session-pinned Local Harness grants (`grant == Some`) omit cross-host discovery/connect tools
///   (`desktop_list_hosts`, `desktop_connect_host`) and dynamically append `desktop_spawn_agents`
///   ONLY for verified live depth-0 leads with free session slots.
pub fn mcp_tool_definitions_for_grant(grant: Option<&HarnessMcpGrantInfo>) -> Value {
    let mut tools = mcp_tool_definitions();
    let Some(g) = grant else {
        return tools;
    };
    if let Some(arr) = tools.as_array_mut() {
        arr.retain(|t| {
            !matches!(
                t.get("name").and_then(|v| v.as_str()),
                Some("desktop_list_hosts" | "desktop_connect_host")
            )
        });
    }
    if !g.can_spawn_agents {
        return tools;
    }
    let (remaining, max_per_session) = AGENT_RUNNER.remaining_agent_slots_for_session(&g.session_id);
    if max_per_session <= 1 || remaining == 0 {
        return tools;
    }
    if let Some(arr) = tools.as_array_mut() {
        arr.push(json!({
            "name": "desktop_spawn_agents",
            "description": format!(
                "Spawn 1 to {remaining} parallel VersyxDesk Co-Agents inside this desktop session (up to {max_per_session} total concurrent agents). Each spawned worker appears as its own live agent in the VersyxDesk Active Agents roster, inherits this run's safety/approval policy (depth-1 only), shares the fair FIFO input lease, and coordinates via desktop_coop_board."
            ),
            "inputSchema": {
                "type": "object",
                "properties": {
                    "agents": {
                        "type": "array",
                        "minItems": 1,
                        "maxItems": (MAX_AGENTS_PER_SESSION_HARD_CAP as usize).saturating_sub(1),
                        "description": "Co-agents to launch concurrently (capped by remaining session slots).",
                        "items": {
                            "type": "object",
                            "properties": {
                                "label": {
                                    "type": "string",
                                    "description": "Short role name shown in the VersyxDesk roster & viewport cursor pill (e.g. 'Assets Analyst', 'Form Section 2', 'Terminal 1')"
                                },
                                "goal": {
                                    "type": "string",
                                    "description": "Clear, self-contained subtask goal for this co-agent"
                                },
                                "workspaceRegion": {
                                    "type": "object",
                                    "description": "Optional pixel bounds { x, y, width, height } scoping this co-agent's work area",
                                    "properties": {
                                        "x": { "type": "number" },
                                        "y": { "type": "number" },
                                        "width": { "type": "number" },
                                        "height": { "type": "number" }
                                    },
                                    "required": ["x", "y", "width", "height"]
                                },
                                "workspaceRegionName": {
                                    "type": "string",
                                    "description": "Optional saved region name on this host"
                                },
                                "targetWindowHwnd": {
                                    "type": "number",
                                    "description": "Optional positive window handle (hwnd) from desktop_list_windows scoping this co-agent to a specific window"
                                },
                                "targetWindow": {
                                    "type": "object",
                                    "description": "Optional target window { hwnd, title?, processName? } from desktop_list_windows",
                                    "properties": {
                                        "hwnd": { "type": "number" },
                                        "title": { "type": "string" },
                                        "processName": { "type": "string" }
                                    },
                                    "required": ["hwnd"]
                                },
                                "maxSteps": {
                                    "type": "number",
                                    "description": "Optional step cap for this co-agent (1..50)"
                                }
                            },
                            "required": ["goal"]
                        }
                    }
                },
                "required": ["agents"]
            }
        }));
    }
    tools
}

fn parse_region_obj(v: Option<&Value>) -> Result<Option<ScreenRegion>, String> {
    parse_region_obj_named(v, "region")
}

fn parse_region_obj_named(
    v: Option<&Value>,
    field_name: &str,
) -> Result<Option<ScreenRegion>, String> {
    let Some(val) = v else {
        return Ok(None);
    };
    if val.is_null() {
        return Ok(None);
    }
    let obj = val
        .as_object()
        .ok_or_else(|| format!("\"{field_name}\" must be an object {{ x, y, width, height }}"))?;
    let get_u32 = |k: &str| -> Result<u32, String> {
        let num = obj
            .get(k)
            .and_then(|v| v.as_f64())
            .filter(|f| f.is_finite() && *f >= 0.0)
            .ok_or_else(|| format!("{field_name}.{k} must be a non-negative finite number"))?;
        Ok(num.round() as u32)
    };
    Ok(Some(ScreenRegion {
        x: get_u32("x")?,
        y: get_u32("y")?,
        width: get_u32("width")?,
        height: get_u32("height")?,
    }))
}

fn json_strict_u64(v: &Value) -> Option<u64> {
    if let Some(u) = v.as_u64() {
        return Some(u);
    }
    let f = v.as_f64()?;
    if f.is_finite() && f >= 0.0 && f.fract() == 0.0 && f <= (u64::MAX as f64) {
        Some(f as u64)
    } else {
        None
    }
}

fn json_finite_u64(v: Option<&Value>) -> Option<u64> {
    let val = v?;
    if let Some(u) = val.as_u64() {
        return Some(u);
    }
    let f = val.as_f64()?;
    if f.is_finite() && f >= 0.0 {
        Some(f.round().min(u64::MAX as f64) as u64)
    } else {
        None
    }
}

fn json_finite_u32(v: Option<&Value>) -> Option<u32> {
    json_finite_u64(v).map(|n| n.min(u32::MAX as u64) as u32)
}

fn resolve_session(
    args: &Value,
    header_session: Option<&str>,
    query_session: Option<&str>,
) -> Result<Arc<DesktopSession>, String> {
    let explicit = args
        .get("sessionId")
        .and_then(|v| v.as_str())
        .or(query_session)
        .or(header_session)
        .map(str::trim)
        .filter(|s| !s.is_empty());

    if let Some(id) = explicit {
        return SESSION_MANAGER
            .get_session(id)
            .ok_or_else(|| format!("VersyxDesk session not found: {id}"));
    }

    SESSION_MANAGER.get_active_session().ok_or_else(|| {
        "No active VersyxDesk session. Launch a host or Windows Sandbox in VersyxDesk first, or pass sessionId.".into()
    })
}

fn mcp_text(val: Value) -> Value {
    json!({
        "type": "text",
        "text": serde_json::to_string_pretty(&val).unwrap_or_else(|_| val.to_string()),
    })
}

fn mcp_image(shot: &CapturedScreenshot) -> Value {
    json!({
        "type": "image",
        "data": STANDARD.encode(&shot.buffer),
        "mimeType": "image/png",
    })
}

fn mcp_ok(content: Vec<Value>) -> Value {
    json!({
        "content": content,
        "isError": false,
    })
}

fn mcp_err(msg: impl Into<String>) -> Value {
    json!({
        "content": [{ "type": "text", "text": msg.into() }],
        "isError": true,
    })
}

fn mcp_stale_err(expected_epoch: u64, current_epoch: u64, current_frame_seq: u64) -> Value {
    let payload = json!({
        "ok": false,
        "staleFrame": true,
        "expectedInputEpoch": expected_epoch,
        "currentInputEpoch": current_epoch,
        "currentFrameSeq": current_frame_seq,
        "error": format!(
            "Desktop state changed since expectedInputEpoch ({expected_epoch} -> {current_epoch}). Call desktop_screenshot or desktop_inspect_ui to observe the latest frame before retrying."
        ),
    });
    json!({
        "content": [mcp_text(payload)],
        "isError": true,
    })
}

fn mcp_exec_err(err: ActionExecError) -> Value {
    match err {
        ActionExecError::StaleFrame {
            expected_epoch,
            current_epoch,
            current_frame_seq,
        } => mcp_stale_err(expected_epoch, current_epoch, current_frame_seq),
        ActionExecError::Other(msg) => mcp_err(msg),
    }
}

struct McpCoopCallOpts {
    expected_input_epoch: Option<u64>,
    cursor_tag: Option<LeaseCursorTag>,
    workspace_region: Option<ScreenRegion>,
}

fn is_ask_mode_blocked_mcp_call(name: &str, args: &Value) -> bool {
    match name {
        "desktop_list_hosts"
        | "desktop_list_sessions"
        | "desktop_info"
        | "desktop_screenshot"
        | "desktop_inspect_ui"
        | "desktop_list_windows"
        | "desktop_wait_for_change" => false,
        "desktop_coop_board" => {
            let action = args
                .get("action")
                .and_then(|v| v.as_str())
                .unwrap_or("read");
            action != "read"
        }
        "desktop_regions" => args.get("action").and_then(|v| v.as_str()) != Some("list"),
        "desktop_files" => !matches!(
            args.get("action").and_then(|v| v.as_str()),
            Some("list" | "read")
        ),
        "desktop_clipboard" => args
            .get("text")
            .is_some_and(|v| !v.is_null()),
        _ => true,
    }
}

fn region_contained_in(inner: ScreenRegion, outer: ScreenRegion) -> bool {
    let inner_r = inner.x.saturating_add(inner.width);
    let inner_b = inner.y.saturating_add(inner.height);
    let outer_r = outer.x.saturating_add(outer.width);
    let outer_b = outer.y.saturating_add(outer.height);
    inner.x >= outer.x && inner.y >= outer.y && inner_r <= outer_r && inner_b <= outer_b
}

fn extract_mcp_coop_opts(
    args: &Value,
    desktop_width: u32,
    desktop_height: u32,
    harness_grant: Option<&HarnessMcpGrantInfo>,
) -> Result<McpCoopCallOpts, String> {
    let expected_input_epoch = match args.get("expectedInputEpoch") {
        None | Some(Value::Null) => None,
        Some(v) => match json_strict_u64(v) {
            Some(ep) => Some(ep),
            None => {
                return Err(
                    "\"expectedInputEpoch\" must be a non-negative integer.".into(),
                );
            }
        },
    };
    let cursor_tag = match args.get("agentLabel") {
        None | Some(Value::Null) => harness_grant.map(|g| LeaseCursorTag {
            run_id: g.run_id.clone(),
            agent_label: g.agent_label.clone(),
            agent_color: g.agent_color.clone(),
        }),
        Some(Value::String(s)) => {
            let clean = sanitize_agent_label(s);
            if let Some(g) = harness_grant {
                // Depth-1 children are strictly locked to their assigned identity; depth-0 leads
                // always bind ownership to `g.run_id` so leases & claims auto-release cleanly and
                // peer identities can never be spoofed.
                if g.parent_run_id.is_some()
                    || clean.is_empty()
                    || clean.eq_ignore_ascii_case(&g.agent_label)
                {
                    Some(LeaseCursorTag {
                        run_id: g.run_id.clone(),
                        agent_label: g.agent_label.clone(),
                        agent_color: g.agent_color.clone(),
                    })
                } else {
                    Some(LeaseCursorTag {
                        run_id: g.run_id.clone(),
                        agent_label: clean,
                        agent_color: g.agent_color.clone(),
                    })
                }
            } else if clean.is_empty() {
                None
            } else {
                let color = agent_color_for_label(&clean).to_string();
                Some(LeaseCursorTag {
                    run_id: format!("mcp:{clean}"),
                    agent_label: clean,
                    agent_color: color,
                })
            }
        }
        Some(_) => return Err("\"agentLabel\" must be a string.".into()),
    };
    let caller_region = match parse_region_obj_named(args.get("workspaceRegion"), "workspaceRegion")? {
        Some(r) => Some(
            normalize_region(
                PartialRegion {
                    x: r.x as f64,
                    y: r.y as f64,
                    width: r.width as f64,
                    height: r.height as f64,
                },
                desktop_width,
                desktop_height,
            )
            .map_err(|e| format!("Invalid workspaceRegion: {e}"))?,
        ),
        None => None,
    };
    // If this run carries an assigned `workspace_region` on its grant, enforce it server-side so
    // a harnessed co-agent can never widen or bypass its assigned bounds.
    let workspace_region = match (harness_grant.and_then(|g| g.workspace_region), caller_region) {
        (Some(assigned), Some(requested)) => {
            if !region_contained_in(requested, assigned) {
                return Err(format!(
                    "Requested workspaceRegion ({}x{} at {},{}) exceeds assigned co-agent workspace ({}x{} at {},{}).",
                    requested.width,
                    requested.height,
                    requested.x,
                    requested.y,
                    assigned.width,
                    assigned.height,
                    assigned.x,
                    assigned.y
                ));
            }
            Some(requested)
        }
        (Some(assigned), None) => Some(assigned),
        (None, requested) => requested,
    };
    Ok(McpCoopCallOpts {
        expected_input_epoch,
        cursor_tag,
        workspace_region,
    })
}

fn parse_spawn_co_agent_specs(
    args: &Value,
    desktop_width: u32,
    desktop_height: u32,
) -> Result<(Vec<SpawnCoAgentSpec>, usize), String> {
    let Some(arr) = args.get("agents").and_then(|v| v.as_array()) else {
        return Err("\"agents\" must be a non-empty array of co-agent specifications.".into());
    };
    if arr.is_empty() {
        return Err("\"agents\" must contain at least 1 co-agent specification.".into());
    }
    let max_children = (MAX_AGENTS_PER_SESSION_HARD_CAP as usize).saturating_sub(1);
    let extra_truncated = arr.len().saturating_sub(max_children);
    let mut specs = Vec::new();
    for (idx, item) in arr.iter().take(max_children).enumerate() {
        let Some(obj) = item.as_object() else {
            return Err(format!("agents[{idx}] must be an object with a \"goal\" string."));
        };
        let raw_goal = match obj.get("goal") {
            Some(Value::String(s)) => s.trim(),
            _ => {
                return Err(format!(
                    "agents[{idx}].goal must be a non-empty string."
                ));
            }
        };
        if raw_goal.is_empty() {
            return Err(format!("agents[{idx}].goal cannot be empty."));
        }
        let goal: String = raw_goal.chars().take(2_000).collect();

        let label = match obj.get("label") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => {
                let clean = sanitize_agent_label(s);
                (!clean.is_empty()).then_some(clean)
            }
            Some(_) => return Err(format!("agents[{idx}].label must be a string.")),
        };

        let workspace_region = match parse_region_obj_named(
            obj.get("workspaceRegion")
                .or_else(|| obj.get("workspace_region")),
            &format!("agents[{idx}].workspaceRegion"),
        )? {
            Some(r) => Some(
                normalize_region(
                    PartialRegion {
                        x: r.x as f64,
                        y: r.y as f64,
                        width: r.width as f64,
                        height: r.height as f64,
                    },
                    desktop_width,
                    desktop_height,
                )
                .map_err(|e| format!("Invalid agents[{idx}].workspaceRegion: {e}"))?,
            ),
            None => None,
        };

        let workspace_region_name = match obj
            .get("workspaceRegionName")
            .or_else(|| obj.get("workspace_region_name"))
        {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => {
                let trimmed = s.trim();
                (!trimmed.is_empty()).then(|| trimmed.chars().take(64).collect())
            }
            Some(_) => {
                return Err(format!(
                    "agents[{idx}].workspaceRegionName must be a string."
                ));
            }
        };

        let target_window = if let Some(tw_val) = obj
            .get("targetWindow")
            .or_else(|| obj.get("target_window"))
            .filter(|v| !v.is_null())
        {
            let Some(w) = tw_val.as_object() else {
                return Err(format!(
                    "agents[{idx}].targetWindow must be an object {{ hwnd, title?, processName? }}."
                ));
            };
            let Some(hwnd) = w.get("hwnd").and_then(json_strict_u64).filter(|&h| h > 0) else {
                return Err(format!(
                    "agents[{idx}].targetWindow.hwnd must be a positive integer."
                ));
            };
            let title = w
                .get("title")
                .or_else(|| w.get("titleContains"))
                .or_else(|| w.get("title_contains"))
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| s.chars().take(120).collect());
            let process_name = w
                .get("processName")
                .or_else(|| w.get("process_name"))
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| s.chars().take(64).collect());
            Some(
                AgentWindowTarget {
                    hwnd,
                    title,
                    process_name,
                }
                .sanitized(),
            )
        } else if let Some(hwnd_val) = obj
            .get("targetWindowHwnd")
            .or_else(|| obj.get("target_window_hwnd"))
            .filter(|v| !v.is_null())
        {
            let Some(hwnd) = json_strict_u64(hwnd_val).filter(|&h| h > 0) else {
                return Err(format!(
                    "agents[{idx}].targetWindowHwnd must be a positive integer."
                ));
            };
            Some(
                AgentWindowTarget {
                    hwnd,
                    title: None,
                    process_name: None,
                }
                .sanitized(),
            )
        } else {
            None
        };

        let max_steps = match obj.get("maxSteps").or_else(|| obj.get("max_steps")) {
            None | Some(Value::Null) => None,
            Some(v) => match json_strict_u64(v).filter(|&n| (1..=50).contains(&n)) {
                Some(n) => Some(n as u32),
                None => {
                    return Err(format!(
                        "agents[{idx}].maxSteps must be an integer between 1 and 50."
                    ));
                }
            },
        };

        specs.push(SpawnCoAgentSpec {
            label,
            goal,
            workspace_region,
            workspace_region_name,
            target_window,
            max_steps,
        });
    }
    Ok((specs, extra_truncated))
}

fn sanitize_secret_mcp_args_summary(args: &Value) -> String {
    let mut cloned = args.clone();
    if let Some(obj) = cloned.as_object_mut() {
        for key in ["text", "content", "message", "target", "goal", "agents"] {
            if obj.contains_key(key) {
                obj.insert(key.to_string(), Value::String("••••".to_string()));
            }
        }
        if let Some(steps) = obj.get_mut("steps").and_then(|v| v.as_array_mut()) {
            for step in steps {
                for sub_key in ["args", "arguments"] {
                    if let Some(sub) = step.get_mut(sub_key).and_then(|v| v.as_object_mut()) {
                        for k in ["text", "content", "message"] {
                            if sub.contains_key(k) {
                                sub.insert(k.to_string(), Value::String("••••".to_string()));
                            }
                        }
                    }
                }
                if let Some(step_obj) = step.as_object_mut() {
                    for k in ["text", "content", "message"] {
                        if step_obj.contains_key(k) {
                            step_obj.insert(k.to_string(), Value::String("••••".to_string()));
                        }
                    }
                }
            }
        }
    }
    args_summary(&cloned)
}

fn args_summary(args: &Value) -> String {
    let raw = serde_json::to_string(args).unwrap_or_default();
    if raw.chars().count() <= 140 {
        raw
    } else {
        format!("{}...", raw.chars().take(137).collect::<String>())
    }
}

pub async fn execute_mcp_tool(
    name: &str,
    args: &Value,
    header_session: Option<&str>,
    query_session: Option<&str>,
) -> Value {
    execute_mcp_tool_with_grant(name, args, header_session, query_session, None).await
}

pub async fn execute_mcp_tool_with_grant(
    name: &str,
    args: &Value,
    header_session: Option<&str>,
    query_session: Option<&str>,
    harness_grant: Option<&HarnessMcpGrantInfo>,
) -> Value {
    // Enforce server-side Ask-mode read-only policy for harnessed runs.
    if let Some(grant) = harness_grant
        && grant.autonomy_mode == AutonomyMode::Ask
        && is_ask_mode_blocked_mcp_call(name, args)
    {
        return mcp_err("Ask mode is read-only — mutating desktop actions are disabled.");
    }

    // Enforce session pinning for per-run Local Harness grants so a harnessed CLI cannot pivot
    // to another desktop session.
    let effective_query_session = if let Some(grant) = harness_grant {
        let explicit_arg = args
            .get("sessionId")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let explicit_hdr = header_session.map(str::trim).filter(|s| !s.is_empty());
        let explicit_q = query_session.map(str::trim).filter(|s| !s.is_empty());
        for requested in [explicit_arg, explicit_hdr, explicit_q].into_iter().flatten() {
            if requested != grant.session_id {
                return mcp_err(
                    "Agent MCP grant is bound to its owning session and cannot target another session.",
                );
            }
        }
        Some(grant.session_id.as_str())
    } else {
        query_session
    };

    // Multi-host orchestration tools run BEFORE `resolve_session` so cold-start orchestrators
    // can discover saved hosts, list sessions, and launch targets with zero open sessions.
    // Session-pinned Local Harness grants are strictly barred from enumerating or opening other
    // hosts and only see their own session in `desktop_list_sessions`.
    match name {
        "desktop_list_hosts" => {
            if harness_grant.is_some() {
                return mcp_err(
                    "desktop_list_hosts is disabled for session-pinned Local Harness agent grants.",
                );
            }
            return execute_desktop_list_hosts(args);
        }
        "desktop_list_sessions" => {
            return execute_desktop_list_sessions(args, harness_grant);
        }
        "desktop_connect_host" => {
            if harness_grant.is_some() {
                return mcp_err(
                    "desktop_connect_host is disabled for session-pinned Local Harness agent grants.",
                );
            }
            return execute_desktop_connect_host(args).await;
        }
        _ => {}
    }

    let session = match resolve_session(args, header_session, effective_query_session) {
        Ok(s) => s,
        Err(e) => return mcp_err(e),
    };

    let is_secret_grant = harness_grant.is_some_and(|g| g.has_secret_goal);
    let force_confirm_approval =
        harness_grant.is_some_and(|g| g.autonomy_mode == AutonomyMode::Confirm);
    let target_window_hwnd =
        harness_grant.and_then(|g| g.target_window.as_ref().map(|tw| tw.hwnd));
    let grant_cursor_tag = harness_grant.map(|g| LeaseCursorTag {
        run_id: g.run_id.clone(),
        agent_label: g.agent_label.clone(),
        agent_color: g.agent_color.clone(),
    });
    let summary = if is_secret_grant {
        sanitize_secret_mcp_args_summary(args)
    } else {
        args_summary(args)
    };
    let record_mcp_err = |tool: &str, label: &str, args_sum: &str, err: &str| {
        session.record_mcp_error_tagged(tool, label, args_sum, err, grant_cursor_tag.as_ref());
    };

    match name {
        "desktop_spawn_agents" => {
            let Some(grant) = harness_grant else {
                let msg = "desktop_spawn_agents is only available to a lead Local Harness run launched by VersyxDesk (not external MCP clients).".to_string();
                record_mcp_err(name, "Spawn co-agents (unauthorized)", &summary, &msg);
                return mcp_err(msg);
            };
            // Fail fast BEFORE parsing args or invoking `track_mcp_call` so secret parameters
            // never leak into previews/activities and blocked callers never trigger approval prompts.
            if grant.parent_run_id.is_some() {
                let msg = "Co-agents cannot recursively spawn sub-agents (max delegation depth is 1).".to_string();
                record_mcp_err(name, "Spawn co-agents (depth limit)", &summary, &msg);
                return mcp_err(msg);
            }
            if grant.has_secret_goal {
                let msg = "Multi-agent delegation is disabled on runs with secret parameters to prevent secret disclosure.".to_string();
                record_mcp_err(name, "Spawn co-agents (secret blocked)", &summary, &msg);
                return mcp_err(msg);
            }
            if grant.autonomy_mode == AutonomyMode::Ask {
                let msg = "Ask mode is read-only — spawning co-agents is disabled.".to_string();
                record_mcp_err(name, "Spawn co-agents (ask mode)", &summary, &msg);
                return mcp_err(msg);
            }
            if !grant.can_spawn_agents {
                let msg = "Multi-agent delegation is disabled when maxAgentsPerSession is set to 1.".to_string();
                record_mcp_err(name, "Spawn co-agents (disabled)", &summary, &msg);
                return mcp_err(msg);
            }
            let (dw, dh) = session.dimensions();
            let (specs, extra_truncated) = match parse_spawn_co_agent_specs(args, dw, dh) {
                Ok(s) => s,
                Err(e) => {
                    record_mcp_err(name, "Spawn co-agents (invalid args)", &summary, &e);
                    return mcp_err(e);
                }
            };
            let preview_action = DesktopAction::SpawnAgents {
                agents: specs.clone(),
            };
            let label = format_action_label(&preview_action);
            let grant_owned = grant.clone();
            // When the parent harness run is in `Confirm` mode, `spawn_co_agents_from_harness_mcp`
            // already gates execution via the unified Co-Pilot approval inbox — avoid double-prompting.
            // In `Autonomous` mode, mark mutating so `McpApprovalMode::ConfirmAll` still gates it.
            let require_mcp_gate = grant.autonomy_mode != AutonomyMode::Confirm;
            let res = session
                .track_mcp_call_with_coop_policy(
                    name,
                    &label,
                    &summary,
                    Some(&preview_action),
                    require_mcp_gate,
                    false,
                    grant_cursor_tag.as_ref(),
                    move |_| async move {
                        let outcome = AGENT_RUNNER
                            .spawn_co_agents_from_harness_mcp(&grant_owned, specs, extra_truncated)
                            .await
                            .map_err(ActionExecError::Other)?;
                        let spawned_json: Vec<Value> = outcome
                            .spawned
                            .iter()
                            .map(|c| {
                                json!({
                                    "runId": c.run_id,
                                    "label": c.agent_label,
                                    "color": c.agent_color,
                                    "status": c.status,
                                    "autonomyMode": c.autonomy_mode,
                                    "workspaceRegion": c.workspace_region,
                                    "targetWindow": c.target_window,
                                })
                            })
                            .collect();
                        Ok(mcp_ok(vec![mcp_text(json!({
                            "ok": true,
                            "spawnedCount": spawned_json.len(),
                            "spawned": spawned_json,
                            "skipped": outcome.skipped,
                            "remainingSlots": outcome.remaining_slots,
                            "maxAgentsPerSession": outcome.max_agents_per_session,
                        }))]))
                    },
                )
                .await;
            res.unwrap_or_else(mcp_exec_err)
        }
        "desktop_list_windows" => {
            let res = session
                .track_mcp_call_tagged(
                    name,
                    "List remote windows",
                    &summary,
                    None,
                    false,
                    grant_cursor_tag.as_ref(),
                    || async {
                    session
                        .coop()
                        .wait_for_idle_before_observe(
                            None,
                            Duration::from_millis(PRE_OBSERVE_LEASE_WAIT_MS),
                        )
                        .await;
                    let input_epoch = session.input_epoch();
                    let frame_seq = session.latest_frame_seq();
                    let windows = session.list_remote_windows().await?;
                    let supported = session.get_info().window_control_supported;
                    Ok(mcp_ok(vec![mcp_text(json!({
                        "windows": windows,
                        "windowControlSupported": supported,
                        "inputEpoch": input_epoch,
                        "frameSeq": frame_seq,
                    }))]))
                })
                .await;
            res.unwrap_or_else(mcp_err)
        }

        "desktop_focus_window" => {
            let (dw, dh) = session.dimensions();
            let hwnd = match args.get("hwnd").and_then(json_strict_u64) {
                Some(h) if h > 0 => h,
                _ => {
                    let msg = "\"hwnd\" must be a positive integer from desktop_list_windows.".to_string();
                    record_mcp_err(name, "Focus window (invalid args)", &summary, &msg);
                    return mcp_err(msg);
                }
            };
            if let Some(assigned_hwnd) = target_window_hwnd
                && hwnd != assigned_hwnd
            {
                let msg = format!(
                    "Co-agent is pinned to target window hwnd {assigned_hwnd} and cannot focus another window (hwnd {hwnd})."
                );
                record_mcp_err(name, "Focus window (window pinned)", &summary, &msg);
                return mcp_err(msg);
            }
            let coop_opts = match extract_mcp_coop_opts(args, dw, dh, harness_grant) {
                Ok(o) => o,
                Err(e) => {
                    record_mcp_err(name, "Focus window (invalid args)", &summary, &e);
                    return mcp_err(e);
                }
            };
            if let Some(expected) = coop_opts.expected_input_epoch {
                let cur = session.input_epoch();
                if cur != expected {
                    record_mcp_err(
                        name,
                        &format!("Focus window #{hwnd} (stale epoch {expected} != {cur})"),
                        &summary,
                        "Stale frame: desktop state changed since expectedInputEpoch.",
                    );
                    return mcp_stale_err(expected, cur, session.latest_frame_seq());
                }
            }
            let preview_action = DesktopAction::FocusWindow { hwnd, title: None };
            let label = format_action_label(&preview_action);
            let session_exec = session.clone();
            let cursor_tag_ref = coop_opts.cursor_tag.clone();
            let res = session
                .track_mcp_call_with_coop_policy(
                    name,
                    &label,
                    &summary,
                    Some(&preview_action),
                    true,
                    force_confirm_approval,
                    cursor_tag_ref.as_ref(),
                    move |_| async move {
                        let (win, new_epoch) = session_exec
                            .focus_remote_window_with_coop(
                                hwnd,
                                ActionSource::Mcp,
                                coop_opts.expected_input_epoch,
                                coop_opts.cursor_tag,
                            )
                            .await?;
                        Ok(mcp_ok(vec![mcp_text(json!({
                            "ok": true,
                            "window": win,
                            "inputEpoch": new_epoch,
                            "frameSeq": session_exec.latest_frame_seq(),
                        }))]))
                    },
                )
                .await;
            res.unwrap_or_else(mcp_exec_err)
        }

        "desktop_coop_board" => {
            let action = match args.get("action") {
                None | Some(Value::Null) => "read",
                Some(Value::String(s)) => s.as_str(),
                Some(_) => {
                    let msg = "\"action\" must be one of \"read\", \"post\", \"claim\", or \"done\".".to_string();
                    record_mcp_err(name, "Coop board (invalid args)", &summary, &msg);
                    return mcp_err(msg);
                }
            };
            if !matches!(action, "read" | "post" | "claim" | "done") {
                let msg = format!(
                    "Unsupported desktop_coop_board action \"{action}\" (expected read, post, claim, or done)."
                );
                record_mcp_err(name, "Coop board (invalid args)", &summary, &msg);
                return mcp_err(msg);
            }
            if let Some(grant) = harness_grant
                && grant.has_secret_goal
                && action != "read"
            {
                let msg = "Writing to the Shared Coordination Board is disabled on runs with secret parameters to prevent secret disclosure.".to_string();
                record_mcp_err(name, "Coop board (secret blocked)", &summary, &msg);
                return mcp_err(msg);
            }
            let (owner_id, author_label, author_color) = match args.get("agentLabel") {
                None | Some(Value::Null) => {
                    if let Some(g) = harness_grant {
                        (
                            g.run_id.clone(),
                            g.agent_label.clone(),
                            g.agent_color.clone(),
                        )
                    } else {
                        let lbl = "MCP".to_string();
                        let col = agent_color_for_label(&lbl).to_string();
                        (format!("mcp:{lbl}"), lbl, col)
                    }
                }
                Some(Value::String(s)) => {
                    let clean = sanitize_agent_label(s);
                    if let Some(g) = harness_grant {
                        if g.parent_run_id.is_some()
                            || clean.is_empty()
                            || clean.eq_ignore_ascii_case(&g.agent_label)
                        {
                            (
                                g.run_id.clone(),
                                g.agent_label.clone(),
                                g.agent_color.clone(),
                            )
                        } else {
                            (g.run_id.clone(), clean, g.agent_color.clone())
                        }
                    } else if clean.is_empty() {
                        let lbl = "MCP".to_string();
                        let col = agent_color_for_label(&lbl).to_string();
                        (format!("mcp:{lbl}"), lbl, col)
                    } else {
                        let col = agent_color_for_label(&clean).to_string();
                        (format!("mcp:{clean}"), clean, col)
                    }
                }
                Some(_) => {
                    let msg = "\"agentLabel\" must be a string.".to_string();
                    record_mcp_err(name, "Coop board (invalid args)", &summary, &msg);
                    return mcp_err(msg);
                }
            };
            let (dw, dh) = session.dimensions();
            let claim_region = match parse_region_obj_named(args.get("region"), "region") {
                Ok(Some(r)) => match normalize_region(
                    PartialRegion {
                        x: r.x as f64,
                        y: r.y as f64,
                        width: r.width as f64,
                        height: r.height as f64,
                    },
                    dw,
                    dh,
                ) {
                    Ok(norm) => Some(norm),
                    Err(e) => {
                        record_mcp_err(name, "Coop board (invalid region)", &summary, &e);
                        return mcp_err(e);
                    }
                },
                Ok(None) => None,
                Err(e) => {
                    record_mcp_err(name, "Coop board (invalid region)", &summary, &e);
                    return mcp_err(e);
                }
            };
            let target = match args.get("target") {
                None | Some(Value::Null) => None,
                Some(Value::String(s)) => Some(s.clone()),
                Some(_) => {
                    let msg = "\"target\" must be a string.".to_string();
                    record_mcp_err(name, "Coop board (invalid args)", &summary, &msg);
                    return mcp_err(msg);
                }
            };
            let text = match args.get("text").or_else(|| args.get("message")) {
                None | Some(Value::Null) => None,
                Some(Value::String(s)) => Some(s.clone()),
                Some(_) => {
                    let msg = "\"text\" must be a string.".to_string();
                    record_mcp_err(name, "Coop board (invalid args)", &summary, &msg);
                    return mcp_err(msg);
                }
            };
            let label = format!("Coop board: {action}");
            let session_exec = session.clone();
            let action_owned = action.to_string();
            let res = session
                .track_mcp_call_tagged(
                    name,
                    &label,
                    &summary,
                    None,
                    false,
                    grant_cursor_tag.as_ref(),
                    move || async move {
                    match action_owned.as_str() {
                        "read" => {}
                        "post" => {
                            let body = text.as_deref().unwrap_or("");
                            session_exec.coop().post_board_note(
                                Some(&owner_id),
                                &author_label,
                                &author_color,
                                CoopBoardKind::Note,
                                target.as_deref(),
                                body,
                            )?;
                            session_exec.broadcast_coop_board_update();
                        }
                        "claim" => {
                            let tgt = target.as_deref().unwrap_or("");
                            session_exec.coop().claim_board_target(
                                &owner_id,
                                &author_label,
                                &author_color,
                                tgt,
                                claim_region,
                                text.as_deref(),
                            )?;
                            session_exec.broadcast_coop_board_update();
                        }
                        "done" => {
                            let tgt = target.as_deref().unwrap_or("");
                            session_exec.coop().complete_board_claim(
                                Some(&owner_id),
                                &author_label,
                                &author_color,
                                tgt,
                                text.as_deref(),
                            )?;
                            session_exec.broadcast_coop_board_update();
                        }
                        _ => {}
                    }
                    let snap = session_exec.coop().full_snapshot();
                    let active_agents: Vec<Value> = AGENT_RUNNER
                        .list_active_runs_for_session(&session_exec.id)
                        .into_iter()
                        .map(|r| {
                            json!({
                                "runId": r.run_id,
                                "label": r.agent_label,
                                "color": r.agent_color,
                                "status": r.status,
                                "parentRunId": r.parent_run_id,
                                "stepCount": r.steps.len(),
                                "workspaceRegion": r.workspace_region,
                                "targetWindow": r.target_window,
                            })
                        })
                        .collect();
                    Ok(mcp_ok(vec![mcp_text(json!({
                        "ok": true,
                        "action": action_owned,
                        "board": snap.board,
                        "lease": snap.lease,
                        "activeAgents": active_agents,
                        "inputEpoch": snap.input_epoch,
                        "frameSeq": session_exec.latest_frame_seq(),
                    }))]))
                })
                .await;
            res.unwrap_or_else(mcp_err)
        }

        "desktop_info" => {
            let res = session
                .track_mcp_call_tagged(
                    name,
                    "Inspect session info",
                    &summary,
                    None,
                    false,
                    grant_cursor_tag.as_ref(),
                    || async {
                    let info = redact_session_info_for_mcp(session.get_info());
                    let host = CONFIG_STORE
                        .get_host(&session.host.id)
                        .map(|h| ConfigStore::to_public_host(&h));
                    let host_regions = CONFIG_STORE
                        .get_host(&session.host.id)
                        .and_then(|h| h.saved_regions)
                        .unwrap_or_default();
                    let recent = session.recorded_actions();
                    let recent_tail: Vec<_> = recent.into_iter().rev().take(10).collect();
                    Ok(mcp_ok(vec![mcp_text(json!({
                        "session": info,
                        "inputEpoch": session.input_epoch(),
                        "frameSeq": session.latest_frame_seq(),
                        "savedRegions": host_regions,
                        "guardrails": host.as_ref().map(|h| &h.guardrails),
                        "recentActions": recent_tail,
                    }))]))
                })
                .await;
            res.unwrap_or_else(mcp_err)
        }

        "desktop_screenshot" => {
            let with_grid = args.get("withGrid").and_then(|v| v.as_bool()).unwrap_or(true);
            let grid_step = json_finite_u32(args.get("gridStep")).map(|n| n.clamp(10, 400));
            let max_width = json_finite_u32(args.get("maxWidth")).map(|n| n.clamp(64, 4096));
            let region = match parse_region_obj(args.get("region")) {
                Ok(r) => r,
                Err(e) => return mcp_err(e),
            };
            let region_name = args.get("regionName").and_then(|v| v.as_str()).map(String::from);

            let res = session
                .track_mcp_call_tagged(
                    name,
                    "Capture desktop screenshot",
                    &summary,
                    None,
                    false,
                    grant_cursor_tag.as_ref(),
                    || async {
                    // Wait briefly for any in-flight leased mutation + frame settle so cooperating
                    // MCP subagents never snapshot a half-drawn stroke or mid-typing frame.
                    session
                        .coop()
                        .wait_for_idle_before_observe(
                            None,
                            Duration::from_millis(PRE_OBSERVE_LEASE_WAIT_MS),
                        )
                        .await;
                    let (shot, frame, input_epoch) = session
                        .capture_screenshot_with_frame(
                            with_grid,
                            max_width,
                            region,
                            region_name.as_deref(),
                            grid_step,
                        )
                        .await?;
                    let meta = json!({
                        "sessionId": session.id,
                        "desktopWidth": shot.width,
                        "desktopHeight": shot.height,
                        "imageWidth": shot.image_width,
                        "imageHeight": shot.image_height,
                        "region": shot.region,
                        "withGrid": with_grid,
                        "inputEpoch": input_epoch,
                        "frameSeq": frame.seq,
                    });
                    Ok(mcp_ok(vec![mcp_text(meta), mcp_image(&shot)]))
                })
                .await;
            res.unwrap_or_else(mcp_err)
        }

        "desktop_inspect_ui" => {
            let scope = match args.get("scope").and_then(|v| v.as_str()) {
                Some("foreground") | None => UiInspectScope::Foreground,
                Some("desktop") => UiInspectScope::Desktop,
                Some("point") => UiInspectScope::Point,
                Some(other) => return mcp_err(format!("Invalid scope \"{other}\"")),
            };
            let ocr_fallback = match args.get("ocrFallback").and_then(|v| v.as_str()) {
                Some("auto") | None => OcrFallbackMode::Auto,
                Some("always") => OcrFallbackMode::Always,
                Some("off") => OcrFallbackMode::Off,
                Some(other) => return mcp_err(format!("Invalid ocrFallback \"{other}\"")),
            };
            let region = match parse_region_obj(args.get("region")) {
                Ok(r) => r,
                Err(e) => return mcp_err(e),
            };
            let region_name = args.get("regionName").and_then(|v| v.as_str()).map(String::from);
            let max_depth =
                json_finite_u32(args.get("maxDepth")).map(|n| n.clamp(1, MAX_UI_DEPTH as u32) as u8);
            let max_nodes =
                json_finite_u32(args.get("maxNodes")).map(|n| n.clamp(1, MAX_UI_NODES as u32) as u16);
            let include_offscreen = args
                .get("includeOffscreen")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let ocr_include_words = args
                .get("ocrIncludeWords")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let point_x = args
                .get("pointX")
                .and_then(|v| v.as_f64())
                .filter(|f| f.is_finite())
                .map(|f| f.round().clamp(i32::MIN as f64, i32::MAX as f64) as i32);
            let point_y = args
                .get("pointY")
                .and_then(|v| v.as_f64())
                .filter(|f| f.is_finite())
                .map(|f| f.round().clamp(i32::MIN as f64, i32::MAX as f64) as i32);
            let filter_text = args
                .get("filterText")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from);
            let roles = args.get("roles").and_then(|v| v.as_array()).map(|arr| {
                arr.iter()
                    .filter_map(|item| item.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from)
                    .collect::<Vec<_>>()
            });
            let opts = UiInspectOptions {
                scope,
                max_depth,
                max_nodes,
                include_offscreen,
                point_x,
                point_y,
                region,
                region_name,
                ocr_fallback,
                ocr_include_words,
                filter_text,
                roles,
            };
            let label = format!("Inspect UI ({})", scope.as_str());
            let res = session
                .track_mcp_call_tagged(
                    name,
                    &label,
                    &summary,
                    None,
                    false,
                    grant_cursor_tag.as_ref(),
                    || async {
                    session
                        .coop()
                        .wait_for_idle_before_observe(
                            None,
                            Duration::from_millis(PRE_OBSERVE_LEASE_WAIT_MS),
                        )
                        .await;
                    let input_epoch = session.input_epoch();
                    let frame_seq = session.latest_frame_seq();
                    let result = session.inspect_ui(opts).await?;
                    let mut val = serde_json::to_value(&result)
                        .map_err(|e| format!("Failed to serialize UI inspection result: {e}"))?;
                    if let Some(obj) = val.as_object_mut() {
                        obj.insert("inputEpoch".into(), json!(input_epoch));
                        obj.insert("frameSeq".into(), json!(frame_seq));
                    }
                    Ok(mcp_ok(vec![mcp_text(val)]))
                })
                .await;
            res.unwrap_or_else(mcp_err)
        }

        "desktop_wait_for_change" => {
            let region = match parse_region_obj(args.get("region")) {
                Ok(r) => r,
                Err(e) => return mcp_err(e),
            };
            let mode = match args.get("mode").and_then(|v| v.as_str()) {
                Some("change_then_settle") => Some(VisualWaitMode::ChangeThenSettle),
                Some("change") | None => Some(VisualWaitMode::Change),
                Some(other) => return mcp_err(format!("Invalid wait mode \"{other}\"")),
            };
            let screenshot_scope = match args.get("screenshotScope").and_then(|v| v.as_str()) {
                Some("full") => Some(ScreenshotScope::Full),
                Some("region") => Some(ScreenshotScope::Region),
                _ => None,
            };
            let opts = VisualWaitOptions {
                mode,
                region,
                region_name: args.get("regionName").and_then(|v| v.as_str()).map(String::from),
                timeout_ms: json_finite_u64(args.get("timeoutMs")),
                settle_ms: json_finite_u64(args.get("settleMs")),
                poll_interval_ms: json_finite_u64(args.get("pollIntervalMs")),
                pixel_delta_threshold: json_finite_u64(args.get("pixelDeltaThreshold"))
                    .map(|n| n.min(255) as u8),
                min_changed_pixels: json_finite_u64(args.get("minChangedPixels")),
                min_change_percent: args
                    .get("minChangePercent")
                    .and_then(|v| v.as_f64())
                    .filter(|n| n.is_finite()),
                ignore_caret: args.get("ignoreCaret").and_then(|v| v.as_bool()),
                with_grid: args.get("withGrid").and_then(|v| v.as_bool()),
                screenshot_scope,
                max_width: json_finite_u32(args.get("maxWidth")).map(|n| n.clamp(64, 4096)),
            };

            let res = session
                .track_mcp_call_tagged(
                    name,
                    "Wait for visual change",
                    &summary,
                    None,
                    false,
                    grant_cursor_tag.as_ref(),
                    || async {
                    let result = session.wait_for_visual_change(opts).await?;
                    let meta = json!({
                        "status": result.status,
                        "mode": result.mode,
                        "changed": result.changed,
                        "settled": result.settled,
                        "elapsedMs": result.elapsed_ms,
                        "framesChecked": result.frames_checked,
                        "peakChangePercent": result.peak_change_percent,
                        "lastChangePercent": result.last_change_percent,
                        "changedPixels": result.changed_pixels,
                        "changedBounds": result.changed_bounds,
                        "region": result.region,
                        "desktopWidth": result.desktop_width,
                        "desktopHeight": result.desktop_height,
                        "inputEpoch": result.input_epoch,
                        "frameSeq": result.frame_seq,
                    });
                    Ok(mcp_ok(vec![mcp_text(meta), mcp_image(&result.screenshot)]))
                })
                .await;
            res.unwrap_or_else(mcp_err)
        }

        "desktop_action_sequence" => {
            let Some(steps_val) = args.get("steps").and_then(|v| v.as_array()) else {
                return mcp_err("desktop_action_sequence requires a \"steps\" array.");
            };
            if steps_val.len() > crate::playbooks::MAX_SINGLE_TURN_SEQUENCE_STEPS {
                return mcp_err(format!(
                    "Action sequence supports at most {} steps per call.",
                    crate::playbooks::MAX_SINGLE_TURN_SEQUENCE_STEPS
                ));
            }
            let mut steps = Vec::new();
            for sv in steps_val {
                let Ok(step) = serde_json::from_value::<ActionSequenceStepInput>(sv.clone()) else {
                    // Fallback: support `{ action: "click", x: 1, y: 2 }` or `{ tool: "click", args: ... }`
                    let action = sv
                        .get("action")
                        .or_else(|| sv.get("tool"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    let extra: HashMap<String, Value> = sv
                        .as_object()
                        .map(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
                        .unwrap_or_default();
                    steps.push(ActionSequenceStepInput {
                        action,
                        tool: sv.get("tool").and_then(|v| v.as_str()).map(String::from),
                        args: None,
                        arguments: None,
                        delay_after_ms: json_finite_u64(sv.get("delayAfterMs")),
                        extra,
                    });
                    continue;
                };
                steps.push(step);
            }

            let pause_before_submit = args
                .get("pauseBeforeSubmit")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let settle_ms = json_finite_u64(args.get("settleMs"));
            let cp_grid = args
                .get("checkpointWithGrid")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let cp_region = match parse_region_obj(args.get("checkpointRegion")) {
                Ok(r) => r,
                Err(e) => return mcp_err(e),
            };
            let cp_region_name = args
                .get("checkpointRegionName")
                .and_then(|v| v.as_str())
                .map(String::from);
            let cp_max_width = json_finite_u32(args.get("checkpointMaxWidth")).map(|n| n.clamp(64, 4096));

            let (dw, dh) = session.dimensions();
            let safe_seq_summary = if is_secret_grant {
                summary.clone()
            } else {
                sanitize_sequence_args_summary(args, &summary)
            };
            let coop_opts = match extract_mcp_coop_opts(args, dw, dh, harness_grant) {
                Ok(o) => o,
                Err(e) => {
                    record_mcp_err(
                        name,
                        &format!("{name} (invalid args)"),
                        &safe_seq_summary,
                        &e,
                    );
                    return mcp_err(e);
                }
            };
            if let Some(expected) = coop_opts.expected_input_epoch {
                let cur = session.input_epoch();
                if cur != expected {
                    record_mcp_err(
                        name,
                        &format!("Action sequence (stale epoch {expected} != {cur})"),
                        &safe_seq_summary,
                        "Stale frame: desktop state changed since expectedInputEpoch.",
                    );
                    return mcp_stale_err(expected, cur, session.latest_frame_seq());
                }
            }

            let session_exec = session.clone();
            let cursor_tag_ref = coop_opts.cursor_tag.clone();
            let res = session
                .track_mcp_call_with_coop(
                    name,
                    &format!("Action sequence ({} steps)", steps.len()),
                    &safe_seq_summary,
                    None,
                    false, // per-step Co-Pilot gating happens inside execute_action_sequence!
                    cursor_tag_ref.as_ref(),
                    move |_| async move {
                        let seq = session_exec
                            .execute_action_sequence_with_coop_policy(
                                steps,
                                ActionSource::Mcp,
                                pause_before_submit,
                                settle_ms,
                                cp_grid,
                                cp_region,
                                cp_region_name.as_deref(),
                                cp_max_width,
                                true,
                                force_confirm_approval,
                                is_secret_grant,
                                coop_opts.expected_input_epoch,
                                coop_opts.cursor_tag,
                                coop_opts.workspace_region,
                                target_window_hwnd,
                            )
                            .await?;

                        let meta = json!({
                            "ok": seq.ok,
                            "status": seq.status,
                            "pausedBeforeSubmit": seq.paused_before_submit,
                            "completedSteps": seq.completed_steps,
                            "totalSteps": seq.total_steps,
                            "steps": seq.steps,
                            "checkpointError": seq.checkpoint_error,
                            "inputEpoch": seq.checkpoint_input_epoch,
                            "frameSeq": seq.checkpoint_frame_seq,
                        });
                        let mut blocks = vec![mcp_text(meta)];
                        if let Some(ref shot) = seq.checkpoint {
                            blocks.push(mcp_image(shot));
                        }
                        if seq.ok || seq.paused_before_submit {
                            Ok(mcp_ok(blocks))
                        } else {
                            Ok(json!({ "content": blocks, "isError": true }))
                        }
                    },
                )
                .await;
            res.unwrap_or_else(mcp_exec_err)
        }

        "desktop_regions" => {
            let action = args
                .get("action")
                .and_then(|v| v.as_str())
                .unwrap_or("list");
            let res = session
                .track_mcp_call_with_coop_policy(
                    name,
                    &format!("Regions: {action}"),
                    &summary,
                    None,
                    action != "list",
                    force_confirm_approval,
                    grant_cursor_tag.as_ref(),
                    |_| async {
                    match action {
                        "list" => {
                            let regions = CONFIG_STORE
                                .get_host(&session.host.id)
                                .and_then(|h| h.saved_regions)
                                .unwrap_or_default();
                            Ok(mcp_ok(vec![mcp_text(json!({ "regions": regions }))]))
                        }
                        "save" => {
                            let reg_name = args
                                .get("name")
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .trim()
                                .to_string();
                            let num = |k: &str| -> Result<u32, ActionExecError> {
                                args.get(k)
                                    .and_then(|v| v.as_f64())
                                    .filter(|f| f.is_finite() && *f >= 0.0)
                                    .map(|f| f.round() as u32)
                                    .ok_or_else(|| {
                                        ActionExecError::Other(format!(
                                            "regions save requires numeric {k}"
                                        ))
                                    })
                            };
                            let saved = SavedRegion {
                                name: reg_name.clone(),
                                description: args
                                    .get("description")
                                    .and_then(|v| v.as_str())
                                    .map(String::from),
                                x: num("x")?,
                                y: num("y")?,
                                width: num("width")?,
                                height: num("height")?,
                            };
                            let regions = CONFIG_STORE
                                .upsert_host_region(&session.host.id, saved)
                                .map_err(ActionExecError::Other)?;
                            Ok(mcp_ok(vec![mcp_text(json!({
                                "saved": reg_name,
                                "regions": regions,
                            }))]))
                        }
                        "delete" => {
                            let reg_name = args
                                .get("name")
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .trim()
                                .to_string();
                            let regions = CONFIG_STORE
                                .delete_host_region(&session.host.id, &reg_name)
                                .map_err(ActionExecError::Other)?;
                            Ok(mcp_ok(vec![mcp_text(json!({
                                "deleted": reg_name,
                                "regions": regions,
                            }))]))
                        }
                        other => Err(ActionExecError::Other(format!(
                            "Unsupported desktop_regions action \"{other}\""
                        ))),
                    }
                })
                .await;
            res.unwrap_or_else(mcp_exec_err)
        }

        "desktop_files" => {
            let action = args
                .get("action")
                .and_then(|v| v.as_str())
                .unwrap_or("list");
            let res = session
                .track_mcp_call_with_coop_policy(
                    name,
                    &format!("Files: {action}"),
                    &summary,
                    None,
                    action == "write",
                    force_confirm_approval,
                    grant_cursor_tag.as_ref(),
                    |_| async {
                    match action {
                        "list" => {
                            let files = session.list_transferred_files();
                            let dir = session.get_transfers_dir().to_string_lossy().to_string();
                            Ok(mcp_ok(vec![mcp_text(json!({
                                "directory": dir,
                                "files": files,
                            }))]))
                        }
                        "write" => {
                            let filename = args
                                .get("filename")
                                .and_then(|v| v.as_str())
                                .ok_or_else(|| {
                                    ActionExecError::Other(
                                        "desktop_files write requires filename".to_string(),
                                    )
                                })?;
                            let content = args
                                .get("content")
                                .and_then(|v| v.as_str())
                                .unwrap_or("");
                            let enc = args
                                .get("encoding")
                                .and_then(|v| v.as_str())
                                .unwrap_or("utf8");
                            let bytes = if enc == "base64" {
                                STANDARD
                                    .decode(content)
                                    .map_err(|e| {
                                        ActionExecError::Other(format!(
                                            "Invalid base64 content: {e}"
                                        ))
                                    })?
                            } else {
                                content.as_bytes().to_vec()
                            };
                            let info = session
                                .save_transferred_file_async(filename, bytes)
                                .await
                                .map_err(ActionExecError::Other)?;
                            Ok(mcp_ok(vec![mcp_text(json!({ "file": info }))]))
                        }
                        "read" => {
                            let filename = args
                                .get("filename")
                                .and_then(|v| v.as_str())
                                .ok_or_else(|| {
                                    ActionExecError::Other(
                                        "desktop_files read requires filename".to_string(),
                                    )
                                })?;
                            let path = session
                                .get_transferred_file_path(filename)
                                .ok_or_else(|| {
                                    ActionExecError::Other(format!(
                                        "File not found or invalid path: {filename}"
                                    ))
                                })?;
                            let meta = tokio::fs::metadata(&path).await.map_err(|e| {
                                ActionExecError::Other(format!("Failed reading file metadata: {e}"))
                            })?;
                            if meta.len() > 25 * 1024 * 1024 {
                                return Err(ActionExecError::Other(
                                    "File exceeds maximum transfer read size of 25 MB.".into(),
                                ));
                            }
                            let bytes = tokio::fs::read(&path).await.map_err(|e| {
                                ActionExecError::Other(format!("Failed reading file: {e}"))
                            })?;
                            let requested_enc = args
                                .get("encoding")
                                .and_then(|v| v.as_str())
                                .unwrap_or("utf8");
                            let (actual_enc, body) = if requested_enc == "base64" {
                                ("base64", STANDARD.encode(&bytes))
                            } else {
                                match String::from_utf8(bytes.clone()) {
                                    Ok(s) => ("utf8", s),
                                    Err(_) => ("base64", STANDARD.encode(&bytes)),
                                }
                            };
                            Ok(mcp_ok(vec![mcp_text(json!({
                                "filename": filename,
                                "size": bytes.len(),
                                "encoding": actual_enc,
                                "content": body,
                            }))]))
                        }
                        other => Err(ActionExecError::Other(format!(
                            "Unsupported desktop_files action \"{other}\""
                        ))),
                    }
                })
                .await;
            res.unwrap_or_else(mcp_exec_err)
        }

        "desktop_click_element" | "desktop_type_element" => {
            let (dw, dh) = session.dimensions();
            let coop_opts = match extract_mcp_coop_opts(args, dw, dh, harness_grant) {
                Ok(o) => o,
                Err(e) => {
                    let safe_err_summary = if name == "desktop_type_element" {
                        sanitize_type_element_args_summary(args, &summary)
                    } else {
                        summary.clone()
                    };
                    record_mcp_err(name, &format!("{name} (invalid args)"), &safe_err_summary, &e);
                    return mcp_err(e);
                }
            };
            if let Some(expected) = coop_opts.expected_input_epoch {
                let cur = session.input_epoch();
                if cur != expected {
                    let safe_err_summary = if name == "desktop_type_element" {
                        sanitize_type_element_args_summary(args, &summary)
                    } else {
                        summary.clone()
                    };
                    record_mcp_err(
                        name,
                        &format!("{name} (stale epoch {expected} != {cur})"),
                        &safe_err_summary,
                        "Stale frame: desktop state changed since expectedInputEpoch.",
                    );
                    return mcp_stale_err(expected, cur, session.latest_frame_seq());
                }
            }
            let raw_action = match map_mutating_mcp_action(name, args, dw, dh) {
                Ok(a) => a,
                Err(e) => {
                    let safe_err_summary = if name == "desktop_type_element" {
                        sanitize_type_element_args_summary(args, &summary)
                    } else {
                        summary.clone()
                    };
                    record_mcp_err(name, &format!("{name} (invalid args)"), &safe_err_summary, &e);
                    return mcp_err(e);
                }
            };
            // Resolve target live BEFORE Co-Pilot/MCP approval so Ghost Action Preview displays
            // exact bounding box, target reticle, and Protected Zone checks while awaiting approval.
            let prepared = match session
                .prepare_semantic_action_with_identity(raw_action.clone())
                .await
            {
                Ok(p) => p,
                Err(e) => {
                    let redact_err =
                        is_secret_grant || session.is_action_password_sensitive_for_session(&raw_action);
                    let safe_err_summary = if redact_err || name == "desktop_type_element" {
                        sanitize_type_element_args_summary(args, &summary)
                    } else {
                        summary.clone()
                    };
                    let err_label = format_action_label_redacted(&raw_action, redact_err);
                    record_mcp_err(name, &err_label, &safe_err_summary, &e);
                    return mcp_err(e);
                }
            };
            if let Some(ws_region) = coop_opts.workspace_region
                && let Some(bounds_err) =
                    check_action_workspace_bounds(&prepared.action, ws_region)
            {
                let redact_bounds =
                    is_secret_grant || is_action_password_sensitive(&prepared.action);
                let safe_err_summary = if redact_bounds {
                    sanitize_type_element_args_summary(args, &summary)
                } else {
                    summary.clone()
                };
                let bounds_label = format_action_label_redacted(&prepared.action, redact_bounds);
                record_mcp_err(name, &bounds_label, &safe_err_summary, &bounds_err);
                return mcp_err(bounds_err);
            }
            let is_pwd_preview = is_action_password_sensitive(&prepared.action);
            let redact_text = is_secret_grant || is_pwd_preview;
            let safe_summary = if redact_text {
                sanitize_type_element_args_summary(args, &summary)
            } else {
                summary.clone()
            };
            let label = format_action_label_redacted(&prepared.action, redact_text);
            let action_ref = if redact_text {
                redact_action_text_payload(&prepared.action)
            } else {
                prepared.action.clone()
            };
            let session_exec = session.clone();
            let expected_epoch = coop_opts.expected_input_epoch;
            let cursor_tag = coop_opts.cursor_tag;
            let cursor_tag_ref = cursor_tag.clone();
            let ws_region = coop_opts.workspace_region;
            let res = session
                .track_mcp_call_with_coop_policy(
                    name,
                    &label,
                    &safe_summary,
                    Some(&action_ref),
                    true,
                    force_confirm_approval,
                    cursor_tag_ref.as_ref(),
                    move |waited_for_approval| async move {
                        let (msg, resolved, new_epoch) = session_exec
                            .execute_prepared_semantic_action_with_coop_and_window(
                                prepared,
                                ActionSource::Mcp,
                                redact_text,
                                waited_for_approval,
                                expected_epoch,
                                cursor_tag,
                                ws_region,
                                target_window_hwnd,
                            )
                            .await?;
                        Ok(mcp_ok(vec![mcp_text(json!({
                            "ok": true,
                            "action": msg,
                            "resolved": resolved,
                            "inputEpoch": new_epoch,
                            "frameSeq": session_exec.latest_frame_seq(),
                        }))]))
                    },
                )
                .await;
            res.unwrap_or_else(mcp_exec_err)
        }

        "desktop_clipboard" => {
            if let Some(txt) = args.get("text").and_then(|v| v.as_str()) {
                let (dw, dh) = session.dimensions();
                let coop_opts = match extract_mcp_coop_opts(args, dw, dh, harness_grant) {
                    Ok(o) => o,
                    Err(e) => {
                        record_mcp_err(
                            name,
                            &format!("{name} (invalid args)"),
                            &summary,
                            &e,
                        );
                        return mcp_err(e);
                    }
                };
                if let Some(expected) = coop_opts.expected_input_epoch {
                    let cur = session.input_epoch();
                    if cur != expected {
                        record_mcp_err(
                            name,
                            &format!("Set clipboard (stale epoch {expected} != {cur})"),
                            &summary,
                            "Stale frame: desktop state changed since expectedInputEpoch.",
                        );
                        return mcp_stale_err(expected, cur, session.latest_frame_seq());
                    }
                }
                let action = DesktopAction::ClipboardSet {
                    text: txt.to_string(),
                };
                let label = format_action_label_redacted(&action, is_secret_grant);
                let action_ref = if is_secret_grant {
                    redact_action_text_payload(&action)
                } else {
                    action.clone()
                };
                let session_exec = session.clone();
                let cursor_tag_ref = coop_opts.cursor_tag.clone();
                let res = session
                    .track_mcp_call_with_coop_policy(
                        name,
                        &label,
                        &summary,
                        Some(&action_ref),
                        true,
                        force_confirm_approval,
                        cursor_tag_ref.as_ref(),
                        move |_| async move {
                            let (_, _, new_epoch) = session_exec
                                .execute_prepared_semantic_action_with_coop_and_window(
                                    PreparedSemanticAction {
                                        action,
                                        target: None,
                                    },
                                    ActionSource::Mcp,
                                    is_secret_grant,
                                    false,
                                    coop_opts.expected_input_epoch,
                                    coop_opts.cursor_tag,
                                    None,
                                    None,
                                )
                                .await?;
                            Ok(mcp_ok(vec![mcp_text(json!({
                                "ok": true,
                                "clipboardText": if is_secret_grant {
                                    "••••".to_string()
                                } else {
                                    session_exec.clipboard_text()
                                },
                                "inputEpoch": new_epoch,
                                "frameSeq": session_exec.latest_frame_seq(),
                            }))]))
                        },
                    )
                    .await;
                res.unwrap_or_else(mcp_exec_err)
            } else {
                let res = session
                    .track_mcp_call_tagged(
                        name,
                        "Read clipboard",
                        &summary,
                        None,
                        false,
                        grant_cursor_tag.as_ref(),
                        || async {
                        Ok(mcp_ok(vec![mcp_text(json!({
                            "clipboardText": session.clipboard_text(),
                        }))]))
                    })
                    .await;
                res.unwrap_or_else(mcp_err)
            }
        }

        _ => {
            let (dw, dh) = session.dimensions();
            let mapped = map_mutating_mcp_action(name, args, dw, dh);
            let action = match mapped {
                Ok(a) => a,
                Err(e) => return mcp_err(e),
            };
            let coop_opts = match extract_mcp_coop_opts(args, dw, dh, harness_grant) {
                Ok(o) => o,
                Err(e) => {
                    record_mcp_err(
                        name,
                        &format!("{name} (invalid args)"),
                        &summary,
                        &e,
                    );
                    return mcp_err(e);
                }
            };
            if let Some(ws_region) = coop_opts.workspace_region
                && let Some(bounds_err) = check_action_workspace_bounds(&action, ws_region)
            {
                record_mcp_err(
                    name,
                    &format_action_label_redacted(&action, is_secret_grant),
                    &summary,
                    &bounds_err,
                );
                return mcp_err(bounds_err);
            }
            if let Some(expected) = coop_opts.expected_input_epoch {
                let cur = session.input_epoch();
                if cur != expected {
                    record_mcp_err(
                        name,
                        &format!(
                            "{} (stale epoch {expected} != {cur})",
                            format_action_label_redacted(&action, is_secret_grant)
                        ),
                        &summary,
                        "Stale frame: desktop state changed since expectedInputEpoch.",
                    );
                    return mcp_stale_err(expected, cur, session.latest_frame_seq());
                }
            }
            let label = format_action_label_redacted(&action, is_secret_grant);
            let action_ref = if is_secret_grant {
                redact_action_text_payload(&action)
            } else {
                action.clone()
            };
            let session_exec = session.clone();
            let cursor_tag_ref = coop_opts.cursor_tag.clone();
            let res = session
                .track_mcp_call_with_coop_policy(
                    name,
                    &label,
                    &summary,
                    Some(&action_ref),
                    true,
                    force_confirm_approval,
                    cursor_tag_ref.as_ref(),
                    move |_| async move {
                        let (msg, _, new_epoch) = session_exec
                            .execute_prepared_semantic_action_with_coop_and_window(
                                PreparedSemanticAction {
                                    action,
                                    target: None,
                                },
                                ActionSource::Mcp,
                                is_secret_grant,
                                false,
                                coop_opts.expected_input_epoch,
                                coop_opts.cursor_tag,
                                coop_opts.workspace_region,
                                target_window_hwnd,
                            )
                            .await?;
                        Ok(mcp_ok(vec![mcp_text(json!({
                            "ok": true,
                            "action": msg,
                            "inputEpoch": new_epoch,
                            "frameSeq": session_exec.latest_frame_seq(),
                        }))]))
                    },
                )
                .await;
            res.unwrap_or_else(mcp_exec_err)
        }
    }
}

fn sanitize_type_element_args_summary(args: &Value, fallback: &str) -> String {
    let mut cloned = args.clone();
    if let Some(obj) = cloned.as_object_mut()
        && obj.contains_key("text")
    {
        obj.insert("text".to_string(), Value::String("••••".to_string()));
        return serde_json::to_string(&cloned)
            .unwrap_or_else(|_| "{\"text\":\"••••\"}".to_string())
            .chars()
            .take(120)
            .collect();
    }
    fallback.chars().take(120).collect()
}

fn sanitize_sequence_args_summary(args: &Value, fallback: &str) -> String {
    let mut cloned = args.clone();
    let mut modified = false;
    if let Some(steps) = cloned.get_mut("steps").and_then(|v| v.as_array_mut()) {
        for step in steps {
            let act_name = step
                .get("action")
                .or_else(|| step.get("tool"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if matches!(
                act_name.as_str(),
                "type_element" | "desktop_type_element" | "typeelement"
            ) {
                for key in ["args", "arguments"] {
                    if let Some(sub) = step.get_mut(key).and_then(|v| v.as_object_mut())
                        && sub.contains_key("text")
                    {
                        sub.insert("text".to_string(), Value::String("••••".to_string()));
                        modified = true;
                    }
                }
                if let Some(obj) = step.as_object_mut()
                    && obj.contains_key("text")
                {
                    obj.insert("text".to_string(), Value::String("••••".to_string()));
                    modified = true;
                }
            }
        }
    }
    if modified {
        serde_json::to_string(&cloned)
            .unwrap_or_else(|_| fallback.to_string())
            .chars()
            .take(120)
            .collect()
    } else {
        fallback.to_string()
    }
}

fn map_mutating_mcp_action(
    name: &str,
    args: &Value,
    width: u32,
    height: u32,
) -> Result<DesktopAction, String> {
    let clamp_x = |n: f64| n.round().clamp(0.0, width.saturating_sub(1) as f64) as i32;
    let clamp_y = |n: f64| n.round().clamp(0.0, height.saturating_sub(1) as f64) as i32;
    let req_num = |k: &str| -> Result<f64, String> {
        args.get(k)
            .and_then(|v| v.as_f64())
            .filter(|f| f.is_finite())
            .ok_or_else(|| format!("{name} requires numeric \"{k}\""))
    };

    match name {
        "desktop_click" => {
            let button = match args.get("button").and_then(|v| v.as_str()) {
                Some("right") => Some(MouseButton::Right),
                Some("middle") => Some(MouseButton::Middle),
                _ => Some(MouseButton::Left),
            };
            Ok(DesktopAction::Click {
                x: clamp_x(req_num("x")?),
                y: clamp_y(req_num("y")?),
                button,
            })
        }
        "desktop_double_click" => Ok(DesktopAction::DoubleClick {
            x: clamp_x(req_num("x")?),
            y: clamp_y(req_num("y")?),
        }),
        "desktop_right_click" => Ok(DesktopAction::RightClick {
            x: clamp_x(req_num("x")?),
            y: clamp_y(req_num("y")?),
        }),
        "desktop_click_element" => {
            let target =
                crate::agent::tools::parse_ui_element_selector(args, width, height)?;
            let button = match args.get("button") {
                None | Some(Value::Null) => Some(MouseButton::Left),
                Some(Value::String(s)) if s == "left" => Some(MouseButton::Left),
                Some(Value::String(s)) if s == "right" => Some(MouseButton::Right),
                Some(Value::String(s)) if s == "middle" => Some(MouseButton::Middle),
                Some(other) => {
                    return Err(format!(
                        "Invalid button \"{other}\". Expected left, right, or middle."
                    ));
                }
            };
            let double_click = match args.get("doubleClick") {
                None | Some(Value::Null) => None,
                Some(Value::Bool(b)) => (*b).then_some(true),
                Some(_) => return Err("\"doubleClick\" must be a boolean.".into()),
            };
            Ok(DesktopAction::ClickElement {
                target,
                button,
                double_click,
                resolved_x: None,
                resolved_y: None,
                resolved_rect: None,
                resolved_label: None,
            })
        }
        "desktop_type_element" => {
            let target =
                crate::agent::tools::parse_ui_element_selector(args, width, height)?;
            let text = args
                .get("text")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "desktop_type_element requires string \"text\"".to_string())?
                .to_string();
            let clear_first = match args.get("clearFirst") {
                None | Some(Value::Null) => None,
                Some(Value::Bool(b)) => (*b).then_some(true),
                Some(_) => return Err("\"clearFirst\" must be a boolean.".into()),
            };
            let newline_mode = match args.get("newlineMode").and_then(|v| v.as_str()) {
                Some("enter") => Some(NewlineMode::Enter),
                Some("shift_enter") | None => Some(NewlineMode::ShiftEnter),
                Some(other) => return Err(format!("Invalid newlineMode \"{other}\"")),
            };
            let method = match args.get("method").and_then(|v| v.as_str()) {
                Some("paste") => Some(TypeMethod::Paste),
                Some("keys") | None => Some(TypeMethod::Keys),
                Some(other) => return Err(format!("Invalid method \"{other}\"")),
            };
            Ok(DesktopAction::TypeElement {
                target,
                text,
                clear_first,
                submit: Some(args.get("submit").and_then(|v| v.as_bool()).unwrap_or(false)),
                newline_mode,
                method,
                restore_clipboard: args.get("restoreClipboard").and_then(|v| v.as_bool()),
                resolved_x: None,
                resolved_y: None,
                resolved_rect: None,
                resolved_label: None,
                resolved_is_password: None,
            })
        }
        "desktop_drag" => Ok(DesktopAction::Drag {
            from_x: clamp_x(req_num("fromX")?),
            from_y: clamp_y(req_num("fromY")?),
            to_x: clamp_x(req_num("toX")?),
            to_y: clamp_y(req_num("toY")?),
        }),
        "desktop_scroll" => Ok(DesktopAction::Scroll {
            x: clamp_x(req_num("x")?),
            y: clamp_y(req_num("y")?),
            delta_y: req_num("deltaY")?.round() as i32,
        }),
        "desktop_type" => {
            let text = args
                .get("text")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "desktop_type requires string \"text\"".to_string())?
                .to_string();
            let newline_mode = match args.get("newlineMode").and_then(|v| v.as_str()) {
                Some("enter") => Some(NewlineMode::Enter),
                Some("shift_enter") | None => Some(NewlineMode::ShiftEnter),
                Some(other) => return Err(format!("Invalid newlineMode \"{other}\"")),
            };
            let method = match args.get("method").and_then(|v| v.as_str()) {
                Some("paste") => Some(TypeMethod::Paste),
                Some("keys") | None => Some(TypeMethod::Keys),
                Some(other) => return Err(format!("Invalid method \"{other}\"")),
            };
            Ok(DesktopAction::TypeText {
                text,
                submit: Some(args.get("submit").and_then(|v| v.as_bool()).unwrap_or(false)),
                newline_mode,
                method,
                restore_clipboard: args.get("restoreClipboard").and_then(|v| v.as_bool()),
            })
        }
        "desktop_paste" => {
            let text = args
                .get("text")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "desktop_paste requires string \"text\"".to_string())?
                .to_string();
            Ok(DesktopAction::TypeText {
                text,
                submit: Some(args.get("submit").and_then(|v| v.as_bool()).unwrap_or(false)),
                newline_mode: None,
                method: Some(TypeMethod::Paste),
                restore_clipboard: args.get("restoreClipboard").and_then(|v| v.as_bool()),
            })
        }
        "desktop_press_key" => {
            let key = args
                .get("key")
                .and_then(|v| v.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "desktop_press_key requires non-empty \"key\"".to_string())?;
            Ok(DesktopAction::PressKey { key })
        }
        "desktop_hotkey" => {
            let keys: Vec<String> = match args.get("keys") {
                Some(Value::Array(arr)) => arr
                    .iter()
                    .filter_map(|v| v.as_str().map(|s| s.trim().to_string()))
                    .filter(|s| !s.is_empty())
                    .collect(),
                Some(Value::String(s)) => s
                    .split('+')
                    .map(|p| p.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect(),
                _ => vec![],
            };
            if keys.is_empty() {
                return Err("desktop_hotkey requires non-empty \"keys\"".into());
            }
            if keys.len() > crate::types::MAX_ACTION_PREVIEW_HOTKEY_KEYS {
                return Err(format!(
                    "desktop_hotkey supports at most {} keys per chord.",
                    crate::types::MAX_ACTION_PREVIEW_HOTKEY_KEYS
                ));
            }
            Ok(DesktopAction::Hotkey { keys })
        }
        _ => Err(format!("Unknown MCP tool: {name}")),
    }
}

pub async fn handle_mcp_json_rpc(
    req: &Value,
    header_session: Option<&str>,
    query_session: Option<&str>,
) -> Option<Value> {
    handle_mcp_json_rpc_with_context(req, header_session, query_session, None).await
}

pub async fn handle_mcp_json_rpc_with_context(
    req: &Value,
    header_session: Option<&str>,
    query_session: Option<&str>,
    mcp_session_id: Option<&str>,
) -> Option<Value> {
    handle_mcp_json_rpc_with_harness_grant(req, header_session, query_session, mcp_session_id, None)
        .await
}

pub async fn handle_mcp_json_rpc_with_harness_grant(
    req: &Value,
    header_session: Option<&str>,
    query_session: Option<&str>,
    mcp_session_id: Option<&str>,
    harness_grant: Option<&HarnessMcpGrantInfo>,
) -> Option<Value> {
    let id = req.get("id").cloned();
    let method = req.get("method").and_then(|v| v.as_str()).unwrap_or("");

    // Notifications (no id or notifications/initialized) produce 204 / no JSON-RPC body
    if id.is_none() || method == "notifications/initialized" {
        return None;
    }

    let req_id = id.unwrap();
    let params = req.get("params").cloned().unwrap_or_else(|| json!({}));

    let result = match method {
        "initialize" => {
            json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "result": {
                    "protocolVersion": "2024-11-05",
                    "serverInfo": {
                        "name": "versyxdesk",
                        "version": crate::core_version(),
                    },
                    "capabilities": {
                        "tools": { "listChanged": false },
                        "prompts": { "listChanged": false },
                        "resources": {
                            "subscribe": true,
                            "listChanged": false
                        }
                    }
                }
            })
        }
        "ping" => {
            json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "result": {}
            })
        }
        "tools/list" => {
            json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "result": {
                    "tools": mcp_tool_definitions_for_grant(harness_grant),
                }
            })
        }
        "tools/call" => {
            let tool_name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let tool_args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            let tool_result = execute_mcp_tool_with_grant(
                tool_name,
                &tool_args,
                header_session,
                query_session,
                harness_grant,
            )
            .await;
            json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "result": tool_result,
            })
        }
        "prompts/list" => {
            let prompts = build_mcp_prompts_list_for_grant(harness_grant);
            json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "result": {
                    "prompts": prompts,
                }
            })
        }
        "prompts/get" => handle_mcp_prompts_get(&req_id, &params, harness_grant),
        "resources/list" => {
            json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "result": {
                    "resources": build_mcp_resources_list_for_grant(harness_grant),
                }
            })
        }
        "resources/templates/list" => {
            json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "result": {
                    "resourceTemplates": build_mcp_resource_templates_list(),
                }
            })
        }
        "resources/read" => handle_mcp_resources_read(&req_id, &params, harness_grant).await,
        "resources/subscribe" => {
            handle_mcp_resources_subscribe(&req_id, &params, mcp_session_id, harness_grant)
        }
        "resources/unsubscribe" => {
            handle_mcp_resources_unsubscribe(&req_id, &params, mcp_session_id, harness_grant)
        }
        other => {
            json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "error": {
                    "code": -32601,
                    "message": format!("Method not found: {other}"),
                }
            })
        }
    };

    Some(result)
}

fn format_mcp_playbook_description(
    pb: &crate::types::Playbook,
    hosts_by_id: &std::collections::HashMap<String, String>,
) -> String {
    let base = match pb.description.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(d) => format!("{} — {d}", pb.name),
        None => pb.name.clone(),
    };
    if let Some(ref hid) = pb.host_id {
        let host_label = hosts_by_id
            .get(hid)
            .map(|n| format!("{n} ({hid})"))
            .unwrap_or_else(|| hid.clone());
        format!("[Host: {host_label}] {base}")
    } else {
        base
    }
}

pub fn build_mcp_prompts_list_for_grant(grant: Option<&HarnessMcpGrantInfo>) -> Vec<Value> {
    let pinned_host_id: Option<Option<String>> = grant.map(|g| {
        SESSION_MANAGER
            .get_session(&g.session_id)
            .map(|s| s.host.id.clone())
    });

    let hosts_by_id: std::collections::HashMap<String, String> =
        crate::store::config::CONFIG_STORE
            .list_public_hosts()
            .into_iter()
            .filter(|h| match &pinned_host_id {
                None => true,
                Some(Some(hid)) => h.id == *hid,
                Some(None) => false,
            })
            .map(|h| (h.id, h.name))
            .collect();

    crate::store::config::CONFIG_STORE
        .list_playbooks(None)
        .into_iter()
        .filter(|pb| match (&pinned_host_id, pb.host_id.as_deref()) {
            (None, _) => true,
            (Some(_), None) => true,
            (Some(Some(hid)), Some(pb_hid)) => pb_hid == hid.as_str(),
            (Some(None), Some(_)) => false,
        })
        .map(|pb| {
            let desc = format_mcp_playbook_description(&pb, &hosts_by_id);
            let arguments: Vec<Value> = pb
                .params
                .into_iter()
                .map(|p| {
                    let mut arg_desc = p
                        .description
                        .or(p.label)
                        .unwrap_or_else(|| p.name.clone());
                    if p.secret {
                        arg_desc = format!("{arg_desc} (secret)");
                    }
                    json!({
                        "name": p.name,
                        "description": arg_desc,
                        "required": p.required,
                    })
                })
                .collect();
            json!({
                "name": pb.id,
                "description": desc,
                "arguments": arguments,
            })
        })
        .collect()
}

fn handle_mcp_prompts_get(
    req_id: &Value,
    params: &Value,
    harness_grant: Option<&HarnessMcpGrantInfo>,
) -> Value {
    let Some(name) = params
        .get("name")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return json!({
            "jsonrpc": "2.0",
            "id": req_id,
            "error": {
                "code": -32602,
                "message": "prompts/get requires non-empty string \"name\".",
            }
        });
    };

    let Some(playbook) = crate::store::config::CONFIG_STORE.get_playbook(name) else {
        return json!({
            "jsonrpc": "2.0",
            "id": req_id,
            "error": {
                "code": -32602,
                "message": format!("Unknown prompt/playbook: {name}"),
            }
        });
    };
    if let Some(grant) = harness_grant
        && let Some(ref pb_hid) = playbook.host_id
    {
        let allowed = SESSION_MANAGER
            .get_session(&grant.session_id)
            .is_some_and(|s| s.host.id == *pb_hid);
        if !allowed {
            return json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "error": {
                    "code": -32602,
                    "message": format!("Unknown prompt/playbook: {name}"),
                }
            });
        }
    }

    let mut supplied = std::collections::HashMap::new();
    if let Some(args_val) = params.get("arguments")
        && !args_val.is_null()
    {
        let Some(obj) = args_val.as_object() else {
            return json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "error": {
                    "code": -32602,
                    "message": "prompts/get \"arguments\" must be an object mapping parameter names to strings.",
                }
            });
        };
        for (k, v) in obj {
            let Some(s) = v.as_str() else {
                return json!({
                    "jsonrpc": "2.0",
                    "id": req_id,
                    "error": {
                        "code": -32602,
                        "message": format!("prompts/get argument \"{k}\" must be a string."),
                    }
                });
            };
            supplied.insert(k.clone(), s.to_string());
        }
    }

    let hosts_by_id: std::collections::HashMap<String, String> = crate::store::config::CONFIG_STORE
        .list_public_hosts()
        .into_iter()
        .map(|h| (h.id, h.name))
        .collect();
    let full_desc = format_mcp_playbook_description(&playbook, &hosts_by_id);

    match crate::playbooks::render_playbook_as_mcp_prompt(&playbook, &supplied) {
        Ok(text) => json!({
            "jsonrpc": "2.0",
            "id": req_id,
            "result": {
                "description": full_desc,
                "messages": [
                    {
                        "role": "user",
                        "content": {
                            "type": "text",
                            "text": text,
                        }
                    }
                ]
            }
        }),
        Err(err) => json!({
            "jsonrpc": "2.0",
            "id": req_id,
            "error": {
                "code": -32602,
                "message": err,
            }
        }),
    }
}

// ==================== Multi-Host MCP Tools & Resources ====================

fn build_sanitized_hosts_payload(protocol_filter: Option<HostProtocol>) -> Value {
    let ui_prefs = CONFIG_STORE.get_ui_preferences();
    let sandbox_enabled = ui_prefs.show_sandbox;
    let sessions = SESSION_MANAGER.list_sessions();
    let active_sid = SESSION_MANAGER.active_session_id();

    let mut sessions_by_host: HashMap<String, Vec<String>> = HashMap::new();
    let mut connected_by_host: HashMap<String, usize> = HashMap::new();
    for s in &sessions {
        sessions_by_host
            .entry(s.host_id.clone())
            .or_default()
            .push(s.id.clone());
        if s.connected {
            *connected_by_host.entry(s.host_id.clone()).or_insert(0) += 1;
        }
    }

    let hosts: Vec<Value> = CONFIG_STORE
        .list_public_hosts()
        .into_iter()
        .filter(|h| sandbox_enabled || h.protocol != HostProtocol::Sandbox)
        .filter(|h| protocol_filter.is_none_or(|pf| h.protocol == pf))
        .map(|mut h| {
            // Never disclose local client filesystem paths to external MCP clients.
            h.rdp_shared_dir = None;
            let active_session_ids = sessions_by_host.remove(&h.id).unwrap_or_default();
            let connected_count = connected_by_host.get(&h.id).copied().unwrap_or(0);
            let mut val = serde_json::to_value(&h).unwrap_or_else(|_| json!({}));
            if let Some(obj) = val.as_object_mut() {
                obj.insert("activeSessionIds".into(), json!(active_session_ids));
                obj.insert("connectedSessionCount".into(), json!(connected_count));
            }
            val
        })
        .collect();

    json!({
        "hosts": hosts,
        "count": hosts.len(),
        "sandboxEnabled": sandbox_enabled,
        "activeSessionId": active_sid,
        "maxConcurrentSessions": MAX_CONCURRENT_SESSIONS,
    })
}

pub fn redact_session_info_for_mcp(mut info: crate::types::SessionInfo) -> crate::types::SessionInfo {
    // Never disclose local client filesystem paths (%USERPROFILE%\Videos\VersyxDesk\...,
    // RDP shared folders, etc.) to MCP clients.
    if let Some(ref mut rec) = info.video_recording {
        rec.file_path = None;
        rec.last_completed_path = None;
    }
    info.rdp_shared_dir = None;
    info
}

fn build_sessions_payload(
    host_id_filter: Option<&str>,
    pinned_session_id: Option<&str>,
) -> Value {
    let active_sid = SESSION_MANAGER.active_session_id();
    let sessions: Vec<Value> = SESSION_MANAGER
        .list_sessions()
        .into_iter()
        .filter(|s| pinned_session_id.is_none_or(|ps| s.id == ps))
        .filter(|s| host_id_filter.is_none_or(|hid| s.host_id == hid))
        .map(|s| {
            let is_active = active_sid.as_deref() == Some(s.id.as_str());
            let clean = redact_session_info_for_mcp(s);
            let mut val = serde_json::to_value(&clean).unwrap_or_else(|_| json!({}));
            if let Some(obj) = val.as_object_mut() {
                obj.insert("isActive".into(), json!(is_active));
            }
            val
        })
        .collect();

    let visible_active_sid = match pinned_session_id {
        Some(ps) => active_sid.filter(|a| a == ps),
        None => active_sid,
    };

    json!({
        "sessions": sessions,
        "count": sessions.len(),
        "activeSessionId": visible_active_sid,
        "maxConcurrentSessions": MAX_CONCURRENT_SESSIONS,
    })
}

fn build_session_info_payload(session: &DesktopSession) -> Value {
    let info = redact_session_info_for_mcp(session.get_info());
    let raw_host = CONFIG_STORE.get_host(&session.host.id);
    let host = raw_host.as_ref().map(|h| {
        let mut pub_host = ConfigStore::to_public_host(h);
        pub_host.rdp_shared_dir = None;
        pub_host
    });
    let host_regions = raw_host
        .and_then(|h| h.saved_regions)
        .unwrap_or_default();
    let active_sid = SESSION_MANAGER.active_session_id();
    json!({
        "session": info,
        "isActive": active_sid.as_deref() == Some(session.id.as_str()),
        "host": host,
        "savedRegions": host_regions,
        "guardrails": host.as_ref().map(|h| &h.guardrails),
    })
}

fn build_session_actions_payload(session: &DesktopSession) -> Value {
    const MAX_RESOURCE_ACTIONS: usize = 100;
    const MAX_RESOURCE_MCP_ACTIVITIES: usize = 50;

    let all_recorded = session.recorded_actions();
    let rec_start = all_recorded.len().saturating_sub(MAX_RESOURCE_ACTIONS);
    let recorded = &all_recorded[rec_start..];

    let all_mcp = session.mcp_activities();
    let mcp_start = all_mcp.len().saturating_sub(MAX_RESOURCE_MCP_ACTIVITIES);
    let mcp_activities = &all_mcp[mcp_start..];

    json!({
        "sessionId": session.id,
        "hostId": session.host.id,
        "totalRecordedActions": all_recorded.len(),
        "recordedActions": recorded,
        "totalMcpActivities": all_mcp.len(),
        "mcpActivities": mcp_activities,
    })
}

fn execute_desktop_list_hosts(args: &Value) -> Value {
    let protocol_filter = match args.get("protocol") {
        None | Some(Value::Null) => None,
        Some(v) => match v.as_str().map(str::trim) {
            Some("native") => Some(HostProtocol::Native),
            Some("rdp") => Some(HostProtocol::Rdp),
            Some("vnc") => Some(HostProtocol::Vnc),
            Some("sandbox") => Some(HostProtocol::Sandbox),
            _ => {
                return mcp_err(
                    "Invalid protocol filter. Expected one of: native, rdp, vnc, sandbox.",
                );
            }
        },
    };
    mcp_ok(vec![mcp_text(build_sanitized_hosts_payload(
        protocol_filter,
    ))])
}

fn execute_desktop_list_sessions(
    args: &Value,
    harness_grant: Option<&HarnessMcpGrantInfo>,
) -> Value {
    let host_filter = match args.get("hostId") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed)
            }
        }
        Some(_) => return mcp_err("\"hostId\" must be a string."),
    };
    mcp_ok(vec![mcp_text(build_sessions_payload(
        host_filter,
        harness_grant.map(|g| g.session_id.as_str()),
    ))])
}

async fn execute_desktop_connect_host(args: &Value) -> Value {
    // Strictly allowlist parameters so arbitrary targets, credentials, or typos are always rejected.
    const ALLOWED_CONNECT_FIELDS: &[&str] = &[
        "hostId",
        "hostName",
        "reuseExisting",
        "activate",
        "waitMs",
        "width",
        "height",
    ];
    if let Some(obj) = args.as_object() {
        for key in obj.keys() {
            if !ALLOWED_CONNECT_FIELDS.contains(&key.as_str()) {
                return mcp_err(format!(
                    "desktop_connect_host only connects to already-saved VersyxDesk hosts using allowed parameters ({}); unexpected parameter \"{key}\" is not permitted.",
                    ALLOWED_CONNECT_FIELDS.join(", ")
                ));
            }
        }
    }

    let host_id = match args.get("hostId") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => {
            let t = s.trim();
            if t.is_empty() { None } else { Some(t.to_string()) }
        }
        Some(_) => return mcp_err("\"hostId\" must be a string."),
    };
    let host_name = match args.get("hostName") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => {
            let t = s.trim();
            if t.is_empty() { None } else { Some(t.to_string()) }
        }
        Some(_) => return mcp_err("\"hostName\" must be a string."),
    };

    if host_id.is_none() && host_name.is_none() {
        return mcp_err(
            "desktop_connect_host requires \"hostId\" (preferred) or \"hostName\" matching a saved host from desktop_list_hosts.",
        );
    }

    let show_sandbox = CONFIG_STORE.get_ui_preferences().show_sandbox;
    let all_hosts = CONFIG_STORE.list_hosts();
    let target_host = match resolve_connect_host_from_list(
        &all_hosts,
        show_sandbox,
        host_id.as_deref(),
        host_name.as_deref(),
    ) {
        Ok(h) => h,
        Err(msg) => return mcp_err(msg),
    };

    let reuse_existing = match args.get("reuseExisting") {
        None | Some(Value::Null) => true,
        Some(Value::Bool(b)) => *b,
        Some(_) => return mcp_err("\"reuseExisting\" must be a boolean."),
    };
    let activate = match args.get("activate") {
        None | Some(Value::Null) => true,
        Some(Value::Bool(b)) => *b,
        Some(_) => return mcp_err("\"activate\" must be a boolean."),
    };
    let wait_ms = match args.get("waitMs") {
        None | Some(Value::Null) => 5_000u64,
        Some(v) => match json_finite_u64(Some(v)) {
            Some(ms) => ms.min(15_000),
            None => return mcp_err("\"waitMs\" must be a non-negative finite number (0..=15000)."),
        },
    };
    let width = match args.get("width") {
        None | Some(Value::Null) => None,
        Some(v) => match json_finite_u32(Some(v)) {
            Some(w) => Some(w.clamp(640, 4096)),
            None => return mcp_err("\"width\" must be a finite number (640..=4096)."),
        },
    };
    let height = match args.get("height") {
        None | Some(Value::Null) => None,
        Some(v) => match json_finite_u32(Some(v)) {
            Some(h) => Some(h.clamp(480, 2160)),
            None => return mcp_err("\"height\" must be a finite number (480..=2160)."),
        },
    };

    // Do not switch `active_session_id` until after readiness / liveness verification so a
    // failed initial connection never hijacks an active desktop session or leaks a dead slot.
    let (session, reused) = if reuse_existing
        && let Some(existing) = SESSION_MANAGER.find_session_by_host_id(&target_host.id)
        && !existing.is_disposed()
        && SESSION_MANAGER.get_session(&existing.id).is_some()
    {
        (existing, true)
    } else {
        match SESSION_MANAGER.create_session_with_options(&target_host.id, width, height, false) {
            Ok(s) => (s, false),
            Err(e) => return mcp_err(e),
        }
    };

    let (mut info, mut connecting, mut last_error) = session.info_with_connection_status();
    if wait_ms > 0 && !(info.connected && info.headless_ready) {
        let deadline = Instant::now() + Duration::from_millis(wait_ms);
        let mut frame_rx = session.subscribe_frames();
        let mut ev_rx = session.subscribe_events();
        loop {
            let (cur_info, is_conn, _) = session.info_with_connection_status();
            if (cur_info.connected && cur_info.headless_ready)
                || (!cur_info.connected && !is_conn && cur_info.reconnect.is_none())
                || session.is_disposed()
            {
                break;
            }
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            let remain = (deadline - now).min(Duration::from_millis(100));
            tokio::select! {
                _ = frame_rx.changed() => {}
                _ = ev_rx.recv() => {}
                _ = tokio::time::sleep(remain) => {}
            }
        }
        let (final_info, is_conn, err) = session.info_with_connection_status();
        info = final_info;
        connecting = is_conn;
        last_error = err;
    }

    // Clean up newly spawned sessions that failed immediately (no active reconnect) so retries
    // never leak permanent dead slots toward MAX_CONCURRENT_SESSIONS or clobber active_session_id.
    if !reused && !info.connected && !connecting && info.reconnect.is_none() {
        SESSION_MANAGER.delete_session(&session.id);
        let reason =
            last_error.unwrap_or_else(|| "Session closed before establishing connection.".into());
        return mcp_err(format!(
            "Failed to connect to saved host \"{}\" ({}): {reason}",
            target_host.name, target_host.id
        ));
    }

    if session.is_disposed() || SESSION_MANAGER.get_session(&session.id).is_none() {
        return mcp_err(format!(
            "Session for saved host \"{}\" ({}) closed before becoming ready.",
            target_host.name, target_host.id
        ));
    }

    if activate && !SESSION_MANAGER.set_active_session(&session.id) {
        return mcp_err(format!(
            "Session for saved host \"{}\" ({}) closed before activation.",
            target_host.name, target_host.id
        ));
    }

    let is_active = SESSION_MANAGER.active_session_id().as_deref() == Some(session.id.as_str());
    let clean_info = redact_session_info_for_mcp(info);
    mcp_ok(vec![mcp_text(json!({
        "sessionId": session.id,
        "hostId": session.host.id,
        "hostName": session.host.name,
        "protocol": session.host.protocol,
        "reused": reused,
        "isActive": is_active,
        "ready": clean_info.connected && clean_info.headless_ready,
        "connected": clean_info.connected,
        "connecting": connecting,
        "headlessReady": clean_info.headless_ready,
        "width": clean_info.width,
        "height": clean_info.height,
        "lastError": last_error,
        "session": clean_info,
    }))])
}

fn build_mcp_resources_list_for_grant(grant: Option<&HarnessMcpGrantInfo>) -> Vec<Value> {
    let mut resources = Vec::new();
    if grant.is_none() {
        resources.push(json!({
            "uri": "versyxdesk://hosts",
            "name": "Saved Windows Hosts",
            "description": "Sanitized list of saved VersyxDesk hosts (zero secrets) and active session bindings.",
            "mimeType": "application/json",
        }));
        resources.push(json!({
            "uri": "versyxdesk://sessions",
            "name": "Active Desktop Sessions",
            "description": "Live VersyxDesk remote desktop sessions across all connected hosts.",
            "mimeType": "application/json",
        }));
    }

    for sess in SESSION_MANAGER.list_sessions() {
        if let Some(g) = grant
            && sess.id != g.session_id
        {
            continue;
        }
        let sid = &sess.id;
        let label = &sess.host_name;
        resources.push(json!({
            "uri": format!("versyxdesk://sessions/{sid}/info"),
            "name": format!("{label} ({sid}) — Session Info"),
            "description": "Session metadata, monitor geometry, saved regions, and host guardrails.",
            "mimeType": "application/json",
        }));
        resources.push(json!({
            "uri": format!("versyxdesk://sessions/{sid}/actions"),
            "name": format!("{label} ({sid}) — Action & MCP Log"),
            "description": "Recent recorded desktop actions and MCP tool activity log for this session.",
            "mimeType": "application/json",
        }));
        resources.push(json!({
            "uri": format!("versyxdesk://sessions/{sid}/screenshot"),
            "name": format!("{label} ({sid}) — Live Screenshot"),
            "description": "Live headless-compatible PNG snapshot of the remote Windows desktop.",
            "mimeType": "image/png",
        }));
        resources.push(json!({
            "uri": format!("versyxdesk://sessions/{sid}/clipboard"),
            "name": format!("{label} ({sid}) — Remote Clipboard"),
            "description": "Current remote Windows plain-text clipboard synced through VersyxDesk.",
            "mimeType": "text/plain",
        }));
    }

    resources
}

fn is_resource_allowed_for_grant(
    uri: &VersyxResourceUri,
    grant: Option<&HarnessMcpGrantInfo>,
) -> bool {
    let Some(g) = grant else {
        return true;
    };
    match uri {
        VersyxResourceUri::Hosts | VersyxResourceUri::Sessions => false,
        VersyxResourceUri::SessionInfo(sid)
        | VersyxResourceUri::SessionActions(sid)
        | VersyxResourceUri::SessionScreenshot(sid)
        | VersyxResourceUri::SessionClipboard(sid) => sid == &g.session_id,
    }
}

fn build_mcp_resource_templates_list() -> Vec<Value> {
    vec![
        json!({
            "uriTemplate": "versyxdesk://sessions/{sessionId}/info",
            "name": "Session Info",
            "description": "Metadata, monitors, saved regions, and guardrails for a live VersyxDesk session.",
            "mimeType": "application/json",
        }),
        json!({
            "uriTemplate": "versyxdesk://sessions/{sessionId}/actions",
            "name": "Session Action & MCP Log",
            "description": "Recent recorded desktop actions and MCP tool call activity for a live session.",
            "mimeType": "application/json",
        }),
        json!({
            "uriTemplate": "versyxdesk://sessions/{sessionId}/screenshot",
            "name": "Session Live Screenshot",
            "description": "Live PNG screenshot snapshot of a remote Windows desktop session.",
            "mimeType": "image/png",
        }),
        json!({
            "uriTemplate": "versyxdesk://sessions/{sessionId}/clipboard",
            "name": "Session Clipboard",
            "description": "Current plain-text remote clipboard synced for a live session.",
            "mimeType": "text/plain",
        }),
    ]
}

fn mcp_resource_not_found(req_id: &Value, uri: &str, message: impl Into<String>) -> Value {
    let safe_uri: String = uri.chars().take(256).collect();
    json!({
        "jsonrpc": "2.0",
        "id": req_id,
        "error": {
            "code": -32002,
            "message": message.into(),
            "data": { "uri": safe_uri }
        }
    })
}

async fn handle_mcp_resources_read(
    req_id: &Value,
    params: &Value,
    harness_grant: Option<&HarnessMcpGrantInfo>,
) -> Value {
    let Some(uri_raw) = params
        .get("uri")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return json!({
            "jsonrpc": "2.0",
            "id": req_id,
            "error": {
                "code": -32602,
                "message": "resources/read requires non-empty string \"uri\".",
            }
        });
    };

    let parsed = match parse_versyx_resource_uri(uri_raw) {
        Ok(p) => p,
        Err(err) => return mcp_resource_not_found(req_id, uri_raw, err),
    };
    let canonical = parsed.canonical_uri();
    if !is_resource_allowed_for_grant(&parsed, harness_grant) {
        return mcp_resource_not_found(
            req_id,
            &canonical,
            "Agent MCP grant is bound to its owning session and cannot access external resources.",
        );
    }

    match parsed {
        VersyxResourceUri::Hosts => {
            let payload = build_sanitized_hosts_payload(None);
            let text = serde_json::to_string_pretty(&payload).unwrap_or_else(|_| payload.to_string());
            json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "result": {
                    "contents": [{
                        "uri": canonical,
                        "mimeType": "application/json",
                        "text": text,
                    }]
                }
            })
        }
        VersyxResourceUri::Sessions => {
            let payload = build_sessions_payload(None, None);
            let text = serde_json::to_string_pretty(&payload).unwrap_or_else(|_| payload.to_string());
            json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "result": {
                    "contents": [{
                        "uri": canonical,
                        "mimeType": "application/json",
                        "text": text,
                    }]
                }
            })
        }
        VersyxResourceUri::SessionInfo(sid) => {
            let Some(session) = SESSION_MANAGER.get_session(&sid) else {
                return mcp_resource_not_found(
                    req_id,
                    &canonical,
                    format!("VersyxDesk session not found: {sid}"),
                );
            };
            let payload = build_session_info_payload(&session);
            let text = serde_json::to_string_pretty(&payload).unwrap_or_else(|_| payload.to_string());
            json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "result": {
                    "contents": [{
                        "uri": canonical,
                        "mimeType": "application/json",
                        "text": text,
                    }]
                }
            })
        }
        VersyxResourceUri::SessionActions(sid) => {
            let Some(session) = SESSION_MANAGER.get_session(&sid) else {
                return mcp_resource_not_found(
                    req_id,
                    &canonical,
                    format!("VersyxDesk session not found: {sid}"),
                );
            };
            let payload = build_session_actions_payload(&session);
            let text = serde_json::to_string_pretty(&payload).unwrap_or_else(|_| payload.to_string());
            json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "result": {
                    "contents": [{
                        "uri": canonical,
                        "mimeType": "application/json",
                        "text": text,
                    }]
                }
            })
        }
        VersyxResourceUri::SessionScreenshot(sid) => {
            let Some(session) = SESSION_MANAGER.get_session(&sid) else {
                return mcp_resource_not_found(
                    req_id,
                    &canonical,
                    format!("VersyxDesk session not found: {sid}"),
                );
            };
            match session
                .capture_screenshot(false, Some(1280), None, None, None)
                .await
            {
                Ok(shot) => json!({
                    "jsonrpc": "2.0",
                    "id": req_id,
                    "result": {
                        "contents": [{
                            "uri": canonical,
                            "mimeType": "image/png",
                            "blob": STANDARD.encode(&shot.buffer),
                        }]
                    }
                }),
                Err(err) => json!({
                    "jsonrpc": "2.0",
                    "id": req_id,
                    "error": {
                        "code": -32603,
                        "message": err,
                        "data": { "uri": canonical }
                    }
                }),
            }
        }
        VersyxResourceUri::SessionClipboard(sid) => {
            let Some(session) = SESSION_MANAGER.get_session(&sid) else {
                return mcp_resource_not_found(
                    req_id,
                    &canonical,
                    format!("VersyxDesk session not found: {sid}"),
                );
            };
            json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "result": {
                    "contents": [{
                        "uri": canonical,
                        "mimeType": "text/plain",
                        "text": session.clipboard_text(),
                    }]
                }
            })
        }
    }
}

fn handle_mcp_resources_subscribe(
    req_id: &Value,
    params: &Value,
    mcp_session_id: Option<&str>,
    harness_grant: Option<&HarnessMcpGrantInfo>,
) -> Value {
    let Some(mcp_sid) = mcp_session_id.map(str::trim).filter(|s| !s.is_empty()) else {
        return json!({
            "jsonrpc": "2.0",
            "id": req_id,
            "error": {
                "code": -32602,
                "message": "resources/subscribe requires a valid Mcp-Session-Id header obtained from initialize.",
            }
        });
    };
    let Some(uri_raw) = params
        .get("uri")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return json!({
            "jsonrpc": "2.0",
            "id": req_id,
            "error": {
                "code": -32602,
                "message": "resources/subscribe requires non-empty string \"uri\".",
            }
        });
    };
    let parsed = match parse_versyx_resource_uri(uri_raw) {
        Ok(p) => p,
        Err(err) => return mcp_resource_not_found(req_id, uri_raw, err),
    };
    let canonical = parsed.canonical_uri();
    if !is_resource_allowed_for_grant(&parsed, harness_grant) {
        return mcp_resource_not_found(
            req_id,
            &canonical,
            "Agent MCP grant is bound to its owning session and cannot access external resources.",
        );
    }
    match MCP_SSE_REGISTRY.subscribe_for_owner(
        mcp_sid,
        parsed,
        harness_grant.map(|g| g.run_id.as_str()),
    ) {
        Ok(()) => json!({
            "jsonrpc": "2.0",
            "id": req_id,
            "result": {}
        }),
        Err((-32002, msg)) => mcp_resource_not_found(req_id, &canonical, msg),
        Err((code, msg)) => json!({
            "jsonrpc": "2.0",
            "id": req_id,
            "error": {
                "code": code,
                "message": msg,
            }
        }),
    }
}

fn handle_mcp_resources_unsubscribe(
    req_id: &Value,
    params: &Value,
    mcp_session_id: Option<&str>,
    harness_grant: Option<&HarnessMcpGrantInfo>,
) -> Value {
    let Some(mcp_sid) = mcp_session_id.map(str::trim).filter(|s| !s.is_empty()) else {
        return json!({
            "jsonrpc": "2.0",
            "id": req_id,
            "error": {
                "code": -32602,
                "message": "resources/unsubscribe requires a valid Mcp-Session-Id header obtained from initialize.",
            }
        });
    };
    let Some(uri_raw) = params
        .get("uri")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return json!({
            "jsonrpc": "2.0",
            "id": req_id,
            "error": {
                "code": -32602,
                "message": "resources/unsubscribe requires non-empty string \"uri\".",
            }
        });
    };
    let parsed = match parse_versyx_resource_uri(uri_raw) {
        Ok(p) => p,
        Err(err) => return mcp_resource_not_found(req_id, uri_raw, err),
    };
    let canonical = parsed.canonical_uri();
    match MCP_SSE_REGISTRY.unsubscribe_for_owner(
        mcp_sid,
        &canonical,
        harness_grant.map(|g| g.run_id.as_str()),
    ) {
        Ok(()) => json!({
            "jsonrpc": "2.0",
            "id": req_id,
            "result": {}
        }),
        Err((code, msg)) => json!({
            "jsonrpc": "2.0",
            "id": req_id,
            "error": {
                "code": code,
                "message": msg,
            }
        }),
    }
}

fn resolve_connect_host_from_list(
    hosts: &[crate::types::HostConfig],
    show_sandbox: bool,
    host_id: Option<&str>,
    host_name: Option<&str>,
) -> Result<crate::types::HostConfig, String> {
    let target_host = if let Some(hid) = host_id {
        let host = hosts
            .iter()
            .find(|h| h.id == hid)
            .cloned()
            .ok_or_else(|| format!("Saved host not found: {hid}"))?;
        if let Some(hname) = host_name
            && host.name.trim().to_lowercase() != hname.to_lowercase()
        {
            return Err(format!(
                "Host mismatch: hostId \"{hid}\" belongs to \"{}\", not \"{hname}\".",
                host.name
            ));
        }
        host
    } else {
        let raw_name = host_name.unwrap_or("");
        let needle = raw_name.to_lowercase();
        let mut matches: Vec<_> = hosts
            .iter()
            .filter(|h| h.name.trim().to_lowercase() == needle)
            .cloned()
            .collect();
        // When Sandbox is hidden in settings and a visible non-Sandbox host matches by name,
        // don't let the hidden Sandbox entry trigger a false ambiguity error.
        if !show_sandbox && matches.iter().any(|h| h.protocol != HostProtocol::Sandbox) {
            matches.retain(|h| h.protocol != HostProtocol::Sandbox);
        }
        match matches.len() {
            0 => {
                return Err(format!(
                    "No saved host found matching hostName \"{raw_name}\". Call desktop_list_hosts to inspect saved hosts."
                ));
            }
            1 => matches.into_iter().next().unwrap(),
            _ => {
                let ids: Vec<String> = matches.iter().map(|h| h.id.clone()).collect();
                return Err(format!(
                    "Ambiguous hostName \"{raw_name}\" matches multiple saved hosts ({}). Pass explicit hostId instead.",
                    ids.join(", ")
                ));
            }
        }
    };

    if target_host.protocol == HostProtocol::Sandbox && !show_sandbox {
        return Err(
            "Windows Sandbox is disabled in VersyxDesk settings. Enable it in Settings or choose another saved host."
                .to_string(),
        );
    }
    Ok(target_host)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::HostConfig;

    fn make_host(id: &str, name: &str, protocol: HostProtocol) -> HostConfig {
        HostConfig {
            id: id.into(),
            name: name.into(),
            description: None,
            protocol,
            hostname: "192.0.2.10".into(),
            port: 4685,
            username: None,
            password: None,
            domain: None,
            security: None,
            ignore_cert: None,
            pinned_cert_sha256: None,
            mac_address: None,
            wol_broadcast: None,
            width: None,
            height: None,
            dpi: None,
            resize_method: None,
            monitor_preset: None,
            enable_wallpaper: None,
            enable_font_smoothing: None,
            enable_desktop_composition: None,
            enable_audio: None,
            color_depth: None,
            saved_regions: None,
            guardrails: None,
            key_deck: None,
            ssh_tunnel: None,
            transport_mode: None,
            rdp_monitor_layout: None,
            rdp_drive_redirection: None,
            rdp_shared_dir: None,
            rdp_drive_read_only: None,
            tags: None,
            created_at: String::new(),
            updated_at: String::new(),
        }
    }

    #[test]
    fn resolve_connect_host_respects_show_sandbox_and_avoids_hidden_ambiguity() {
        let sandbox = make_host("sandbox-win11", "Windows 11 Sandbox", HostProtocol::Sandbox);
        let real_same_name =
            make_host("host-real", "Windows 11 Sandbox", HostProtocol::Native);
        let real_dup_a = make_host("host-a", "Workstation", HostProtocol::Native);
        let real_dup_b = make_host("host-b", "Workstation", HostProtocol::Rdp);

        // 1. Hidden sandbox is rejected when targeted directly by hostId or hostName
        let only_sandbox = [sandbox.clone()];
        assert!(
            resolve_connect_host_from_list(&only_sandbox, false, Some("sandbox-win11"), None)
                .unwrap_err()
                .contains("disabled")
        );
        assert!(
            resolve_connect_host_from_list(
                &only_sandbox,
                false,
                None,
                Some("windows 11 sandbox")
            )
            .unwrap_err()
            .contains("disabled")
        );

        // 2. Hidden sandbox does NOT trigger false ambiguity with a visible host of the same name
        let mixed = [sandbox.clone(), real_same_name.clone()];
        let picked = resolve_connect_host_from_list(
            &mixed,
            false,
            None,
            Some("windows 11 sandbox"),
        )
        .expect("visible real host should win over hidden sandbox");
        assert_eq!(picked.id, "host-real");

        // 3. When sandbox IS enabled, same-name collision IS ambiguous
        assert!(
            resolve_connect_host_from_list(&mixed, true, None, Some("Windows 11 Sandbox"))
                .unwrap_err()
                .contains("Ambiguous")
        );

        // 4. Duplicate real hosts are ambiguous; mismatched hostId+hostName fails cleanly
        let dups = [real_dup_a, real_dup_b];
        assert!(
            resolve_connect_host_from_list(&dups, true, None, Some("workstation"))
                .unwrap_err()
                .contains("Ambiguous")
        );
        assert!(
            resolve_connect_host_from_list(&dups, true, Some("host-a"), Some("Other Name"))
                .unwrap_err()
                .contains("Host mismatch")
        );
    }

    #[tokio::test]
    async fn mcp_desktop_info_list_and_resource_redact_recording_paths() {
        let sess = SESSION_MANAGER
            .create_session("sandbox-win11", Some(640), Some(360))
            .expect("sandbox session");
        let secret_active = "C:\\Users\\demo-user\\Videos\\VersyxDesk\\active-secret.mp4";
        let secret_prev = "C:\\Users\\demo-user\\Videos\\VersyxDesk\\prev-secret.mkv";
        sess.set_test_recording_status(Some(crate::types::SessionRecordingStatus {
            recording: true,
            format: crate::types::SessionRecordingFormat::Mp4,
            include_audio: true,
            file_path: Some(secret_active.to_string()),
            last_completed_path: Some(secret_prev.to_string()),
            ..Default::default()
        }));

        // 1. desktop_info tool
        let info_req = json!({
            "jsonrpc": "2.0",
            "id": 10,
            "method": "tools/call",
            "params": { "name": "desktop_info", "arguments": { "sessionId": sess.id } }
        });
        let info_str = handle_mcp_json_rpc(&info_req, None, None)
            .await
            .expect("desktop_info")
            .to_string();
        assert!(!info_str.contains(secret_active) && !info_str.contains(secret_prev));
        assert!(!info_str.contains("filePath") && !info_str.contains("lastCompletedPath"));
        assert!(info_str.contains("videoRecording"));

        // 2. desktop_list_sessions tool
        let list_req = json!({
            "jsonrpc": "2.0",
            "id": 11,
            "method": "tools/call",
            "params": { "name": "desktop_list_sessions", "arguments": {} }
        });
        let list_str = handle_mcp_json_rpc(&list_req, None, None)
            .await
            .expect("desktop_list_sessions")
            .to_string();
        assert!(!list_str.contains(secret_active) && !list_str.contains(secret_prev));
        assert!(!list_str.contains("filePath") && !list_str.contains("lastCompletedPath"));

        // 3. versyxdesk://sessions/{id}/info resource
        let res_req = json!({
            "jsonrpc": "2.0",
            "id": 12,
            "method": "resources/read",
            "params": { "uri": format!("versyxdesk://sessions/{}/info", sess.id) }
        });
        let res_str = handle_mcp_json_rpc(&res_req, None, None)
            .await
            .expect("resources/read")
            .to_string();
        assert!(!res_str.contains(secret_active) && !res_str.contains(secret_prev));
        assert!(!res_str.contains("filePath") && !res_str.contains("lastCompletedPath"));

        // 4. desktop_connect_host reusing existing live session must also redact paths
        let connect_req = json!({
            "jsonrpc": "2.0",
            "id": 13,
            "method": "tools/call",
            "params": {
                "name": "desktop_connect_host",
                "arguments": { "hostId": "sandbox-win11", "reuseExisting": true, "waitMs": 0 }
            }
        });
        let connect_str = handle_mcp_json_rpc(&connect_req, None, None)
            .await
            .expect("desktop_connect_host")
            .to_string();
        assert!(!connect_str.contains(secret_active) && !connect_str.contains(secret_prev));
        assert!(!connect_str.contains("filePath") && !connect_str.contains("lastCompletedPath"));

        SESSION_MANAGER.delete_session(&sess.id);
    }
}
