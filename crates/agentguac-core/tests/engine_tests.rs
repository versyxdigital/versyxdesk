use agentguac_core::agent::providers::harness::resolve_harness_timeout_ms;
use agentguac_core::guac::framebuffer::{GuacFramebuffer, encode_rgba_as_png};
use agentguac_core::guac::guardrails::{check_action_guardrails, normalize_hotkey_signature};
use agentguac_core::guac::keysyms::{
    hotkey_to_key_events, keysym, resolve_keysym, text_to_key_events,
};
use agentguac_core::guac::protocol::{
    GuacParser, code_point_length, encode_image_stream, encode_instruction,
};
use agentguac_core::guac::session_manager::SESSION_MANAGER;
use agentguac_core::guac::visual_diff::{
    FrameDiffOptions, FrameSample, PartialRegion, compare_frame_samples, normalize_region,
};
use agentguac_core::server::start_server;
use agentguac_core::store::config::{CONFIG_STORE, ConfigStore, normalize_ollama_base_url};
use agentguac_core::types::{
    ActionSequenceStatus, ActionSequenceStepInput, ActionSource, DesktopAction, HostGuardrails,
    McpApprovalMode, NewlineMode, ProtectedZone, ScreenRegion, SequenceStepStatus, TypeMethod,
    VisualWaitMode, VisualWaitOptions,
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::time::Duration;

#[test]
fn protocol_unicode_and_multichunk() {
    assert_eq!(code_point_length("Hi 🚀"), 4);
    let instr = encode_instruction("clipboard", &["0", "Hi 🚀"]);
    assert_eq!(instr, "9.clipboard,1.0,4.Hi 🚀;");

    let mut parser = GuacParser::new();
    // Feed in fragmented chunks plus empty `;;` keepalive separators
    assert!(parser.receive("4.size,1.0,4.128").is_empty());
    let parsed = parser.receive("0,3.720;;;9.clipboard,1.0,4.Hi 🚀;");
    assert_eq!(parsed.len(), 2);
    assert_eq!(parsed[0].opcode, "size");
    assert_eq!(parsed[0].args, vec!["0", "1280", "720"]);
    assert_eq!(parsed[1].opcode, "clipboard");
    assert_eq!(parsed[1].args, vec!["0", "Hi 🚀"]);
}

#[test]
fn keysyms_shift_aware_and_newline_modes() {
    assert_eq!(resolve_keysym("Ctrl"), Some(keysym::CTRL));
    assert_eq!(resolve_keysym("Super_L"), Some(keysym::WIN));
    assert_eq!(resolve_keysym("Return"), Some(keysym::ENTER));

    let shift_steps = text_to_key_events("A\r\nb\rc", NewlineMode::ShiftEnter);
    // 'A' requires Shift down + 'A' down/up + Shift up
    assert_eq!(shift_steps[0].keysym, keysym::SHIFT);
    assert_eq!(shift_steps[0].pressed, 1);
    assert_eq!(shift_steps[1].keysym, 'A' as u32);
    // Both '\r\n' and '\r' normalized to '\n' with Shift+Enter
    let enter_with_shift_count = shift_steps
        .windows(2)
        .filter(|w| w[0].keysym == keysym::SHIFT && w[0].pressed == 1 && w[1].keysym == keysym::ENTER)
        .count();
    assert_eq!(enter_with_shift_count, 2);

    let enter_steps = text_to_key_events("a\r\nb", NewlineMode::Enter);
    assert!(!enter_steps.iter().any(|s| s.keysym == keysym::SHIFT));
    assert!(enter_steps.iter().any(|s| s.keysym == keysym::ENTER && s.pressed == 1));

    let combo = hotkey_to_key_events(&["ctrl", "c"]);
    assert_eq!(combo.len(), 4);
    assert_eq!((combo[0].keysym, combo[0].pressed), (keysym::CTRL, 1));
    assert_eq!((combo[1].keysym, combo[1].pressed), ('c' as u32, 1));
    assert_eq!((combo[2].keysym, combo[2].pressed), ('c' as u32, 0));
    assert_eq!((combo[3].keysym, combo[3].pressed), (keysym::CTRL, 0));
}

#[test]
fn framebuffer_src_scoping_overlapping_copy_and_sync() {
    let mut fb = GuacFramebuffer::new(100, 100);
    let mut p = GuacParser::new();

    // Paint background blue
    for instr in p.receive(&encode_instruction("rect", &["0", "0", "0", "100", "100"])) {
        fb.apply_instruction(&instr);
    }
    for instr in p.receive(&encode_instruction("cfill", &["14", "0", "10", "20", "30", "255"])) {
        fb.apply_instruction(&instr);
    }

    // Paint inner red rectangle with SRC (mask = 12): outside pixels MUST stay [10,20,30,255]!
    for instr in p.receive(&encode_instruction("rect", &["0", "10", "10", "20", "20"])) {
        fb.apply_instruction(&instr);
    }
    for instr in p.receive(&encode_instruction("cfill", &["12", "0", "200", "40", "50", "255"])) {
        fb.apply_instruction(&instr);
    }
    for instr in p.receive(&encode_instruction("sync", &["1"])) {
        fb.apply_instruction(&instr);
    }

    let frame = fb.latest_rgba_frame();
    let outside_idx = ((5 * 100 + 5) * 4) as usize;
    assert_eq!(&frame.data[outside_idx..outside_idx + 4], &[10, 20, 30, 255]);
    let inside_idx = ((15 * 100 + 15) * 4) as usize;
    assert_eq!(&frame.data[inside_idx..inside_idx + 4], &[200, 40, 50, 255]);

    // Overlapping same-layer copy from (10,10,20,20) to (18,18) must preserve source block accurately
    for instr in p.receive(&encode_instruction(
        "copy",
        &["0", "10", "10", "20", "20", "12", "0", "18", "18"],
    )) {
        fb.apply_instruction(&instr);
    }
    for instr in p.receive(&encode_instruction("sync", &["2"])) {
        fb.apply_instruction(&instr);
    }
    let copied = fb.latest_rgba_frame();
    let moved_corner = ((35 * 100 + 35) * 4) as usize;
    assert_eq!(&copied.data[moved_corner..moved_corner + 4], &[200, 40, 50, 255]);

    // Image stream decoding test
    let small_rgba = [99u8, 180, 77, 255].repeat(4 * 4);
    let png = encode_rgba_as_png(4, 4, &small_rgba).unwrap();
    for raw in encode_image_stream(1, 0, "image/png", 50, 50, &png, 128) {
        for instr in p.receive(&raw) {
            fb.apply_instruction(&instr);
        }
    }
    for instr in p.receive(&encode_instruction("sync", &["3"])) {
        fb.apply_instruction(&instr);
    }
    let after_img = fb.latest_rgba_frame();
    let img_idx = ((51 * 100 + 51) * 4) as usize;
    assert_eq!(&after_img.data[img_idx..img_idx + 4], &[99, 180, 77, 255]);

    // Negative offscreen Guacamole buffer (-1) -> layer 0 copy + dispose
    for raw in [
        encode_instruction("size", &["-1", "16", "16"]),
        encode_instruction("rect", &["-1", "0", "0", "16", "16"]),
        encode_instruction("cfill", &["12", "-1", "44", "220", "160", "255"]),
        encode_instruction("copy", &["-1", "0", "0", "16", "16", "12", "0", "70", "70"]),
        encode_instruction("dispose", &["-1"]),
        encode_instruction("sync", &["4"]),
    ] {
        for instr in p.receive(&raw) {
            fb.apply_instruction(&instr);
        }
    }
    let after_buf = fb.latest_rgba_frame();
    let buf_idx = ((75 * 100 + 75) * 4) as usize;
    assert_eq!(&after_buf.data[buf_idx..buf_idx + 4], &[44, 220, 160, 255]);

    // Idle sync without layer 0 mutations must NOT bump seq or re-snapshot the full buffer
    let seq_before = after_buf.seq;
    for instr in p.receive(&encode_instruction("sync", &["5"])) {
        fb.apply_instruction(&instr);
    }
    assert_eq!(fb.latest_rgba_frame().seq, seq_before);

    // Initial sync instructions include size + img + blob + end + sync
    let sync_instrs = fb.emit_initial_sync_instructions(Some("TestHost")).unwrap();
    assert!(sync_instrs.iter().any(|s| s.contains(".size,")));
    assert!(sync_instrs.iter().any(|s| s.contains(".img,")));
    assert!(sync_instrs.iter().any(|s| s.contains(".blob,")));
    assert!(sync_instrs.iter().any(|s| s.contains(".end,")));
    assert!(sync_instrs.iter().any(|s| s.contains(".sync,")));
}

#[test]
fn visual_diff_caret_filtering_and_bounds() {
    let reg = normalize_region(
        PartialRegion {
            x: -20.0,
            y: 10.0,
            width: 500.0,
            height: 2000.0,
        },
        1280,
        720,
    )
    .unwrap();
    assert_eq!(
        reg,
        ScreenRegion {
            x: 0,
            y: 10,
            width: 480,
            height: 710,
        }
    );

    let w = 100u32;
    let h = 100u32;
    let base = vec![20u8; (w * h * 4) as usize];
    let mut with_caret = base.clone();
    // Draw a 2x18 vertical blinking cursor line (within <=6w, <=40h, <=180px)
    for y in 20..38 {
        for x in 40..42 {
            let idx = ((y * w + x) * 4) as usize;
            with_caret[idx] = 250;
            with_caret[idx + 1] = 250;
            with_caret[idx + 2] = 250;
            with_caret[idx + 3] = 255;
        }
    }

    let sample_a = FrameSample { width: w, height: h, rgba: base };
    let sample_b = FrameSample { width: w, height: h, rgba: with_caret };

    let caret_ignored = compare_frame_samples(
        &sample_a,
        &sample_b,
        &FrameDiffOptions {
            pixel_delta_threshold: 18,
            min_changed_pixels: 10,
            min_change_percent: 0.01,
            ignore_caret: true,
        },
    );
    assert!(caret_ignored.ignored_as_caret);
    assert!(!caret_ignored.significant);

    let caret_detected = compare_frame_samples(
        &sample_a,
        &sample_b,
        &FrameDiffOptions {
            pixel_delta_threshold: 18,
            min_changed_pixels: 10,
            min_change_percent: 0.01,
            ignore_caret: false,
        },
    );
    assert!(!caret_detected.ignored_as_caret);
    assert!(caret_detected.significant);
}

#[test]
fn guardrails_order_independent_and_protected_zones() {
    assert_eq!(normalize_hotkey_signature("L + Super_L"), "win+l");
    assert_eq!(normalize_hotkey_signature("Alt + Ctrl + Escape"), "alt+ctrl+escape");

    let g = HostGuardrails {
        blocked_hotkeys: vec!["win+l".into(), "ctrl+alt+del".into()],
        protected_zones: vec![ProtectedZone {
            name: "Power Menu".into(),
            x: 100,
            y: 100,
            width: 50,
            height: 50,
        }],
    };

    assert!(check_action_guardrails(
        &DesktopAction::Hotkey {
            keys: vec!["l".into(), "Windows".into()],
        },
        Some(&g),
    )
    .is_some());

    assert!(check_action_guardrails(
        &DesktopAction::Click {
            x: 120,
            y: 120,
            button: None,
        },
        Some(&g),
    )
    .is_some());

    assert!(check_action_guardrails(
        &DesktopAction::Drag {
            from_x: 10,
            from_y: 10,
            to_x: 125,
            to_y: 125,
        },
        Some(&g),
    )
    .is_some());

    assert!(check_action_guardrails(
        &DesktopAction::Click {
            x: 10,
            y: 10,
            button: None,
        },
        Some(&g),
    )
    .is_none());
}

#[test]
fn config_store_isolation_guardrail_defaults_and_ollama_norm() {
    assert_eq!(
        normalize_ollama_base_url(Some("0.0.0.0:11434")),
        "http://127.0.0.1:11434"
    );

    let tmp_dir = std::env::temp_dir().join(format!("agentguac-test-cfg-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&tmp_dir).unwrap();
    // Write legacy host missing guardrails & savedRegions
    std::fs::write(
        tmp_dir.join("config.json"),
        json!({
            "hosts": [{
                "id": "legacy-pc",
                "name": "Legacy PC",
                "protocol": "rdp",
                "hostname": "192.168.1.10",
                "port": 3389,
                "password": "super-secret-password",
                "createdAt": "2025-01-01T00:00:00Z",
                "updatedAt": "2025-01-01T00:00:00Z"
            }],
            "providers": {
                "anthropic": { "apiKey": "sk-ant-1234567890abcdef" }
            }
        })
        .to_string(),
    )
    .unwrap();

    let store = ConfigStore::new_at(tmp_dir.clone());
    let hosts = store.list_public_hosts();
    assert_eq!(hosts.len(), 1);
    assert_eq!(hosts[0].guardrails.blocked_hotkeys, vec!["win+l"]);
    assert!(hosts[0].has_password);
    let serialized = serde_json::to_string(&store.get_sanitized_config()).unwrap();
    assert!(!serialized.contains("sk-ant-1234567890abcdef"));
    assert!(!serialized.contains("super-secret-password"));

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn harness_timeout_resolution_cases() {
    assert_eq!(resolve_harness_timeout_ms(Some(0)), None);
    assert_eq!(resolve_harness_timeout_ms(None), Some(120_000));
    assert_eq!(resolve_harness_timeout_ms(Some(-500)), Some(120_000));
    assert_eq!(resolve_harness_timeout_ms(Some(43_200_000)), Some(43_200_000));
    assert_eq!(resolve_harness_timeout_ms(Some(9_999_999_999)), Some(2_147_000_000));
}

#[tokio::test]
async fn sandbox_session_primitives_and_guardrails() {
    let sess = SESSION_MANAGER
        .create_session("sandbox-win11", Some(1280), Some(720))
        .expect("create sandbox session");

    // 1. 1:1 cropped region screenshot
    let crop = sess
        .capture_screenshot(
            false,
            Some(400),
            Some(ScreenRegion {
                x: 100,
                y: 80,
                width: 300,
                height: 200,
            }),
            None,
            None,
        )
        .await
        .unwrap();
    assert_eq!((crop.image_width, crop.image_height), (300, 200));

    // 2. Human bypasses win+l while Agent is blocked
    sess.execute_action(
        DesktopAction::Hotkey {
            keys: vec!["win".into(), "l".into()],
        },
        ActionSource::Human,
    )
    .await
    .unwrap();
    let blocked = sess
        .execute_action(
            DesktopAction::Hotkey {
                keys: vec!["l".into(), "Win".into()],
            },
            ActionSource::Agent,
        )
        .await;
    assert!(blocked.is_err());

    // 3. Paste + restoreClipboard restores prior clipboard text
    sess.set_clipboard("ORIGINAL_CLIP");
    sess.execute_action(
        DesktopAction::TypeText {
            text: "Hello From Paste".into(),
            submit: Some(false),
            newline_mode: None,
            method: Some(TypeMethod::Paste),
            restore_clipboard: Some(true),
        },
        ActionSource::Mcp,
    )
    .await
    .unwrap();
    assert_eq!(sess.clipboard_text(), "ORIGINAL_CLIP");

    // 4. wait_for_visual_change timeout on static region, and change on triggering Win+R Run dialog
    let static_wait = sess
        .wait_for_visual_change(VisualWaitOptions {
            mode: Some(VisualWaitMode::Change),
            region: Some(ScreenRegion {
                x: 1100,
                y: 20,
                width: 100,
                height: 80,
            }),
            timeout_ms: Some(350),
            poll_interval_ms: Some(70),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(static_wait.status, "timeout");
    assert!(!static_wait.changed);

    let sess_trigger = sess.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(120)).await;
        let _ = sess_trigger
            .execute_action(
                DesktopAction::Hotkey {
                    keys: vec!["win".into(), "r".into()],
                },
                ActionSource::Api,
            )
            .await;
    });
    let change_wait = sess
        .wait_for_visual_change(VisualWaitOptions {
            mode: Some(VisualWaitMode::ChangeThenSettle),
            timeout_ms: Some(2500),
            settle_ms: Some(250),
            poll_interval_ms: Some(60),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(change_wait.status, "settled");
    assert!(change_wait.changed);
    assert!(change_wait.settled);

    // 5. execute_action_sequence: pause_before_submit + error stop
    let seq = sess
        .execute_action_sequence(
            vec![
                ActionSequenceStepInput {
                    action: "paste".into(),
                    tool: None,
                    args: None,
                    arguments: None,
                    delay_after_ms: None,
                    extra: HashMap::from([("text".into(), json!("notepad"))]),
                },
                ActionSequenceStepInput {
                    action: "press_key".into(),
                    tool: None,
                    args: None,
                    arguments: None,
                    delay_after_ms: None,
                    extra: HashMap::from([("key".into(), json!("Enter"))]),
                },
            ],
            ActionSource::Mcp,
            true,
            Some(120),
            false,
            None,
            None,
            None,
            false,
        )
        .await
        .unwrap();
    assert!(seq.paused_before_submit);
    assert_eq!(seq.status, ActionSequenceStatus::PausedBeforeSubmit);
    assert_eq!(seq.completed_steps, 1);
    assert_eq!(seq.steps[1].status, SequenceStepStatus::PausedBeforeSubmit);

    let err_seq = sess
        .execute_action_sequence(
            vec![
                ActionSequenceStepInput {
                    action: "wait".into(),
                    tool: None,
                    args: None,
                    arguments: None,
                    delay_after_ms: None,
                    extra: HashMap::from([("ms".into(), json!(100))]),
                },
                ActionSequenceStepInput {
                    action: "hotkey".into(),
                    tool: None,
                    args: None,
                    arguments: None,
                    delay_after_ms: None,
                    extra: HashMap::from([("keys".into(), json!(["win", "l"]))]),
                },
                ActionSequenceStepInput {
                    action: "wait".into(),
                    tool: None,
                    args: None,
                    arguments: None,
                    delay_after_ms: None,
                    extra: HashMap::from([("ms".into(), json!(100))]),
                },
            ],
            ActionSource::Mcp,
            false,
            Some(50),
            false,
            None,
            None,
            None,
            false,
        )
        .await
        .unwrap();
    assert!(!err_seq.ok);
    assert_eq!(err_seq.status, ActionSequenceStatus::Error);
    assert_eq!(err_seq.steps[1].status, SequenceStepStatus::Error);
    assert_eq!(err_seq.steps[2].status, SequenceStepStatus::Skipped);

    // 6. DVR timeline + File staging safety
    sess.record_timeline_snapshot(ActionSource::Api, "snapshot", "Test Frame", true)
        .await;
    assert!(!sess.timeline_frames().is_empty());
    sess.clear_timeline();
    assert!(sess.timeline_frames().is_empty());

    assert!(sess.save_transferred_file("..", b"bad").is_err());
    let oversized = vec![0u8; 25 * 1024 * 1024 + 1];
    assert!(sess.save_transferred_file("too_big.bin", &oversized).is_err());
    assert!(sess.get_transferred_file_path("../secret.txt").is_none());

    // 7. MCP Co-Pilot approval gate
    sess.set_mcp_approval_mode(McpApprovalMode::ConfirmSubmit);
    let submit_action = DesktopAction::PressKey {
        key: "Enter".into(),
    };
    let s_clone = sess.clone();
    let gate_task = tokio::spawn(async move {
        s_clone
            .track_mcp_call("desktop_press_key", "Enter", "{}", Some(&submit_action), true, || async {
                Ok("ok".to_string())
            })
            .await
    });
    tokio::time::sleep(Duration::from_millis(80)).await;
    let awaiting_id = sess
        .mcp_activities()
        .into_iter()
        .find(|a| a.tool == "desktop_press_key")
        .map(|a| a.id)
        .expect("activity queued");
    assert!(sess.resolve_mcp_approval(&awaiting_id, false));
    assert!(gate_task.await.unwrap().is_err());

    SESSION_MANAGER.delete_session(&sess.id);
}

#[tokio::test]
async fn live_http_and_mcp_16_tools_end_to_end() {
    let handle = start_server("127.0.0.1", 0, None)
        .await
        .expect("bind ephemeral test server");
    let base = format!("http://{}", handle.local_addr);
    let client = reqwest::Client::new();

    // 1. Health endpoint
    let health: Value = client
        .get(format!("{base}/api/health"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(health["ok"], true);
    assert_eq!(health["engine"], "rust");

    // 2. Create sandbox session via REST
    let created: Value = client
        .post(format!("{base}/api/sessions"))
        .json(&json!({ "hostId": "sandbox-win11" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let sess_id = created["session"]["id"].as_str().unwrap().to_string();

    // 3. MCP initialize + tools/list verifying all 16 tools
    let init_resp: Value = client
        .post(format!("{base}/mcp?sessionId={sess_id}"))
        .json(&json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(init_resp["result"]["serverInfo"]["name"], "agentguac");

    let list_resp: Value = client
        .post(format!("{base}/mcp?sessionId={sess_id}"))
        .json(&json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let tools = list_resp["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 16);

    // 4. desktop_regions save + desktop_screenshot by regionName
    let reg_save: Value = client
        .post(format!("{base}/mcp?sessionId={sess_id}"))
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "desktop_regions",
                "arguments": {
                    "action": "save",
                    "name": "test_taskbar",
                    "x": 0, "y": 670, "width": 400, "height": 50
                }
            }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(reg_save["result"]["isError"], false);

    let shot_resp: Value = client
        .post(format!("{base}/mcp?sessionId={sess_id}"))
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": "desktop_screenshot",
                "arguments": { "regionName": "test_taskbar", "withGrid": true }
            }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(shot_resp["result"]["isError"], false);
    let img_b64 = shot_resp["result"]["content"][1]["data"].as_str().unwrap();
    let png_bytes = STANDARD.decode(img_b64).unwrap();
    assert!(png_bytes.starts_with(b"\x89PNG"));

    // 5. desktop_files write + read
    let fw: Value = client
        .post(format!("{base}/mcp?sessionId={sess_id}"))
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "tools/call",
            "params": {
                "name": "desktop_files",
                "arguments": { "action": "write", "filename": "_smoke_e2e.txt", "content": "Rust OK" }
            }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(fw["result"]["isError"], false);

    let fr: Value = client
        .post(format!("{base}/mcp?sessionId={sess_id}"))
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 6,
            "method": "tools/call",
            "params": {
                "name": "desktop_files",
                "arguments": { "action": "read", "filename": "_smoke_e2e.txt" }
            }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let read_meta: Value =
        serde_json::from_str(fr["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(read_meta["content"], "Rust OK");

    // 6. Blocked hotkey win+l returns MCP error cleanly
    let hk: Value = client
        .post(format!("{base}/mcp?sessionId={sess_id}"))
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 7,
            "method": "tools/call",
            "params": {
                "name": "desktop_hotkey",
                "arguments": { "keys": ["win", "l"] }
            }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(hk["result"]["isError"], true);

    // Cleanup test region, file, session, and server
    let _ = CONFIG_STORE.delete_host_region("sandbox-win11", "test_taskbar");
    let _ = std::fs::remove_file(
        CONFIG_STORE
            .get_transfers_dir("sandbox-win11")
            .join("_smoke_e2e.txt"),
    );
    client
        .delete(format!("{base}/api/sessions/{sess_id}"))
        .send()
        .await
        .unwrap();
    handle.shutdown();
}

#[test]
fn codex_models_payload_parses_live_models_and_filters_hidden() {
    let payload = json!({
        "models": [
            { "slug": "gpt-6.2-sol", "display_name": "GPT-6.2-Sol", "visibility": "list" },
            { "slug": "gpt-6.2-astra", "display_name": "GPT-6.2-Astra", "visibility": "list" },
            { "slug": "gpt-reserve", "display_name": "GPT-Reserve", "visibility": "hide" },
            { "slug": "gpt-6.2-sol", "display_name": "Duplicate", "visibility": "list" },
            { "slug": "gpt-6.1-terra", "display_name": "GPT-6.1 Terra" }
        ]
    });
    let parsed = agentguac_core::agent::providers::openai_sub::parse_codex_models_payload(&payload);
    assert_eq!(parsed.len(), 3);
    assert_eq!(parsed[0].id, "gpt-6.2-sol");
    assert_eq!(parsed[0].display_name, "GPT-6.2-Sol");
    assert_eq!(parsed[1].id, "gpt-6.2-astra");
    assert_eq!(parsed[2].id, "gpt-6.1-terra");
}

#[tokio::test]
async fn session_latest_rgba_frame_updates_without_active_frame_subscribers() {
    let sess = SESSION_MANAGER
        .create_session("sandbox-win11", Some(1280), Some(720))
        .expect("create sandbox session");
    let seq_before = sess.latest_rgba_frame().seq;
    // Trigger an action that repaints Sandbox while ZERO callers hold `subscribe_frames()`!
    sess.execute_action(
        DesktopAction::Hotkey {
            keys: vec!["win".into(), "r".into()],
        },
        ActionSource::Human,
    )
    .await
    .unwrap();
    // Wait briefly for wire_sandbox_events task to forward via send_replace
    tokio::time::sleep(std::time::Duration::from_millis(80)).await;
    let seq_after = sess.latest_rgba_frame().seq;
    assert!(
        seq_after > seq_before,
        "Expected latest_rgba_frame().seq to advance without subscribers (before={seq_before}, after={seq_after})"
    );
    SESSION_MANAGER.delete_session(&sess.id);
}

#[test]
fn framebuffer_negative_buffer_auto_grows_on_larger_img() {
    let mut fb = GuacFramebuffer::new(64, 64);
    // First size negative buffer -1 to 8x8
    for raw in [
        encode_instruction("size", &["-1", "8", "8"]),
        encode_instruction("size", &["0", "64", "64"]),
    ] {
        for i in GuacParser::new().receive(&raw) {
            fb.apply_instruction(&i);
        }
    }
    // Now stream a 24x24 solid red PNG into -1 WITHOUT a prior `size` instruction
    let mut red = vec![0u8; 24 * 24 * 4];
    for px in red.as_chunks_mut::<4>().0 {
        px.copy_from_slice(&[220, 40, 30, 255]);
    }
    let png = agentguac_core::guac::framebuffer::encode_rgba_as_png(24, 24, &red).unwrap();
    let mut stream = agentguac_core::guac::protocol::encode_image_stream(
        9,
        -1,
        "image/png",
        0,
        0,
        &png,
        4096,
    );
    stream.push(encode_instruction(
        "copy",
        &["-1", "0", "0", "24", "24", "12", "0", "10", "10"],
    ));
    stream.push(encode_instruction("sync", &["1000"]));
    let mut p = GuacParser::new();
    for raw in stream {
        for i in p.receive(&raw) {
            fb.apply_instruction(&i);
        }
    }
    let frame = fb.latest_rgba_frame();
    // Pixel (30, 30) is inside the 24x24 tile copied to (10, 10) -> must be red (220, 40, 30), NOT clipped at 8x8!
    let off = ((30 * 64 + 30) * 4) as usize;
    assert_eq!(&frame.data[off..off + 4], &[220, 40, 30, 255]);
}
