use serde::{Deserialize, Serialize};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OperationMode {
    /// Local Multi-WAN connection distribution (No VPS required, SOCKS5/HTTP socket multiplexer)
    LocalMultiWan,
    /// Remote VPS tunneling for kernel-level full OS bonding via Wintun
    VpsTunnel,
}

impl OperationMode {
    pub fn display_name(&self) -> &'static str {
        match self {
            OperationMode::LocalMultiWan => "⚡ Local Multi-WAN Mode (No VPS Required)",
            OperationMode::VpsTunnel => "🌐 VPS Tunnel Mode (Full OS Bonding)",
        }
    }

    pub fn description(&self) -> &'static str {
        match self {
            OperationMode::LocalMultiWan => {
                "Distributes multi-connection traffic (browsers, Steam, download managers, torrents) across Wi-Fi, Ethernet, and Hotspot directly on your PC."
            }
            OperationMode::VpsTunnel => {
                "Captures all Windows IP traffic via kernel Wintun adapter and bonds packets through a companion Linux VPS server."
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BondingMode {
    /// Round-robin / weighted distribution across all healthy interfaces to maximize aggregated speed
    Stripe,
    /// Smart path selection: routes traffic via the lowest-latency, lowest-loss connection
    Preferred,
    /// Send duplicate packets over multiple connections for zero packet loss & minimal latency
    Redundant,
}

impl BondingMode {
    pub fn all() -> [BondingMode; 3] {
        [BondingMode::Stripe, BondingMode::Preferred, BondingMode::Redundant]
    }

    pub fn display_name(&self) -> &'static str {
        match self {
            BondingMode::Stripe => "STRIPE (Round-Robin Distribution)",
            BondingMode::Preferred => "PREFERRED (Lowest Latency Link)",
            BondingMode::Redundant => "REDUNDANT (Zero Loss Duplication)",
        }
    }

    pub fn description(&self) -> &'static str {
        match self {
            BondingMode::Stripe => "Distributes connections and packets across all active physical adapters.",
            BondingMode::Preferred => "Intelligently routes traffic to the fastest path with automatic seamless failover.",
            BondingMode::Redundant => "Sends duplicate packets over all connections. Perfect for gaming & VoIP.",
        }
    }
}

impl fmt::Display for BondingMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.display_name())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClientConfig {
    pub operation_mode: OperationMode,
    pub local_proxy_port: u16,
    pub auto_configure_system_proxy: bool,
    pub server_host: String,
    pub server_port: u16,
    pub encryption_key: String,
    pub bonding_mode: BondingMode,
    pub tun_ip: String,
    pub tun_gateway: String,
    pub tun_netmask: String,
    pub tun_mtu: u16,
    pub ping_interval_ms: u64,
    pub jitter_buffer_timeout_ms: u64,
    pub auto_reconnect: bool,
    pub excluded_interfaces: Vec<String>,
}

impl Default for ClientConfig {
    fn default() -> Self {
        Self {
            operation_mode: OperationMode::LocalMultiWan,
            local_proxy_port: 10808,
            auto_configure_system_proxy: true,
            server_host: "127.0.0.1".to_string(),
            server_port: 51820,
            encryption_key: "netbond_secret_key_change_me_to_random_32_bytes".to_string(),
            bonding_mode: BondingMode::Stripe,
            tun_ip: "10.8.0.2".to_string(),
            tun_gateway: "10.8.0.1".to_string(),
            tun_netmask: "255.255.255.0".to_string(),
            tun_mtu: 1420,
            ping_interval_ms: 500,
            jitter_buffer_timeout_ms: 35,
            auto_reconnect: true,
            excluded_interfaces: Vec::new(),
        }
    }
}

impl ClientConfig {
    pub fn config_file_path() -> PathBuf {
        if let Some(mut dir) = dirs_next_app_dir() {
            dir.push("client_config.json");
            dir
        } else {
            PathBuf::from("netbond_client_config.json")
        }
    }

    pub fn load_or_default() -> Self {
        let path = Self::config_file_path();
        if path.exists() {
            if let Ok(data) = fs::read_to_string(&path) {
                if let Ok(cfg) = serde_json::from_str(&data) {
                    return cfg;
                }
            }
        }
        let default_cfg = Self::default();
        let _ = default_cfg.save();
        default_cfg
    }

    pub fn save(&self) -> Result<(), std::io::Error> {
        let path = Self::config_file_path();
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let data = serde_json::to_string_pretty(self).map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
        fs::write(path, data)
    }

    pub fn server_endpoint(&self) -> String {
        format!("{}:{}", self.server_host, self.server_port)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerConfig {
    pub listen_port: u16,
    pub encryption_key: String,
    pub tun_name: String,
    pub tun_ip: String,
    pub tun_netmask: String,
    pub tun_mtu: u16,
    pub jitter_buffer_timeout_ms: u64,
    pub cleanup_stale_client_sec: u64,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            listen_port: 51820,
            encryption_key: "netbond_secret_key_change_me_to_random_32_bytes".to_string(),
            tun_name: "tun0".to_string(),
            tun_ip: "10.8.0.1".to_string(),
            tun_netmask: "255.255.255.0".to_string(),
            tun_mtu: 1420,
            jitter_buffer_timeout_ms: 35,
            cleanup_stale_client_sec: 30,
        }
    }
}

impl ServerConfig {
    pub fn config_file_path() -> PathBuf {
        PathBuf::from("netbond_server_config.json")
    }

    pub fn load_or_default() -> Self {
        let path = Self::config_file_path();
        if path.exists() {
            if let Ok(data) = fs::read_to_string(&path) {
                if let Ok(cfg) = serde_json::from_str(&data) {
                    return cfg;
                }
            }
        }
        let default_cfg = Self::default();
        let _ = default_cfg.save();
        default_cfg
    }

    pub fn save(&self) -> Result<(), std::io::Error> {
        let data = serde_json::to_string_pretty(self).map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
        fs::write(Self::config_file_path(), data)
    }
}

fn dirs_next_app_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        if let Ok(appdata) = std::env::var("APPDATA") {
            let mut p = PathBuf::from(appdata);
            p.push("NetBond");
            return Some(p);
        }
    }
    #[cfg(not(windows))]
    {
        if let Ok(home) = std::env::var("HOME") {
            let mut p = PathBuf::from(home);
            p.push(".config");
            p.push("netbond");
            return Some(p);
        }
    }
    None
}
