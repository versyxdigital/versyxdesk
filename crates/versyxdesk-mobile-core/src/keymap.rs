//! Portable Virtual Gaming Keymap Profile schema, built-in presets, and strict validator
//! shared across VersyxDesk iOS (`SwiftUI`) and Android (`Jetpack Compose`) clients.
//!
//! Profiles serialize as versioned camelCase JSON (`<= 256 KiB`) so users can export, share, and
//! import per-game and per-host layouts seamlessly between iOS and Android devices.

use crate::error::MobileError;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use versyxdesk_core::desktop::keysyms::{MAX_KEY_DECK_KEYS_PER_CHORD, canonicalize_key_token};

/// Current portable keymap profile schema version.
pub const KEYMAP_SCHEMA_VERSION: u32 = 1;
/// Hard ceiling on imported/exported keymap JSON size (`256 KiB`).
pub const MAX_KEYMAP_JSON_BYTES: usize = 256 * 1024;
/// Maximum number of virtual controls permitted in a single profile.
pub const MAX_KEYMAP_CONTROLS: usize = 48;
/// Minimum radial menu slices.
pub const MIN_RADIAL_SLICES: usize = 4;
/// Maximum radial menu slices.
pub const MAX_RADIAL_SLICES: usize = 8;

const MAX_PROFILE_ID_CHARS: usize = 64;
const MAX_PROFILE_NAME_CHARS: usize = 64;
const MAX_PROFILE_DESC_CHARS: usize = 160;
const MAX_CONTROL_ID_CHARS: usize = 48;
const MAX_CONTROL_LABEL_CHARS: usize = 24;

/// Allowed XUSB button bitmask (matches `0x3E GamepadEvent` protocol invariant `& 0xF7FF`).
const XUSB_VALID_BUTTON_MASK: u16 = 0xF7FF;
/// Allowed 5-button mouse mask (LMB, MMB, RMB, X1, X2).
const VALID_MOUSE_BUTTON_MASK: u8 = 0x1F;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, uniffi::Enum)]
#[serde(rename_all = "camelCase")]
pub enum MobileKeymapStickSide {
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, uniffi::Enum)]
#[serde(rename_all = "camelCase")]
pub enum MobileKeymapButtonShape {
    Circle,
    Pill,
}

/// Concrete remote input action bound to a keymap button, D-pad direction, or radial slice.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, uniffi::Enum)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum MobileKeymapAction {
    /// One or more canonical VersyxDesk key tokens (e.g. `["ctrl", "z"]` or `["space"]`).
    #[serde(rename_all = "camelCase")]
    KeyChord { keys: Vec<String> },
    /// Mouse button bitmask (`0x01` LMB, `0x02` MMB, `0x04` RMB, `0x08` X1, `0x10` X2).
    #[serde(rename_all = "camelCase")]
    MouseButton { button_mask: u8 },
    /// Single wheel detent (`+120` up/right, `-120` down/left).
    #[serde(rename_all = "camelCase")]
    MouseWheel { delta_y: i16, delta_x: i16 },
    /// XUSB controller button bitmask (masked `& 0xF7FF` for `0x3E GamepadEvent`).
    #[serde(rename_all = "camelCase")]
    GamepadButton { button_mask: u16 },
    /// XUSB analog trigger full pull (`false` = LT, `true` = RT).
    #[serde(rename_all = "camelCase")]
    GamepadTrigger { is_right: bool },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, uniffi::Record)]
#[serde(rename_all = "camelCase")]
pub struct MobileKeymapRadialSlice {
    pub label: String,
    pub action: MobileKeymapAction,
}

/// Virtual overlay control kind and behavior settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, uniffi::Enum)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum MobileKeymapControlKind {
    /// 8-way virtual thumbstick driving keyboard movement keys (with optional outer-ring sprint).
    #[serde(rename_all = "camelCase")]
    WasdStick {
        up_key: String,
        down_key: String,
        left_key: String,
        right_key: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sprint_key: Option<String>,
        deadzone: f32,
    },
    /// Virtual analog thumbstick routed to `0x3E GamepadEvent` left or right stick axes.
    #[serde(rename_all = "camelCase")]
    AnalogStick {
        side: MobileKeymapStickSide,
        deadzone: f32,
        click_button: bool,
    },
    /// 4-way / 8-way D-pad binding arbitrary actions to Up, Down, Left, and Right.
    #[serde(rename_all = "camelCase")]
    DPad {
        up: MobileKeymapAction,
        down: MobileKeymapAction,
        left: MobileKeymapAction,
        right: MobileKeymapAction,
    },
    /// Circular or pill translucent button supporting single key, chord, mouse, or gamepad action.
    #[serde(rename_all = "camelCase")]
    KeyButton {
        label: String,
        shape: MobileKeymapButtonShape,
        action: MobileKeymapAction,
        toggle_hold: bool,
    },
    /// Hold-drag-release radial wheel menu (`4..=8` slices).
    #[serde(rename_all = "camelCase")]
    RadialMenu {
        label: String,
        slices: Vec<MobileKeymapRadialSlice>,
    },
    /// Touch-look camera drag surface routed directly to `0x36 RelativeMouseEvent`.
    #[serde(rename_all = "camelCase")]
    TouchLookPad {
        width: f32,
        height: f32,
        sensitivity: f32,
        invert_y: bool,
    },
}

/// Positioned translucent overlay control in normalized viewport coordinates (`0.0..=1.0`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, uniffi::Record)]
#[serde(rename_all = "camelCase")]
pub struct MobileKeymapControl {
    pub id: String,
    /// Horizontal center in normalized viewport coordinates (`0.0..=1.0`).
    pub x: f32,
    /// Vertical center in normalized viewport coordinates (`0.0..=1.0`).
    pub y: f32,
    /// Normalized diameter / width scale relative to viewport short axis (`0.04..=0.50`).
    pub size: f32,
    /// Control resting opacity (`0.15..=1.0`).
    pub opacity: f32,
    pub kind: MobileKeymapControlKind,
}

/// Complete switchable, importable/exportable per-game or per-host virtual gaming keymap profile.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, uniffi::Record)]
#[serde(rename_all = "camelCase")]
pub struct MobileKeymapProfile {
    pub schema_version: u32,
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Optional saved target host ID binding so opening that host selects this profile automatically.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_id: Option<String>,
    pub controls: Vec<MobileKeymapControl>,
    pub updated_at: String,
}

fn is_bidi_or_control(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{061C}'
                | '\u{200E}'
                | '\u{200F}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202A}'..='\u{202E}'
                | '\u{2066}'..='\u{2069}'
        )
}

fn sanitize_text(raw: &str, max_chars: usize) -> String {
    raw.trim()
        .chars()
        .filter(|c| !is_bidi_or_control(*c))
        .take(max_chars)
        .collect::<String>()
        .trim()
        .to_string()
}

fn sanitize_id(raw: &str, max_chars: usize) -> String {
    raw.trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(max_chars)
        .collect()
}

fn require_finite(name: &str, value: f32) -> Result<f32, MobileError> {
    if !value.is_finite() {
        return Err(MobileError::invalid(format!(
            "Keymap field \"{name}\" must be a finite number."
        )));
    }
    Ok(value)
}

fn canonicalize_single_key(field: &str, raw: &str) -> Result<String, MobileError> {
    canonicalize_key_token(raw).ok_or_else(|| {
        MobileError::invalid(format!(
            "Unsupported key token \"{raw}\" in keymap field \"{field}\"."
        ))
    })
}

fn validate_action(field: &str, action: MobileKeymapAction) -> Result<MobileKeymapAction, MobileError> {
    match action {
        MobileKeymapAction::KeyChord { keys } => {
            if keys.is_empty() || keys.len() > MAX_KEY_DECK_KEYS_PER_CHORD {
                return Err(MobileError::invalid(format!(
                    "Keymap chord \"{field}\" must contain 1..={MAX_KEY_DECK_KEYS_PER_CHORD} keys."
                )));
            }
            let mut seen = HashSet::with_capacity(keys.len());
            let mut out = Vec::with_capacity(keys.len());
            for raw in keys {
                let canonical = canonicalize_single_key(field, &raw)?;
                if seen.insert(canonical.clone()) {
                    out.push(canonical);
                }
            }
            Ok(MobileKeymapAction::KeyChord { keys: out })
        }
        MobileKeymapAction::MouseButton { button_mask } => {
            let clean = button_mask & VALID_MOUSE_BUTTON_MASK;
            if clean == 0 {
                return Err(MobileError::invalid(format!(
                    "Keymap mouse action \"{field}\" must specify at least one valid mouse button bit."
                )));
            }
            Ok(MobileKeymapAction::MouseButton { button_mask: clean })
        }
        MobileKeymapAction::MouseWheel { delta_y, delta_x } => {
            if delta_y == 0 && delta_x == 0 {
                return Err(MobileError::invalid(format!(
                    "Keymap wheel action \"{field}\" must have a non-zero delta."
                )));
            }
            Ok(MobileKeymapAction::MouseWheel {
                delta_y: delta_y.clamp(-1200, 1200),
                delta_x: delta_x.clamp(-1200, 1200),
            })
        }
        MobileKeymapAction::GamepadButton { button_mask } => {
            let clean = button_mask & XUSB_VALID_BUTTON_MASK;
            if clean == 0 {
                return Err(MobileError::invalid(format!(
                    "Keymap gamepad button \"{field}\" must specify a valid XUSB button bit."
                )));
            }
            Ok(MobileKeymapAction::GamepadButton { button_mask: clean })
        }
        MobileKeymapAction::GamepadTrigger { is_right } => {
            Ok(MobileKeymapAction::GamepadTrigger { is_right })
        }
    }
}

fn validate_control(control: MobileKeymapControl) -> Result<MobileKeymapControl, MobileError> {
    let id = sanitize_id(&control.id, MAX_CONTROL_ID_CHARS);
    if id.is_empty() {
        return Err(MobileError::invalid(
            "Keymap control ID must contain 1..=48 ASCII alphanumeric, '-' or '_' characters.",
        ));
    }
    let x = require_finite("x", control.x)?.clamp(0.0, 1.0);
    let y = require_finite("y", control.y)?.clamp(0.0, 1.0);
    let size = require_finite("size", control.size)?.clamp(0.04, 0.50);
    let opacity = require_finite("opacity", control.opacity)?.clamp(0.15, 1.0);

    let kind = match control.kind {
        MobileKeymapControlKind::WasdStick {
            up_key,
            down_key,
            left_key,
            right_key,
            sprint_key,
            deadzone,
        } => {
            let dz = require_finite("deadzone", deadzone)?.clamp(0.05, 0.45);
            let clean_sprint = match sprint_key {
                Some(s) if !s.trim().is_empty() => {
                    Some(canonicalize_single_key("wasd.sprintKey", &s)?)
                }
                _ => None,
            };
            MobileKeymapControlKind::WasdStick {
                up_key: canonicalize_single_key("wasd.upKey", &up_key)?,
                down_key: canonicalize_single_key("wasd.downKey", &down_key)?,
                left_key: canonicalize_single_key("wasd.leftKey", &left_key)?,
                right_key: canonicalize_single_key("wasd.rightKey", &right_key)?,
                sprint_key: clean_sprint,
                deadzone: dz,
            }
        }
        MobileKeymapControlKind::AnalogStick {
            side,
            deadzone,
            click_button,
        } => MobileKeymapControlKind::AnalogStick {
            side,
            deadzone: require_finite("deadzone", deadzone)?.clamp(0.05, 0.45),
            click_button,
        },
        MobileKeymapControlKind::DPad {
            up,
            down,
            left,
            right,
        } => MobileKeymapControlKind::DPad {
            up: validate_action("dpad.up", up)?,
            down: validate_action("dpad.down", down)?,
            left: validate_action("dpad.left", left)?,
            right: validate_action("dpad.right", right)?,
        },
        MobileKeymapControlKind::KeyButton {
            label,
            shape,
            action,
            toggle_hold,
        } => {
            let clean_label = sanitize_text(&label, MAX_CONTROL_LABEL_CHARS);
            if clean_label.is_empty() {
                return Err(MobileError::invalid(format!(
                    "Keymap button \"{id}\" label cannot be empty."
                )));
            }
            MobileKeymapControlKind::KeyButton {
                label: clean_label,
                shape,
                action: validate_action(&format!("button.{id}"), action)?,
                toggle_hold,
            }
        }
        MobileKeymapControlKind::RadialMenu { label, slices } => {
            let clean_label = sanitize_text(&label, MAX_CONTROL_LABEL_CHARS);
            if clean_label.is_empty() {
                return Err(MobileError::invalid(format!(
                    "Radial menu \"{id}\" label cannot be empty."
                )));
            }
            if !(MIN_RADIAL_SLICES..=MAX_RADIAL_SLICES).contains(&slices.len()) {
                return Err(MobileError::invalid(format!(
                    "Radial menu \"{id}\" must contain {MIN_RADIAL_SLICES}..={MAX_RADIAL_SLICES} slices."
                )));
            }
            let mut clean_slices = Vec::with_capacity(slices.len());
            for (idx, slice) in slices.into_iter().enumerate() {
                let slice_label = sanitize_text(&slice.label, MAX_CONTROL_LABEL_CHARS);
                if slice_label.is_empty() {
                    return Err(MobileError::invalid(format!(
                        "Radial menu \"{id}\" slice {idx} label cannot be empty."
                    )));
                }
                clean_slices.push(MobileKeymapRadialSlice {
                    label: slice_label,
                    action: validate_action(&format!("radial.{id}.{idx}"), slice.action)?,
                });
            }
            MobileKeymapControlKind::RadialMenu {
                label: clean_label,
                slices: clean_slices,
            }
        }
        MobileKeymapControlKind::TouchLookPad {
            width,
            height,
            sensitivity,
            invert_y,
        } => MobileKeymapControlKind::TouchLookPad {
            width: require_finite("width", width)?.clamp(0.10, 1.0),
            height: require_finite("height", height)?.clamp(0.10, 1.0),
            sensitivity: require_finite("sensitivity", sensitivity)?.clamp(0.1, 5.0),
            invert_y,
        },
    };

    Ok(MobileKeymapControl {
        id,
        x,
        y,
        size,
        opacity,
        kind,
    })
}

/// Validates and normalizes a [`MobileKeymapProfile`] (bounds, unique control IDs, canonical key
/// tokens, `0xF7FF` gamepad masks, radial slice arity, and BiDi/control character stripping).
#[uniffi::export]
pub fn validate_keymap_profile(
    profile: MobileKeymapProfile,
) -> Result<MobileKeymapProfile, MobileError> {
    if profile.schema_version != KEYMAP_SCHEMA_VERSION {
        return Err(MobileError::invalid(format!(
            "Unsupported keymap profile schemaVersion {} (expected {KEYMAP_SCHEMA_VERSION}).",
            profile.schema_version
        )));
    }
    let id = sanitize_id(&profile.id, MAX_PROFILE_ID_CHARS);
    if id.is_empty() {
        return Err(MobileError::invalid(
            "Keymap profile ID must contain 1..=64 ASCII alphanumeric, '-' or '_' characters.",
        ));
    }
    let name = sanitize_text(&profile.name, MAX_PROFILE_NAME_CHARS);
    if name.is_empty() {
        return Err(MobileError::invalid("Keymap profile name cannot be empty."));
    }
    if profile.controls.len() > MAX_KEYMAP_CONTROLS {
        return Err(MobileError::invalid(format!(
            "Keymap profile exceeds maximum of {MAX_KEYMAP_CONTROLS} controls."
        )));
    }

    let mut seen_ids = HashSet::with_capacity(profile.controls.len());
    let mut clean_controls = Vec::with_capacity(profile.controls.len());
    for ctrl in profile.controls {
        let validated = validate_control(ctrl)?;
        if !seen_ids.insert(validated.id.clone()) {
            return Err(MobileError::invalid(format!(
                "Duplicate keymap control ID \"{}\".",
                validated.id
            )));
        }
        clean_controls.push(validated);
    }

    let description = profile
        .description
        .as_deref()
        .map(|d| sanitize_text(d, MAX_PROFILE_DESC_CHARS))
        .filter(|d| !d.is_empty());
    let host_id = profile
        .host_id
        .as_deref()
        .map(|h| sanitize_id(h, MAX_PROFILE_ID_CHARS))
        .filter(|h| !h.is_empty());
    let updated_at = {
        let clean = sanitize_text(&profile.updated_at, 40);
        if clean.is_empty() {
            chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
        } else {
            clean
        }
    };

    Ok(MobileKeymapProfile {
        schema_version: KEYMAP_SCHEMA_VERSION,
        id,
        name,
        description,
        host_id,
        controls: clean_controls,
        updated_at,
    })
}

/// Parses and validates a portable JSON keymap profile string (`<= 256 KiB`).
#[uniffi::export]
pub fn import_keymap_profile_json(json: String) -> Result<MobileKeymapProfile, MobileError> {
    if json.is_empty() {
        return Err(MobileError::invalid("Keymap profile JSON is empty."));
    }
    if json.len() > MAX_KEYMAP_JSON_BYTES {
        return Err(MobileError::invalid(format!(
            "Keymap profile JSON exceeds maximum size of {} KiB.",
            MAX_KEYMAP_JSON_BYTES / 1024
        )));
    }
    let parsed: MobileKeymapProfile = serde_json::from_str(&json)
        .map_err(|e| MobileError::invalid(format!("Invalid keymap profile JSON: {e}")))?;
    validate_keymap_profile(parsed)
}

/// Validates and exports a [`MobileKeymapProfile`] as formatted portable UTF-8 JSON (`<= 256 KiB`).
#[uniffi::export]
pub fn export_keymap_profile_json(profile: MobileKeymapProfile) -> Result<String, MobileError> {
    let clean = validate_keymap_profile(profile)?;
    let json = serde_json::to_string_pretty(&clean).map_err(|e| MobileError::Internal {
        detail: format!("Failed serializing keymap profile JSON: {e}"),
    })?;
    if json.len() > MAX_KEYMAP_JSON_BYTES {
        return Err(MobileError::invalid(format!(
            "Exported keymap profile JSON exceeds maximum size of {} KiB.",
            MAX_KEYMAP_JSON_BYTES / 1024
        )));
    }
    Ok(json)
}

fn key_btn(
    id: &str,
    label: &str,
    pos: (f32, f32, f32),
    shape: MobileKeymapButtonShape,
    keys: &[&str],
    toggle_hold: bool,
) -> MobileKeymapControl {
    MobileKeymapControl {
        id: id.into(),
        x: pos.0,
        y: pos.1,
        size: pos.2,
        opacity: 0.72,
        kind: MobileKeymapControlKind::KeyButton {
            label: label.into(),
            shape,
            action: MobileKeymapAction::KeyChord {
                keys: keys.iter().map(|s| (*s).to_string()).collect(),
            },
            toggle_hold,
        },
    }
}

fn mouse_btn(
    id: &str,
    label: &str,
    pos: (f32, f32, f32),
    shape: MobileKeymapButtonShape,
    button_mask: u8,
    toggle_hold: bool,
) -> MobileKeymapControl {
    MobileKeymapControl {
        id: id.into(),
        x: pos.0,
        y: pos.1,
        size: pos.2,
        opacity: 0.78,
        kind: MobileKeymapControlKind::KeyButton {
            label: label.into(),
            shape,
            action: MobileKeymapAction::MouseButton { button_mask },
            toggle_hold,
        },
    }
}

fn gp_btn(
    id: &str,
    label: &str,
    pos: (f32, f32, f32),
    shape: MobileKeymapButtonShape,
    button_mask: u16,
) -> MobileKeymapControl {
    MobileKeymapControl {
        id: id.into(),
        x: pos.0,
        y: pos.1,
        size: pos.2,
        opacity: 0.75,
        kind: MobileKeymapControlKind::KeyButton {
            label: label.into(),
            shape,
            action: MobileKeymapAction::GamepadButton { button_mask },
            toggle_hold: false,
        },
    }
}

fn slice_key(label: &str, keys: &[&str]) -> MobileKeymapRadialSlice {
    MobileKeymapRadialSlice {
        label: label.into(),
        action: MobileKeymapAction::KeyChord {
            keys: keys.iter().map(|s| (*s).to_string()).collect(),
        },
    }
}

/// Returns the 3 curated built-in switchable keymap presets (**FPS / Shooter**,
/// **Action / RPG (Controller)**, and **3D / CAD / Blender**), guaranteed valid under
/// [`validate_keymap_profile`].
#[uniffi::export]
pub fn default_keymap_presets() -> Vec<MobileKeymapProfile> {
    let ts = "2026-01-01T00:00:00Z".to_string();

    // 1. FPS / Shooter (WASD + Touch-Look Relative Mouse + Combat buttons + 6-slice Weapon Radial)
    let fps = MobileKeymapProfile {
        schema_version: KEYMAP_SCHEMA_VERSION,
        id: "preset-fps-shooter".into(),
        name: "FPS / Shooter".into(),
        description: Some(
            "WASD thumbstick with outer-ring Sprint, Touch-Look camera, Fire/ADS, and Weapon Wheel."
                .into(),
        ),
        host_id: None,
        controls: vec![
            MobileKeymapControl {
                id: "wasd-move".into(),
                x: 0.16,
                y: 0.70,
                size: 0.24,
                opacity: 0.65,
                kind: MobileKeymapControlKind::WasdStick {
                    up_key: "w".into(),
                    down_key: "s".into(),
                    left_key: "a".into(),
                    right_key: "d".into(),
                    sprint_key: Some("shift".into()),
                    deadzone: 0.14,
                },
            },
            MobileKeymapControl {
                id: "look-pad".into(),
                x: 0.74,
                y: 0.50,
                size: 0.44,
                opacity: 0.20,
                kind: MobileKeymapControlKind::TouchLookPad {
                    width: 0.48,
                    height: 0.76,
                    sensitivity: 1.35,
                    invert_y: false,
                },
            },
            mouse_btn(
                "btn-fire",
                "FIRE",
                (0.86, 0.66, 0.13),
                MobileKeymapButtonShape::Circle,
                0x01,
                false,
            ),
            mouse_btn(
                "btn-ads",
                "ADS",
                (0.74, 0.72, 0.10),
                MobileKeymapButtonShape::Circle,
                0x04,
                true,
            ),
            key_btn(
                "btn-jump",
                "Space",
                (0.88, 0.84, 0.10),
                MobileKeymapButtonShape::Circle,
                &["space"],
                false,
            ),
            key_btn(
                "btn-reload",
                "R",
                (0.76, 0.86, 0.09),
                MobileKeymapButtonShape::Circle,
                &["r"],
                false,
            ),
            key_btn(
                "btn-crouch",
                "Ctrl",
                (0.65, 0.86, 0.09),
                MobileKeymapButtonShape::Pill,
                &["ctrl"],
                true,
            ),
            key_btn(
                "btn-use",
                "E",
                (0.88, 0.46, 0.09),
                MobileKeymapButtonShape::Circle,
                &["e"],
                false,
            ),
            key_btn(
                "btn-tab",
                "Tab",
                (0.10, 0.20, 0.08),
                MobileKeymapButtonShape::Pill,
                &["tab"],
                false,
            ),
            key_btn(
                "btn-esc",
                "Esc",
                (0.21, 0.20, 0.08),
                MobileKeymapButtonShape::Pill,
                &["escape"],
                false,
            ),
            MobileKeymapControl {
                id: "radial-weapons".into(),
                x: 0.62,
                y: 0.24,
                size: 0.11,
                opacity: 0.72,
                kind: MobileKeymapControlKind::RadialMenu {
                    label: "Gear".into(),
                    slices: vec![
                        slice_key("1", &["1"]),
                        slice_key("2", &["2"]),
                        slice_key("3", &["3"]),
                        slice_key("4", &["4"]),
                        slice_key("Frag", &["g"]),
                        slice_key("Quick", &["q"]),
                    ],
                },
            },
        ],
        updated_at: ts.clone(),
    };

    // 2. Action / RPG (Virtual Xbox 360 Controller routed to 0x3E GamepadEvent)
    let rpg = MobileKeymapProfile {
        schema_version: KEYMAP_SCHEMA_VERSION,
        id: "preset-action-rpg".into(),
        name: "Action / RPG (Controller)".into(),
        description: Some(
            "Full dual-stick virtual Xbox 360 layout with D-Pad, ABXY, bumpers, and triggers."
                .into(),
        ),
        host_id: None,
        controls: vec![
            MobileKeymapControl {
                id: "stick-left".into(),
                x: 0.16,
                y: 0.68,
                size: 0.22,
                opacity: 0.68,
                kind: MobileKeymapControlKind::AnalogStick {
                    side: MobileKeymapStickSide::Left,
                    deadzone: 0.12,
                    click_button: true,
                },
            },
            MobileKeymapControl {
                id: "stick-right".into(),
                x: 0.68,
                y: 0.74,
                size: 0.20,
                opacity: 0.68,
                kind: MobileKeymapControlKind::AnalogStick {
                    side: MobileKeymapStickSide::Right,
                    deadzone: 0.12,
                    click_button: true,
                },
            },
            MobileKeymapControl {
                id: "dpad".into(),
                x: 0.30,
                y: 0.78,
                size: 0.18,
                opacity: 0.68,
                kind: MobileKeymapControlKind::DPad {
                    up: MobileKeymapAction::GamepadButton { button_mask: 0x0001 },
                    down: MobileKeymapAction::GamepadButton { button_mask: 0x0002 },
                    left: MobileKeymapAction::GamepadButton { button_mask: 0x0004 },
                    right: MobileKeymapAction::GamepadButton { button_mask: 0x0008 },
                },
            },
            gp_btn("gp-a", "A", (0.86, 0.74, 0.09), MobileKeymapButtonShape::Circle, 0x1000),
            gp_btn("gp-b", "B", (0.93, 0.62, 0.09), MobileKeymapButtonShape::Circle, 0x2000),
            gp_btn("gp-x", "X", (0.79, 0.62, 0.09), MobileKeymapButtonShape::Circle, 0x4000),
            gp_btn("gp-y", "Y", (0.86, 0.50, 0.09), MobileKeymapButtonShape::Circle, 0x8000),
            gp_btn("gp-lb", "LB", (0.12, 0.26, 0.09), MobileKeymapButtonShape::Pill, 0x0100),
            gp_btn("gp-rb", "RB", (0.88, 0.26, 0.09), MobileKeymapButtonShape::Pill, 0x0200),
            MobileKeymapControl {
                id: "gp-lt".into(),
                x: 0.12,
                y: 0.15,
                size: 0.09,
                opacity: 0.75,
                kind: MobileKeymapControlKind::KeyButton {
                    label: "LT".into(),
                    shape: MobileKeymapButtonShape::Pill,
                    action: MobileKeymapAction::GamepadTrigger { is_right: false },
                    toggle_hold: false,
                },
            },
            MobileKeymapControl {
                id: "gp-rt".into(),
                x: 0.88,
                y: 0.15,
                size: 0.09,
                opacity: 0.75,
                kind: MobileKeymapControlKind::KeyButton {
                    label: "RT".into(),
                    shape: MobileKeymapButtonShape::Pill,
                    action: MobileKeymapAction::GamepadTrigger { is_right: true },
                    toggle_hold: false,
                },
            },
            gp_btn(
                "gp-back",
                "View",
                (0.42, 0.18, 0.08),
                MobileKeymapButtonShape::Pill,
                0x0020,
            ),
            gp_btn(
                "gp-start",
                "Menu",
                (0.58, 0.18, 0.08),
                MobileKeymapButtonShape::Pill,
                0x0010,
            ),
        ],
        updated_at: ts.clone(),
    };

    // 3. 3D / CAD / Blender (MMB Orbit + Modifiers + Transform keys + View Radial)
    let cad = MobileKeymapProfile {
        schema_version: KEYMAP_SCHEMA_VERSION,
        id: "preset-3d-cad".into(),
        name: "3D / CAD / Blender".into(),
        description: Some(
            "Orbit/Pan modifier pills, Move/Rotate/Scale hotkeys, Undo, and 6-view radial pie."
                .into(),
        ),
        host_id: None,
        controls: vec![
            mouse_btn(
                "cad-orbit",
                "Orbit",
                (0.12, 0.76, 0.11),
                MobileKeymapButtonShape::Pill,
                0x02,
                true,
            ),
            key_btn(
                "cad-shift",
                "Shift",
                (0.12, 0.62, 0.10),
                MobileKeymapButtonShape::Pill,
                &["shift"],
                true,
            ),
            key_btn(
                "cad-ctrl",
                "Ctrl",
                (0.12, 0.48, 0.10),
                MobileKeymapButtonShape::Pill,
                &["ctrl"],
                true,
            ),
            key_btn(
                "cad-alt",
                "Alt",
                (0.12, 0.34, 0.10),
                MobileKeymapButtonShape::Pill,
                &["alt"],
                true,
            ),
            key_btn(
                "cad-move",
                "G",
                (0.88, 0.54, 0.09),
                MobileKeymapButtonShape::Circle,
                &["g"],
                false,
            ),
            key_btn(
                "cad-rot",
                "R",
                (0.88, 0.68, 0.09),
                MobileKeymapButtonShape::Circle,
                &["r"],
                false,
            ),
            key_btn(
                "cad-scale",
                "S",
                (0.88, 0.82, 0.09),
                MobileKeymapButtonShape::Circle,
                &["s"],
                false,
            ),
            key_btn(
                "cad-mode",
                "Tab",
                (0.76, 0.82, 0.09),
                MobileKeymapButtonShape::Pill,
                &["tab"],
                false,
            ),
            key_btn(
                "cad-undo",
                "Undo",
                (0.24, 0.18, 0.09),
                MobileKeymapButtonShape::Pill,
                &["ctrl", "z"],
                false,
            ),
            MobileKeymapControl {
                id: "cad-views".into(),
                x: 0.76,
                y: 0.24,
                size: 0.11,
                opacity: 0.74,
                kind: MobileKeymapControlKind::RadialMenu {
                    label: "View".into(),
                    slices: vec![
                        slice_key("Front", &["1"]),
                        slice_key("Right", &["3"]),
                        slice_key("Top", &["7"]),
                        slice_key("Cam", &["0"]),
                        slice_key("Frame", &["period"]),
                        slice_key("X-Ray", &["alt", "z"]),
                    ],
                },
            },
        ],
        updated_at: ts,
    };

    vec![fps, rpg, cad]
}
