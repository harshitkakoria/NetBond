#![allow(dead_code, unused_imports, unused_variables)]

mod config;
mod crypto;
mod protocol;
mod reorder;
mod scheduler;
mod server;
mod tun;

use clap::Parser;
use config::ServerConfig;
use log::info;
use server::ServerEngine;

#[derive(Parser, Debug)]
#[command(name = "netbond-server", version = "0.1.0", about = "NetBond Linux VPS Server Daemon")]
struct ServerCli {
    #[arg(short, long, default_value = "51820", help = "UDP listen port")]
    port: u16,

    #[arg(short, long, default_value = "netbond_secret_key_change_me_to_random_32_bytes", help = "Encryption pre-shared key (passphrase or hex)")]
    key: String,

    #[arg(long, default_value = "10.8.0.1", help = "Server TUN virtual IP address")]
    tun_ip: String,

    #[arg(long, default_value = "tun0", help = "Virtual TUN adapter name")]
    tun_name: String,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

    let cli = ServerCli::parse();

    println!("============================================================");
    println!("  🌐 NetBond Server Daemon v0.1.0");
    println!("  Listening on UDP port: {}", cli.port);
    println!("  TUN Virtual IP:        {}", cli.tun_ip);
    println!("  Encryption:            ChaCha20-Poly1305 AEAD");
    println!("============================================================");

    let mut cfg = ServerConfig::load_or_default();
    cfg.listen_port = cli.port;
    cfg.encryption_key = cli.key;
    cfg.tun_ip = cli.tun_ip;
    cfg.tun_name = cli.tun_name;

    let engine = ServerEngine::new(cfg);
    if let Err(e) = engine.run().await {
        eprintln!("Server error: {}", e);
    }

    Ok(())
}
