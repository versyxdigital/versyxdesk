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
    App, AppContext as _, Application, Bounds, Context, IntoElement, ParentElement as _, Render,
    Styled as _, Window, WindowBounds, WindowOptions, div, prelude::FluentBuilder as _, px, size,
};
use gpui_component::Root;
use gpui_component::resizable::{h_resizable, resizable_panel};
use state::AgentGuacWorkbench;
use std::sync::Arc;

impl Render for AgentGuacWorkbench {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_gpu_images(window);

        let main_area = if let Some(ref sess) = self.active_session {
            let info = sess.get_info();
            viewport::render_viewport(self, &info, window, cx).into_any_element()
        } else {
            launcher::render_launcher(self, window, cx).into_any_element()
        };

        let body = if self.show_sidebar {
            h_resizable("workbench-split")
                .with_state(&self.sidebar_resizable)
                .child(resizable_panel().child(main_area))
                .child(
                    resizable_panel()
                        .size(px(400.))
                        .size_range(px(330.)..px(580.))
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
            .text_color(theme::text_primary())
            .child(topbar::render_topbar(self, window, cx))
            .child(div().flex_1().min_h(px(0.)).w_full().child(body))
            .when_some(topbar::render_topbar_popovers(self, window, cx), |root, pop| {
                root.child(pop)
            })
            .when_some(host_modal::render_host_modal(self, window, cx), |root, modal| {
                root.child(modal)
            })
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

    let host = std::env::var("AGENTGUAC_HOST")
        .or_else(|_| std::env::var("HOST"))
        .unwrap_or_else(|_| "127.0.0.1".to_string());
    let port: u16 = std::env::var("AGENTGUAC_PORT")
        .or_else(|_| std::env::var("PORT"))
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(4680);

    let server_handle = tokio_rt.block_on(start_server(&host, port, None))?;
    let bound_port = server_handle.local_addr.port();
    tracing::info!(
        "AgentGuac Native Workbench embedded HTTP/MCP listening on http://{}",
        server_handle.local_addr
    );

    // CRITICAL: Keep the Tokio runtime entered on the GPUI main thread so any
    // in-process session/agent call (`SESSION_MANAGER.create_session`, `AGENT_RUNNER.start_run`,
    // `reconnect`, etc.) always has a live Tokio reactor!
    let _tokio_guard = tokio_rt.enter();

    Application::new()
        .with_assets(gpui_component_assets::Assets)
        .run(move |cx: &mut App| {
            gpui_component::init(cx);

            let bounds = Bounds::centered(None, size(px(1480.), px(920.)), cx);
            let rt_clone = tokio_rt.clone();
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    ..Default::default()
                },
                move |window, cx| {
                    theme::apply_agentguac_theme(window, cx);
                    window.set_window_title("AgentGuac — Native Windows Control Workbench");
                    let wb = cx.new(|cx| AgentGuacWorkbench::new(rt_clone, bound_port, window, cx));
                    cx.new(|cx| Root::new(wb, window, cx))
                },
            )
            .expect("open main AgentGuac window");
            cx.activate(true);
        });

    server_handle.shutdown();
    Ok(())
}
