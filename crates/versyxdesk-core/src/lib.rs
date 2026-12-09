pub mod agent;
pub mod desktop;
pub mod mcp;
pub mod server;
pub mod store;
pub mod types;

pub fn core_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}
