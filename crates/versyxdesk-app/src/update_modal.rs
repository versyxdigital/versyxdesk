use crate::assets::VersyxIcon;
use crate::markdown::{self, MarkdownVariant};
use crate::state::{UpdateUiState, VersyxDeskWorkbench};
use crate::theme;
use gpui::{
    AnyElement, App, Context, FontWeight, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px, relative, rgba,
};
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::{ElementExt as _, Icon, IconName};
use versyxdesk_core::i18n::{
    Locale, MsgKey, ResolvedLanguage, format_date_short, format_decimal, format_integer, t, t_fmt,
};
use versyxdesk_core::updater::{
    DEFAULT_RELEASES_PAGE_URL, DownloadProgress, DownloadStage, InstallEligibility, SemVer,
    StagedUpdate, UpdateReleaseInfo,
};

/// Dedicated markdown scope ID so release notes scroll handles never collide with AI chat runs.
const UPDATE_NOTES_MD_SCOPE: usize = 0x5658_5550;

pub fn render_update_modal(
    wb: &VersyxDeskWorkbench,
    window: &mut Window,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> Option<AnyElement> {
    if !wb.update_modal_open {
        return None;
    }

    let lang = wb.resolved_language;
    let current_ver = versyxdesk_core::core_version();
    let max_modal_h = (f32::from(window.viewport_size().height) - 48.0).clamp(240.0, 620.0);
    let is_installing = matches!(wb.update_state, UpdateUiState::Installing { .. });
    let header_title = t(
        lang,
        match &wb.update_state {
            UpdateUiState::Idle | UpdateUiState::Checking => MsgKey::ModalUpdateTitleChecking,
            UpdateUiState::UpToDate { .. } => MsgKey::ModalUpdateTitleUpToDate,
            UpdateUiState::Available { .. } => MsgKey::ModalUpdateTitleAvailable,
            UpdateUiState::Downloading { .. } => MsgKey::ModalUpdateTitleDownloading,
            UpdateUiState::ReadyToInstall { .. } => MsgKey::ModalUpdateTitleReady,
            UpdateUiState::Installing { .. } => MsgKey::ModalUpdateTitleInstalling,
            UpdateUiState::Error { .. } => MsgKey::ModalUpdateTitleError,
        },
    )
    .into_owned();

    let (body_el, footer_el) = match &wb.update_state {
        UpdateUiState::Idle | UpdateUiState::Checking => render_checking_content(lang, cx),
        UpdateUiState::UpToDate { latest_version } => {
            render_up_to_date_content(lang, current_ver, latest_version.as_deref(), cx)
        }
        UpdateUiState::Available { release } => {
            render_available_content(wb, current_ver, release, cx)
        }
        UpdateUiState::Downloading {
            release,
            progress,
            save_only,
        } => render_downloading_content(lang, release, *progress, *save_only, cx),
        UpdateUiState::ReadyToInstall { release, staged } => {
            render_ready_content(wb, release, staged, cx)
        }
        UpdateUiState::Installing { release } => render_installing_content(lang, release),
        UpdateUiState::Error { message, release } => {
            render_error_content(lang, message, release.as_ref(), cx)
        }
    };

    Some(
        div()
            .id("update-modal-root")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .p_6()
            // Separate backdrop sibling behind the occluded card so outside clicks close the
            // modal while left-mouse drags inside release notes bubble to `TextSelectionLayer`.
            .child(
                div()
                    .id("update-modal-backdrop")
                    .occlude()
                    .absolute()
                    .inset_0()
                    .bg(rgba(0x000000cc))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            this.close_update_modal(window, cx);
                            cx.stop_propagation();
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|this, _, window, cx| {
                            this.close_update_modal(window, cx);
                            cx.stop_propagation();
                        }),
                    ),
            )
            .child(
                div()
                    .id("update-modal-card")
                    .relative()
                    .occlude()
                    .track_focus(&wb.update_modal_focus)
                    .w(px(520.))
                    .max_w_full()
                    .max_h(px(max_modal_h))
                    .rounded(px(theme::RADIUS_MD))
                    .bg(theme::bg_modal())
                    .border_1()
                    .border_color(theme::border_hairline())
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    // Header
                    .child(
                        div()
                            .flex_none()
                            .px(px(18.))
                            .py(px(14.))
                            .border_b_1()
                            .border_color(theme::border_hairline())
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_3()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .flex_none()
                                            .size(px(32.))
                                            .rounded(px(theme::RADIUS_SM))
                                            .bg(theme::bg_app())
                                            .border_1()
                                            .border_color(theme::border_hairline())
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(theme::render_versyx_mark(20.)),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .min_w_0()
                                            .child(
                                                div()
                                                    .w_full()
                                                    .truncate()
                                                    .text_size(px(theme::TEXT_LG))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(theme::text_white())
                                                    .child(header_title),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .truncate()
                                                    .font_family(theme::MONO_FONT)
                                                    .text_size(px(theme::TEXT_XS))
                                                    .text_color(theme::text_muted())
                                                    .child(format!("v{current_ver}")),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .id("um-close")
                                    .flex_none()
                                    .p(px(5.))
                                    .rounded(px(theme::RADIUS_SM))
                                    .when(!is_installing, |btn| {
                                        btn.cursor_pointer()
                                            .hover(|s| s.bg(theme::bg_hover()))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.close_update_modal(window, cx);
                                            }))
                                    })
                                    .when(is_installing, |btn| btn.cursor_default())
                                    .child(
                                        Icon::new(IconName::Close)
                                            .size(px(15.))
                                            .text_color(if is_installing {
                                                theme::text_dim()
                                            } else {
                                                theme::text_muted()
                                            }),
                                    ),
                            ),
                    )
                    // Body
                    .child(body_el)
                    // Footer
                    .child(footer_el),
            )
            .into_any_element(),
    )
}

fn render_checking_content(
    lang: ResolvedLanguage,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> (AnyElement, AnyElement) {
    let body = div()
        .w_full()
        .px(px(20.))
        .py(px(36.))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(10.))
        .child(
            Icon::new(IconName::LoaderCircle)
                .size(px(22.))
                .text_color(theme::text_primary()),
        )
        .child(
            div()
                .text_size(px(theme::TEXT_SM))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme::text_primary())
                .child(t(lang, MsgKey::ModalUpdateCheckingGithub).into_owned()),
        )
        .child(
            div()
                .font_family(theme::MONO_FONT)
                .text_size(px(theme::TEXT_XS))
                .text_color(theme::text_dim())
                .child("versyxdigital/versyxdesk"),
        )
        .into_any_element();

    let footer = modal_footer()
        .justify_end()
        .child(ghost_button(
            "um-checking-close",
            t(lang, MsgKey::CommonClose).into_owned(),
            cx.listener(|this, _, window, cx| {
                this.close_update_modal(window, cx);
            }),
        ))
        .into_any_element();

    (body, footer)
}

fn render_up_to_date_content(
    lang: ResolvedLanguage,
    current_ver: &str,
    latest_version: Option<&str>,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> (AnyElement, AnyElement) {
    let publishing_note = latest_version.and_then(|lv| {
        let cur = SemVer::parse(current_ver)?;
        let lat = SemVer::parse(lv)?;
        (lat > cur).then(|| {
            t_fmt(
                lang,
                MsgKey::ModalUpdatePublishingNote,
                &[("version", lv)],
            )
        })
    });

    let body = div()
        .w_full()
        .px(px(20.))
        .py(px(28.))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(10.))
        .child(
            div()
                .size(px(38.))
                .rounded_full()
                .bg(theme::signal_live_bg())
                .border_1()
                .border_color(theme::signal_live_border())
                .flex()
                .items_center()
                .justify_center()
                .child(
                    Icon::new(IconName::CircleCheck)
                        .size(px(20.))
                        .text_color(theme::signal_live()),
                ),
        )
        .child(
            div()
                .text_size(px(theme::TEXT_BASE))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme::text_white())
                .child(t(lang, MsgKey::ModalUpdateUpToDateHeading).into_owned()),
        )
        .child(
            div()
                .text_size(px(theme::TEXT_XS))
                .text_color(theme::text_muted())
                .child(t_fmt(
                    lang,
                    MsgKey::ModalUpdateUpToDateDetail,
                    &[("version", current_ver)],
                )),
        )
        .when_some(publishing_note, |col, note| {
            col.child(
                div()
                    .mt(px(4.))
                    .w_full()
                    .px(px(10.))
                    .py(px(8.))
                    .rounded(px(theme::RADIUS_SM))
                    .bg(theme::bg_elevated())
                    .border_1()
                    .border_color(theme::border_subtle())
                    .text_size(px(theme::TEXT_XS))
                    .text_color(theme::text_secondary())
                    .child(note),
            )
        })
        .into_any_element();

    let footer = modal_footer()
        .justify_between()
        .child(ghost_button(
            "um-uptodate-releases",
            t(lang, MsgKey::ModalUpdateGithubReleasesLink).into_owned(),
            cx.listener(|_this, _, _, cx| {
                open_safe_url(DEFAULT_RELEASES_PAGE_URL, cx);
            }),
        ))
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(6.))
                .child(
                    div()
                        .id("um-check-again")
                        .h(px(30.))
                        .px(px(10.))
                        .rounded(px(theme::RADIUS_SM))
                        .bg(theme::bg_pill())
                        .border_1()
                        .border_color(theme::border_hairline())
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .whitespace_nowrap()
                        .text_size(px(theme::TEXT_XS))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::text_primary())
                        .cursor_pointer()
                        .hover(|s| {
                            s.bg(theme::bg_pill_hover())
                                .border_color(theme::border_strong())
                                .text_color(theme::text_white())
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.check_for_updates(true, cx);
                        }))
                        .child(
                            Icon::new(VersyxIcon::RefreshCw)
                                .size(px(12.5))
                                .text_color(theme::text_secondary()),
                        )
                        .child(t(lang, MsgKey::ModalUpdateCheckAgain).into_owned()),
                )
                .child(ghost_button(
                    "um-uptodate-close",
                    t(lang, MsgKey::CommonClose).into_owned(),
                    cx.listener(|this, _, window, cx| {
                        this.close_update_modal(window, cx);
                    }),
                )),
        )
        .into_any_element();

    (body, footer)
}

fn render_available_content(
    wb: &VersyxDeskWorkbench,
    current_ver: &str,
    release: &UpdateReleaseInfo,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> (AnyElement, AnyElement) {
    let lang = wb.resolved_language;
    let eligibility_known = wb.install_eligibility.is_some();
    let can_install_in_place = wb
        .install_eligibility
        .as_ref()
        .is_some_and(InstallEligibility::is_supported);
    let release_date = format_release_date_for_locale(release.published_at.as_deref(), lang);
    let size_label =
        (release.asset_size > 0).then(|| format_bytes_for_locale(release.asset_size, lang));
    let meta_parts: Vec<String> = release_date.into_iter().chain(size_label).collect();
    let meta_text = meta_parts.join(" · ");

    let show_release_title = {
        let name = release.name.trim();
        !name.is_empty()
            && !name.eq_ignore_ascii_case(&release.tag_name)
            && !name.eq_ignore_ascii_case(&release.version)
            && !name.eq_ignore_ascii_case(&format!("v{}", release.version))
    };

    let active_work_warning = wb.active_work_warning_summary();
    let eligibility_notice = wb
        .install_eligibility
        .as_ref()
        .and_then(|e| render_eligibility_notice(lang, e));
    let github_url = release.html_url.clone();
    let skip_label = t_fmt(
        lang,
        MsgKey::ModalUpdateSkipVersion,
        &[("version", release.version.as_str())],
    );

    let notes_content = if release.body.trim().is_empty() {
        div()
            .text_size(px(theme::TEXT_XS))
            .text_color(theme::text_dim())
            .child(t(lang, MsgKey::ModalUpdateNoReleaseNotes).into_owned())
            .into_any_element()
    } else {
        div()
            .w_full()
            .min_w_0()
            .child(markdown::render_markdown(
                UPDATE_NOTES_MD_SCOPE,
                &release.body,
                MarkdownVariant::Compact,
            ))
            .contain_text_selection("update-notes")
            .into_any_element()
    };

    let body = div()
        .flex_1()
        .min_h(px(0.))
        .w_full()
        .p(px(18.))
        .flex()
        .flex_col()
        .gap(px(12.))
        .overflow_hidden()
        // Version transition row
        .child(
            div()
                .flex_none()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .font_family(theme::MONO_FONT)
                                .text_size(px(theme::TEXT_XS))
                                .text_color(theme::text_muted())
                                .child(format!("v{current_ver}")),
                        )
                        .child(
                            div()
                                .text_size(px(theme::TEXT_XS))
                                .text_color(theme::text_dim())
                                .child("→"),
                        )
                        .child(
                            div()
                                .px(px(7.))
                                .py(px(2.))
                                .rounded(px(theme::RADIUS_XS))
                                .bg(theme::signal_live_bg())
                                .border_1()
                                .border_color(theme::signal_live_border())
                                .font_family(theme::MONO_FONT)
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::signal_live_text())
                                .child(format!("v{}", release.version)),
                        ),
                )
                .when(!meta_text.is_empty(), |row| {
                    row.child(
                        div()
                            .flex_none()
                            .font_family(theme::MONO_FONT)
                            .text_size(px(theme::TEXT_XS))
                            .text_color(theme::text_dim())
                            .child(meta_text),
                    )
                }),
        )
        .when(show_release_title, |col| {
            col.child(
                div()
                    .flex_none()
                    .w_full()
                    .truncate()
                    .text_size(px(theme::TEXT_SM))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme::text_primary())
                    .child(release.name.clone()),
            )
        })
        // Scrollable GitHub Markdown release notes box
        // CRITICAL GPUI/Taffy invariant: `.flex().flex_col().overflow_hidden()` around `.overflow_y_scrollbar()`.
        .child(
            div()
                .flex_1()
                .min_h(px(0.))
                .w_full()
                .rounded(px(theme::RADIUS_SM))
                .bg(theme::bg_input())
                .border_1()
                .border_color(theme::border_subtle())
                .flex()
                .flex_col()
                .overflow_hidden()
                .child(
                    div()
                        .id("update-notes-scroll")
                        .size_full()
                        .overflow_y_scrollbar()
                        .child(div().w_full().p(px(12.)).child(notes_content)),
                ),
        )
        // Contextual notices
        .when(can_install_in_place, |col| {
            col.when_some(active_work_warning, |c, summary| {
                c.child(amber_notice(t_fmt(
                    lang,
                    MsgKey::ModalUpdateAvailableActiveWork,
                    &[("summary", summary.as_str())],
                )))
            })
        })
        .when_some(eligibility_notice, |col, notice| col.child(notice))
        .into_any_element();

    let cta_label = t(
        lang,
        if !eligibility_known {
            MsgKey::ModalUpdateCheckingPermissions
        } else if can_install_in_place {
            MsgKey::ModalUpdateDownloadAndUpdate
        } else {
            MsgKey::ModalUpdateDownloadSaveExe
        },
    )
    .into_owned();

    let footer = modal_footer()
        .justify_between()
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(4.))
                .child(ghost_button(
                    "um-skip",
                    skip_label,
                    cx.listener(|this, _, window, cx| {
                        this.skip_available_update(window, cx);
                    }),
                ))
                .child(ghost_button(
                    "um-view-github",
                    t(lang, MsgKey::ModalUpdateViewOnGithub).into_owned(),
                    cx.listener(move |_this, _, _, cx| {
                        open_safe_url(&github_url, cx);
                    }),
                )),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(6.))
                .child(ghost_button(
                    "um-not-now",
                    t(lang, MsgKey::ModalUpdateNotNow).into_owned(),
                    cx.listener(|this, _, window, cx| {
                        this.close_update_modal(window, cx);
                    }),
                ))
                .child(
                    div()
                        .id("um-download-cta")
                        .h(px(30.))
                        .px(px(12.))
                        .rounded(px(theme::RADIUS_SM))
                        .bg(if eligibility_known {
                            theme::btn_primary_bg()
                        } else {
                            theme::bg_pill()
                        })
                        .border_1()
                        .border_color(if eligibility_known {
                            theme::btn_primary_border()
                        } else {
                            theme::border_subtle()
                        })
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(6.))
                        .whitespace_nowrap()
                        .text_size(px(theme::TEXT_XS))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if eligibility_known {
                            theme::text_white()
                        } else {
                            theme::text_dim()
                        })
                        .when(eligibility_known, |btn| {
                            btn.cursor_pointer()
                                .hover(|s| {
                                    s.bg(theme::btn_primary_hover())
                                        .border_color(theme::btn_primary_border_hover())
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.start_update_download(!can_install_in_place, cx);
                                }))
                        })
                        .when(!eligibility_known, |btn| btn.cursor_default())
                        .child(if eligibility_known {
                            Icon::new(VersyxIcon::Download)
                                .size(px(13.))
                                .text_color(theme::text_white())
                        } else {
                            Icon::new(IconName::LoaderCircle)
                                .size(px(13.))
                                .text_color(theme::text_dim())
                        })
                        .child(cta_label),
                ),
        )
        .into_any_element();

    (body, footer)
}

fn render_downloading_content(
    lang: ResolvedLanguage,
    release: &UpdateReleaseInfo,
    progress: DownloadProgress,
    save_only: bool,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> (AnyElement, AnyElement) {
    let stage_label = match progress.stage {
        DownloadStage::DownloadingBinary if save_only => {
            t(lang, MsgKey::ModalUpdateStageDownloadingSaveOnly).into_owned()
        }
        stage => stage.localized_label(lang).into_owned(),
    };

    let ratio = match progress.stage {
        DownloadStage::VerifyingChecksum | DownloadStage::ReadyToInstall => 1.0_f32,
        DownloadStage::FetchingChecksums => 0.06_f32,
        DownloadStage::DownloadingBinary => match progress.total_bytes {
            Some(total) if total > 0 => {
                (progress.downloaded_bytes as f64 / total as f64).clamp(0.0, 1.0) as f32
            }
            _ => 0.25_f32,
        },
    };

    let bytes_label = match progress.total_bytes {
        Some(total) if total > 0 => {
            let pct = ((progress.downloaded_bytes as f64 / total as f64) * 100.0).clamp(0.0, 100.0);
            let dl = format_bytes_for_locale(progress.downloaded_bytes, lang);
            let tot = format_bytes_for_locale(total, lang);
            let pct_str = format_integer(lang.locale, pct.round() as u64);
            t_fmt(
                lang,
                MsgKey::ModalUpdateProgressRatio,
                &[
                    ("downloaded", dl.as_str()),
                    ("total", tot.as_str()),
                    ("percent", pct_str.as_str()),
                ],
            )
        }
        _ if progress.downloaded_bytes > 0 => {
            let dl = format_bytes_for_locale(progress.downloaded_bytes, lang);
            t_fmt(
                lang,
                MsgKey::ModalUpdateProgressDownloaded,
                &[("downloaded", dl.as_str())],
            )
        }
        _ => t(lang, MsgKey::ModalUpdateProgressPreparing).into_owned(),
    };

    let body = div()
        .w_full()
        .p(px(20.))
        .flex()
        .flex_col()
        .gap(px(14.))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .min_w_0()
                        .child(
                            Icon::new(IconName::LoaderCircle)
                                .size(px(15.))
                                .text_color(theme::text_primary())
                                .flex_none(),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(px(theme::TEXT_SM))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::text_primary())
                                .child(stage_label),
                        ),
                )
                .child(
                    div()
                        .flex_none()
                        .px(px(6.))
                        .py(px(1.))
                        .rounded(px(theme::RADIUS_XS))
                        .bg(theme::bg_pill())
                        .border_1()
                        .border_color(theme::border_hairline())
                        .font_family(theme::MONO_FONT)
                        .text_size(px(theme::TEXT_2XS))
                        .text_color(theme::text_secondary())
                        .child(format!("v{}", release.version)),
                ),
        )
        // Monochrome progress bar (`bg_input()` track + `accent_solid()` fill)
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(7.))
                .child(
                    div()
                        .w_full()
                        .h(px(6.))
                        .rounded_full()
                        .bg(theme::bg_input())
                        .border_1()
                        .border_color(theme::border_subtle())
                        .overflow_hidden()
                        .child(
                            div()
                                .h_full()
                                .w(relative(ratio))
                                .rounded_full()
                                .bg(theme::accent_solid()),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .font_family(theme::MONO_FONT)
                        .text_size(px(theme::TEXT_XS))
                        .text_color(theme::text_muted())
                        .child(div().min_w_0().truncate().child(release.asset_name.clone()))
                        .child(div().flex_none().child(bytes_label)),
                ),
        )
        .child(
            div()
                .text_size(px(theme::TEXT_XS))
                .text_color(theme::text_dim())
                .child(
                    t(
                        lang,
                        if save_only {
                            MsgKey::ModalUpdateVerifySaveOnlyHint
                        } else {
                            MsgKey::ModalUpdateVerifyInPlaceHint
                        },
                    )
                    .into_owned(),
                ),
        )
        .into_any_element();

    let footer = modal_footer()
        .justify_end()
        .child(ghost_button(
            "um-cancel-download",
            t(lang, MsgKey::CommonCancel).into_owned(),
            cx.listener(|this, _, _, cx| {
                this.cancel_update_download(cx);
            }),
        ))
        .into_any_element();

    (body, footer)
}

fn render_ready_content(
    wb: &VersyxDeskWorkbench,
    release: &UpdateReleaseInfo,
    staged: &StagedUpdate,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> (AnyElement, AnyElement) {
    let lang = wb.resolved_language;
    let can_install_in_place = wb
        .install_eligibility
        .as_ref()
        .is_some_and(InstallEligibility::is_supported);
    let active_work_warning = wb.active_work_warning_summary();
    let eligibility_notice = wb
        .install_eligibility
        .as_ref()
        .and_then(|e| render_eligibility_notice(lang, e));
    let short_hash = short_sha256_preview(&staged.sha256_hex);

    let body = div()
        .w_full()
        .p(px(20.))
        .flex()
        .flex_col()
        .gap(px(12.))
        .child(
            div()
                .px(px(12.))
                .py(px(11.))
                .rounded(px(theme::RADIUS_SM))
                .bg(theme::signal_live_bg())
                .border_1()
                .border_color(theme::signal_live_border())
                .flex()
                .items_start()
                .gap(px(10.))
                .child(
                    Icon::new(IconName::CircleCheck)
                        .size(px(18.))
                        .text_color(theme::signal_live())
                        .flex_none(),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(
                            div()
                                .text_size(px(theme::TEXT_SM))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::signal_live_text())
                                .child(t(lang, MsgKey::ModalUpdateChecksumVerified).into_owned()),
                        )
                        .child(
                            div()
                                .w_full()
                                .truncate()
                                .font_family(theme::MONO_FONT)
                                .text_size(px(theme::TEXT_XS))
                                .text_color(theme::text_secondary())
                                .child(format!(
                                    "v{} · {} · {}",
                                    release.version,
                                    format_bytes_for_locale(staged.size_bytes, lang),
                                    short_hash
                                )),
                        ),
                ),
        )
        .when(can_install_in_place, |col| {
            col.child(
                div()
                    .text_size(px(theme::TEXT_XS))
                    .text_color(theme::text_muted())
                    .child(t_fmt(
                        lang,
                        MsgKey::ModalUpdateReadyStagedDesc,
                        &[("asset", release.asset_name.as_str())],
                    )),
            )
        })
        .when(can_install_in_place, |col| {
            col.when_some(active_work_warning, |c, summary| {
                c.child(amber_notice(t_fmt(
                    lang,
                    MsgKey::ModalUpdateReadyActiveWork,
                    &[("summary", summary.as_str())],
                )))
            })
        })
        .when_some(eligibility_notice, |col, notice| col.child(notice))
        .into_any_element();

    let footer = if can_install_in_place {
        modal_footer()
            .justify_end()
            .child(ghost_button(
                "um-ready-later",
                t(lang, MsgKey::ModalUpdateLater).into_owned(),
                cx.listener(|this, _, window, cx| {
                    this.close_update_modal(window, cx);
                }),
            ))
            .child(primary_button(
                "um-install-restart",
                t(lang, MsgKey::ModalUpdateInstallRestartNow).into_owned(),
                cx.listener(|this, _, window, cx| {
                    this.install_staged_update_and_restart(window, cx);
                }),
            ))
            .into_any_element()
    } else {
        modal_footer()
            .justify_end()
            .child(ghost_button(
                "um-ready-close",
                t(lang, MsgKey::CommonClose).into_owned(),
                cx.listener(|this, _, window, cx| {
                    this.close_update_modal(window, cx);
                }),
            ))
            .child(primary_button(
                "um-save-verified-exe",
                t(lang, MsgKey::ModalUpdateSaveVerifiedExe).into_owned(),
                cx.listener(|this, _, _, cx| {
                    this.save_verified_update_as(cx);
                }),
            ))
            .into_any_element()
    };

    (body, footer)
}

fn render_installing_content(
    lang: ResolvedLanguage,
    release: &UpdateReleaseInfo,
) -> (AnyElement, AnyElement) {
    let body = div()
        .w_full()
        .px(px(20.))
        .py(px(36.))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(10.))
        .child(
            Icon::new(IconName::LoaderCircle)
                .size(px(24.))
                .text_color(theme::text_primary()),
        )
        .child(
            div()
                .text_size(px(theme::TEXT_SM))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme::text_white())
                .child(t(lang, MsgKey::ModalUpdateReplacingRestarting).into_owned()),
        )
        .child(
            div()
                .font_family(theme::MONO_FONT)
                .text_size(px(theme::TEXT_XS))
                .text_color(theme::text_dim())
                .child(t_fmt(
                    lang,
                    MsgKey::ModalUpdateApplyingVersion,
                    &[("version", release.version.as_str())],
                )),
        )
        .into_any_element();

    let footer = modal_footer()
        .justify_end()
        .child(
            div()
                .h(px(30.))
                .px(px(12.))
                .rounded(px(theme::RADIUS_SM))
                .bg(theme::bg_pill())
                .border_1()
                .border_color(theme::border_subtle())
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(theme::TEXT_XS))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme::text_dim())
                .cursor_default()
                .child(t(lang, MsgKey::ModalUpdateInstallingEllipsis).into_owned()),
        )
        .into_any_element();

    (body, footer)
}

fn render_error_content(
    lang: ResolvedLanguage,
    message: &str,
    release: Option<&UpdateReleaseInfo>,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> (AnyElement, AnyElement) {
    let releases_url = release
        .map(|r| r.html_url.clone())
        .unwrap_or_else(|| DEFAULT_RELEASES_PAGE_URL.to_string());

    let body = div()
        .w_full()
        .p(px(20.))
        .flex()
        .flex_col()
        .gap(px(12.))
        .child(
            div()
                .px(px(12.))
                .py(px(10.))
                .rounded(px(theme::RADIUS_SM))
                .bg(theme::rose_bg())
                .border_1()
                .border_color(theme::rose_border())
                .flex()
                .items_start()
                .gap(px(8.))
                .child(
                    Icon::new(IconName::TriangleAlert)
                        .size(px(15.))
                        .text_color(theme::rose_400())
                        .flex_none(),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(theme::TEXT_XS))
                        .text_color(theme::rose_200())
                        .child(message.to_string()),
                ),
        )
        .child(
            div()
                .text_size(px(theme::TEXT_XS))
                .text_color(theme::text_muted())
                .child(t(lang, MsgKey::ModalUpdateErrorHint).into_owned()),
        )
        .into_any_element();

    let footer = modal_footer()
        .justify_between()
        .child(ghost_button(
            "um-err-releases",
            t(lang, MsgKey::ModalUpdateGithubReleasesLink).into_owned(),
            cx.listener(move |_this, _, _, cx| {
                open_safe_url(&releases_url, cx);
            }),
        ))
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(6.))
                .child(ghost_button(
                    "um-err-close",
                    t(lang, MsgKey::CommonClose).into_owned(),
                    cx.listener(|this, _, window, cx| {
                        this.close_update_modal(window, cx);
                    }),
                ))
                .child(primary_button(
                    "um-err-retry",
                    t(lang, MsgKey::CommonRetry).into_owned(),
                    cx.listener(|this, _, _, cx| {
                        this.retry_from_update_error(cx);
                    }),
                )),
        )
        .into_any_element();

    (body, footer)
}

fn render_eligibility_notice(
    lang: ResolvedLanguage,
    eligibility: &InstallEligibility,
) -> Option<AnyElement> {
    match eligibility {
        InstallEligibility::Supported { .. } => None,
        InstallEligibility::CargoCheckout { .. } => Some(
            div()
                .flex_none()
                .px(px(10.))
                .py(px(8.))
                .rounded(px(theme::RADIUS_SM))
                .bg(theme::bg_elevated())
                .border_1()
                .border_color(theme::border_hairline())
                .flex()
                .items_start()
                .gap(px(8.))
                .child(
                    Icon::new(IconName::Info)
                        .size(px(14.))
                        .text_color(theme::text_secondary())
                        .flex_none(),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(theme::TEXT_XS))
                        .text_color(theme::text_secondary())
                        .child(t(lang, MsgKey::ModalUpdateEligibilityCargoCheckout).into_owned()),
                )
                .into_any_element(),
        ),
        InstallEligibility::ReadOnlyDirectory { exe_path } => {
            let folder = exe_path
                .parent()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| exe_path.display().to_string());
            Some(amber_notice(t_fmt(
                lang,
                MsgKey::ModalUpdateEligibilityReadOnlyDir,
                &[("folder", folder.as_str())],
            )))
        }
        InstallEligibility::UnsupportedPlatform => Some(
            div()
                .flex_none()
                .px(px(10.))
                .py(px(8.))
                .rounded(px(theme::RADIUS_SM))
                .bg(theme::bg_elevated())
                .border_1()
                .border_color(theme::border_hairline())
                .flex()
                .items_start()
                .gap(px(8.))
                .child(
                    Icon::new(IconName::Info)
                        .size(px(14.))
                        .text_color(theme::text_secondary())
                        .flex_none(),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(theme::TEXT_XS))
                        .text_color(theme::text_secondary())
                        .child(
                            t(lang, MsgKey::ModalUpdateEligibilityUnsupportedPlatform).into_owned(),
                        ),
                )
                .into_any_element(),
        ),
    }
}

fn amber_notice(text: String) -> AnyElement {
    div()
        .flex_none()
        .px(px(10.))
        .py(px(8.))
        .rounded(px(theme::RADIUS_SM))
        .bg(theme::amber_bg())
        .border_1()
        .border_color(theme::amber_border())
        .flex()
        .items_start()
        .gap(px(8.))
        .child(
            Icon::new(IconName::TriangleAlert)
                .size(px(14.))
                .text_color(theme::amber_400())
                .flex_none(),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(theme::TEXT_XS))
                .text_color(theme::amber_200())
                .child(text),
        )
        .into_any_element()
}

fn modal_footer() -> gpui::Div {
    div()
        .flex_none()
        .px(px(18.))
        .py(px(12.))
        .border_t_1()
        .border_color(theme::border_hairline())
        .bg(theme::bg_composer())
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(8.))
}

fn ghost_button(
    id: &'static str,
    label: impl Into<gpui::SharedString>,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .h(px(30.))
        .px(px(9.))
        .rounded(px(theme::RADIUS_SM))
        .flex()
        .items_center()
        .justify_center()
        .whitespace_nowrap()
        .text_size(px(theme::TEXT_XS))
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme::text_secondary())
        .cursor_pointer()
        .hover(|s| s.bg(theme::bg_hover()).text_color(theme::text_white()))
        .on_click(on_click)
        .child(label.into())
}

fn primary_button(
    id: &'static str,
    label: impl Into<gpui::SharedString>,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .h(px(30.))
        .px(px(12.))
        .rounded(px(theme::RADIUS_SM))
        .bg(theme::btn_primary_bg())
        .border_1()
        .border_color(theme::btn_primary_border())
        .flex()
        .items_center()
        .justify_center()
        .whitespace_nowrap()
        .text_size(px(theme::TEXT_XS))
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme::text_white())
        .cursor_pointer()
        .hover(|s| {
            s.bg(theme::btn_primary_hover())
                .border_color(theme::btn_primary_border_hover())
        })
        .on_click(on_click)
        .child(label.into())
}

fn open_safe_url(raw: &str, cx: &mut App) {
    if let Some(safe_url) = markdown::sanitize_external_url(raw) {
        cx.open_url(&safe_url);
    } else {
        tracing::warn!(url = %raw.trim(), "Blocked unsafe external update URL");
    }
}

fn format_bytes_for_locale(bytes: u64, lang: ResolvedLanguage) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    if bytes as f64 >= MB {
        format!("{} MB", format_decimal(lang.locale, bytes as f64 / MB, 1))
    } else if bytes as f64 >= KB {
        format!("{} KB", format_decimal(lang.locale, bytes as f64 / KB, 1))
    } else {
        format!("{} B", format_integer(lang.locale, bytes))
    }
}

#[cfg(test)]
fn format_bytes(bytes: u64) -> String {
    format_bytes_for_locale(bytes, ResolvedLanguage::ENGLISH)
}

fn format_release_date_for_locale(
    published_at: Option<&str>,
    lang: ResolvedLanguage,
) -> Option<String> {
    let raw = published_at?.trim();
    if raw.is_empty() {
        return None;
    }
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(raw) {
        if lang.locale == Locale::En {
            return Some(dt.format("%b %d, %Y").to_string());
        }
        return Some(format_date_short(lang.locale, dt.date_naive()));
    }
    let date_prefix = raw.split('T').next().unwrap_or(raw).trim();
    (!date_prefix.is_empty()).then(|| date_prefix.to_string())
}

#[cfg(test)]
fn format_release_date(published_at: Option<&str>) -> Option<String> {
    format_release_date_for_locale(published_at, ResolvedLanguage::ENGLISH)
}

fn short_sha256_preview(hex: &str) -> String {
    let trimmed = hex.trim();
    if trimmed.len() >= 16 && trimmed.is_ascii() {
        format!("{}…{}", &trimmed[..8], &trimmed[trimmed.len() - 8..])
    } else {
        trimmed.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_bytes_human_readable() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(1536), "1.5 KB");
        assert_eq!(format_bytes(18 * 1024 * 1024 + 512 * 1024), "18.5 MB");
    }

    #[test]
    fn format_release_date_parses_rfc3339_and_fallbacks() {
        assert_eq!(
            format_release_date(Some("2026-04-12T18:30:00Z")).as_deref(),
            Some("Apr 12, 2026")
        );
        assert_eq!(
            format_release_date(Some("2026-04-12")).as_deref(),
            Some("2026-04-12")
        );
        assert_eq!(format_release_date(Some("   ")), None);
        assert_eq!(format_release_date(None), None);
    }

    #[test]
    fn format_bytes_and_release_date_respect_locale() {
        let de = ResolvedLanguage::new(Locale::De);
        let ja = ResolvedLanguage::new(Locale::Ja);
        assert_eq!(format_bytes_for_locale(1536, de), "1,5 KB");
        assert_eq!(
            format_release_date_for_locale(Some("2026-04-12T18:30:00Z"), de).as_deref(),
            Some("12.04.2026")
        );
        assert_eq!(
            format_release_date_for_locale(Some("2026-04-12T18:30:00Z"), ja).as_deref(),
            Some("2026/04/12")
        );
    }

    #[test]
    fn short_sha256_preview_truncates_64_hex_digest() {
        let digest = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        assert_eq!(short_sha256_preview(digest), "01234567…89abcdef");
        assert_eq!(short_sha256_preview("abcd"), "abcd");
    }
}
