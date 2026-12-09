#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod host_modal;
mod launcher;
mod sidebar;
mod state;
mod theme;
mod topbar;
mod viewport;

use agentguac_core::server::start_server;
use gpui::{
    App, AppContext as _, Application, Bounds, Context, IntoElement, KeyBinding, ParentElement as _,
    Render, Styled as _, Window, WindowBounds, WindowOptions, actions, div,
    prelude::FluentBuilder as _, px, size,
};
use gpui_component::Root;
use gpui_component::resizable::{h_resizable, resizable_panel};
use state::VersyxDeskWorkbench;
use std::sync::Arc;

actions!(versyxdesk_viewport, [ViewportTab, ViewportShiftTab]);

impl Render for VersyxDeskWorkbench {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_gpu_images(window, cx);

        // Compute session snapshot ONCE per render (avoids 5 redundant Mutex locks across TopBar + Viewport)
        let active_info = self.active_session.as_ref().map(|s| s.get_info());
        let is_connecting = self
            .active_session
            .as_ref()
            .map(|s| s.is_connecting())
            .unwrap_or(false);
        let last_error = self
            .active_session
            .as_ref()
            .and_then(|s| s.last_error());

        let main_area = if let Some(ref info) = active_info {
            viewport::render_viewport(self, info, is_connecting, last_error, window, cx)
                .into_any_element()
        } else {
            launcher::render_launcher(self, window, cx).into_any_element()
        };

        let body = if self.show_sidebar {
            h_resizable("workbench-split")
                .with_state(&self.sidebar_resizable)
                .child(resizable_panel().child(main_area))
                .child(
                    resizable_panel()
                        .size(px(420.))
                        .size_range(px(350.)..px(600.))
                        .child(sidebar::render_sidebar(self, window, cx)),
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
            .font_family(theme::UI_FONT)
            .text_color(theme::text_primary())
            .child(topbar::render_topbar(
                self,
                active_info.as_ref(),
                is_connecting,
                window,
                cx,
            ))
            // CRITICAL: `.flex().flex_col().overflow_hidden()` prevents Display::Block from
            // running PerformLayout on h_resizable with height=None during Taffy ComputeSize,
            // permanently fixing the FILL-mode sidebar vertical squish bug!
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.))
                    .w_full()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(body),
            )
            .when_some(topbar::render_topbar_popovers(self, window, cx), |root, pop| {
                root.child(pop)
            })
            .when_some(host_modal::render_host_modal(self, window, cx), |root, modal| {
                root.child(modal)
            })
            .when_some(
                sidebar::dvr_tab::render_dvr_zoom_modal(self, window, cx),
                |root, zoom| root.child(zoom),
            )
    }
}

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let tokio_rt = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()?,
    );

    let host = std::env::var("VERSYXDESK_HOST")
        .or_else(|_| std::env::var("AGENTGUAC_HOST"))
        .or_else(|_| std::env::var("HOST"))
        .unwrap_or_else(|_| "127.0.0.1".to_string());
    let port: u16 = std::env::var("VERSYXDESK_PORT")
        .or_else(|_| std::env::var("AGENTGUAC_PORT"))
        .or_else(|_| std::env::var("PORT"))
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(4680);

    let server_handle = tokio_rt.block_on(start_server(&host, port, None))?;
    let bound_port = server_handle.local_addr.port();
    tracing::info!(
        "VersyxDesk embedded HTTP/MCP server listening on http://{}",
        server_handle.local_addr
    );

    // Keep the Tokio runtime entered on the GPUI main thread so any in-process
    // session/agent call always has a live Tokio reactor.
    let _tokio_guard = tokio_rt.enter();

    Application::new()
        .with_assets(gpui_component_assets::Assets)
        .run(move |cx: &mut App| {
            gpui_component::init(cx);
            theme::register_versyx_fonts(cx);

            // Intercept Tab / Shift+Tab when the remote desktop viewport is focused so
            // gpui_component::Root does not steal focus away from the remote Windows desktop.
            cx.bind_keys([
                KeyBinding::new("tab", ViewportTab, Some("RemoteViewport")),
                KeyBinding::new("shift-tab", ViewportShiftTab, Some("RemoteViewport")),
            ]);

            let bounds = Bounds::centered(None, size(px(1540.), px(940.)), cx);
            let rt_clone = tokio_rt.clone();
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    ..Default::default()
                },
                move |window, cx| {
                    theme::apply_versyx_theme(window, cx);
                    window.set_window_title("VersyxDesk — Versyx Digital");
                    let wb =
                        cx.new(|cx| VersyxDeskWorkbench::new(rt_clone, bound_port, window, cx));
                    cx.new(|cx| Root::new(wb, window, cx))
                },
            )
            .expect("open main VersyxDesk window");
            cx.activate(true);
        });

    server_handle.shutdown();
    Ok(())
}
