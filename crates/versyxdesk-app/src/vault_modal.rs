use crate::assets::VersyxIcon;
use crate::state::{VaultModalTab, VersyxDeskWorkbench};
use crate::theme;
use gpui::{
    AnyElement, Bounds, Context, FontWeight, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, Window, WindowControlArea,
    canvas, div, fill, point, prelude::FluentBuilder as _, px, rgba, size,
};
use gpui_component::checkbox::Checkbox;
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::{Disableable as _, Icon, IconName};
use std::sync::Arc;
use versyxdesk_core::desktop::discovery::PairingAddressKind;
use versyxdesk_core::desktop::qr::{QR_QUIET_ZONE_MODULES, QrMatrix};
use versyxdesk_core::i18n::{MsgKey, ResolvedLanguage, format_integer, t, t_fmt, t_plural};
use versyxdesk_core::store::backup::BackupImportMode;
use versyxdesk_core::types::{MAX_COMPANION_DEVICES, VaultLockMode, WindowsHelloAvailability};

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
                                    "MASTER PASSWORD"
                                } else {
                                    "WINDOWS ACCOUNT"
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
    let tabs: [(VaultModalTab, String); 3] = [
        (
            VaultModalTab::VaultLock,
            t(lang, MsgKey::ModalVaultTabLock).into_owned(),
        ),
        (
            VaultModalTab::BackupRestore,
            t(lang, MsgKey::ModalVaultTabBackup).into_owned(),
        ),
        (
            VaultModalTab::MobileCompanion,
            t(lang, MsgKey::ModalVaultTabCompanion).into_owned(),
        ),
    ];

    let tab_body = match active_tab {
        VaultModalTab::VaultLock => render_vault_lock_tab(wb, cx),
        VaultModalTab::BackupRestore => render_backup_restore_tab(wb, cx),
        VaultModalTab::MobileCompanion => render_companion_bridge_tab(wb, cx),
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
                            .flex_wrap()
                            .items_center()
                            .gap_x(px(16.))
                            .gap_y(px(2.))
                            .children(tabs.into_iter().map(|(tab, label)| {
                                let selected = tab == active_tab;
                                div()
                                    .id(match tab {
                                        VaultModalTab::VaultLock => "vault-tab-lock",
                                        VaultModalTab::BackupRestore => "vault-tab-backup",
                                        VaultModalTab::MobileCompanion => "vault-tab-companion",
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
                                        if this.vault_modal_tab != tab {
                                            this.companion_clear_transient_state();
                                            this.vault_modal_tab = tab;
                                            if tab == VaultModalTab::MobileCompanion {
                                                this.refresh_companion_tab_data_async(cx);
                                            }
                                            cx.notify();
                                        }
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

fn render_qr_canvas(matrix: Arc<QrMatrix>, size_px: f32) -> impl IntoElement {
    canvas(
        |bounds, _window, _cx| bounds,
        move |bounds, _, window, _cx| {
            let ox: f32 = bounds.origin.x.into();
            let oy: f32 = bounds.origin.y.into();
            let w: f32 = bounds.size.width.into();
            let h: f32 = bounds.size.height.into();
            let dim = w.min(h).max(1.0);

            window.paint_quad(fill(bounds, rgba(0xffffffff)));

            let mod_count = matrix.size();
            if mod_count == 0 {
                return;
            }
            let total_mods = mod_count.saturating_add(QR_QUIET_ZONE_MODULES.saturating_mul(2));
            let cell = (dim / total_mods as f32).floor().max(1.0);
            let symbol_px = cell * (total_mods as f32);
            let start_x = ox + ((w - symbol_px) * 0.5).floor();
            let start_y = oy + ((h - symbol_px) * 0.5).floor();
            let qz_px = cell * (QR_QUIET_ZONE_MODULES as f32);

            for (y, x_start, run_len) in matrix.dark_row_spans() {
                let rx = start_x + qz_px + (x_start as f32) * cell;
                let ry = start_y + qz_px + (y as f32) * cell;
                let rw = (run_len as f32) * cell;
                window.paint_quad(fill(
                    Bounds::new(point(px(rx), px(ry)), size(px(rw), px(cell))),
                    rgba(0x000000ff),
                ));
            }
        },
    )
    .size(px(size_px))
    .flex_none()
}

fn format_companion_timestamp(iso: &str) -> String {
    let trimmed = iso.trim();
    trimmed.chars().take(16).collect::<String>().replace('T', " ")
}

fn render_companion_bridge_tab(
    wb: &VersyxDeskWorkbench,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> AnyElement {
    let lang = wb.resolved_language;
    if wb.vault_status.locked {
        return div()
            .w_full()
            .p(px(14.))
            .rounded(px(theme::RADIUS_SM))
            .bg(theme::amber_bg_dark())
            .border_1()
            .border_color(theme::amber_border())
            .text_size(px(theme::TEXT_XS))
            .text_color(theme::amber_200())
            .child(t(lang, MsgKey::ModalCompanionVaultLockedNotice).into_owned())
            .into_any_element();
    }

    let cfg = &wb.companion_config;
    let status = &wb.companion_status;
    let busy = wb.companion_busy;
    let draft_bind = wb.companion_draft_bind.as_str();
    let tailscale_ip = wb
        .companion_pairing_addresses
        .iter()
        .find(|a| a.kind == PairingAddressKind::Tailscale)
        .map(|a| a.ip.clone());

    let (status_dot, status_text, status_color) = if let Some(ref err) = status.last_error {
        (
            theme::rose_500(),
            t_fmt(lang, MsgKey::ModalCompanionStatusError, &[("error", err)]),
            theme::rose_200(),
        )
    } else if status.running {
        let addr_s = status
            .bound_addr
            .map(|a| a.to_string())
            .unwrap_or_else(|| format!("{}:{}", cfg.bind, cfg.port));
        (
            theme::signal_live(),
            t_fmt(lang, MsgKey::ModalCompanionStatusEnabled, &[("addr", &addr_s)]),
            theme::signal_live_text(),
        )
    } else {
        (
            theme::text_dim(),
            t(lang, MsgKey::ModalCompanionStatusDisabled).into_owned(),
            theme::text_muted(),
        )
    };

    let saved_is_loopback = cfg.bind == "127.0.0.1" || cfg.bind == "::1";
    let saved_is_wildcard = cfg.bind == "0.0.0.0" || cfg.bind == "::";
    let selectable_addrs: Vec<_> = wb
        .companion_pairing_addresses
        .iter()
        .filter(|a| a.kind != PairingAddressKind::Loopback)
        .cloned()
        .collect();
    let at_device_limit = cfg.devices.len() >= MAX_COMPANION_DEVICES;
    let count_s = format_integer(lang.locale, cfg.devices.len() as u64);
    let max_s = format_integer(lang.locale, MAX_COMPANION_DEVICES as u64);

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(14.))
        .when_some(wb.companion_error.as_ref(), |col, err| {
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
        // 1. Status & Opt-In Toggle Card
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
                                        .bg(status_dot),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(theme::TEXT_SM))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(theme::text_white())
                                        .child(
                                            t(lang, MsgKey::ModalCompanionStatusTitle).into_owned(),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .flex_none()
                                .px(px(7.))
                                .py(px(2.))
                                .rounded(px(theme::RADIUS_XS))
                                .bg(theme::bg_app())
                                .border_1()
                                .border_color(theme::border_subtle())
                                .font_family(theme::MONO_FONT)
                                .text_size(px(theme::TEXT_2XS))
                                .text_color(status_color)
                                .child(status_text),
                        ),
                )
                .child(
                    div()
                        .text_size(px(theme::TEXT_XS))
                        .text_color(theme::text_muted())
                        .child(t(lang, MsgKey::ModalCompanionStatusDesc).into_owned()),
                )
                .child(
                    div()
                        .pt(px(2.))
                        .child(
                            Checkbox::new("companion-enable-toggle")
                                .checked(cfg.enabled)
                                .disabled(busy)
                                .label(t(lang, MsgKey::ModalCompanionToggleEnable).into_owned())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.companion_toggle_enabled(cx);
                                })),
                        ),
                ),
        )
        // 2. Network & TLS 1.3 Identity Card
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
                        .font_family(theme::MONO_FONT)
                        .text_size(px(theme::TEXT_2XS))
                        .text_color(theme::text_dim())
                        .child(t(lang, MsgKey::ModalCompanionNetworkTitle).into_owned()),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(
                            div()
                                .text_size(px(theme::TEXT_XS))
                                .text_color(theme::text_secondary())
                                .child(t(lang, MsgKey::ModalCompanionBindLabel).into_owned()),
                        )
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .flex_wrap()
                                .gap(px(6.))
                                .child(render_companion_pill(
                                    "companion-bind-loopback",
                                    t(lang, MsgKey::ModalCompanionBindLoopback).into_owned(),
                                    draft_bind == "127.0.0.1",
                                    busy,
                                    cx.listener(|this, _, window, cx| {
                                        this.companion_select_bind(
                                            "127.0.0.1".to_string(),
                                            window,
                                            cx,
                                        );
                                    }),
                                ))
                                .child(render_companion_pill(
                                    "companion-bind-lan",
                                    t(lang, MsgKey::ModalCompanionBindLan).into_owned(),
                                    draft_bind == "0.0.0.0",
                                    busy,
                                    cx.listener(|this, _, window, cx| {
                                        this.companion_select_bind(
                                            "0.0.0.0".to_string(),
                                            window,
                                            cx,
                                        );
                                    }),
                                ))
                                .when_some(tailscale_ip, |row, ts_ip| {
                                    let active = draft_bind == ts_ip;
                                    let label = t_fmt(
                                        lang,
                                        MsgKey::ModalCompanionBindTailscale,
                                        &[("ip", &ts_ip)],
                                    );
                                    row.child(render_companion_pill(
                                        "companion-bind-tailscale",
                                        label,
                                        active,
                                        busy,
                                        cx.listener(move |this, _, window, cx| {
                                            this.companion_select_bind(
                                                ts_ip.clone(),
                                                window,
                                                cx,
                                            );
                                        }),
                                    ))
                                }),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_wrap()
                        .items_end()
                        .justify_between()
                        .gap(px(10.))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(4.))
                                .w(px(120.))
                                .child(
                                    div()
                                        .text_size(px(theme::TEXT_XS))
                                        .text_color(theme::text_secondary())
                                        .child(
                                            t(lang, MsgKey::ModalCompanionPortLabel).into_owned(),
                                        ),
                                )
                                .child(theme::styled_compact_input(&wb.companion_port_input)),
                        )
                        .child(
                            div()
                                .id("companion-apply-network-btn")
                                .px(px(12.))
                                .py(px(6.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(theme::bg_pill())
                                .border_1()
                                .border_color(theme::border_strong())
                                .when(!busy, |d| {
                                    d.cursor_pointer()
                                        .hover(|s| s.bg(theme::bg_pill_hover()))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.companion_apply_network(window, cx);
                                        }))
                                })
                                .when(busy, |d| d.opacity(0.6))
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::text_white())
                                .child(
                                    t(lang, MsgKey::ModalCompanionBtnApplyNetwork).into_owned(),
                                ),
                        ),
                )
                .child(div().w_full().h(px(1.)).bg(theme::border_subtle()))
                // TLS 1.3 Certificate Fingerprint + Rotate
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(
                            div()
                                .text_size(px(theme::TEXT_XS))
                                .text_color(theme::text_secondary())
                                .child(t(lang, MsgKey::ModalCompanionFpLabel).into_owned()),
                        )
                        .child(
                            div()
                                .w_full()
                                .px(px(8.))
                                .py(px(6.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(theme::bg_app())
                                .border_1()
                                .border_color(theme::border_subtle())
                                .font_family(theme::MONO_FONT)
                                .text_size(px(theme::TEXT_2XS))
                                .text_color(theme::text_secondary())
                                .child(
                                    status
                                        .cert_sha256_colon
                                        .clone()
                                        .unwrap_or_else(|| "—".to_string()),
                                ),
                        )
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .justify_between()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .id("companion-copy-fp-btn")
                                        .px(px(10.))
                                        .py(px(5.))
                                        .rounded(px(theme::RADIUS_SM))
                                        .bg(theme::bg_app())
                                        .border_1()
                                        .border_color(theme::border_hairline())
                                        .when(status.cert_sha256_colon.is_some(), |d| {
                                            d.cursor_pointer()
                                                .hover(|s| s.bg(theme::bg_hover()))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.companion_copy_fingerprint(cx);
                                                }))
                                        })
                                        .text_size(px(theme::TEXT_XS))
                                        .text_color(theme::text_primary())
                                        .child(
                                            t(lang, MsgKey::ModalCompanionBtnCopyFp).into_owned(),
                                        ),
                                )
                                .child(
                                    div()
                                        .id("companion-rotate-cert-btn")
                                        .px(px(10.))
                                        .py(px(5.))
                                        .rounded(px(theme::RADIUS_SM))
                                        .bg(if wb.companion_rotate_armed {
                                            theme::amber_bg_dark()
                                        } else {
                                            theme::bg_app()
                                        })
                                        .border_1()
                                        .border_color(if wb.companion_rotate_armed {
                                            theme::amber_border()
                                        } else {
                                            theme::border_hairline()
                                        })
                                        .when(!busy, |d| {
                                            d.cursor_pointer()
                                                .hover(|s| s.bg(theme::bg_hover()))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.companion_rotate_certificate(cx);
                                                }))
                                        })
                                        .when(busy, |d| d.opacity(0.6))
                                        .text_size(px(theme::TEXT_XS))
                                        .font_weight(if wb.companion_rotate_armed {
                                            FontWeight::MEDIUM
                                        } else {
                                            FontWeight::NORMAL
                                        })
                                        .text_color(if wb.companion_rotate_armed {
                                            theme::amber_200()
                                        } else {
                                            theme::text_secondary()
                                        })
                                        .child(
                                            t(
                                                lang,
                                                if wb.companion_rotate_armed {
                                                    MsgKey::ModalCompanionBtnRotateCertConfirm
                                                } else {
                                                    MsgKey::ModalCompanionBtnRotateCert
                                                },
                                            )
                                            .into_owned(),
                                        ),
                                ),
                        ),
                ),
        )
        // 3. Pair New Mobile Device Card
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
                        .font_family(theme::MONO_FONT)
                        .text_size(px(theme::TEXT_2XS))
                        .text_color(theme::text_dim())
                        .child(t(lang, MsgKey::ModalCompanionPairTitle).into_owned()),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(
                            div()
                                .text_size(px(theme::TEXT_XS))
                                .text_color(theme::text_secondary())
                                .child(t(lang, MsgKey::ModalCompanionDeviceLabel).into_owned()),
                        )
                        .child(theme::styled_input(&wb.companion_device_label_input)),
                )
                .when(saved_is_loopback, |card| {
                    card.child(
                        div()
                            .w_full()
                            .px(px(10.))
                            .py(px(8.))
                            .rounded(px(theme::RADIUS_SM))
                            .bg(theme::bg_app())
                            .border_1()
                            .border_color(theme::border_subtle())
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(160.))
                                    .text_size(px(theme::TEXT_XS))
                                    .text_color(theme::text_muted())
                                    .child(t(lang, MsgKey::ModalCompanionQrSshHint).into_owned()),
                            )
                            .child(render_companion_pill(
                                "companion-switch-lan-inline",
                                t(lang, MsgKey::ModalCompanionBindLan).into_owned(),
                                false,
                                busy,
                                cx.listener(|this, _, window, cx| {
                                    this.companion_select_bind(
                                        "0.0.0.0".to_string(),
                                        window,
                                        cx,
                                    );
                                }),
                            )),
                    )
                })
                .when(saved_is_wildcard && !selectable_addrs.is_empty(), |card| {
                    card.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .child(
                                div()
                                    .text_size(px(theme::TEXT_XS))
                                    .text_color(theme::text_secondary())
                                    .child(
                                        t(lang, MsgKey::ModalCompanionQrAddrLabel).into_owned(),
                                    ),
                            )
                            .child(div().w_full().flex().flex_wrap().gap(px(6.)).children(
                                selectable_addrs.iter().enumerate().map(|(idx, addr)| {
                                    let selected =
                                        wb.companion_selected_qr_ip.as_deref() == Some(addr.ip.as_str());
                                    let ip_click = addr.ip.clone();
                                    let label = if addr.kind == PairingAddressKind::Tailscale {
                                        format!("Tailscale · {}", addr.ip)
                                    } else {
                                        format!("LAN · {}", addr.ip)
                                    };
                                    render_companion_pill(
                                        ("companion-qr-ip", idx),
                                        label,
                                        selected,
                                        busy,
                                        cx.listener(move |this, _, _, cx| {
                                            this.companion_select_qr_address(ip_click.clone(), cx);
                                        }),
                                    )
                                }),
                            )),
                    )
                })
                .child(
                    div()
                        .w_full()
                        .flex()
                        .justify_end()
                        .child(
                            div()
                                .id("companion-generate-qr-btn")
                                .px(px(12.))
                                .py(px(7.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(theme::bg_pill())
                                .border_1()
                                .border_color(theme::border_strong())
                                .flex()
                                .items_center()
                                .gap(px(7.))
                                .when(!busy && !at_device_limit, |d| {
                                    d.cursor_pointer()
                                        .hover(|s| s.bg(theme::bg_pill_hover()))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.companion_generate_qr(window, cx);
                                        }))
                                })
                                .when(busy || at_device_limit, |d| d.opacity(0.5))
                                .child(
                                    Icon::new(VersyxIcon::QrCode)
                                        .size(px(14.))
                                        .text_color(theme::text_white()),
                                )
                                .child(
                                    div()
                                        .text_size(px(theme::TEXT_XS))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(theme::text_white())
                                        .child(
                                            t(lang, MsgKey::ModalCompanionBtnGenerateQr)
                                                .into_owned(),
                                        ),
                                ),
                        ),
                )
                // Active one-time QR Display
                .when_some(wb.companion_qr_matrix.as_ref(), |card, matrix| {
                    card.child(
                        div()
                            .w_full()
                            .p(px(14.))
                            .rounded(px(theme::RADIUS_SM))
                            .bg(theme::bg_app())
                            .border_1()
                            .border_color(theme::border_hairline())
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(10.))
                            .when_some(wb.companion_qr_device_label.as_ref(), |qr_box, label| {
                                qr_box.child(
                                    div()
                                        .text_size(px(theme::TEXT_SM))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(theme::text_white())
                                        .child(label.clone()),
                                )
                            })
                            .child(
                                div()
                                    .p(px(8.))
                                    .rounded(px(theme::RADIUS_SM))
                                    .bg(rgba(0xffffffff))
                                    .child(render_qr_canvas(matrix.clone(), 220.0)),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .px(px(10.))
                                    .py(px(7.))
                                    .rounded(px(theme::RADIUS_SM))
                                    .bg(theme::amber_bg_dark())
                                    .border_1()
                                    .border_color(theme::amber_border())
                                    .text_size(px(theme::TEXT_XS))
                                    .text_color(theme::amber_200())
                                    .child(
                                        t(lang, MsgKey::ModalCompanionQrTokenWarning).into_owned(),
                                    ),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .justify_center()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .id("companion-copy-uri-btn")
                                            .px(px(12.))
                                            .py(px(6.))
                                            .rounded(px(theme::RADIUS_SM))
                                            .bg(theme::bg_card())
                                            .border_1()
                                            .border_color(theme::border_hairline())
                                            .cursor_pointer()
                                            .hover(|s| s.bg(theme::bg_hover()))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.companion_copy_qr_uri(cx);
                                            }))
                                            .text_size(px(theme::TEXT_XS))
                                            .text_color(theme::text_primary())
                                            .child(
                                                t(lang, MsgKey::ModalCompanionBtnCopyLink)
                                                    .into_owned(),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .id("companion-qr-done-btn")
                                            .px(px(12.))
                                            .py(px(6.))
                                            .rounded(px(theme::RADIUS_SM))
                                            .bg(theme::bg_pill())
                                            .border_1()
                                            .border_color(theme::border_strong())
                                            .cursor_pointer()
                                            .hover(|s| s.bg(theme::bg_pill_hover()))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.companion_clear_qr(cx);
                                            }))
                                            .text_size(px(theme::TEXT_XS))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(theme::text_white())
                                            .child(
                                                t(lang, MsgKey::ModalCompanionBtnDone).into_owned(),
                                            ),
                                    ),
                            ),
                    )
                }),
        )
        // 4. Paired Mobile Devices Card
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
                        .w_full()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .child(
                            div()
                                .font_family(theme::MONO_FONT)
                                .text_size(px(theme::TEXT_2XS))
                                .text_color(theme::text_dim())
                                .child(t_fmt(
                                    lang,
                                    MsgKey::ModalCompanionDevicesTitle,
                                    &[("count", &count_s), ("max", &max_s)],
                                )),
                        )
                        .when(!cfg.devices.is_empty(), |hdr| {
                            hdr.child(
                                div()
                                    .id("companion-revoke-all-btn")
                                    .px(px(9.))
                                    .py(px(4.))
                                    .rounded(px(theme::RADIUS_SM))
                                    .bg(if wb.companion_revoke_all_armed {
                                        rgba(0x2a0f14ff).into()
                                    } else {
                                        theme::bg_app()
                                    })
                                    .border_1()
                                    .border_color(if wb.companion_revoke_all_armed {
                                        theme::rose_border()
                                    } else {
                                        theme::border_hairline()
                                    })
                                    .when(!busy, |d| {
                                        d.cursor_pointer()
                                            .hover(|s| s.bg(theme::bg_hover()))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.companion_revoke_all(cx);
                                            }))
                                    })
                                    .when(busy, |d| d.opacity(0.6))
                                    .text_size(px(theme::TEXT_2XS))
                                    .font_weight(if wb.companion_revoke_all_armed {
                                        FontWeight::MEDIUM
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(if wb.companion_revoke_all_armed {
                                        theme::rose_200()
                                    } else {
                                        theme::text_secondary()
                                    })
                                    .child(
                                        t(
                                            lang,
                                            if wb.companion_revoke_all_armed {
                                                MsgKey::ModalCompanionBtnRevokeAllConfirm
                                            } else {
                                                MsgKey::ModalCompanionBtnRevokeAll
                                            },
                                        )
                                        .into_owned(),
                                    ),
                            )
                        }),
                )
                .when(cfg.devices.is_empty(), |card| {
                    card.child(
                        div()
                            .w_full()
                            .py(px(10.))
                            .text_size(px(theme::TEXT_XS))
                            .text_color(theme::text_muted())
                            .child(t(lang, MsgKey::ModalCompanionDevicesEmpty).into_owned()),
                    )
                })
                .children(cfg.devices.iter().enumerate().map(|(idx, dev)| {
                    let is_connected = status.connected_device_ids.contains(&dev.id);
                    let armed = wb.companion_revoke_armed_id.as_deref() == Some(dev.id.as_str());
                    let dev_id = dev.id.clone();
                    let last_seen_str = match dev.last_used_at.as_deref() {
                        Some(ts) => {
                            let short_ts = format_companion_timestamp(ts);
                            t_fmt(
                                lang,
                                MsgKey::ModalCompanionDeviceLastSeen,
                                &[("time", &short_ts)],
                            )
                        }
                        None => t(lang, MsgKey::ModalCompanionDeviceNeverUsed).into_owned(),
                    };

                    div()
                        .w_full()
                        .p(px(10.))
                        .rounded(px(theme::RADIUS_SM))
                        .bg(theme::bg_app())
                        .border_1()
                        .border_color(theme::border_subtle())
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .justify_between()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.))
                                        .child(
                                            div()
                                                .min_w_0()
                                                .truncate()
                                                .text_size(px(theme::TEXT_SM))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(theme::text_white())
                                                .child(dev.label.clone()),
                                        )
                                        .when(is_connected, |row| {
                                            row.child(
                                                div()
                                                    .flex_none()
                                                    .px(px(6.))
                                                    .py(px(1.))
                                                    .rounded(px(theme::RADIUS_XS))
                                                    .bg(theme::signal_live_bg())
                                                    .border_1()
                                                    .border_color(theme::signal_live_border())
                                                    .font_family(theme::MONO_FONT)
                                                    .text_size(px(theme::TEXT_2XS))
                                                    .text_color(theme::signal_live_text())
                                                    .child(
                                                        t(
                                                            lang,
                                                            MsgKey::ModalCompanionDeviceConnected,
                                                        )
                                                        .into_owned(),
                                                    ),
                                            )
                                        }),
                                )
                                .child(
                                    div()
                                        .flex_none()
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(theme::TEXT_2XS))
                                        .text_color(theme::text_dim())
                                        .child(dev.token_preview.clone()),
                                ),
                        )
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .justify_between()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .text_size(px(theme::TEXT_2XS))
                                        .text_color(theme::text_muted())
                                        .child(last_seen_str),
                                )
                                .child(
                                    div()
                                        .id(("companion-revoke-dev", idx))
                                        .px(px(8.))
                                        .py(px(3.))
                                        .rounded(px(theme::RADIUS_XS))
                                        .bg(if armed {
                                            rgba(0x2a0f14ff).into()
                                        } else {
                                            theme::bg_card()
                                        })
                                        .border_1()
                                        .border_color(if armed {
                                            theme::rose_border()
                                        } else {
                                            theme::border_hairline()
                                        })
                                        .when(!busy, |d| {
                                            d.cursor_pointer()
                                                .hover(|s| s.bg(theme::bg_hover()))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.companion_revoke_device(
                                                        dev_id.clone(),
                                                        cx,
                                                    );
                                                }))
                                        })
                                        .when(busy, |d| d.opacity(0.6))
                                        .text_size(px(theme::TEXT_2XS))
                                        .font_weight(if armed {
                                            FontWeight::MEDIUM
                                        } else {
                                            FontWeight::NORMAL
                                        })
                                        .text_color(if armed {
                                            theme::rose_200()
                                        } else {
                                            theme::text_secondary()
                                        })
                                        .child(
                                            t(
                                                lang,
                                                if armed {
                                                    MsgKey::ModalCompanionBtnRevokeConfirm
                                                } else {
                                                    MsgKey::ModalCompanionBtnRevoke
                                                },
                                            )
                                            .into_owned(),
                                        ),
                                ),
                        )
                })),
        )
        .into_any_element()
}

fn render_companion_pill(
    id: impl Into<gpui::ElementId>,
    label: String,
    active: bool,
    disabled: bool,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .px(px(9.))
        .py(px(5.))
        .rounded(px(theme::RADIUS_SM))
        .bg(if active {
            theme::bg_pill()
        } else {
            theme::bg_app()
        })
        .border_1()
        .border_color(if active {
            theme::border_strong()
        } else {
            theme::border_hairline()
        })
        .when(!disabled, |d| {
            d.cursor_pointer()
                .hover(|s| s.bg(theme::bg_pill_hover()))
                .on_click(on_click)
        })
        .when(disabled, |d| d.opacity(0.5))
        .text_size(px(theme::TEXT_XS))
        .font_weight(if active {
            FontWeight::MEDIUM
        } else {
            FontWeight::NORMAL
        })
        .text_color(if active {
            theme::text_white()
        } else {
            theme::text_secondary()
        })
        .child(label)
}
