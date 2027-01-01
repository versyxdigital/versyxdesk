#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod assets;
mod audio;
mod clipboard;
mod color_picker;
mod command_palette;
mod file_browser;
mod help_drawer;
mod host_modal;
mod keyboard_grab;
mod language_picker;
mod launcher;
mod markdown;
mod mermaid;
mod monitor_window;
mod notifications;
mod pen_input;
mod relative_mouse;
mod shell_drawer;
mod sidebar;
mod state;
mod theme;
mod topbar;
mod update_modal;
mod vault_modal;
mod viewport;

use versyxdesk_core::server::start_server;
use gpui::{
    App, AppContext as _, Bounds, Context, InteractiveElement as _, IntoElement,
    KeyBinding, KeyDownEvent, KeyUpEvent, MouseButton, MouseMoveEvent, MouseUpEvent, ParentElement as _,
    Render, Styled as _, TitlebarOptions, Window, WindowBounds, WindowOptions, actions, div,
    prelude::FluentBuilder as _, px, rgba, size,
};
use gpui_component::Root;
use gpui_component::resizable::{h_resizable, resizable_panel};
use state::VersyxDeskWorkbench;
use std::sync::Arc;

actions!(versyxdesk_viewport, [ViewportTab, ViewportShiftTab]);
actions!(versyxdesk_shell, [ShellTab, ShellShiftTab]);
actions!(
    versyxdesk_agent_chat,
    [
        AgentChatCopyContextRun,
        AgentChatCopyConversation,
        AgentChatReplyContextMessage,
        AgentChatBranchContextMessage
    ]
);

impl Render for VersyxDeskWorkbench {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_gpu_images(window, cx);
        self.sync_render_window_state(window, cx);

        if self.vault_status.locked {
            return vault_modal::render_vault_lock_screen(self, window, cx);
        }

        // Compute session snapshot ONCE per render (avoids redundant Mutex locks across Chrome + Viewport)
        let active_info = self.active_session.as_ref().map(|s| s.get_info());
        let hide_chrome = window.is_fullscreen() && active_info.is_some();
        let is_connecting = self
            .active_session
            .as_ref()
            .map(|s| s.is_connecting())
            .unwrap_or(false);
        let last_error = self
            .active_session
            .as_ref()
            .and_then(|s| s.last_error());

        // Resolve both chrome rows together against the immutable session snapshot (Spec v1.0 §10)
        let chrome_layout = self.resolve_chrome_layout_for_frame(
            active_info.as_ref(),
            is_connecting,
            window,
        );
        let client_w: f32 = window.viewport_size().width.into();

        let main_area = if let Some(ref info) = active_info {
            viewport::render_viewport(self, info, is_connecting, last_error, window, cx)
                .into_any_element()
        } else {
            launcher::render_launcher(self, window, cx).into_any_element()
        };

        // At narrow widths (< 680 px), render the sidebar as a right-anchored overlay drawer so
        // h_resizable never crushes the remote desktop viewport to zero width.
        let overlay_sidebar = self.show_sidebar && client_w < 680.0;
        let body = if self.show_sidebar && !overlay_sidebar {
            let max_sb = (client_w * 0.55).clamp(280.0, 600.0);
            let min_sb = 260.0f32.min(max_sb);
            let default_sb = 420.0f32.clamp(min_sb, max_sb);
            h_resizable("workbench-split")
                .with_state(&self.sidebar_resizable)
                .child(resizable_panel().child(main_area))
                .child(
                    resizable_panel()
                        .size(px(default_sb))
                        .size_range(px(min_sb)..px(max_sb))
                        .child(sidebar::render_sidebar(self, active_info.as_ref(), window, cx)),
                )
                .into_any_element()
        } else {
            main_area
        };

        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme::bg_app())
            .font(theme::ui_font_for_locale(self.resolved_language.locale))
            .text_color(theme::text_primary())
            .on_key_down(cx.listener(|this, _evt: &KeyDownEvent, _window, _cx| {
                // Global Escape is handled exclusively by `cx.intercept_keystrokes` in `state.rs`
                // so active Windows/CJK IME pre-edit composition cancels cleanly on the first
                // `Esc` without a bubble-phase duplicate closing modals or aborting agent runs.
                this.note_user_activity();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, _| {
                    this.note_user_activity();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, _| {
                    this.note_user_activity();
                }),
            )
            .on_scroll(cx.listener(|this, _, _, _| {
                this.note_user_activity();
            }))
            .on_key_up(cx.listener(|this, evt: &KeyUpEvent, _, _| {
                if evt.keystroke.key.eq_ignore_ascii_case("f11") {
                    this.f11_key_held = false;
                }
            }))
            // Smoothly continue & finalize viewport rubber-band drags even when the pointer crosses
            // over the TopBar, Sidebar, or outside the application window edge.
            .on_mouse_move(cx.listener(|this, evt: &MouseMoveEvent, window, cx| {
                this.note_user_activity();
                if !this.is_viewport_draw_dragging() {
                    return;
                }
                let (Some(cb), Some(sess)) =
                    (this.viewport_canvas_bounds.get(), this.active_session.as_ref())
                else {
                    return;
                };
                let (rw, rh) = sess.dimensions();
                if evt.dragging() {
                    if let Some((rx, ry)) =
                        viewport::map_canvas_point_to_remote_clamped(evt.position, cb, rw, rh)
                    {
                        this.update_viewport_draw_drag(rx, ry, cx);
                    }
                } else {
                    let end =
                        viewport::map_canvas_point_to_remote_clamped(evt.position, cb, rw, rh);
                    this.finish_viewport_draw_drag(end, rw, rh, window, cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, evt: &MouseUpEvent, window, cx| {
                    if !this.is_viewport_draw_dragging() {
                        return;
                    }
                    let Some(sess) = this.active_session.as_ref() else {
                        return;
                    };
                    let (rw, rh) = sess.dimensions();
                    let end = this.viewport_canvas_bounds.get().and_then(|cb| {
                        viewport::map_canvas_point_to_remote_clamped(evt.position, cb, rw, rh)
                    });
                    this.finish_viewport_draw_drag(end, rw, rh, window, cx);
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, evt: &MouseUpEvent, window, cx| {
                    if !this.is_viewport_draw_dragging() {
                        return;
                    }
                    let Some(sess) = this.active_session.as_ref() else {
                        return;
                    };
                    let (rw, rh) = sess.dimensions();
                    let end = this.viewport_canvas_bounds.get().and_then(|cb| {
                        viewport::map_canvas_point_to_remote_clamped(evt.position, cb, rw, rh)
                    });
                    this.finish_viewport_draw_drag(end, rw, rh, window, cx);
                }),
            )
            .when(!hide_chrome, |root| {
                root.child(
                    div()
                        .id("versyx-chrome")
                        .flex_none()
                        .w_full()
                        .flex()
                        .flex_col()
                        .track_focus(&self.chrome_focus)
                        .child(topbar::render_titlebar(
                            self,
                            active_info.as_ref(),
                            is_connecting,
                            &chrome_layout.titlebar,
                            window,
                            cx,
                        ))
                        .child(topbar::render_session_row(
                            self,
                            active_info.as_ref(),
                            &chrome_layout.session_row,
                            window,
                            cx,
                        )),
                )
            })
            // CRITICAL: `.flex().flex_col().overflow_hidden()` prevents Display::Block from
            // running PerformLayout on h_resizable with height=None during Taffy ComputeSize,
            // permanently fixing the FILL-mode sidebar vertical squish bug!
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h(px(0.))
                    .w_full()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(body)
                    .when(overlay_sidebar, |stage| {
                        let sb_w = (client_w - 48.0).clamp(260.0, 380.0);
                        stage.child(
                            div()
                                .id("narrow-sidebar-drawer")
                                .occlude()
                                .absolute()
                                .top_0()
                                .bottom_0()
                                .right_0()
                                .w(px(sb_w))
                                .border_l_1()
                                .border_color(theme::chrome_divider())
                                .shadow_lg()
                                .flex()
                                .flex_col()
                                .overflow_hidden()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                                .on_scroll(|_, _, cx| cx.stop_propagation())
                                .child(sidebar::render_sidebar(
                                    self,
                                    active_info.as_ref(),
                                    window,
                                    cx,
                                )),
                        )
                    }),
            )
            .when_some(
                topbar::render_topbar_popovers(
                    self,
                    active_info.as_ref(),
                    is_connecting,
                    Some(&chrome_layout),
                    window,
                    cx,
                ),
                |root, pop| root.child(pop),
            )
            .when_some(host_modal::render_host_modal(self, window, cx), |root, modal| {
                root.child(modal)
            })
            .when_some(
                sidebar::dvr_tab::render_dvr_zoom_modal(self, window, cx),
                |root, zoom| root.child(zoom),
            )
            .when_some(
                help_drawer::render_help_drawer(self, window, cx),
                |root, drawer| root.child(drawer),
            )
            .when_some(
                vault_modal::render_vault_modal(self, window, cx),
                |root, modal| root.child(modal),
            )
            .when_some(
                update_modal::render_update_modal(self, window, cx),
                |root, modal| root.child(modal),
            )
            .when_some(
                file_browser::render_file_browser_modal(self, active_info.as_ref(), window, cx),
                |root, modal| root.child(modal),
            )
            .when_some(
                command_palette::render_command_palette(self, active_info.as_ref(), window, cx),
                |root, palette| root.child(palette),
            )
            // Global HUD Toast (works across Mission Control, Host Modal, and Active Sessions!)
            .when_some(self.hud_toast.as_ref(), |root, toast| {
                let (bg, border, col) = match toast.kind.as_str() {
                    "warning" => (
                        theme::amber_bg_dark(),
                        theme::amber_border(),
                        theme::amber_200(),
                    ),
                    "error" => (
                        rgba(0x1a0c0ef2).into(),
                        theme::rose_border(),
                        theme::rose_200(),
                    ),
                    "success" => (
                        rgba(0x0b160ff2).into(),
                        theme::signal_live_border(),
                        theme::signal_live_text(),
                    ),
                    _ => (
                        rgba(0x111111f2).into(),
                        theme::border_strong(),
                        theme::text_primary(),
                    ),
                };
                let toast_top = if hide_chrome {
                    if self.is_fullscreen_pill_shown() {
                        50.
                    } else {
                        14.
                    }
                } else {
                    topbar::TOTAL_CHROME_HEIGHT + 10.
                };
                root.child(
                    div()
                        .absolute()
                        .top(px(toast_top))
                        .left_0()
                        .right_0()
                        .px_4()
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .max_w(px(560.))
                                .px(px(12.))
                                .py(px(6.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(bg)
                                .border_1()
                                .border_color(border)
                                .shadow_md()
                                .truncate()
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(col)
                                .child(toast.text.clone()),
                        ),
                )
            })
            .into_any_element()
    }
}

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info,quinn_udp=error")),
        )
        .init();

    // Wait for any previous updated PID to release port 4680 and remove `<current_exe>.old`.
    let is_post_update = versyxdesk_core::updater::handle_startup_update_handoff();

    let tokio_rt = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()?,
    );

    let host = std::env::var("VERSYXDESK_HOST")
        .or_else(|_| std::env::var("HOST"))
        .unwrap_or_else(|_| "127.0.0.1".to_string());
    let port: u16 = std::env::var("VERSYXDESK_PORT")
        .or_else(|_| std::env::var("PORT"))
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(4680);

    // After an in-place update relaunch, retry transiently busy ports (`AddrInUse`) up to ~3s
    // in case the previous process's Windows socket teardown lags briefly behind PID exit.
    let server_handle = tokio_rt.block_on(async {
        let max_attempts = if is_post_update { 20 } else { 1 };
        for attempt in 1..=max_attempts {
            match start_server(&host, port, None).await {
                Ok(handle) => return Ok(handle),
                Err(err) => {
                    let is_addr_in_use = err.chain().any(|cause| {
                        cause
                            .downcast_ref::<std::io::Error>()
                            .is_some_and(|io| io.kind() == std::io::ErrorKind::AddrInUse)
                    });
                    if is_addr_in_use && attempt < max_attempts {
                        tracing::warn!(
                            attempt,
                            max_attempts,
                            port,
                            "Port transiently busy during post-update relaunch; retrying..."
                        );
                        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
                        continue;
                    }
                    return Err(err);
                }
            }
        }
        unreachable!("max_attempts is always >= 1")
    })?;
    let bound_host = server_handle.local_addr.ip().to_string();
    let bound_port = server_handle.local_addr.port();
    tracing::info!(
        "VersyxDesk embedded HTTP/MCP server listening on http://{}",
        server_handle.local_addr
    );

    // Sync opt-in Mobile AI Co-Pilot Companion Bridge (disabled by default: 0 sockets/tasks when off).
    tokio_rt.block_on(async {
        let cb_cfg = versyxdesk_core::store::config::CONFIG_STORE.get_companion_bridge_config();
        if cb_cfg.enabled && cb_cfg.port != bound_port {
            let status = versyxdesk_core::server::companion::COMPANION_BRIDGE
                .sync_with_config()
                .await;
            if let Some(err) = status.last_error {
                tracing::warn!("Mobile Companion Bridge startup failed: {err}");
            }
        }
    });

    // Keep the Tokio runtime entered on the GPUI main thread so any in-process
    // session/agent call always has a live Tokio reactor.
    let _tokio_guard = tokio_rt.enter();

    gpui_platform::application()
        .with_assets(assets::VersyxAssets)
        .run(move |cx: &mut App| {
            gpui_component::init(cx);
            let startup_os_locale = versyxdesk_core::i18n::detect_system_locale();
            let startup_pref = versyxdesk_core::store::config::CONFIG_STORE
                .get_ui_preferences()
                .language;
            theme::sync_gpui_locale(versyxdesk_core::i18n::resolve_runtime_language(
                startup_pref,
                startup_os_locale,
            ));
            theme::register_versyx_fonts(cx);

            // Intercept Tab / Shift+Tab when the remote desktop viewport is focused so
            // gpui_component::Root does not steal focus away from the remote Windows desktop.
            cx.bind_keys([
                KeyBinding::new("tab", ViewportTab, Some("RemoteViewport")),
                KeyBinding::new("shift-tab", ViewportShiftTab, Some("RemoteViewport")),
                KeyBinding::new("tab", ShellTab, Some("RemoteShell")),
                KeyBinding::new("shift-tab", ShellShiftTab, Some("RemoteShell")),
            ]);

            let bounds = Bounds::centered(None, size(px(1540.), px(940.)), cx);
            let rt_clone = tokio_rt.clone();
            let open_task = cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: Some(TitlebarOptions {
                        title: Some("VersyxDesk — Versyx Digital".into()),
                        appears_transparent: true,
                        traffic_light_position: None,
                    }),
                    window_min_size: Some(size(px(480.), px(420.))),
                    ..Default::default()
                },
                move |window, cx| {
                    theme::apply_versyx_theme(window, cx);
                    window.set_window_title("VersyxDesk — Versyx Digital");
                    let wb = cx.new(|cx| {
                        VersyxDeskWorkbench::new(rt_clone, bound_host, bound_port, window, cx)
                    });
                    let wb_close = wb.downgrade();
                    window.on_window_should_close(cx, move |_window, cx| {
                        let _ = wb_close.update(cx, |this, cx| {
                            this.disable_keyboard_grab(cx);
                            this.close_all_popout_windows(cx);
                            this.desktop_notifier.shutdown();
                        });
                        true
                    });
                    cx.new(|cx| Root::new(wb, window, cx))
                },
            );
            cx.spawn(async move |cx| {
                if let Err(err) = open_task.await {
                    tracing::error!("Failed to open main VersyxDesk window: {err}");
                    cx.update(|app| app.quit());
                } else {
                    cx.update(|app| app.activate(true));
                }
            })
            .detach();
        });

    versyxdesk_core::server::companion::COMPANION_BRIDGE.shutdown();
    versyxdesk_core::desktop::session_manager::SESSION_MANAGER.dispose_all();
    server_handle.shutdown();
    Ok(())
}
