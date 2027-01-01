use std::net::SocketAddr;
use std::path::PathBuf;
use versyxdesk_core::agent::runner::AGENT_RUNNER;
use versyxdesk_core::desktop::discovery::enumerate_host_pairing_addresses;
use versyxdesk_core::desktop::qr::encode_qr_matrix;
use versyxdesk_core::desktop::session_manager::SESSION_MANAGER;
use versyxdesk_core::server::companion::COMPANION_BRIDGE;
use versyxdesk_core::server::start_server;
use versyxdesk_core::store::config::{CONFIG_STORE, sanitize_companion_bind_addr};

#[derive(Debug, PartialEq, Eq)]
struct ServerCliArgs {
    host: String,
    port: u16,
    web_dist: Option<PathBuf>,
    companion_bridge: Option<bool>,
    companion_bind: Option<String>,
    companion_port: Option<u16>,
    companion_pair: Option<String>,
    companion_list_devices: bool,
    companion_revoke: Option<String>,
    show_help: bool,
    show_version: bool,
    show_licenses: bool,
}

fn parse_env_bool(raw: &str) -> Option<bool> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" => Some(false),
        _ => None,
    }
}

fn parse_cli_args_from<I, S>(
    iter: I,
    default_host: String,
    default_port: u16,
    default_web_dist: Option<PathBuf>,
    default_companion_bridge: Option<bool>,
    default_companion_bind: Option<String>,
    default_companion_port: Option<u16>,
) -> ServerCliArgs
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    let mut out = ServerCliArgs {
        host: default_host,
        port: default_port,
        web_dist: default_web_dist,
        companion_bridge: default_companion_bridge,
        companion_bind: default_companion_bind,
        companion_port: default_companion_port,
        companion_pair: None,
        companion_list_devices: false,
        companion_revoke: None,
        show_help: false,
        show_version: false,
        show_licenses: false,
    };

    let mut args = iter.into_iter().map(Into::into);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => out.show_help = true,
            "-V" | "--version" => out.show_version = true,
            "--license" | "--licenses" => out.show_licenses = true,
            "--host" => {
                if let Some(v) = args.next() {
                    out.host = v;
                }
            }
            "--port" => {
                if let Some(v) = args.next()
                    && let Ok(p) = v.parse()
                {
                    out.port = p;
                }
            }
            "--web-dist" => {
                if let Some(v) = args.next() {
                    out.web_dist = Some(PathBuf::from(v));
                }
            }
            "--companion-bridge" => out.companion_bridge = Some(true),
            "--no-companion-bridge" => out.companion_bridge = Some(false),
            "--companion-bind" => {
                if let Some(v) = args.next() {
                    out.companion_bind = Some(v);
                }
            }
            "--companion-port" => {
                if let Some(v) = args.next()
                    && let Ok(p) = v.parse()
                {
                    out.companion_port = Some(p);
                }
            }
            "--companion-pair" => {
                if let Some(v) = args.next() {
                    out.companion_pair = Some(v);
                }
            }
            "--companion-list-devices" => out.companion_list_devices = true,
            "--companion-revoke" => {
                if let Some(v) = args.next() {
                    out.companion_revoke = Some(v);
                }
            }
            _ => {}
        }
    }
    out
}

fn print_help() {
    println!(
        "VersyxDesk Headless Server v{} — Versyx Digital (Apache-2.0 License)\n\n\
         USAGE:\n  versyxdesk-server [OPTIONS]\n\n\
         OPTIONS:\n  \
           --host <IP>                 Local HTTP/WS/MCP bind address (default: 127.0.0.1 or $HOST)\n  \
           --port <PORT>               Local HTTP/WS/MCP port (default: 4680 or $PORT)\n  \
           --web-dist <DIR>            Optional static web UI directory\n  \
           --companion-bridge          Enable opt-in TLS 1.3 Mobile Companion Bridge for this run\n  \
           --no-companion-bridge       Disable Mobile Companion Bridge for this run\n  \
           --companion-bind <IP>       Companion Bridge bind IP (default: config or 127.0.0.1)\n  \
           --companion-port <PORT>     Companion Bridge TLS 1.3 port (default: config or 4686)\n  \
           --companion-pair <LABEL>    Mint a revocable mobile device token, print pairing URI/QR, and exit\n  \
           --companion-list-devices    List paired mobile companion devices (sanitized) and exit\n  \
           --companion-revoke <ID>     Revoke a paired mobile device by ID and exit\n  \
           --licenses                  Print VersyxDesk and third-party open-source licenses\n  \
           -V, --version               Print server version\n  \
           -h, --help                  Show this help message",
        versyxdesk_core::core_version()
    );
}

fn resolve_pairing_host_for_cli(bind_ip: &str, port: u16) -> String {
    if let Ok(ip) = bind_ip.parse::<std::net::IpAddr>() {
        let addrs = enumerate_host_pairing_addresses(SocketAddr::new(ip, port));
        if let Some(first) = addrs.first() {
            return first.ip.clone();
        }
    }
    bind_ip.to_string()
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let default_host = std::env::var("HOST").unwrap_or_else(|_| "127.0.0.1".to_string());
    let default_port: u16 = std::env::var("PORT")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(4680);
    let default_web_dist: Option<PathBuf> = std::env::var("VERSYXDESK_WEB_DIST")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from);
    let default_companion_bridge = std::env::var("VERSYXDESK_COMPANION_BRIDGE")
        .ok()
        .and_then(|v| parse_env_bool(&v));
    let default_companion_bind = std::env::var("VERSYXDESK_COMPANION_BIND")
        .ok()
        .filter(|s| !s.trim().is_empty());
    let default_companion_port = std::env::var("VERSYXDESK_COMPANION_PORT")
        .ok()
        .and_then(|s| s.parse::<u16>().ok());

    let cli = parse_cli_args_from(
        std::env::args().skip(1),
        default_host,
        default_port,
        default_web_dist,
        default_companion_bridge,
        default_companion_bind,
        default_companion_port,
    );

    if cli.show_help {
        print_help();
        return Ok(());
    }
    if cli.show_version {
        println!(
            "VersyxDesk-Server v{} (Apache-2.0 License)",
            versyxdesk_core::core_version()
        );
        return Ok(());
    }
    if cli.show_licenses {
        versyxdesk_core::licenses::write_licenses_to_stdout();
        return Ok(());
    }

    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info,quinn_udp=error")),
        )
        .init();

    if CONFIG_STORE.is_vault_locked() {
        if let Ok(pass) = std::env::var("VERSYXDESK_VAULT_PASSPHRASE")
            && !pass.is_empty()
        {
            match CONFIG_STORE.unlock_vault_with_passphrase(&pass) {
                Ok(_) => tracing::info!("Unlocked VersyxDesk vault via VERSYXDESK_VAULT_PASSPHRASE."),
                Err(err) => tracing::warn!(
                    "Failed unlocking VersyxDesk vault via VERSYXDESK_VAULT_PASSPHRASE: {err}"
                ),
            }
        } else {
            tracing::warn!(
                "VersyxDesk vault is locked; /api/*, /mcp, and Mobile Companion Bridge endpoints will return 423 Locked until unlocked (set VERSYXDESK_VAULT_PASSPHRASE for passphrase-mode headless servers)."
            );
        }
    }

    // One-shot Companion Bridge management CLI actions (strictly local).
    if cli.companion_list_devices {
        let cfg = CONFIG_STORE.get_sanitized_companion_bridge_config();
        println!(
            "Mobile Companion Bridge: {} ({}:{}) — {} paired device(s)",
            if cfg.enabled { "enabled" } else { "disabled" },
            cfg.bind,
            cfg.port,
            cfg.device_count
        );
        for dev in &cfg.devices {
            println!(
                "  {}  {:<24}  {}  created={}  last_seen={}",
                dev.id,
                dev.label,
                dev.token_preview,
                dev.created_at,
                dev.last_used_at.as_deref().unwrap_or("never")
            );
        }
        return Ok(());
    }

    if let Some(ref revoke_id) = cli.companion_revoke {
        match COMPANION_BRIDGE.revoke_device(revoke_id) {
            Ok(true) => {
                println!("Revoked Mobile Companion device: {revoke_id}");
                return Ok(());
            }
            Ok(false) => {
                anyhow::bail!("Paired Mobile Companion device not found: {revoke_id}");
            }
            Err(err) => anyhow::bail!("{err}"),
        }
    }

    if let Some(ref label) = cli.companion_pair {
        let saved = CONFIG_STORE.get_companion_bridge_config();
        let bind_ip = match cli.companion_bind.as_deref() {
            Some(raw) => sanitize_companion_bind_addr(raw).map_err(anyhow::Error::msg)?,
            None => saved.bind.clone(),
        };
        let port = cli.companion_port.unwrap_or(saved.port);
        let pairing_host = resolve_pairing_host_for_cli(&bind_ip, port);
        let tunnel_ssh = bind_ip == "127.0.0.1" || bind_ip == "::1";
        let (info, uri) = COMPANION_BRIDGE
            .pair_new_device_with_target(label, &pairing_host, port, tunnel_ssh)
            .map_err(anyhow::Error::msg)?;
        println!("Paired Mobile Companion device: {} ({})", info.label, info.id);
        println!("WARNING: The pairing URI and QR code below contain a live secret device token.");
        println!("Pairing URI:\n{}\n", uri.as_str());
        if let Ok(matrix) = encode_qr_matrix(uri.as_str()) {
            println!("{}", matrix.render_terminal_utf8());
        }
        return Ok(());
    }

    let handle = start_server(&cli.host, cli.port, cli.web_dist).await?;
    tracing::info!(
        "VersyxDesk headless server listening on http://{} (MCP: /mcp)",
        handle.local_addr
    );

    let saved_cb = CONFIG_STORE.get_companion_bridge_config();
    let cb_enabled = cli.companion_bridge.unwrap_or(saved_cb.enabled);
    if cb_enabled {
        let cb_bind = match cli.companion_bind.as_deref() {
            Some(raw) => sanitize_companion_bind_addr(raw).map_err(anyhow::Error::msg)?,
            None => saved_cb.bind,
        };
        let cb_port = cli.companion_port.unwrap_or(saved_cb.port);
        if cb_port < 1024 || cb_port == handle.local_addr.port() {
            tracing::error!(
                "Skipping Mobile Companion Bridge startup: invalid or colliding port {cb_port}"
            );
        } else {
            let status = COMPANION_BRIDGE
                .apply_explicit_config(true, cb_bind, cb_port, false)
                .await;
            if let Some(err) = status.last_error {
                tracing::error!("Mobile Companion Bridge failed to start: {err}");
            }
        }
    }

    tokio::signal::ctrl_c().await?;
    tracing::info!("Shutting down VersyxDesk server and disposing active sessions...");
    COMPANION_BRIDGE.shutdown();
    versyxdesk_core::desktop::watchers::REGION_WATCHER_MANAGER.clear_all();
    versyxdesk_core::fleet::FLEET_DISPATCHER.cancel_all();
    AGENT_RUNNER.stop_all_runs();
    SESSION_MANAGER.dispose_all_async().await;
    handle.shutdown();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_server_cli_flags_cover_info_bind_and_companion_options() {
        let help = parse_cli_args_from(["--help"], "127.0.0.1".into(), 4680, None, None, None, None);
        assert!(help.show_help);
        assert!(!help.show_version);
        assert!(!help.show_licenses);

        let short_help =
            parse_cli_args_from(["-h"], "127.0.0.1".into(), 4680, None, None, None, None);
        assert!(short_help.show_help);

        let ver = parse_cli_args_from(["-V"], "127.0.0.1".into(), 4680, None, None, None, None);
        assert!(ver.show_version);

        let ver_long =
            parse_cli_args_from(["--version"], "127.0.0.1".into(), 4680, None, None, None, None);
        assert!(ver_long.show_version);

        let lic =
            parse_cli_args_from(["--licenses"], "127.0.0.1".into(), 4680, None, None, None, None);
        assert!(lic.show_licenses);

        let lic_singular =
            parse_cli_args_from(["--license"], "127.0.0.1".into(), 4680, None, None, None, None);
        assert!(lic_singular.show_licenses);

        let bind = parse_cli_args_from(
            [
                "--host",
                "192.0.2.10",
                "--port",
                "4691",
                "--web-dist",
                "dist",
                "--companion-bridge",
                "--companion-bind",
                "0.0.0.0",
                "--companion-port",
                "4686",
            ],
            "127.0.0.1".into(),
            4680,
            None,
            None,
            None,
            None,
        );
        assert_eq!(bind.host, "192.0.2.10");
        assert_eq!(bind.port, 4691);
        assert_eq!(bind.web_dist, Some(PathBuf::from("dist")));
        assert_eq!(bind.companion_bridge, Some(true));
        assert_eq!(bind.companion_bind.as_deref(), Some("0.0.0.0"));
        assert_eq!(bind.companion_port, Some(4686));
        assert!(!bind.show_help && !bind.show_version && !bind.show_licenses);

        let pair = parse_cli_args_from(
            ["--companion-pair", "Pixel 9", "--no-companion-bridge"],
            "127.0.0.1".into(),
            4680,
            None,
            Some(true),
            None,
            None,
        );
        assert_eq!(pair.companion_pair.as_deref(), Some("Pixel 9"));
        assert_eq!(pair.companion_bridge, Some(false));

        let mgmt = parse_cli_args_from(
            ["--companion-list-devices", "--companion-revoke", "cdev-abcd1234"],
            "127.0.0.1".into(),
            4680,
            None,
            None,
            None,
            None,
        );
        assert!(mgmt.companion_list_devices);
        assert_eq!(mgmt.companion_revoke.as_deref(), Some("cdev-abcd1234"));
    }
}
