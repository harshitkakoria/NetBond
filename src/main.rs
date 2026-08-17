#![allow(dead_code, unused_imports, unused_variables)]

mod cli;
mod client;
mod config;
mod crypto;
mod health;
mod local;
mod net;
mod protocol;
mod reorder;
mod scheduler;
mod server;
mod tun;
mod ui;

use clap::Parser;
use cli::CliArgs;
use config::{BondingMode, ClientConfig, OperationMode, ServerConfig};
use local::LocalMultiWanEngine;
use net::SystemProxyManager;
use log::{error, info, warn};
use net::{discover_physical_interfaces, register_exit_route_cleanup};
use std::net::Ipv4Addr;
use std::sync::Arc;
use ui::NetBondApp;

fn is_running_as_admin() -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::Shell::IsUserAnAdmin;
        unsafe { IsUserAnAdmin() != 0 }
    }
    #[cfg(not(windows))]
    {
        true
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

    let args = CliArgs::parse();

    // 1. List Interfaces mode
    if args.list_interfaces {
        println!("============================================================");
        println!("  🌐 NetBond - Detected Physical Network Interfaces");
        println!("============================================================");
        let ifaces = discover_physical_interfaces();
        if ifaces.is_empty() {
            println!("No active physical adapters detected.");
        } else {
            for (idx, iface) in ifaces.iter().enumerate() {
                println!(
                    "[{}] {} {} (IP: {}, GW: {:?}, Up: {})",
                    idx + 1,
                    iface.interface_type.display_icon(),
                    iface.name,
                    iface.ip_addr,
                    iface.gateway,
                    iface.is_up
                );
                println!("    Description: {}", iface.description);
                println!("    GUID:        {}", iface.guid);
            }
        }
        return Ok(());
    }

    // Check Administrator Privileges (only needed for VPS Tunnel mode)
    if !args.local && !is_running_as_admin() {
        eprintln!("\n⚠️ NOTE: VPS Tunnel Mode requires Administrator privileges for virtual adapters and IP routes.");
        eprintln!("Local Multi-WAN Mode does NOT require admin. Use --local or select it in the GUI.\n");
    }

    // Register global exit route cleanup (only for VPS tunnel mode)
    if !args.local {
        let tun_gw: Ipv4Addr = "10.8.0.1".parse().unwrap();
        register_exit_route_cleanup(tun_gw, None);
    }

    // 2. Server Mode
    if args.server {
        let mut server_cfg = ServerConfig::load_or_default();
        if let Some(port) = args.port {
            server_cfg.listen_port = port;
        }
        if let Some(key) = args.key {
            server_cfg.encryption_key = key;
        }

        println!("============================================================");
        println!("  🌐 Starting NetBond Server on port {}", server_cfg.listen_port);
        println!("============================================================");

        let rt = tokio::runtime::Runtime::new()?;
        rt.block_on(async {
            let engine = server::ServerEngine::new(server_cfg);
            if let Err(e) = engine.run().await {
                error!("Server error: {}", e);
            }
        });
        return Ok(());
    }

    // 2b. Local Multi-WAN Headless Proxy Mode
    if args.local {
        let client_cfg = ClientConfig::load_or_default();
        let port = args.port.unwrap_or(client_cfg.local_proxy_port);
        println!("============================================================");
        println!("  ⚡ NetBond Local Multi-WAN Proxy v0.1.0");
        println!("  Proxy:  127.0.0.1:{}", port);
        println!("  Mode:   Connection Distribution (No VPS Required)");
        println!("============================================================");

        let engine = LocalMultiWanEngine::new(port, client_cfg.excluded_interfaces.clone());
        if let Err(e) = engine.start() {
            eprintln!("Failed to start proxy: {}", e);
            return Ok(());
        }

        let _ = ctrlc::set_handler(move || {
            SystemProxyManager::disable();
            std::process::exit(0);
        });

        println!("Proxy running on 127.0.0.1:{}. Press Ctrl+C to stop.", port);
        loop {
            std::thread::sleep(std::time::Duration::from_secs(2));
            let stats = engine.stats();
            println!(
                "Active: {} conns | ↓ {:.2} Mbps | ↑ {:.2} Mbps | Total: {}",
                stats.total_active_connections,
                (stats.total_rx_bytes_sec * 8.0) / 1_000_000.0,
                (stats.total_tx_bytes_sec * 8.0) / 1_000_000.0,
                stats.total_connections_serviced
            );
        }
    }

    // Load Client Configuration
    let mut client_cfg = ClientConfig::load_or_default();
    if let Some(host) = args.host {
        client_cfg.server_host = host;
    }
    if let Some(port) = args.port {
        client_cfg.server_port = port;
    }
    if let Some(key) = args.key {
        client_cfg.encryption_key = key;
    }
    if let Some(mode_str) = args.mode {
        match mode_str.to_lowercase().as_str() {
            "stripe" => client_cfg.bonding_mode = BondingMode::Stripe,
            "preferred" => client_cfg.bonding_mode = BondingMode::Preferred,
            "redundant" => client_cfg.bonding_mode = BondingMode::Redundant,
            _ => warn!("Unknown bonding mode: '{}', using default", mode_str),
        }
    }

    // 3. Headless CLI Client Mode
    if args.cli {
        println!("============================================================");
        println!("  🌐 NetBond CLI Client v0.1.0");
        println!("  Server:       {}", client_cfg.server_endpoint());
        println!("  Bonding Mode: {}", client_cfg.bonding_mode);
        println!("============================================================");

        let engine = Arc::new(client::ClientEngine::new(client_cfg));
        if let Err(e) = engine.start() {
            eprintln!("Failed to start client: {}", e);
            return Ok(());
        }

        // Keep running in console
        let running = std::sync::atomic::AtomicBool::new(true);
        while running.load(std::sync::atomic::Ordering::Relaxed) {
            std::thread::sleep(std::time::Duration::from_secs(1));
            let stats = engine.stats();
            println!(
                "Status: {:?} | Download: {:.2} Mbps | Upload: {:.2} Mbps | Active Links: {}",
                stats.state,
                (stats.total_rx_bytes_sec * 8.0) / 1_000_000.0,
                (stats.total_tx_bytes_sec * 8.0) / 1_000_000.0,
                stats.active_interfaces_count
            );
        }
        return Ok(());
    }

    // 4. Default: Launch Native Graphical UI
    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("NetBond - Windows Network Bonding")
            .with_inner_size([720.0, 780.0])
            .with_min_inner_size([640.0, 600.0]),
        ..Default::default()
    };

    eframe::run_native(
        "NetBond",
        native_options,
        Box::new(move |cc| Ok(Box::new(NetBondApp::new(cc, client_cfg)))),
    )?;

    Ok(())
}
