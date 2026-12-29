use gpui::{AssetSource, Result, SharedString};
use gpui_component::IconNamed;
use std::borrow::Cow;

const CIRCLE_HELP_SVG: &[u8] = include_bytes!("../assets/icons/circle-help.svg");
const REFRESH_CW_SVG: &[u8] = include_bytes!("../assets/icons/refresh-cw.svg");
const DOWNLOAD_SVG: &[u8] = include_bytes!("../assets/icons/download.svg");
const VOLUME_2_SVG: &[u8] = include_bytes!("../assets/icons/volume-2.svg");
const VOLUME_X_SVG: &[u8] = include_bytes!("../assets/icons/volume-x.svg");
const SCAN_SEARCH_SVG: &[u8] = include_bytes!("../assets/icons/scan-search.svg");
const LINK_2_SVG: &[u8] = include_bytes!("../assets/icons/link-2.svg");
const KEYBOARD_SVG: &[u8] = include_bytes!("../assets/icons/keyboard.svg");
const PIN_SVG: &[u8] = include_bytes!("../assets/icons/pin.svg");
const PIN_OFF_SVG: &[u8] = include_bytes!("../assets/icons/pin-off.svg");
const LOCK_SVG: &[u8] = include_bytes!("../assets/icons/lock.svg");
const SHIELD_CHECK_SVG: &[u8] = include_bytes!("../assets/icons/shield-check.svg");
const MESSAGE_SQUARE_SVG: &[u8] = include_bytes!("../assets/icons/message-square.svg");
const FOLDER_SVG: &[u8] = include_bytes!("../assets/icons/folder.svg");
const FOLDER_PLUS_SVG: &[u8] = include_bytes!("../assets/icons/folder-plus.svg");
const ARROW_UP_SVG: &[u8] = include_bytes!("../assets/icons/arrow-up.svg");
const ACTIVITY_SVG: &[u8] = include_bytes!("../assets/icons/activity.svg");
const BOOK_OPEN_SVG: &[u8] = include_bytes!("../assets/icons/book-open.svg");
const GIT_BRANCH_SVG: &[u8] = include_bytes!("../assets/icons/git-branch.svg");
const REPLY_SVG: &[u8] = include_bytes!("../assets/icons/reply.svg");
const LAYOUT_GRID_SVG: &[u8] = include_bytes!("../assets/icons/layout-grid.svg");
const ZAP_SVG: &[u8] = include_bytes!("../assets/icons/zap.svg");
const ARROW_DOWN_SVG: &[u8] = include_bytes!("../assets/icons/arrow-down.svg");
const PENCIL_SVG: &[u8] = include_bytes!("../assets/icons/pencil.svg");
const CLOCK_SVG: &[u8] = include_bytes!("../assets/icons/clock.svg");
const TRASH_SVG: &[u8] = include_bytes!("../assets/icons/trash.svg");
const ELLIPSIS_SVG: &[u8] = include_bytes!("../assets/icons/ellipsis.svg");
const HOUSE_SVG: &[u8] = include_bytes!("../assets/icons/house.svg");
const SIGNAL_SVG: &[u8] = include_bytes!("../assets/icons/signal.svg");
const MONITOR_SVG: &[u8] = include_bytes!("../assets/icons/monitor.svg");
const CAMERA_SVG: &[u8] = include_bytes!("../assets/icons/camera.svg");
const VIDEO_SVG: &[u8] = include_bytes!("../assets/icons/video.svg");
const CROSSHAIR_SVG: &[u8] = include_bytes!("../assets/icons/crosshair.svg");
const LAYERS_SVG: &[u8] = include_bytes!("../assets/icons/layers.svg");
const MAXIMIZE_2_SVG: &[u8] = include_bytes!("../assets/icons/maximize-2.svg");
const MINIMIZE_2_SVG: &[u8] = include_bytes!("../assets/icons/minimize-2.svg");
const WIFI_OFF_SVG: &[u8] = include_bytes!("../assets/icons/wifi-off.svg");
const CIRCLE_STOP_SVG: &[u8] = include_bytes!("../assets/icons/circle-stop.svg");
const QR_CODE_SVG: &[u8] = include_bytes!("../assets/icons/qr-code.svg");

const CUSTOM_ASSETS: &[(&str, &[u8])] = &[
    ("icons/circle-help.svg", CIRCLE_HELP_SVG),
    ("icons/refresh-cw.svg", REFRESH_CW_SVG),
    ("icons/download.svg", DOWNLOAD_SVG),
    ("icons/volume-2.svg", VOLUME_2_SVG),
    ("icons/volume-x.svg", VOLUME_X_SVG),
    ("icons/scan-search.svg", SCAN_SEARCH_SVG),
    ("icons/link-2.svg", LINK_2_SVG),
    ("icons/keyboard.svg", KEYBOARD_SVG),
    ("icons/pin.svg", PIN_SVG),
    ("icons/pin-off.svg", PIN_OFF_SVG),
    ("icons/lock.svg", LOCK_SVG),
    ("icons/shield-check.svg", SHIELD_CHECK_SVG),
    ("icons/message-square.svg", MESSAGE_SQUARE_SVG),
    ("icons/folder.svg", FOLDER_SVG),
    ("icons/folder-plus.svg", FOLDER_PLUS_SVG),
    ("icons/arrow-up.svg", ARROW_UP_SVG),
    ("icons/activity.svg", ACTIVITY_SVG),
    ("icons/book-open.svg", BOOK_OPEN_SVG),
    ("icons/git-branch.svg", GIT_BRANCH_SVG),
    ("icons/reply.svg", REPLY_SVG),
    ("icons/layout-grid.svg", LAYOUT_GRID_SVG),
    ("icons/zap.svg", ZAP_SVG),
    ("icons/arrow-down.svg", ARROW_DOWN_SVG),
    ("icons/pencil.svg", PENCIL_SVG),
    ("icons/clock.svg", CLOCK_SVG),
    ("icons/trash.svg", TRASH_SVG),
    ("icons/ellipsis.svg", ELLIPSIS_SVG),
    ("icons/house.svg", HOUSE_SVG),
    ("icons/signal.svg", SIGNAL_SVG),
    ("icons/monitor.svg", MONITOR_SVG),
    ("icons/camera.svg", CAMERA_SVG),
    ("icons/video.svg", VIDEO_SVG),
    ("icons/crosshair.svg", CROSSHAIR_SVG),
    ("icons/layers.svg", LAYERS_SVG),
    ("icons/maximize-2.svg", MAXIMIZE_2_SVG),
    ("icons/minimize-2.svg", MINIMIZE_2_SVG),
    ("icons/wifi-off.svg", WIFI_OFF_SVG),
    ("icons/circle-stop.svg", CIRCLE_STOP_SVG),
    ("icons/qr-code.svg", QR_CODE_SVG),
];

/// Composite GPUI asset source serving VersyxDesk's bundled Lucide SVG icons
/// and delegating all other paths to `gpui_kit_assets::Assets`.
pub struct VersyxAssets;

impl AssetSource for VersyxAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if path.is_empty() {
            return Ok(None);
        }
        if let Some((_, bytes)) = CUSTOM_ASSETS.iter().find(|(p, _)| *p == path) {
            return Ok(Some(Cow::Borrowed(bytes)));
        }
        gpui_kit_assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut items = gpui_kit_assets::Assets.list(path)?;
        for (asset_path, _) in CUSTOM_ASSETS {
            if asset_path.starts_with(path)
                && !items.iter().any(|existing| existing.as_ref() == *asset_path)
            {
                items.push(SharedString::from(*asset_path));
            }
        }
        Ok(items)
    }
}

/// Custom Lucide SVG icons bundled directly in `versyxdesk-app`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VersyxIcon {
    CircleHelp,
    RefreshCw,
    Download,
    Volume2,
    VolumeX,
    ScanSearch,
    Link2,
    Keyboard,
    Pin,
    PinOff,
    Lock,
    ShieldCheck,
    MessageSquare,
    Folder,
    FolderPlus,
    ArrowUp,
    Activity,
    BookOpen,
    GitBranch,
    Reply,
    LayoutGrid,
    Zap,
    ArrowDown,
    Pencil,
    Clock,
    Trash,
    Ellipsis,
    House,
    Signal,
    Monitor,
    Camera,
    Video,
    Crosshair,
    Layers,
    Maximize2,
    Minimize2,
    WifiOff,
    CircleStop,
    QrCode,
}

impl IconNamed for VersyxIcon {
    fn path(self) -> SharedString {
        match self {
            Self::CircleHelp => "icons/circle-help.svg".into(),
            Self::RefreshCw => "icons/refresh-cw.svg".into(),
            Self::Download => "icons/download.svg".into(),
            Self::Volume2 => "icons/volume-2.svg".into(),
            Self::VolumeX => "icons/volume-x.svg".into(),
            Self::ScanSearch => "icons/scan-search.svg".into(),
            Self::Link2 => "icons/link-2.svg".into(),
            Self::Keyboard => "icons/keyboard.svg".into(),
            Self::Pin => "icons/pin.svg".into(),
            Self::PinOff => "icons/pin-off.svg".into(),
            Self::Lock => "icons/lock.svg".into(),
            Self::ShieldCheck => "icons/shield-check.svg".into(),
            Self::MessageSquare => "icons/message-square.svg".into(),
            Self::Folder => "icons/folder.svg".into(),
            Self::FolderPlus => "icons/folder-plus.svg".into(),
            Self::ArrowUp => "icons/arrow-up.svg".into(),
            Self::Activity => "icons/activity.svg".into(),
            Self::BookOpen => "icons/book-open.svg".into(),
            Self::GitBranch => "icons/git-branch.svg".into(),
            Self::Reply => "icons/reply.svg".into(),
            Self::LayoutGrid => "icons/layout-grid.svg".into(),
            Self::Zap => "icons/zap.svg".into(),
            Self::ArrowDown => "icons/arrow-down.svg".into(),
            Self::Pencil => "icons/pencil.svg".into(),
            Self::Clock => "icons/clock.svg".into(),
            Self::Trash => "icons/trash.svg".into(),
            Self::Ellipsis => "icons/ellipsis.svg".into(),
            Self::House => "icons/house.svg".into(),
            Self::Signal => "icons/signal.svg".into(),
            Self::Monitor => "icons/monitor.svg".into(),
            Self::Camera => "icons/camera.svg".into(),
            Self::Video => "icons/video.svg".into(),
            Self::Crosshair => "icons/crosshair.svg".into(),
            Self::Layers => "icons/layers.svg".into(),
            Self::Maximize2 => "icons/maximize-2.svg".into(),
            Self::Minimize2 => "icons/minimize-2.svg".into(),
            Self::WifiOff => "icons/wifi-off.svg".into(),
            Self::CircleStop => "icons/circle-stop.svg".into(),
            Self::QrCode => "icons/qr-code.svg".into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_versyx_icons_resolve_valid_svg_bytes() {
        let icons = [
            (VersyxIcon::CircleHelp, "icons/circle-help.svg"),
            (VersyxIcon::RefreshCw, "icons/refresh-cw.svg"),
            (VersyxIcon::Download, "icons/download.svg"),
            (VersyxIcon::Volume2, "icons/volume-2.svg"),
            (VersyxIcon::VolumeX, "icons/volume-x.svg"),
            (VersyxIcon::ScanSearch, "icons/scan-search.svg"),
            (VersyxIcon::Link2, "icons/link-2.svg"),
            (VersyxIcon::Keyboard, "icons/keyboard.svg"),
            (VersyxIcon::Pin, "icons/pin.svg"),
            (VersyxIcon::PinOff, "icons/pin-off.svg"),
            (VersyxIcon::Lock, "icons/lock.svg"),
            (VersyxIcon::ShieldCheck, "icons/shield-check.svg"),
            (VersyxIcon::MessageSquare, "icons/message-square.svg"),
            (VersyxIcon::Folder, "icons/folder.svg"),
            (VersyxIcon::FolderPlus, "icons/folder-plus.svg"),
            (VersyxIcon::ArrowUp, "icons/arrow-up.svg"),
            (VersyxIcon::Activity, "icons/activity.svg"),
            (VersyxIcon::BookOpen, "icons/book-open.svg"),
            (VersyxIcon::GitBranch, "icons/git-branch.svg"),
            (VersyxIcon::Reply, "icons/reply.svg"),
            (VersyxIcon::LayoutGrid, "icons/layout-grid.svg"),
            (VersyxIcon::Zap, "icons/zap.svg"),
            (VersyxIcon::ArrowDown, "icons/arrow-down.svg"),
            (VersyxIcon::Pencil, "icons/pencil.svg"),
            (VersyxIcon::Clock, "icons/clock.svg"),
            (VersyxIcon::Trash, "icons/trash.svg"),
            (VersyxIcon::Ellipsis, "icons/ellipsis.svg"),
            (VersyxIcon::House, "icons/house.svg"),
            (VersyxIcon::Signal, "icons/signal.svg"),
            (VersyxIcon::Monitor, "icons/monitor.svg"),
            (VersyxIcon::Camera, "icons/camera.svg"),
            (VersyxIcon::Video, "icons/video.svg"),
            (VersyxIcon::Crosshair, "icons/crosshair.svg"),
            (VersyxIcon::Layers, "icons/layers.svg"),
            (VersyxIcon::Maximize2, "icons/maximize-2.svg"),
            (VersyxIcon::Minimize2, "icons/minimize-2.svg"),
            (VersyxIcon::WifiOff, "icons/wifi-off.svg"),
            (VersyxIcon::CircleStop, "icons/circle-stop.svg"),
            (VersyxIcon::QrCode, "icons/qr-code.svg"),
        ];

        for (icon, expected_path) in icons {
            let path = icon.path();
            assert_eq!(path.as_ref(), expected_path);

            let bytes = VersyxAssets
                .load(path.as_ref())
                .expect("asset load should succeed")
                .expect("custom icon asset should exist");
            assert!(!bytes.is_empty(), "icon {expected_path} should be non-empty");

            let svg = std::str::from_utf8(&bytes).expect("SVG must be valid UTF-8");
            assert!(svg.contains("<svg"), "icon {expected_path} should contain <svg");
            assert!(
                svg.contains("viewBox=\"0 0 24 24\""),
                "icon {expected_path} should use 24x24 Lucide viewBox"
            );
            assert!(
                svg.contains("stroke=\"currentColor\""),
                "icon {expected_path} should use currentColor stroke"
            );
            assert!(svg.contains("</svg>"), "icon {expected_path} should close </svg>");
        }
    }

    #[test]
    fn versyx_assets_delegates_fallback_and_combines_list() {
        let info_bytes = VersyxAssets
            .load("icons/info.svg")
            .expect("fallback asset load should succeed")
            .expect("gpui-kit-assets info.svg should exist");
        let info_svg = std::str::from_utf8(&info_bytes).expect("fallback SVG must be UTF-8");
        assert!(info_svg.contains("<svg"));

        assert!(
            VersyxAssets
                .load("")
                .expect("empty path should return Ok(None)")
                .is_none()
        );
        assert!(VersyxAssets.load("icons/nonexistent-versyx-icon.svg").is_err());

        let listed = VersyxAssets
            .list("icons/")
            .expect("listing icons/ should succeed");
        assert!(listed.iter().any(|p| p.as_ref() == "icons/circle-help.svg"));
        assert!(listed.iter().any(|p| p.as_ref() == "icons/refresh-cw.svg"));
        assert!(listed.iter().any(|p| p.as_ref() == "icons/download.svg"));
        assert!(listed.iter().any(|p| p.as_ref() == "icons/volume-2.svg"));
        assert!(listed.iter().any(|p| p.as_ref() == "icons/volume-x.svg"));
        assert!(listed.iter().any(|p| p.as_ref() == "icons/scan-search.svg"));
        assert!(listed.iter().any(|p| p.as_ref() == "icons/link-2.svg"));
        assert!(listed.iter().any(|p| p.as_ref() == "icons/activity.svg"));
        assert!(listed.iter().any(|p| p.as_ref() == "icons/git-branch.svg"));
        assert!(listed.iter().any(|p| p.as_ref() == "icons/info.svg"));

        let filtered = VersyxAssets
            .list("icons/circle-help")
            .expect("filtered list should succeed");
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].as_ref(), "icons/circle-help.svg");
    }
}
