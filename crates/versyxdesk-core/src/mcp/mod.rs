use crate::desktop::session_manager::{DesktopSession, SESSION_MANAGER, format_action_label};
use crate::desktop::ui_tree::{MAX_UI_DEPTH, MAX_UI_NODES};
use crate::store::config::{CONFIG_STORE, ConfigStore};
use crate::types::{
    ActionSequenceStepInput, ActionSource, CapturedScreenshot, DesktopAction, MouseButton,
    NewlineMode, OcrFallbackMode, SavedRegion, ScreenRegion, ScreenshotScope, TypeMethod,
    UiInspectOptions, UiInspectScope, VisualWaitMode, VisualWaitOptions,
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;

pub fn mcp_tool_definitions() -> Value {
    json!([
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
    ])
}

fn parse_region_obj(v: Option<&Value>) -> Result<Option<ScreenRegion>, String> {
    let Some(val) = v else {
        return Ok(None);
    };
    if val.is_null() {
        return Ok(None);
    }
    let obj = val
        .as_object()
        .ok_or_else(|| "\"region\" must be an object { x, y, width, height }".to_string())?;
    let get_u32 = |k: &str| -> Result<u32, String> {
        let num = obj
            .get(k)
            .and_then(|v| v.as_f64())
            .filter(|f| f.is_finite() && *f >= 0.0)
            .ok_or_else(|| format!("region.{k} must be a non-negative finite number"))?;
        Ok(num.round() as u32)
    };
    Ok(Some(ScreenRegion {
        x: get_u32("x")?,
        y: get_u32("y")?,
        width: get_u32("width")?,
        height: get_u32("height")?,
    }))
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
    let session = match resolve_session(args, header_session, query_session) {
        Ok(s) => s,
        Err(e) => return mcp_err(e),
    };

    let summary = args_summary(args);

    match name {
        "desktop_info" => {
            let res = session
                .track_mcp_call(name, "Inspect session info", &summary, None, false, || async {
                    let info = session.get_info();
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
                .track_mcp_call(name, "Capture desktop screenshot", &summary, None, false, || async {
                    let shot = session
                        .capture_screenshot(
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
                .track_mcp_call(name, &label, &summary, None, false, || async {
                    let result = session.inspect_ui(opts).await?;
                    let val = serde_json::to_value(&result)
                        .map_err(|e| format!("Failed to serialize UI inspection result: {e}"))?;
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
                .track_mcp_call(name, "Wait for visual change", &summary, None, false, || async {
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
            let mut steps = Vec::with_capacity(steps_val.len());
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

            let res = session
                .track_mcp_call(
                    name,
                    &format!("Action sequence ({} steps)", steps.len()),
                    &summary,
                    None,
                    false, // per-step Co-Pilot gating happens inside execute_action_sequence!
                    || async {
                        let seq = session
                            .execute_action_sequence(
                                steps,
                                ActionSource::Mcp,
                                pause_before_submit,
                                settle_ms,
                                cp_grid,
                                cp_region,
                                cp_region_name.as_deref(),
                                cp_max_width,
                                true,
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
            res.unwrap_or_else(mcp_err)
        }

        "desktop_regions" => {
            let action = args
                .get("action")
                .and_then(|v| v.as_str())
                .unwrap_or("list");
            let res = session
                .track_mcp_call(
                    name,
                    &format!("Regions: {action}"),
                    &summary,
                    None,
                    action != "list",
                    || async {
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
                            let num = |k: &str| -> Result<u32, String> {
                                args.get(k)
                                    .and_then(|v| v.as_f64())
                                    .filter(|f| f.is_finite() && *f >= 0.0)
                                    .map(|f| f.round() as u32)
                                    .ok_or_else(|| format!("regions save requires numeric {k}"))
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
                            let regions =
                                CONFIG_STORE.upsert_host_region(&session.host.id, saved)?;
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
                            let regions =
                                CONFIG_STORE.delete_host_region(&session.host.id, &reg_name)?;
                            Ok(mcp_ok(vec![mcp_text(json!({
                                "deleted": reg_name,
                                "regions": regions,
                            }))]))
                        }
                        other => Err(format!("Unsupported desktop_regions action \"{other}\"")),
                    }
                })
                .await;
            res.unwrap_or_else(mcp_err)
        }

        "desktop_files" => {
            let action = args
                .get("action")
                .and_then(|v| v.as_str())
                .unwrap_or("list");
            let res = session
                .track_mcp_call(name, &format!("Files: {action}"), &summary, None, action == "write", || async {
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
                                .ok_or_else(|| "desktop_files write requires filename".to_string())?;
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
                                    .map_err(|e| format!("Invalid base64 content: {e}"))?
                            } else {
                                content.as_bytes().to_vec()
                            };
                            let info = session.save_transferred_file_async(filename, bytes).await?;
                            Ok(mcp_ok(vec![mcp_text(json!({ "file": info }))]))
                        }
                        "read" => {
                            let filename = args
                                .get("filename")
                                .and_then(|v| v.as_str())
                                .ok_or_else(|| "desktop_files read requires filename".to_string())?;
                            let path = session
                                .get_transferred_file_path(filename)
                                .ok_or_else(|| format!("File not found or invalid path: {filename}"))?;
                            let meta = tokio::fs::metadata(&path)
                                .await
                                .map_err(|e| format!("Failed reading file metadata: {e}"))?;
                            if meta.len() > 25 * 1024 * 1024 {
                                return Err("File exceeds maximum transfer read size of 25 MB.".into());
                            }
                            let bytes = tokio::fs::read(&path)
                                .await
                                .map_err(|e| format!("Failed reading file: {e}"))?;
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
                        other => Err(format!("Unsupported desktop_files action \"{other}\"")),
                    }
                })
                .await;
            res.unwrap_or_else(mcp_err)
        }

        "desktop_clipboard" => {
            if let Some(txt) = args.get("text").and_then(|v| v.as_str()) {
                let action = DesktopAction::ClipboardSet {
                    text: txt.to_string(),
                };
                let label = format_action_label(&action);
                let action_ref = action.clone();
                let res = session
                    .track_mcp_call(name, &label, &summary, Some(&action_ref), true, || async {
                        session.execute_action(action, ActionSource::Mcp).await?;
                        Ok(mcp_ok(vec![mcp_text(json!({
                            "ok": true,
                            "clipboardText": session.clipboard_text(),
                        }))]))
                    })
                    .await;
                res.unwrap_or_else(mcp_err)
            } else {
                let res = session
                    .track_mcp_call(name, "Read clipboard", &summary, None, false, || async {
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
            let label = format_action_label(&action);
            let action_ref = action.clone();
            let res = session
                .track_mcp_call(name, &label, &summary, Some(&action_ref), true, || async {
                    let msg = session.execute_action(action, ActionSource::Mcp).await?;
                    Ok(mcp_ok(vec![mcp_text(json!({
                        "ok": true,
                        "action": msg,
                    }))]))
                })
                .await;
            res.unwrap_or_else(mcp_err)
        }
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
                        "prompts": { "listChanged": false }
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
                    "tools": mcp_tool_definitions(),
                }
            })
        }
        "tools/call" => {
            let tool_name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let tool_args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            let tool_result =
                execute_mcp_tool(tool_name, &tool_args, header_session, query_session).await;
            json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "result": tool_result,
            })
        }
        "prompts/list" => {
            let prompts = build_mcp_prompts_list();
            json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "result": {
                    "prompts": prompts,
                }
            })
        }
        "prompts/get" => handle_mcp_prompts_get(&req_id, &params),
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

fn build_mcp_prompts_list() -> Vec<Value> {
    let hosts_by_id: std::collections::HashMap<String, String> = crate::store::config::CONFIG_STORE
        .list_public_hosts()
        .into_iter()
        .map(|h| (h.id, h.name))
        .collect();

    crate::store::config::CONFIG_STORE
        .list_playbooks(None)
        .into_iter()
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

fn handle_mcp_prompts_get(req_id: &Value, params: &Value) -> Value {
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
