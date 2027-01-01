use gpui::{AssetSource, Result, SharedString};
use gpui_component::IconNamed;
use std::borrow::Cow;

const CIRCLE_HELP_SVG: &[u8] = include_bytes!("../../versyxdesk-app/assets/icons/circle-help.svg");
const REFRESH_CW_SVG: &[u8] = include_bytes!("../../versyxdesk-app/assets/icons/refresh-cw.svg");
const DOWNLOAD_SVG: &[u8] = include_bytes!("../../versyxdesk-app/assets/icons/download.svg");

const UNPLUG_SVG: &[u8] = include_bytes!("../assets/icons/unplug.svg");
const CLIPBOARD_SVG: &[u8] = include_bytes!("../assets/icons/clipboard.svg");
const FILE_UP_SVG: &[u8] = include_bytes!("../assets/icons/file-up.svg");
const MONITOR_SVG: &[u8] = include_bytes!("../assets/icons/monitor.svg");
const FILE_TEXT_SVG: &[u8] = include_bytes!("../assets/icons/file-text.svg");
const SHIELD_SVG: &[u8] = include_bytes!("../assets/icons/shield.svg");
const POWER_SVG: &[u8] = include_bytes!("../assets/icons/power.svg");
const TRASH_2_SVG: &[u8] = include_bytes!("../assets/icons/trash-2.svg");
const EXTERNAL_LINK_SVG: &[u8] = include_bytes!("../assets/icons/external-link.svg");
const VOLUME_2_SVG: &[u8] = include_bytes!("../assets/icons/volume-2.svg");
const SCAN_SEARCH_SVG: &[u8] = include_bytes!("../assets/icons/scan-search.svg");
const LINK_2_SVG: &[u8] = include_bytes!("../assets/icons/link-2.svg");
const QR_CODE_SVG: &[u8] = include_bytes!("../assets/icons/qr-code.svg");

const CUSTOM_ASSETS: &[(&str, &[u8])] = &[
    ("icons/circle-help.svg", CIRCLE_HELP_SVG),
    ("icons/refresh-cw.svg", REFRESH_CW_SVG),
    ("icons/download.svg", DOWNLOAD_SVG),
    ("icons/unplug.svg", UNPLUG_SVG),
    ("icons/clipboard.svg", CLIPBOARD_SVG),
    ("icons/file-up.svg", FILE_UP_SVG),
    ("icons/monitor.svg", MONITOR_SVG),
    ("icons/file-text.svg", FILE_TEXT_SVG),
    ("icons/shield.svg", SHIELD_SVG),
    ("icons/power.svg", POWER_SVG),
    ("icons/trash-2.svg", TRASH_2_SVG),
    ("icons/external-link.svg", EXTERNAL_LINK_SVG),
    ("icons/volume-2.svg", VOLUME_2_SVG),
    ("icons/scan-search.svg", SCAN_SEARCH_SVG),
    ("icons/link-2.svg", LINK_2_SVG),
    ("icons/qr-code.svg", QR_CODE_SVG),
];

/// Composite GPUI asset source serving VersyxDesk Host's bundled Lucide SVG icons
/// and delegating all other paths to `gpui_kit_assets::Assets`.
pub struct HostAssets;

impl AssetSource for HostAssets {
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

/// Custom Lucide SVG icons bundled directly in `versyxdesk-host`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostIcon {
    CircleHelp,
    RefreshCw,
    Download,
    Unplug,
    Clipboard,
    FileUp,
    Monitor,
    FileText,
    Shield,
    Power,
    Trash2,
    ExternalLink,
    Volume2,
    ScanSearch,
    Link2,
    QrCode,
}

impl IconNamed for HostIcon {
    fn path(self) -> SharedString {
        match self {
            Self::CircleHelp => "icons/circle-help.svg".into(),
            Self::RefreshCw => "icons/refresh-cw.svg".into(),
            Self::Download => "icons/download.svg".into(),
            Self::Unplug => "icons/unplug.svg".into(),
            Self::Clipboard => "icons/clipboard.svg".into(),
            Self::FileUp => "icons/file-up.svg".into(),
            Self::Monitor => "icons/monitor.svg".into(),
            Self::FileText => "icons/file-text.svg".into(),
            Self::Shield => "icons/shield.svg".into(),
            Self::Power => "icons/power.svg".into(),
            Self::Trash2 => "icons/trash-2.svg".into(),
            Self::ExternalLink => "icons/external-link.svg".into(),
            Self::Volume2 => "icons/volume-2.svg".into(),
            Self::ScanSearch => "icons/scan-search.svg".into(),
            Self::Link2 => "icons/link-2.svg".into(),
            Self::QrCode => "icons/qr-code.svg".into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_custom_icons_resolve_valid_svg_bytes() {
        let icons = [
            (HostIcon::CircleHelp, "icons/circle-help.svg"),
            (HostIcon::RefreshCw, "icons/refresh-cw.svg"),
            (HostIcon::Download, "icons/download.svg"),
            (HostIcon::Unplug, "icons/unplug.svg"),
            (HostIcon::Clipboard, "icons/clipboard.svg"),
            (HostIcon::FileUp, "icons/file-up.svg"),
            (HostIcon::Monitor, "icons/monitor.svg"),
            (HostIcon::FileText, "icons/file-text.svg"),
            (HostIcon::Shield, "icons/shield.svg"),
            (HostIcon::Power, "icons/power.svg"),
            (HostIcon::Trash2, "icons/trash-2.svg"),
            (HostIcon::ExternalLink, "icons/external-link.svg"),
            (HostIcon::Volume2, "icons/volume-2.svg"),
            (HostIcon::ScanSearch, "icons/scan-search.svg"),
            (HostIcon::Link2, "icons/link-2.svg"),
            (HostIcon::QrCode, "icons/qr-code.svg"),
        ];

        for (icon, expected_path) in icons {
            let path = icon.path();
            assert_eq!(path.as_ref(), expected_path);

            let bytes = HostAssets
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
            assert!(
                svg.contains("</svg>"),
                "icon {expected_path} should close </svg>"
            );
        }
    }

    #[test]
    fn host_assets_delegates_fallback_and_combines_list() {
        let info_bytes = HostAssets
            .load("icons/info.svg")
            .expect("fallback asset load should succeed")
            .expect("gpui-component info.svg should exist");
        let info_svg = std::str::from_utf8(&info_bytes).expect("fallback SVG must be UTF-8");
        assert!(info_svg.contains("<svg"));

        assert!(
            HostAssets
                .load("")
                .expect("empty path should return Ok(None)")
                .is_none()
        );
        assert!(HostAssets.load("icons/nonexistent-host-icon.svg").is_err());

        let listed = HostAssets
            .list("icons/")
            .expect("listing icons/ should succeed");
        assert!(listed.iter().any(|p| p.as_ref() == "icons/unplug.svg"));
        assert!(listed.iter().any(|p| p.as_ref() == "icons/circle-help.svg"));
        assert!(listed.iter().any(|p| p.as_ref() == "icons/info.svg"));
    }
}
