use crate::assets::VersyxIcon;
use crate::state::{VaultModalTab, VersyxDeskWorkbench};
use crate::theme;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, Window, WindowControlArea,
    div, prelude::FluentBuilder as _, px, rgba,
};
use gpui_component::checkbox::Checkbox;
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::{Disableable as _, Icon, IconName};
use versyxdesk_core::i18n::{MsgKey, ResolvedLanguage, format_integer, t, t_fmt, t_plural};
use versyxdesk_core::store::backup::BackupImportMode;
use versyxdesk_core::types::{VaultLockMode, WindowsHelloAvailability};

const AUTO_LOCK_PRESET_MINUTES: [Option<u32>; 5] = [None, Some(5), Some(15), Some(30), Some(60)];

fn localized_hello_availability(
    avail: WindowsHelloAvailability,
    lang: ResolvedLanguage,
) -> String {
    t(
        lang,
        match avail {
            WindowsHelloAvailability::Available => MsgKey::ModalVaultHelloAvail,
            WindowsHelloAvailability::DeviceNotPresent => MsgKey::ModalVaultHelloNoDevice,
            WindowsHelloAvailability::NotConfiguredForUser => MsgKey::ModalVaultHelloNotConfigured,
            WindowsHelloAvailability::DisabledByPolicy => MsgKey::ModalVaultHelloDisabledPolicy,
            WindowsHelloAvailability::DeviceBusy => MsgKey::ModalVaultHelloBusy,
            WindowsHelloAvailability::Unsupported => MsgKey::ModalVaultHelloUnsupported,
        },
    )
    .into_owned()
}

/// Full-window `.occlude()` startup / manual lock screen rendered whenever `CONFIG_STORE` is locked.
/// Keeps custom Windows 11 titlebar drag & caption controls live while hiding all hosts, sessions,
/// and sidebar surfaces until the user authenticates via Windows Hello or Master Passphrase.
pub fn render_vault_lock_screen(
    wb: &VersyxDeskWorkbench,
    window: &mut Window,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> AnyElement {
    let lang = wb.resolved_language;
    let status = &wb.vault_status;
    let is_maximized = window.is_maximized();
    let show_hello = status.mode == VaultLockMode::WindowsHello
        || (status.mode == VaultLockMode::Passphrase && status.allow_windows_hello_unlock);
    let show_passphrase = status.mode == VaultLockMode::Passphrase;
    let busy = wb.vault_unlock_busy;

    let subtitle = t(
        lang,
        match status.mode {
            VaultLockMode::WindowsHello => MsgKey::ModalVaultSubtitleHello,
            VaultLockMode::Passphrase if status.allow_windows_hello_unlock => {
                MsgKey::ModalVaultSubtitlePassphraseOrHello
            }
            VaultLockMode::Passphrase => MsgKey::ModalVaultSubtitlePassphrase,
            VaultLockMode::DpapiOnly => MsgKey::ModalVaultSubtitleUnlocking,
        },
    )
    .into_owned();

    div()
        .id("vault-lock-screen")
        .occlude()
        .size_full()
        .flex()
        .flex_col()
        .bg(theme::bg_app())
        .font(theme::ui_font_for_locale(wb.resolved_language.locale))
        .text_color(theme::text_primary())
        // Minimal locked titlebar with OS drag & Min/Max/Close caption controls
        .child(
            div()
                .flex_none()
                .h(px(40.))
                .w_full()
                .bg(theme::bg_topbar())
                .border_b_1()
                .border_color(theme::border_hairline())
                .flex()
                .items_center()
                .child(
                    div()
                        .pl(px(14.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(theme::render_versyx_mark(18.))
                        .child(
                            div()
                                .text_size(px(theme::TEXT_SM))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::text_white())
                                .child("VersyxDesk"),
                        )
                        .child(
                            div()
                                .px(px(6.))
                                .py(px(1.5))
                                .rounded(px(theme::RADIUS_XS))
                                .bg(theme::amber_bg_dark())
                                .border_1()
                                .border_color(theme::amber_border())
                                .font_family(theme::MONO_FONT)
                                .text_size(px(theme::TEXT_2XS))
                                .text_color(theme::amber_200())
                                .child(t(lang, MsgKey::ModalVaultBadgeLocked).into_owned()),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .h_full()
                        .window_control_area(WindowControlArea::Drag),
                )
                .child(locked_caption_btn(
                    "vault-win-min",
                    IconName::WindowMinimize,
                    WindowControlArea::Min,
                    false,
                ))
                .child(locked_caption_btn(
                    "vault-win-max",
                    if is_maximized {
                        IconName::WindowRestore
                    } else {
                        IconName::WindowMaximize
                    },
                    WindowControlArea::Max,
                    false,
                ))
                .child(locked_caption_btn(
                    "vault-win-close",
                    IconName::WindowClose,
                    WindowControlArea::Close,
                    true,
                )),
        )
        // Centered Lock Card
        .child(
            div()
                .flex_1()
                .min_h(px(0.))
                .w_full()
                .flex()
                .items_center()
                .justify_center()
                .p(px(24.))
                .child(
                    div()
                        .w(px(430.))
                        .max_w_full()
                        .p(px(24.))
                        .rounded(px(theme::RADIUS_MD))
                        .bg(theme::bg_card())
                        .border_1()
                        .border_color(theme::border_hairline())
                        .shadow_lg()
                        .flex()
                        .flex_col()
                        .gap(px(16.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(12.))
                                .child(
                                    div()
                                        .size(px(40.))
                                        .flex_none()
                                        .rounded(px(theme::RADIUS_SM))
                                        .bg(theme::bg_app())
                                        .border_1()
                                        .border_color(theme::border_hairline())
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(
                                            Icon::new(VersyxIcon::Lock)
                                                .size(px(18.))
                                                .text_color(theme::text_white()),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .gap(px(2.))
                                        .child(
                                            div()
                                                .text_size(px(theme::TEXT_LG))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(theme::text_white())
                                                .child(t(lang, MsgKey::ModalVaultLockTitle).into_owned()),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(theme::TEXT_XS))
                                                .text_color(theme::text_muted())
                                                .child(subtitle),
                                        ),
                                ),
                        )
                        // Windows Hello primary unlock button
                        .when(show_hello, |card| {
                            card.child(
                                div()
                                    .id("vault-unlock-hello-btn")
                                    .w_full()
                                    .h(px(36.))
                                    .rounded(px(theme::RADIUS_SM))
                                    .bg(theme::bg_pill())
                                    .border_1()
                                    .border_color(theme::border_strong())
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .gap(px(8.))
                                    .when(!busy, |d| {
                                        d.cursor_pointer()
                                            .hover(|s| s.bg(theme::bg_pill_hover()))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.trigger_vault_unlock_hello(window, cx);
                                            }))
                                    })
                                    .when(busy, |d| d.opacity(0.6))
                                    .child(
                                        Icon::new(VersyxIcon::ShieldCheck)
                                            .size(px(15.))
                                            .text_color(theme::text_white()),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(theme::TEXT_SM))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(theme::text_white())
                                            .child(
                                                t(
                                                    lang,
                                                    if busy {
                                                        MsgKey::ModalVaultHelloVerifying
                                                    } else {
                                                        MsgKey::ModalVaultHelloUnlock
                                                    },
                                                )
                                                .into_owned(),
                                            ),
                                    ),
                            )
                        })
                        .when(show_hello && show_passphrase, |card| {
                            card.child(
                                div()
                                    .w_full()
                                    .flex()
                                    .items_center()
                                    .gap(px(10.))
                                    .child(div().flex_1().h(px(1.)).bg(theme::border_subtle()))
                                    .child(
                                        div()
                                            .font_family(theme::MONO_FONT)
                                            .text_size(px(theme::TEXT_2XS))
                                            .text_color(theme::text_dim())
                                            .child(
                                                t(lang, MsgKey::ModalVaultOrPassphrase)
                                                    .into_owned(),
                                            ),
                                    )
                                    .child(div().flex_1().h(px(1.)).bg(theme::border_subtle())),
                            )
                        })
                        // Master Passphrase unlock field + button
                        .when(show_passphrase, |card| {
                            card.child(
                                div()
                                    .w_full()
                                    .flex()
                                    .flex_col()
                                    .gap(px(10.))
                                    .child(theme::styled_secret_input(
                                        &wb.vault_unlock_passphrase_input,
                                    ))
                                    .child(
                                        div()
                                            .id("vault-unlock-pass-btn")
                                            .w_full()
                                            .h(px(34.))
                                            .rounded(px(theme::RADIUS_SM))
                                            .bg(if show_hello {
                                                theme::bg_app()
                                            } else {
                                                theme::bg_pill()
                                            })
                                            .border_1()
                                            .border_color(if show_hello {
                                                theme::border_hairline()
                                            } else {
                                                theme::border_strong()
                                            })
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .when(!busy, |d| {
                                                d.cursor_pointer()
                                                    .hover(|s| s.bg(theme::bg_pill_hover()))
                                                    .on_click(cx.listener(|this, _, window, cx| {
                                                        this.trigger_vault_unlock_passphrase(
                                                            window, cx,
                                                        );
                                                    }))
                                            })
                                            .when(busy, |d| d.opacity(0.6))
                                            .child(
                                                div()
                                                    .text_size(px(theme::TEXT_SM))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(theme::text_white())
                                                    .child(
                                                        t(
                                                            lang,
                                                            if busy {
                                                                MsgKey::ModalVaultUnlocking
                                                            } else {
                                                                MsgKey::ModalVaultUnlockPassphrase
                                                            },
                                                        )
                                                        .into_owned(),
                                                    ),
                                            ),
                                    ),
                            )
                        })
                        .when_some(wb.vault_unlock_error.as_ref(), |card, err| {
                            card.child(
                                div()
                                    .w_full()
                                    .px(px(10.))
                                    .py(px(8.))
                                    .rounded(px(theme::RADIUS_SM))
                                    .bg(rgba(0x1f0c10ff))
                                    .border_1()
                                    .border_color(theme::rose_border())
                                    .text_size(px(theme::TEXT_XS))
                                    .text_color(theme::rose_200())
                                    .child(err.clone()),
                            )
                        })
                        .child(
                            div()
                                .pt(px(8.))
                                .border_t_1()
                                .border_color(theme::border_subtle())
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .justify_between()
                                .gap(px(6.))
                                .text_size(px(theme::TEXT_2XS))
                                .font_family(theme::MONO_FONT)
                                .text_color(theme::text_dim())
                                .child(t(lang, MsgKey::ModalVaultLocalApiLocked).into_owned())
                                .child(if status.mode == VaultLockMode::Passphrase {
                                    "ARGON2ID · XCHACHA20"
                                } else {
                                    "WINDOWS DPAPI"
                                }),
                        ),
                ),
        )
        .into_any_element()
}

fn locked_caption_btn(
    id: &'static str,
    icon: IconName,
    area: WindowControlArea,
    is_close: bool,
) -> impl IntoElement {
    div()
        .id(id)
        .w(px(if is_close { 46. } else { 42. }))
        .h_full()
        .flex()
        .items_center()
        .justify_center()
        .text_color(theme::text_muted())
        .hover(move |s| {
            if is_close {
                s.bg(rgba(0xc42b1cff)).text_color(theme::text_white())
            } else {
                s.bg(theme::bg_hover()).text_color(theme::text_white())
            }
        })
        .window_control_area(area)
        .child(Icon::new(icon).size(px(13.)))
}

/// Slide-over `Security & Vault` drawer (560 px wide, matching `help_drawer.rs` architecture).
pub fn render_vault_modal(
    wb: &VersyxDeskWorkbench,
    _window: &mut Window,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> Option<AnyElement> {
    if !wb.vault_modal_open {
        return None;
    }

    let lang = wb.resolved_language;
    let active_tab = wb.vault_modal_tab;
    let tabs: [(VaultModalTab, String); 2] = [
        (
            VaultModalTab::VaultLock,
            t(lang, MsgKey::ModalVaultTabLock).into_owned(),
        ),
        (
            VaultModalTab::BackupRestore,
            t(lang, MsgKey::ModalVaultTabBackup).into_owned(),
        ),
    ];

    let tab_body = match active_tab {
        VaultModalTab::VaultLock => render_vault_lock_tab(wb, cx),
        VaultModalTab::BackupRestore => render_backup_restore_tab(wb, cx),
    };

    Some(
        div()
            .id("vault-drawer-backdrop")
            .occlude()
            .cursor_default()
            .absolute()
            .inset_0()
            .bg(rgba(0x000000aa))
            .flex()
            .justify_end()
            .p(px(12.))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    this.close_vault_modal(window, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    this.close_vault_modal(window, cx);
                }),
            )
            .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .id("vault-drawer-card")
                    .occlude()
                    .w(px(560.))
                    .max_w_full()
                    .h_full()
                    .rounded(px(theme::RADIUS_MD))
                    .bg(theme::bg_modal())
                    .border_1()
                    .border_color(theme::border_hairline())
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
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
                                            .size(px(30.))
                                            .flex_none()
                                            .rounded(px(theme::RADIUS_SM))
                                            .bg(theme::bg_app())
                                            .border_1()
                                            .border_color(theme::border_hairline())
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(
                                                Icon::new(VersyxIcon::ShieldCheck)
                                                    .size(px(16.))
                                                    .text_color(theme::text_white()),
                                            ),
                                    )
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
                                                    .text_size(px(theme::TEXT_BASE))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(theme::text_white())
                                                    .child(
                                                        t(lang, MsgKey::ModalVaultDrawerTitle)
                                                            .into_owned(),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .truncate()
                                                    .text_size(px(theme::TEXT_XS))
                                                    .text_color(theme::text_muted())
                                                    .child(
                                                        t(lang, MsgKey::ModalVaultDrawerSubtitle)
                                                            .into_owned(),
                                                    ),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .id("vault-drawer-close")
                                    .flex_none()
                                    .p(px(5.))
                                    .rounded(px(theme::RADIUS_SM))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(theme::bg_hover()))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.close_vault_modal(window, cx);
                                    }))
                                    .child(
                                        Icon::new(IconName::Close)
                                            .size(px(15.))
                                            .text_color(theme::text_muted()),
                                    ),
                            ),
                    )
                    // Tabs bar
                    .child(
                        div()
                            .flex_none()
                            .px(px(18.))
                            .bg(theme::bg_tabbar())
                            .border_b_1()
                            .border_color(theme::border_hairline())
                            .flex()
                            .items_center()
                            .gap(px(16.))
                            .children(tabs.into_iter().map(|(tab, label)| {
                                let selected = tab == active_tab;
                                div()
                                    .id(match tab {
                                        VaultModalTab::VaultLock => "vault-tab-lock",
                                        VaultModalTab::BackupRestore => "vault-tab-backup",
                                    })
                                    .py(px(10.))
                                    .border_b_2()
                                    .border_color(if selected {
                                        theme::text_white()
                                    } else {
                                        rgba(0x00000000).into()
                                    })
                                    .cursor_pointer()
                                    .text_size(px(theme::TEXT_SM))
                                    .font_weight(if selected {
                                        FontWeight::MEDIUM
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(if selected {
                                        theme::text_white()
                                    } else {
                                        theme::text_muted()
                                    })
                                    .hover(|s| s.text_color(theme::text_white()))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.vault_modal_tab = tab;
                                        cx.notify();
                                    }))
                                    .child(label)
                            })),
                    )
                    // Scrollable tab content (Flex wrapper prevents Taffy Block collapse!)
                    .child(
                        div()
                            .flex_1()
                            .min_h(px(0.))
                            .w_full()
                            .flex()
                            .flex_col()
                            .overflow_hidden()
                            .child(
                                div()
                                    .id("vault-drawer-scroll")
                                    .size_full()
                                    .overflow_y_scrollbar()
                                    .child(
                                        div()
                                            .w_full()
                                            .p(px(18.))
                                            .flex()
                                            .flex_col()
                                            .gap(px(16.))
                                            .child(tab_body),
                                    ),
                            ),
                    ),
            )
            .into_any_element(),
    )
}

fn render_vault_lock_tab(
    wb: &VersyxDeskWorkbench,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> AnyElement {
    let lang = wb.resolved_language;
    let status = &wb.vault_status;
    let draft_mode = wb.vault_draft_mode;
    let hello_avail = wb.vault_hello_availability;
    let hello_ready = hello_avail
        .map(WindowsHelloAvailability::is_available)
        .unwrap_or(false);
    let busy = wb.vault_save_busy;

    let active_mode_label = t(
        lang,
        match status.mode {
            VaultLockMode::DpapiOnly => MsgKey::ModalVaultModeDpapiActive,
            VaultLockMode::WindowsHello => MsgKey::ModalVaultModeHelloActive,
            VaultLockMode::Passphrase => MsgKey::ModalVaultModePassphraseActive,
        },
    )
    .into_owned();
    let selected_badge = t(lang, MsgKey::ModalVaultBadgeSelected).into_owned();

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(14.))
        // Live Encryption Status Card
        .child(
            div()
                .w_full()
                .p(px(14.))
                .rounded(px(theme::RADIUS_SM))
                .bg(theme::bg_card())
                .border_1()
                .border_color(theme::border_hairline())
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .flex_none()
                                        .size(px(7.))
                                        .rounded_full()
                                        .bg(theme::signal_live()),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(theme::TEXT_SM))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(theme::text_white())
                                        .child(active_mode_label),
                                ),
                        )
                        .when(status.mode != VaultLockMode::DpapiOnly, |row| {
                            row.child(
                                div()
                                    .id("vault-lock-now-btn")
                                    .flex_none()
                                    .px(px(10.))
                                    .py(px(4.))
                                    .rounded(px(theme::RADIUS_SM))
                                    .bg(theme::bg_app())
                                    .border_1()
                                    .border_color(theme::border_hairline())
                                    .cursor_pointer()
                                    .hover(|s| s.bg(theme::bg_hover()))
                                    .flex()
                                    .items_center()
                                    .gap(px(5.))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.lock_vault_now(window, cx);
                                    }))
                                    .child(
                                        Icon::new(VersyxIcon::Lock)
                                            .size(px(12.))
                                            .text_color(theme::text_secondary()),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(theme::TEXT_XS))
                                            .text_color(theme::text_primary())
                                            .child(t(lang, MsgKey::ModalVaultLockNow).into_owned()),
                                    ),
                            )
                        }),
                )
                .child(
                    div()
                        .text_size(px(theme::TEXT_XS))
                        .text_color(theme::text_muted())
                        .child(t_fmt(
                            lang,
                            MsgKey::ModalVaultEncryptionDesc,
                            &[("file", "config.json")],
                        )),
                )
                .when(!status.unseal_warnings.is_empty(), |card| {
                    card.child(
                        div()
                            .mt(px(4.))
                            .p(px(10.))
                            .rounded(px(theme::RADIUS_SM))
                            .bg(theme::amber_bg_dark())
                            .border_1()
                            .border_color(theme::amber_border())
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(
                                div()
                                    .text_size(px(theme::TEXT_XS))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme::amber_200())
                                    .child(
                                        t(lang, MsgKey::ModalVaultUnsealWarningsHeading)
                                            .into_owned(),
                                    ),
                            )
                            .children(status.unseal_warnings.iter().map(|w| {
                                div()
                                    .text_size(px(theme::TEXT_XS))
                                    .text_color(theme::text_secondary())
                                    .child(format!("• {w}"))
                            })),
                    )
                }),
        )
        // Lock Mode Selector
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .font_family(theme::MONO_FONT)
                        .text_size(px(theme::TEXT_2XS))
                        .text_color(theme::text_dim())
                        .child(t(lang, MsgKey::ModalVaultSectionLockMode).into_owned()),
                )
                .child(render_mode_option(
                    "vault-mode-dpapi",
                    t(lang, MsgKey::ModalVaultOptDpapiTitle).into_owned(),
                    t(lang, MsgKey::ModalVaultOptDpapiDesc).into_owned(),
                    selected_badge.clone(),
                    draft_mode == VaultLockMode::DpapiOnly,
                    true,
                    None,
                    cx.listener(|this, _, _, cx| {
                        this.vault_draft_mode = VaultLockMode::DpapiOnly;
                        this.vault_config_error = None;
                        cx.notify();
                    }),
                ))
                .child(render_mode_option(
                    "vault-mode-hello",
                    t(lang, MsgKey::ModalVaultOptHelloTitle).into_owned(),
                    t(lang, MsgKey::ModalVaultOptHelloDesc).into_owned(),
                    selected_badge.clone(),
                    draft_mode == VaultLockMode::WindowsHello,
                    hello_ready || status.mode == VaultLockMode::WindowsHello,
                    hello_avail.map(|a| localized_hello_availability(a, lang)),
                    cx.listener(|this, _, _, cx| {
                        this.vault_draft_mode = VaultLockMode::WindowsHello;
                        this.vault_config_error = None;
                        cx.notify();
                    }),
                ))
                .child(render_mode_option(
                    "vault-mode-passphrase",
                    t(lang, MsgKey::ModalVaultOptPassphraseTitle).into_owned(),
                    t(lang, MsgKey::ModalVaultOptPassphraseDesc).into_owned(),
                    selected_badge,
                    draft_mode == VaultLockMode::Passphrase,
                    true,
                    None,
                    cx.listener(|this, _, _, cx| {
                        this.vault_draft_mode = VaultLockMode::Passphrase;
                        this.vault_config_error = None;
                        cx.notify();
                    }),
                )),
        )
        // Passphrase inputs when Passphrase mode is selected
        .when(draft_mode == VaultLockMode::Passphrase, |col| {
            let rotating = status.mode == VaultLockMode::Passphrase;
            col.child(
                div()
                    .w_full()
                    .p(px(14.))
                    .rounded(px(theme::RADIUS_SM))
                    .bg(theme::bg_card())
                    .border_1()
                    .border_color(theme::border_hairline())
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(
                        div()
                            .text_size(px(theme::TEXT_XS))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::text_primary())
                            .child(
                                t(
                                    lang,
                                    if rotating {
                                        MsgKey::ModalVaultChangePassphrase
                                    } else {
                                        MsgKey::ModalVaultCreatePassphrase
                                    },
                                )
                                .into_owned(),
                            ),
                    )
                    .child(theme::styled_secret_input(&wb.vault_new_passphrase_input))
                    .child(theme::styled_secret_input(
                        &wb.vault_confirm_passphrase_input,
                    ))
                    .child(
                        Checkbox::new("vault-hello-quick-unlock")
                            .checked(wb.vault_draft_hello_quick_unlock)
                            .disabled(!hello_ready && !wb.vault_draft_hello_quick_unlock)
                            .label(t(lang, MsgKey::ModalVaultAllowHelloQuickUnlock).into_owned())
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                this.vault_draft_hello_quick_unlock = *checked;
                                cx.notify();
                            })),
                    ),
            )
        })
        // Auto-lock & Disconnect-on-Lock controls (for WindowsHello & Passphrase modes)
        .when(draft_mode != VaultLockMode::DpapiOnly, |col| {
            col.child(
                div()
                    .w_full()
                    .p(px(14.))
                    .rounded(px(theme::RADIUS_SM))
                    .bg(theme::bg_card())
                    .border_1()
                    .border_color(theme::border_hairline())
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(
                        div()
                            .text_size(px(theme::TEXT_XS))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::text_primary())
                            .child(t(lang, MsgKey::ModalVaultAutoLockHeading).into_owned()),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(6.))
                            .children(AUTO_LOCK_PRESET_MINUTES.into_iter().enumerate().map(
                                |(idx, mins)| {
                                    let active = wb.vault_draft_auto_lock_minutes == mins;
                                    let label = match mins {
                                        None => t(lang, MsgKey::CommonOff).into_owned(),
                                        Some(m) => {
                                            let ms = format_integer(lang.locale, m as u64);
                                            t_fmt(
                                                lang,
                                                MsgKey::ModalVaultAutoLockMinutes,
                                                &[("minutes", ms.as_str())],
                                            )
                                        }
                                    };
                                    div()
                                        .id(("vault-autolock", idx))
                                        .px(px(10.))
                                        .py(px(5.))
                                        .rounded(px(theme::RADIUS_SM))
                                        .bg(if active {
                                            theme::bg_tab_active()
                                        } else {
                                            theme::bg_app()
                                        })
                                        .border_1()
                                        .border_color(if active {
                                            theme::border_strong()
                                        } else {
                                            theme::border_hairline()
                                        })
                                        .cursor_pointer()
                                        .hover(|s| s.bg(theme::bg_hover()))
                                        .text_size(px(theme::TEXT_XS))
                                        .text_color(if active {
                                            theme::text_white()
                                        } else {
                                            theme::text_secondary()
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.vault_draft_auto_lock_minutes = mins;
                                            cx.notify();
                                        }))
                                        .child(label)
                                },
                            )),
                    )
                    .child(
                        Checkbox::new("vault-disconnect-on-lock")
                            .checked(wb.vault_draft_disconnect_on_lock)
                            .label(t(lang, MsgKey::ModalVaultDisconnectOnLock).into_owned())
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                this.vault_draft_disconnect_on_lock = *checked;
                                cx.notify();
                            })),
                    ),
            )
        })
        .when_some(wb.vault_config_error.as_ref(), |col, err| {
            col.child(
                div()
                    .w_full()
                    .px(px(10.))
                    .py(px(8.))
                    .rounded(px(theme::RADIUS_SM))
                    .bg(rgba(0x1f0c10ff))
                    .border_1()
                    .border_color(theme::rose_border())
                    .text_size(px(theme::TEXT_XS))
                    .text_color(theme::rose_200())
                    .child(err.clone()),
            )
        })
        // Save button
        .child(
            div()
                .flex()
                .items_center()
                .justify_end()
                .gap(px(8.))
                .child(
                    div()
                        .id("vault-save-settings-btn")
                        .px(px(14.))
                        .py(px(8.))
                        .rounded(px(theme::RADIUS_SM))
                        .bg(theme::bg_pill())
                        .border_1()
                        .border_color(theme::border_strong())
                        .when(!busy, |d| {
                            d.cursor_pointer()
                                .hover(|s| s.bg(theme::bg_pill_hover()))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.save_vault_settings(window, cx);
                                }))
                        })
                        .when(busy, |d| d.opacity(0.6))
                        .text_size(px(theme::TEXT_SM))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::text_white())
                        .child(
                            t(
                                lang,
                                if busy {
                                    MsgKey::ModalVaultSaving
                                } else {
                                    MsgKey::ModalVaultSaveSettings
                                },
                            )
                            .into_owned(),
                        ),
                ),
        )
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_mode_option(
    id: &'static str,
    title: String,
    desc: String,
    selected_badge: String,
    selected: bool,
    enabled: bool,
    status_hint: Option<String>,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .w_full()
        .p(px(12.))
        .rounded(px(theme::RADIUS_SM))
        .bg(if selected {
            theme::bg_tab_active()
        } else {
            theme::bg_card()
        })
        .border_1()
        .border_color(if selected {
            theme::border_strong()
        } else {
            theme::border_hairline()
        })
        .when(enabled, |d| {
            d.cursor_pointer()
                .hover(|s| s.bg(theme::bg_card_hover()))
                .on_click(on_click)
        })
        .when(!enabled, |d| d.opacity(0.55))
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(theme::TEXT_SM))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if selected {
                            theme::text_white()
                        } else {
                            theme::text_primary()
                        })
                        .child(title),
                )
                .when(selected, |row| {
                    row.child(
                        div()
                            .flex_none()
                            .px(px(6.))
                            .py(px(1.))
                            .rounded(px(theme::RADIUS_XS))
                            .bg(theme::bg_app())
                            .border_1()
                            .border_color(theme::border_strong())
                            .font_family(theme::MONO_FONT)
                            .text_size(px(theme::TEXT_2XS))
                            .text_color(theme::text_white())
                            .child(selected_badge),
                    )
                }),
        )
        .child(
            div()
                .text_size(px(theme::TEXT_XS))
                .text_color(theme::text_muted())
                .child(desc),
        )
        .when_some(status_hint, |d, hint| {
            d.child(
                div()
                    .font_family(theme::MONO_FONT)
                    .text_size(px(theme::TEXT_2XS))
                    .text_color(if enabled {
                        theme::signal_live_text()
                    } else {
                        theme::amber_200()
                    })
                    .child(hint),
            )
        })
}

fn render_backup_restore_tab(
    wb: &VersyxDeskWorkbench,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> AnyElement {
    let lang = wb.resolved_language;
    let export_busy = wb.backup_export_busy;
    let import_busy = wb.backup_import_busy;
    let selected_file_label = wb
        .backup_import_path
        .as_ref()
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| t(lang, MsgKey::ModalVaultBackupNoFile).into_owned());

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(16.))
        // ==================== CARD 1: EXPORT ENCRYPTED .VXDBACKUP ====================
        .child(
            div()
                .w_full()
                .p(px(14.))
                .rounded(px(theme::RADIUS_SM))
                .bg(theme::bg_card())
                .border_1()
                .border_color(theme::border_hairline())
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .text_size(px(theme::TEXT_SM))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::text_white())
                                .child(t(lang, MsgKey::ModalVaultExportTitle).into_owned()),
                        )
                        .child(
                            div()
                                .text_size(px(theme::TEXT_XS))
                                .text_color(theme::text_muted())
                                .child(t(lang, MsgKey::ModalVaultExportDesc).into_owned()),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(
                            Checkbox::new("backup-exp-host-secrets")
                                .checked(wb.backup_export_include_host_secrets)
                                .label(t(lang, MsgKey::ModalVaultExportIncHosts).into_owned())
                                .on_click(cx.listener(|this, v: &bool, _, cx| {
                                    this.backup_export_include_host_secrets = *v;
                                    cx.notify();
                                })),
                        )
                        .child(
                            Checkbox::new("backup-exp-ai-providers")
                                .checked(wb.backup_export_include_ai_providers)
                                .label(t(lang, MsgKey::ModalVaultExportIncProviders).into_owned())
                                .on_click(cx.listener(|this, v: &bool, _, cx| {
                                    this.backup_export_include_ai_providers = *v;
                                    cx.notify();
                                })),
                        )
                        .child(
                            Checkbox::new("backup-exp-playbooks")
                                .checked(wb.backup_export_include_playbooks)
                                .label(t(lang, MsgKey::ModalVaultExportIncPlaybooks).into_owned())
                                .on_click(cx.listener(|this, v: &bool, _, cx| {
                                    this.backup_export_include_playbooks = *v;
                                    cx.notify();
                                })),
                        )
                        .child(
                            Checkbox::new("backup-exp-prefs")
                                .checked(wb.backup_export_include_preferences)
                                .label(t(lang, MsgKey::ModalVaultExportIncPrefs).into_owned())
                                .on_click(cx.listener(|this, v: &bool, _, cx| {
                                    this.backup_export_include_preferences = *v;
                                    cx.notify();
                                })),
                        ),
                )
                .child(theme::styled_secret_input(
                    &wb.backup_export_passphrase_input,
                ))
                .child(theme::styled_secret_input(
                    &wb.backup_export_confirm_input,
                ))
                .when_some(wb.backup_export_error.as_ref(), |card, err| {
                    card.child(
                        div()
                            .w_full()
                            .px(px(10.))
                            .py(px(8.))
                            .rounded(px(theme::RADIUS_SM))
                            .bg(rgba(0x1f0c10ff))
                            .border_1()
                            .border_color(theme::rose_border())
                            .text_size(px(theme::TEXT_XS))
                            .text_color(theme::rose_200())
                            .child(err.clone()),
                    )
                })
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_end()
                        .child(
                            div()
                                .id("backup-export-btn")
                                .px(px(14.))
                                .py(px(7.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(theme::bg_pill())
                                .border_1()
                                .border_color(theme::border_strong())
                                .when(!export_busy, |d| {
                                    d.cursor_pointer()
                                        .hover(|s| s.bg(theme::bg_pill_hover()))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.export_encrypted_backup(window, cx);
                                        }))
                                })
                                .when(export_busy, |d| d.opacity(0.6))
                                .text_size(px(theme::TEXT_SM))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::text_white())
                                .child(
                                    t(
                                        lang,
                                        if export_busy {
                                            MsgKey::ModalVaultExportBusy
                                        } else {
                                            MsgKey::ModalVaultExportBtn
                                        },
                                    )
                                    .into_owned(),
                                ),
                        ),
                ),
        )
        // ==================== CARD 2: RESTORE & MIGRATE FROM .VXDBACKUP ====================
        .child(
            div()
                .w_full()
                .p(px(14.))
                .rounded(px(theme::RADIUS_SM))
                .bg(theme::bg_card())
                .border_1()
                .border_color(theme::border_hairline())
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .text_size(px(theme::TEXT_SM))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::text_white())
                                .child(t(lang, MsgKey::ModalVaultRestoreTitle).into_owned()),
                        )
                        .child(
                            div()
                                .text_size(px(theme::TEXT_XS))
                                .text_color(theme::text_muted())
                                .child(t(lang, MsgKey::ModalVaultRestoreDesc).into_owned()),
                        ),
                )
                // File picker row
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .h(px(32.))
                                .px(px(10.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(theme::bg_app())
                                .border_1()
                                .border_color(theme::border_hairline())
                                .flex()
                                .items_center()
                                .child(
                                    div()
                                        .w_full()
                                        .truncate()
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(theme::TEXT_XS))
                                        .text_color(if wb.backup_import_path.is_some() {
                                            theme::text_primary()
                                        } else {
                                            theme::text_dim()
                                        })
                                        .child(selected_file_label),
                                ),
                        )
                        .child(
                            div()
                                .id("backup-choose-file-btn")
                                .flex_none()
                                .h(px(32.))
                                .px(px(12.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(theme::bg_app())
                                .border_1()
                                .border_color(theme::border_hairline())
                                .flex()
                                .items_center()
                                .when(!import_busy, |d| {
                                    d.cursor_pointer()
                                        .hover(|s| s.bg(theme::bg_hover()))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.choose_backup_import_file(cx);
                                        }))
                                })
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::text_primary())
                                .child(t(lang, MsgKey::ModalVaultChooseFile).into_owned()),
                        ),
                )
                .child(theme::styled_secret_input(
                    &wb.backup_import_passphrase_input,
                ))
                .when_some(wb.backup_import_error.as_ref(), |card, err| {
                    card.child(
                        div()
                            .w_full()
                            .px(px(10.))
                            .py(px(8.))
                            .rounded(px(theme::RADIUS_SM))
                            .bg(rgba(0x1f0c10ff))
                            .border_1()
                            .border_color(theme::rose_border())
                            .text_size(px(theme::TEXT_XS))
                            .text_color(theme::rose_200())
                            .child(err.clone()),
                    )
                })
                // Dry-run Preview Summary + Merge / Replace confirmation
                .when_some(wb.backup_import_preview.as_ref(), |card, preview| {
                    let is_replace = wb.backup_import_mode == BackupImportMode::Replace;
                    let hosts_str = t_plural(lang, MsgKey::LangUnitHost, preview.hosts_count as u64, &[]);
                    let sec_count = format_integer(lang.locale, preview.hosts_with_secrets as u64);
                    let with_secrets_str = t_fmt(
                        lang,
                        MsgKey::ModalVaultPreviewWithSecrets,
                        &[("count", sec_count.as_str())],
                    );
                    let regions_str = t_plural(
                        lang,
                        MsgKey::ModalVaultPreviewRegions,
                        preview.saved_regions_count as u64,
                        &[],
                    );
                    let playbooks_str = t_plural(
                        lang,
                        MsgKey::ModalVaultPreviewPlaybooks,
                        preview.playbooks_count as u64,
                        &[],
                    );
                    let counts_summary = t_fmt(
                        lang,
                        MsgKey::ModalVaultPreviewCounts,
                        &[
                            ("hosts", hosts_str.as_str()),
                            ("with_secrets", with_secrets_str.as_str()),
                            ("regions", regions_str.as_str()),
                            ("playbooks", playbooks_str.as_str()),
                        ],
                    );
                    let providers_val = t(
                        lang,
                        if preview.includes_ai_providers {
                            MsgKey::ModalVaultIncluded
                        } else {
                            MsgKey::ModalVaultNotIncluded
                        },
                    );
                    let prefs_val = t(
                        lang,
                        if preview.includes_preferences {
                            MsgKey::ModalVaultIncluded
                        } else {
                            MsgKey::ModalVaultNotIncluded
                        },
                    );
                    let meta_summary = t_fmt(
                        lang,
                        MsgKey::ModalVaultPreviewMeta,
                        &[
                            ("providers", providers_val.as_ref()),
                            ("prefs", prefs_val.as_ref()),
                            ("created", preview.created_at.as_str()),
                        ],
                    );
                    card.child(
                        div()
                            .w_full()
                            .p(px(12.))
                            .rounded(px(theme::RADIUS_SM))
                            .bg(theme::bg_app())
                            .border_1()
                            .border_color(theme::border_strong())
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(px(theme::TEXT_XS))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(theme::signal_live_text())
                                            .child(
                                                t(lang, MsgKey::ModalVaultPreviewHeading)
                                                    .into_owned(),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex_none()
                                            .font_family(theme::MONO_FONT)
                                            .text_size(px(theme::TEXT_2XS))
                                            .text_color(theme::text_dim())
                                            .child(format!("v{}", preview.app_version)),
                                    ),
                            )
                            .child(
                                div()
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(theme::TEXT_XS))
                                    .text_color(theme::text_secondary())
                                    .child(counts_summary),
                            )
                            .when(!preview.host_names.is_empty(), |box_el| {
                                let overflow = preview
                                    .hosts_count
                                    .saturating_sub(preview.host_names.len().min(4));
                                let overflow_str = format_integer(lang.locale, overflow as u64);
                                box_el.child(
                                    div()
                                        .w_full()
                                        .flex()
                                        .flex_wrap()
                                        .gap(px(4.))
                                        .children(preview.host_names.iter().take(4).map(|name| {
                                            div()
                                                .px(px(6.))
                                                .py(px(2.))
                                                .rounded(px(theme::RADIUS_XS))
                                                .bg(theme::bg_card())
                                                .border_1()
                                                .border_color(theme::border_subtle())
                                                .font_family(theme::MONO_FONT)
                                                .text_size(px(theme::TEXT_2XS))
                                                .text_color(theme::text_secondary())
                                                .child(name.clone())
                                        }))
                                        .when(overflow > 0, |row| {
                                            row.child(
                                                div()
                                                    .px(px(6.))
                                                    .py(px(2.))
                                                    .rounded(px(theme::RADIUS_XS))
                                                    .bg(theme::bg_card())
                                                    .font_family(theme::MONO_FONT)
                                                    .text_size(px(theme::TEXT_2XS))
                                                    .text_color(theme::text_dim())
                                                    .child(t_fmt(
                                                        lang,
                                                        MsgKey::ModalVaultPreviewMoreHosts,
                                                        &[("count", overflow_str.as_str())],
                                                    )),
                                            )
                                        }),
                                )
                            })
                            .child(
                                div()
                                    .text_size(px(theme::TEXT_XS))
                                    .text_color(theme::text_muted())
                                    .child(meta_summary),
                            )
                            .when(!preview.overlapping_host_ids.is_empty(), |box_el| {
                                box_el.child(
                                    div()
                                        .text_size(px(theme::TEXT_XS))
                                        .text_color(theme::amber_200())
                                        .child(t_plural(
                                            lang,
                                            MsgKey::ModalVaultPreviewOverlap,
                                            preview.overlapping_host_ids.len() as u64,
                                            &[],
                                        )),
                                )
                            })
                            // Mode selector: Merge vs Replace
                            .child(
                                div()
                                    .w_full()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .id("backup-mode-merge")
                                            .flex_1()
                                            .min_w(px(160.))
                                            .py(px(6.))
                                            .px(px(10.))
                                            .rounded(px(theme::RADIUS_SM))
                                            .bg(if !is_replace {
                                                theme::bg_tab_active()
                                            } else {
                                                theme::bg_card()
                                            })
                                            .border_1()
                                            .border_color(if !is_replace {
                                                theme::border_strong()
                                            } else {
                                                theme::border_hairline()
                                            })
                                            .cursor_pointer()
                                            .text_size(px(theme::TEXT_XS))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(if !is_replace {
                                                theme::text_white()
                                            } else {
                                                theme::text_muted()
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.backup_import_mode = BackupImportMode::Merge;
                                                cx.notify();
                                            }))
                                            .child(
                                                t(lang, MsgKey::ModalVaultModeMerge).into_owned(),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .id("backup-mode-replace")
                                            .flex_1()
                                            .min_w(px(160.))
                                            .py(px(6.))
                                            .px(px(10.))
                                            .rounded(px(theme::RADIUS_SM))
                                            .bg(if is_replace {
                                                theme::amber_bg_dark()
                                            } else {
                                                theme::bg_card()
                                            })
                                            .border_1()
                                            .border_color(if is_replace {
                                                theme::amber_border()
                                            } else {
                                                theme::border_hairline()
                                            })
                                            .cursor_pointer()
                                            .text_size(px(theme::TEXT_XS))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(if is_replace {
                                                theme::amber_200()
                                            } else {
                                                theme::text_muted()
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.backup_import_mode = BackupImportMode::Replace;
                                                cx.notify();
                                            }))
                                            .child(
                                                t(lang, MsgKey::ModalVaultModeReplace).into_owned(),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(theme::TEXT_2XS))
                                    .text_color(theme::text_dim())
                                    .child(
                                        t(lang, MsgKey::ModalVaultSandboxPreserved).into_owned(),
                                    ),
                            ),
                    )
                })
                // Action buttons row: Preview / Apply Restore
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_end()
                        .gap(px(8.))
                        .child(
                            div()
                                .id("backup-preview-btn")
                                .px(px(12.))
                                .py(px(7.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(theme::bg_app())
                                .border_1()
                                .border_color(theme::border_hairline())
                                .when(!import_busy, |d| {
                                    d.cursor_pointer()
                                        .hover(|s| s.bg(theme::bg_hover()))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.preview_encrypted_backup(cx);
                                        }))
                                })
                                .when(import_busy, |d| d.opacity(0.6))
                                .text_size(px(theme::TEXT_SM))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::text_primary())
                                .child(
                                    t(
                                        lang,
                                        if import_busy && wb.backup_import_preview.is_none() {
                                            MsgKey::ModalVaultDecrypting
                                        } else {
                                            MsgKey::ModalVaultDecryptPreview
                                        },
                                    )
                                    .into_owned(),
                                ),
                        )
                        .when(wb.backup_import_preview.is_some(), |row| {
                            let is_replace = wb.backup_import_mode == BackupImportMode::Replace;
                            row.child(
                                div()
                                    .id("backup-apply-btn")
                                    .px(px(14.))
                                    .py(px(7.))
                                    .rounded(px(theme::RADIUS_SM))
                                    .bg(if is_replace {
                                        theme::amber_bg_dark()
                                    } else {
                                        theme::signal_live_bg()
                                    })
                                    .border_1()
                                    .border_color(if is_replace {
                                        theme::amber_border()
                                    } else {
                                        theme::signal_live_border()
                                    })
                                    .when(!import_busy, |d| {
                                        d.cursor_pointer()
                                            .hover(|s| s.opacity(0.9))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.apply_encrypted_backup(window, cx);
                                            }))
                                    })
                                    .when(import_busy, |d| d.opacity(0.6))
                                    .text_size(px(theme::TEXT_SM))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if is_replace {
                                        theme::amber_200()
                                    } else {
                                        theme::signal_live_text()
                                    })
                                    .child(
                                        t(
                                            lang,
                                            if import_busy {
                                                MsgKey::ModalVaultRestoring
                                            } else if is_replace {
                                                MsgKey::ModalVaultApplyReplace
                                            } else {
                                                MsgKey::ModalVaultApplyMerge
                                            },
                                        )
                                        .into_owned(),
                                    ),
                            )
                        }),
                ),
        )
        .into_any_element()
}
