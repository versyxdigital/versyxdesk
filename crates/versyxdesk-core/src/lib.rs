pub mod agent;
pub mod desktop;
pub mod diagnostics;
pub mod fleet;
pub mod mcp;
pub mod playbooks;
pub mod recorder;
pub mod server;
pub mod store;
pub mod types;
pub mod updater;

pub fn core_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}
