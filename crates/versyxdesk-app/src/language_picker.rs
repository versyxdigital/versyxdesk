//! Monochrome GPUI Language Picker Dropdown for VersyxDesk Client.
//!
//! Displays `<Native Name> (<Name in Enabled Language>)` entries (omitting redundant brackets when
//! native == localized), a `System Default (<Resolved>)` option with OS-locale detection, and an
//! optional dev/QA `+35%` pseudo-locale row when enabled. Each locale row applies its own
//! DirectWrite `FontFallbacks` so Japanese (`Yu Gothic UI`), Simplified Chinese (`Microsoft YaHei
//! UI`), and Korean (`Malgun Gothic`) scripts render cleanly side-by-side without Han-unification
//! drift even while English is active.

use crate::state::VersyxDeskWorkbench;
use crate::theme;
use crate::topbar::layout::clamp_popover_left;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _,
    div, point, prelude::FluentBuilder as _, px, rgba,
};
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::{Icon, IconName};
use versyxdesk_core::i18n::{
    self, LanguagePreference, Locale, MsgKey, ResolvedLanguage, format_language_picker_label,
    format_system_default_label,
};

/// Ordered list of selectable `LanguagePreference` options displayed in the Language Picker
/// dropdown (shared by rendering and `↑`/`↓`/`Enter` keyboard navigation).
pub fn language_picker_options(allow_preview: bool, allow_pseudo: bool) -> Vec<LanguagePreference> {
    let locales = Locale::selectable_locales(allow_preview);
    let mut options = Vec::with_capacity(1 + locales.len() + usize::from(allow_pseudo));
    options.push(LanguagePreference::System);
    for loc in locales {
        options.push(LanguagePreference::Locale(loc));
    }
    if allow_pseudo {
        options.push(LanguagePreference::Pseudo);
    }
    options
}

/// Human-facing label for a `LanguagePreference` in the currently active language (used for
/// confirmation toasts and Command Palette subtitles).
pub fn preference_display_label(
    pref: LanguagePreference,
    os_locale: Locale,
    active: ResolvedLanguage,
) -> String {
    match pref {
        LanguagePreference::System => format_system_default_label(os_locale, active),
        LanguagePreference::Locale(loc) => format_language_picker_label(loc, active.locale),
        LanguagePreference::Pseudo => i18n::t(active, MsgKey::LangPickerPseudoLabel).into_owned(),
    }
}

/// Compact badge code for menus and headers (`"QA"` for pseudo-locale, otherwise BCP-47 tag).
pub fn language_badge_code(resolved: ResolvedLanguage) -> &'static str {
    if resolved.pseudo {
        "QA"
    } else {
        resolved.locale.bcp47()
    }
}

/// Compact native label shown inside the Mission Control Hero Header Language trigger button.
pub fn language_trigger_label(resolved: ResolvedLanguage) -> String {
    if resolved.pseudo {
        i18n::t(resolved, MsgKey::LangPickerPseudoBadge).into_owned()
    } else {
        i18n::native_name(resolved.locale).to_string()
    }
}

const LANG_PICKER_ROW_HEIGHT: f32 = 30.0;
const LANG_PICKER_ROW_GAP: f32 = 2.0;
const LANG_PICKER_LIST_PAD_Y: f32 = 6.0;
const LANG_PICKER_DIVIDER_HEIGHT: f32 = 9.0; // 1 px bar + 4 px top/bottom margin
const LANG_PICKER_LIST_MAX_HEIGHT: f32 = 360.0;

/// Keeps the keyboard-highlighted Language Picker row inside the visible scroll viewport.
pub fn scroll_language_picker_into_view(
    scroll: &ScrollHandle,
    selected: usize,
    total_items: usize,
    has_pseudo: bool,
) {
    if total_items == 0 {
        scroll.set_offset(point(px(0.), px(0.)));
        return;
    }
    let idx = selected.min(total_items.saturating_sub(1));
    let viewport_h_raw: f32 = scroll.bounds().size.height.into();
    let viewport_h = if viewport_h_raw > 1.0 {
        viewport_h_raw
    } else {
        LANG_PICKER_LIST_MAX_HEIGHT
    };
    let mut dividers_above = 0usize;
    if idx >= 1 {
        dividers_above += 1;
    }
    if has_pseudo && idx + 1 == total_items && total_items >= 2 {
        dividers_above += 1;
    }
    let stride = LANG_PICKER_ROW_HEIGHT + LANG_PICKER_ROW_GAP;
    let row_top = LANG_PICKER_LIST_PAD_Y
        + idx as f32 * stride
        + dividers_above as f32 * (LANG_PICKER_DIVIDER_HEIGHT + LANG_PICKER_ROW_GAP);
    let row_bottom = row_top + LANG_PICKER_ROW_HEIGHT;
    let current_offset_y: f32 = scroll.offset().y.into();
    let visible_top = (-current_offset_y).max(0.0);
    let visible_bottom = visible_top + viewport_h;
    if row_top < visible_top {
        let next_top = if idx == 0 { 0.0 } else { row_top - LANG_PICKER_LIST_PAD_Y }.max(0.0);
        scroll.set_offset(point(px(0.), px(-next_top)));
    } else if row_bottom > visible_bottom {
        let next_top = (row_bottom + LANG_PICKER_LIST_PAD_Y - viewport_h).max(0.0);
        scroll.set_offset(point(px(0.), px(-next_top)));
    }
}

/// Renders the floating monochrome Language Picker Dropdown popover anchored beneath the Title Bar
/// or Mission Control trigger button.
pub fn render_language_picker_popover(
    wb: &VersyxDeskWorkbench,
    anchor_x: f32,
    top_offset_px: f32,
    client_w: f32,
    max_h: f32,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> AnyElement {
    let pop_w = 312.0f32.min(client_w - 16.0);
    let left = clamp_popover_left(anchor_x, pop_w, client_w, true);
    let resolved = wb.resolved_language;
    let active_pref = wb.language_pref;
    let allow_preview = i18n::is_dev_locale_preview_enabled();
    let allow_pseudo = i18n::is_pseudo_locale_allowed();
    let options = language_picker_options(allow_preview, allow_pseudo);
    let sel = wb
        .popover_selected_idx
        .min(options.len().saturating_sub(1));
    let list_max_h = (max_h - 92.0).clamp(140.0, LANG_PICKER_LIST_MAX_HEIGHT);

    let title = i18n::t(resolved, MsgKey::LangPickerTitle).into_owned();
    let live_hint = i18n::t(resolved, MsgKey::LangPickerLiveReloadHint).into_owned();
    let preview_hint = if i18n::should_show_dev_locale_preview_hint(allow_preview) {
        Some(i18n::t(resolved, MsgKey::LangPickerPreviewHint).into_owned())
    } else {
        None
    };

    let mut rows: Vec<AnyElement> = Vec::with_capacity(options.len() + 2);
    for (idx, opt) in options.into_iter().enumerate() {
        // Place crisp hairline dividers between System Default, explicit locales, and QA Pseudo.
        if idx == 1 || matches!(opt, LanguagePreference::Pseudo) {
            rows.push(
                div()
                    .w_full()
                    .h(px(1.))
                    .my(px(4.))
                    .bg(theme::chrome_divider())
                    .into_any_element(),
            );
        }

        let is_active = opt == active_pref;
        let is_selected = idx == sel;
        let (label, row_font_locale, badge_text) = match opt {
            LanguagePreference::System => (
                format_system_default_label(wb.os_detected_locale, resolved),
                resolved.locale,
                None,
            ),
            LanguagePreference::Locale(loc) => (
                format_language_picker_label(loc, resolved.locale),
                loc,
                Some(loc.bcp47().to_string()),
            ),
            LanguagePreference::Pseudo => (
                i18n::t(resolved, MsgKey::LangPickerPseudoLabel).into_owned(),
                resolved.locale,
                Some(i18n::t(resolved, MsgKey::LangPickerPseudoBadge).into_owned()),
            ),
        };
        let is_pseudo_row = matches!(opt, LanguagePreference::Pseudo);

        rows.push(
            div()
                .id(SharedString::from(format!("lang-opt-{}", opt.as_tag())))
                .w_full()
                .px(px(8.))
                .py(px(6.))
                .rounded(px(theme::RADIUS_SM))
                .bg(if is_selected {
                    theme::chrome_selection_bg()
                } else if is_active {
                    rgba(0xffffff0a).into()
                } else {
                    rgba(0x00000000).into()
                })
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .cursor_pointer()
                .hover(|s| s.bg(theme::chrome_hover_bg()))
                .active(|s| s.bg(theme::chrome_pressed_bg()))
                .on_mouse_move(cx.listener(move |this, _, _, cx| {
                    if this.popover_selected_idx != idx {
                        this.popover_selected_idx = idx;
                        cx.notify();
                    }
                }))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.set_language_preference(opt, window, cx);
                }))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .w_full()
                                .truncate()
                                .font(theme::ui_font_for_locale(row_font_locale))
                                .text_size(px(12.))
                                .font_weight(if is_active {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .text_color(if is_active || is_selected {
                                    theme::chrome_text_selected()
                                } else {
                                    theme::chrome_text_primary()
                                })
                                .child(label),
                        ),
                )
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .when_some(badge_text, |trail, code| {
                            trail.child(
                                div()
                                    .px(px(5.))
                                    .py(px(1.))
                                    .rounded(px(theme::RADIUS_XS))
                                    .bg(if is_pseudo_row {
                                        theme::chrome_status_warning_bg()
                                    } else {
                                        theme::bg_pill()
                                    })
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(10.))
                                    .text_color(if is_pseudo_row {
                                        theme::chrome_status_warning()
                                    } else {
                                        theme::chrome_text_secondary()
                                    })
                                    .child(code),
                            )
                        })
                        .when(is_active, |trail| {
                            trail.child(
                                Icon::new(IconName::Check)
                                    .size(px(12.))
                                    .text_color(theme::chrome_status_positive()),
                            )
                        }),
                )
                .into_any_element(),
        );
    }

    div()
        .id("popover-language-picker")
        .occlude()
        .absolute()
        .top(px(top_offset_px))
        .left(px(left))
        .w(px(pop_w))
        .max_w_full()
        .max_h(px(max_h))
        .min_h(px(0.))
        .rounded(px(theme::RADIUS_LG))
        .bg(theme::chrome_title_bg())
        .border_1()
        .border_color(theme::chrome_divider())
        .shadow_lg()
        .flex()
        .flex_col()
        .overflow_hidden()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
        .on_scroll(|_, _, cx| cx.stop_propagation())
        // Header
        .child(
            div()
                .flex_none()
                .w_full()
                .px(px(10.))
                .py(px(8.))
                .border_b_1()
                .border_color(theme::chrome_divider())
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(7.))
                        .child(
                            Icon::new(IconName::Globe)
                                .size(px(14.))
                                .text_color(theme::chrome_text_secondary()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::chrome_text_primary())
                                .child(title),
                        ),
                )
                .child(
                    div()
                        .flex_none()
                        .px(px(6.))
                        .py(px(1.5))
                        .rounded(px(theme::RADIUS_XS))
                        .bg(if resolved.pseudo {
                            theme::chrome_status_warning_bg()
                        } else {
                            theme::bg_pill()
                        })
                        .font_family(theme::MONO_FONT)
                        .text_size(px(10.))
                        .text_color(if resolved.pseudo {
                            theme::chrome_status_warning()
                        } else {
                            theme::chrome_text_secondary()
                        })
                        .child(language_badge_code(resolved)),
                ),
        )
        // Scrollable options list (strict GPUI/Taffy flex_col + overflow_hidden wrapper!)
        .child(
            div()
                .relative()
                .flex_1()
                .min_h(px(0.))
                .max_h(px(list_max_h))
                .w_full()
                .flex()
                .flex_col()
                .overflow_hidden()
                .child(
                    div()
                        .id("language-picker-scroll")
                        .size_full()
                        .overflow_y_scroll()
                        .track_scroll(&wb.language_picker_scroll)
                        .child(
                            div()
                                .w_full()
                                .p(px(6.))
                                .flex()
                                .flex_col()
                                .gap(px(2.))
                                .children(rows),
                        ),
                )
                .vertical_scrollbar(&wb.language_picker_scroll),
        )
        // Footer
        .child(
            div()
                .flex_none()
                .w_full()
                .px(px(10.))
                .py(px(7.))
                .border_t_1()
                .border_color(theme::chrome_divider())
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .w_full()
                        .truncate()
                        .text_size(px(11.))
                        .text_color(theme::chrome_text_disabled())
                        .child(live_hint),
                )
                .when_some(preview_hint, |col, hint| {
                    col.child(
                        div()
                            .w_full()
                            .truncate()
                            .font_family(theme::MONO_FONT)
                            .text_size(px(10.))
                            .text_color(theme::chrome_status_warning())
                            .child(hint),
                    )
                }),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_picker_options_respect_production_preview_and_pseudo_gates() {
        let mut expected_prod = vec![LanguagePreference::System];
        expected_prod.extend(Locale::ALL.into_iter().map(LanguagePreference::Locale));
        let prod = language_picker_options(false, false);
        assert_eq!(prod, expected_prod);
        assert_eq!(prod.len(), 1 + Locale::ALL.len());

        let mut expected_dev_pseudo = expected_prod;
        expected_dev_pseudo.push(LanguagePreference::Pseudo);
        let dev_pseudo = language_picker_options(false, true);
        assert_eq!(dev_pseudo, expected_dev_pseudo);

        let preview_all = language_picker_options(true, true);
        assert_eq!(preview_all.len(), 1 + Locale::ALL.len() + 1);
        assert_eq!(preview_all[0], LanguagePreference::System);
        assert_eq!(preview_all[1], LanguagePreference::Locale(Locale::En));
        assert_eq!(*preview_all.last().unwrap(), LanguagePreference::Pseudo);
    }

    #[test]
    fn preference_display_labels_format_native_and_localized_names_cleanly() {
        let en = ResolvedLanguage::ENGLISH;
        assert_eq!(
            preference_display_label(LanguagePreference::Locale(Locale::De), Locale::En, en),
            "Deutsch (German)"
        );
        assert_eq!(
            preference_display_label(LanguagePreference::Locale(Locale::En), Locale::En, en),
            "English"
        );
        assert_eq!(
            preference_display_label(LanguagePreference::System, Locale::De, en),
            "System Default (German)"
        );
        assert_eq!(
            preference_display_label(
                LanguagePreference::Locale(Locale::De),
                Locale::En,
                ResolvedLanguage::new(Locale::Fr)
            ),
            "Deutsch (Allemand)"
        );
        assert_eq!(
            preference_display_label(
                LanguagePreference::Locale(Locale::Fr),
                Locale::En,
                ResolvedLanguage::new(Locale::Ru)
            ),
            "Français (Французский)"
        );
        assert_eq!(
            preference_display_label(
                LanguagePreference::Locale(Locale::Pl),
                Locale::En,
                ResolvedLanguage::new(Locale::Uk)
            ),
            "Polski (Польська)"
        );
        assert_eq!(
            preference_display_label(
                LanguagePreference::Locale(Locale::It),
                Locale::En,
                ResolvedLanguage::new(Locale::Es)
            ),
            "Italiano"
        );
        // East Asian (CJK) 12x12 picker matrix formatting & self-label bracket omission.
        assert_eq!(
            preference_display_label(LanguagePreference::Locale(Locale::Ja), Locale::En, en),
            "日本語 (Japanese)"
        );
        assert_eq!(
            preference_display_label(LanguagePreference::Locale(Locale::ZhCn), Locale::En, en),
            "简体中文 (Standard Chinese)"
        );
        assert_eq!(
            preference_display_label(LanguagePreference::Locale(Locale::Ko), Locale::En, en),
            "한국어 (Korean)"
        );
        assert_eq!(
            preference_display_label(
                LanguagePreference::Locale(Locale::De),
                Locale::En,
                ResolvedLanguage::new(Locale::Ja)
            ),
            "Deutsch (ドイツ語)"
        );
        assert_eq!(
            preference_display_label(
                LanguagePreference::Locale(Locale::De),
                Locale::En,
                ResolvedLanguage::new(Locale::ZhCn)
            ),
            "Deutsch (德语)"
        );
        assert_eq!(
            preference_display_label(
                LanguagePreference::Locale(Locale::De),
                Locale::En,
                ResolvedLanguage::new(Locale::Ko)
            ),
            "Deutsch (독일어)"
        );
        assert_eq!(
            preference_display_label(
                LanguagePreference::Locale(Locale::Ja),
                Locale::En,
                ResolvedLanguage::new(Locale::Ja)
            ),
            "日本語"
        );
        assert_eq!(
            preference_display_label(
                LanguagePreference::Locale(Locale::ZhCn),
                Locale::En,
                ResolvedLanguage::new(Locale::ZhCn)
            ),
            "简体中文"
        );
        assert_eq!(
            preference_display_label(
                LanguagePreference::Locale(Locale::Ko),
                Locale::En,
                ResolvedLanguage::new(Locale::Ko)
            ),
            "한국어"
        );
    }

    #[test]
    fn scroll_language_picker_into_view_tracks_downward_and_upward_navigation() {
        let scroll = ScrollHandle::new();
        // Selecting the last item in a 14-row list scrolls downward past the 360 px viewport.
        scroll_language_picker_into_view(&scroll, 13, 14, true);
        let offset_bottom: f32 = scroll.offset().y.into();
        assert!(
            offset_bottom < 0.0,
            "expected negative scroll offset for row 13, got {offset_bottom}"
        );

        // Wrapping back to row 0 resets scroll offset cleanly to top.
        scroll_language_picker_into_view(&scroll, 0, 14, true);
        let offset_top: f32 = scroll.offset().y.into();
        assert_eq!(offset_top, 0.0);
    }
}
