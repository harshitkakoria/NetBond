use crate::config::{BondingMode, ClientConfig};
use crate::crypto::{CryptoEngine, TrafficDirection};
use crate::health::HealthMonitor;
use crate::net::{discover_physical_interfaces, NetworkInterface, RouteManager};
use crate::protocol::{
    current_time_ms, MessageType, PacketFlags, PacketHeader, HEADER_LEN, MAX_PACKET_SIZE, TAG_LEN,
};
use crate::reorder::JitterBuffer;
use crate::scheduler::{PacketScheduler, PathMetric};
use crate::tun::{create_tun_device, TunDevice};
use crossbeam_channel::{unbounded, Receiver, Sender};
use log::{error, info, warn};
use parking_lot::RwLock;
use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::net::UdpSocket as TokioUdpSocket;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClientState {
    Disconnected,
    Connecting,
    Active,
    Reconnecting,
    Error(String),
}

#[derive(Debug, Clone)]
pub struct EngineStats {
    pub state: ClientState,
    pub mode: BondingMode,
    pub total_tx_bytes_sec: f64,
    pub total_rx_bytes_sec: f64,
    pub active_interfaces_count: usize,
    pub path_metrics: Vec<PathMetric>,
    pub jitter_buffer_len: usize,
    pub duplicate_dropped: u64,
}

pub struct ClientEngine {
    config: Arc<RwLock<ClientConfig>>,
    running: Arc<AtomicBool>,
    state: Arc<RwLock<ClientState>>,
    health_monitor: Arc<HealthMonitor>,
    scheduler: Arc<RwLock<PacketScheduler>>,
    log_sender: Sender<String>,
    log_receiver: Receiver<String>,
}

impl ClientEngine {
    pub fn new(config: ClientConfig) -> Self {
        let (log_tx, log_rx) = unbounded();
        let mode = config.bonding_mode;
        Self {
            config: Arc::new(RwLock::new(config)),
            running: Arc::new(AtomicBool::new(false)),
            state: Arc::new(RwLock::new(ClientState::Disconnected)),
            health_monitor: Arc::new(HealthMonitor::new()),
            scheduler: Arc::new(RwLock::new(PacketScheduler::new(mode))),
            log_sender: log_tx,
            log_receiver: log_rx,
        }
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    pub fn state(&self) -> ClientState {
        self.state.read().clone()
    }

    pub fn log_receiver(&self) -> &Receiver<String> {
        &self.log_receiver
    }

    pub fn set_bonding_mode(&self, mode: BondingMode) {
        let mut cfg = self.config.write();
        cfg.bonding_mode = mode;
        self.scheduler.write().set_mode(mode);
        self.log(format!("Bonding mode switched to: {}", mode.display_name()));
    }

    fn log(&self, msg: String) {
        info!("{}", msg);
        let timestamp = chrono::Local::now().format("%H:%M:%S").to_string();
        let formatted = format!("[{}] {}", timestamp, msg);
        let _ = self.log_sender.send(formatted);
    }

    /// Snapshot live telemetry for the UI
    pub fn stats(&self) -> EngineStats {
        let path_metrics = self.health_monitor.get_path_metrics();
        let total_tx = path_metrics.iter().map(|p| p.tx_bytes_sec).sum();
        let total_rx = path_metrics.iter().map(|p| p.rx_bytes_sec).sum();
        let active_count = path_metrics.iter().filter(|p| p.is_active && p.is_healthy).count();

        EngineStats {
            state: self.state(),
            mode: self.scheduler.read().mode(),
            total_tx_bytes_sec: total_tx,
            total_rx_bytes_sec: total_rx,
            active_interfaces_count: active_count,
            path_metrics,
            jitter_buffer_len: 0,
            duplicate_dropped: 0,
        }
    }

    /// Start the network bonding client engine
    pub fn start(&self) -> Result<(), String> {
        if self.running.load(Ordering::SeqCst) {
            return Ok(());
        }

        self.running.store(true, Ordering::SeqCst);
        *self.state.write() = ClientState::Connecting;
        self.log("Starting NetBond Client Engine...".to_string());

        let config = self.config.read().clone();
        let running = self.running.clone();
        let state = self.state.clone();
        let health = self.health_monitor.clone();
        let scheduler = self.scheduler.clone();
        let log_tx = self.log_sender.clone();

        std::thread::spawn(move || {
            let rt = match tokio::runtime::Builder::new_multi_thread()
                .worker_threads(4)
                .enable_all()
                .build()
            {
                Ok(r) => r,
                Err(e) => {
                    let err = format!("Failed to create async runtime: {}", e);
                    error!("{}", err);
                    *state.write() = ClientState::Error(err.clone());
                    let _ = log_tx.send(err);
                    running.store(false, Ordering::SeqCst);
                    return;
                }
            };

            rt.block_on(async move {
                if let Err(e) = run_client_tunnel(config, running.clone(), state.clone(), health, scheduler, log_tx.clone()).await {
                    error!("Tunnel engine stopped with error: {}", e);
                    *state.write() = ClientState::Error(e.clone());
                    let _ = log_tx.send(format!("Error: {}", e));
                } else {
                    *state.write() = ClientState::Disconnected;
                    let _ = log_tx.send("NetBond tunnel stopped successfully.".to_string());
                }
                running.store(false, Ordering::SeqCst);
            });
        });

        Ok(())
    }

    /// Stop the bonding engine and restore system routes
    pub fn stop(&self) {
        self.log("Stopping NetBond engine and restoring routes...".to_string());
        self.running.store(false, Ordering::SeqCst);
        *self.state.write() = ClientState::Disconnected;
    }
}

async fn run_client_tunnel(
    config: ClientConfig,
    running: Arc<AtomicBool>,
    state: Arc<RwLock<ClientState>>,
    health: Arc<HealthMonitor>,
    scheduler: Arc<RwLock<PacketScheduler>>,
    log_tx: Sender<String>,
) -> Result<(), String> {
    let log = |msg: &str| {
        info!("{}", msg);
        let timestamp = chrono::Local::now().format("%H:%M:%S").to_string();
        let _ = log_tx.send(format!("[{}] {}", timestamp, msg));
    };

    // 1. Resolve Server Endpoint
    log(&format!("Resolving remote server: {}", config.server_endpoint()));
    let server_addrs: Vec<SocketAddr> = config
        .server_endpoint()
        .to_socket_addrs()
        .map_err(|e| format!("Failed to resolve server address {}: {}", config.server_endpoint(), e))?
        .collect();

    if server_addrs.is_empty() {
        return Err("No IP addresses found for server".to_string());
    }
    let server_addr = server_addrs[0];
    let server_ipv4 = match server_addr.ip() {
        std::net::IpAddr::V4(ip) => ip,
        _ => return Err("IPv6 server endpoints are currently unsupported".to_string()),
    };
    log(&format!("Connected server target: {}", server_addr));

    // 2. Discover Physical Interfaces
    log("Scanning physical network interfaces (Wi-Fi, Ethernet, Cellular)...");
    let physical_interfaces = discover_physical_interfaces();
    if physical_interfaces.is_empty() {
        return Err("No active physical network interfaces detected".to_string());
    }

    let mut valid_interfaces = Vec::new();
    for iface in physical_interfaces {
        if config.excluded_interfaces.contains(&iface.guid) {
            log(&format!("Skipping excluded adapter: {}", iface.name));
            continue;
        }
        log(&format!(
            "Found physical link: {} [{}] IP: {} Gateway: {:?}",
            iface.name,
            iface.interface_type.display_name(),
            iface.ip_addr,
            iface.gateway
        ));
        valid_interfaces.push(iface);
    }

    if valid_interfaces.is_empty() {
        return Err("All detected network interfaces are excluded".to_string());
    }

    // 3. Bind Dedicated UDP Sockets to each physical adapter
    let mut bound_sockets = HashMap::new();
    let mut path_tx_counters = HashMap::new();
    let mut path_rx_counters = HashMap::new();

    for iface in &valid_interfaces {
        match iface.create_bound_socket() {
            Ok(sock) => {
                let (tx, rx) = health.register_path(iface.id, format!("{} ({})", iface.name, iface.ip_addr));
                bound_sockets.insert(iface.id, Arc::new(sock));
                path_tx_counters.insert(iface.id, tx);
                path_rx_counters.insert(iface.id, rx);
            }
            Err(e) => {
                warn!("Failed to bind socket on interface '{}': {}", iface.name, e);
            }
        }
    }

    if bound_sockets.is_empty() {
        return Err("Could not bind UDP sockets to any physical network interface".to_string());
    }

    log(&format!("Successfully bound {} physical multi-path UDP channels", bound_sockets.len()));

    // 4. Create Virtual TUN Adapter (Wintun)
    let tun_ip: Ipv4Addr = config.tun_ip.parse().map_err(|e| format!("Invalid TUN IP: {}", e))?;
    let tun_netmask: Ipv4Addr = config.tun_netmask.parse().map_err(|e| format!("Invalid TUN Netmask: {}", e))?;
    let tun_gateway: Ipv4Addr = config.tun_gateway.parse().map_err(|e| format!("Invalid TUN Gateway: {}", e))?;

    log("Creating Wintun virtual network adapter (NetBond)...");
    let tun_device = Arc::new(create_tun_device("NetBond", tun_ip, tun_netmask, config.tun_mtu)?);
    log(&format!("Virtual adapter created (IP: {}/24, MTU: {})", tun_ip, config.tun_mtu));

    // 5. Configure Windows IP Routes
    let mut route_mgr = RouteManager::new(server_ipv4, tun_gateway, tun_device.if_index());
    for iface in &valid_interfaces {
        if let Some(gw) = iface.gateway {
            route_mgr.add_physical_bypass_route(gw, iface.if_index);
        }
    }

    log("Configuring Windows IP routes (WireGuard split default routing)...");
    if let Err(e) = route_mgr.apply_routes() {
        warn!("Route setup warning: {}", e);
    }

    // 6. Cryptographic Engine
    let crypto_tx = Arc::new(CryptoEngine::from_passphrase(&config.encryption_key, TrafficDirection::ClientToServer));
    let crypto_rx = Arc::new(CryptoEngine::from_passphrase(&config.encryption_key, TrafficDirection::ServerToClient));
    log("ChaCha20-Poly1305 AEAD encryption initialized.");

    // 7. Jitter Buffer
    let jitter_buffer = Arc::new(RwLock::new(JitterBuffer::new(config.jitter_buffer_timeout_ms, 1024)));

    *state.write() = ClientState::Active;
    log(">>> NetBond Active! Traffic is now bonded across all connections <<<");

    // Spawn Inbound UDP Receiver tasks for each physical socket
    for (path_id, socket) in &bound_sockets {
        let sock = socket.clone();
        let pid = *path_id;
        let running_rx = running.clone();
        let crypto = crypto_rx.clone();
        let jb = jitter_buffer.clone();
        let tun = tun_device.clone();
        let health_rx = health.clone();
        let rx_counter = path_rx_counters.get(&pid).unwrap().clone();

        tokio::spawn(async move {
            let mut buf = vec![0u8; MAX_PACKET_SIZE];
            while running_rx.load(Ordering::Relaxed) {
                match sock.recv_from(&mut buf).await {
                    Ok((len, _from_addr)) => {
                        if len < HEADER_LEN {
                            continue;
                        }
                        rx_counter.fetch_add(len as u64, Ordering::Relaxed);

                        if let Ok(hdr) = PacketHeader::decode(&buf[0..HEADER_LEN]) {
                            match hdr.msg_type {
                                MessageType::Pong => {
                                    health_rx.record_pong_received(pid, hdr.timestamp_ms);
                                }
                                MessageType::Data => {
                                    let ciphertext = &buf[HEADER_LEN..len];
                                    let aad = &buf[0..HEADER_LEN];
                                    if let Ok(plaintext) = crypto.decrypt(
                                        TrafficDirection::ServerToClient,
                                        hdr.path_id,
                                        hdr.seq_num,
                                        aad,
                                        ciphertext,
                                    ) {
                                        let ready_packets = jb.write().push(hdr.seq_num, plaintext);
                                        for pkt in ready_packets {
                                            let _ = tun.write_packet(&pkt);
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    Err(_) => {
                        tokio::time::sleep(Duration::from_millis(5)).await;
                    }
                }
            }
        });
    }

    // Spawn Health Probe & Jitter Buffer flush timer task
    let running_probe = running.clone();
    let health_probe = health.clone();
    let sockets_probe = bound_sockets.clone();
    let jb_flush = jitter_buffer.clone();
    let tun_flush = tun_device.clone();

    tokio::spawn(async move {
        let mut ping_ticker = tokio::time::interval(Duration::from_millis(config.ping_interval_ms));
        let mut speed_ticker = tokio::time::interval(Duration::from_secs(1));
        let mut jitter_ticker = tokio::time::interval(Duration::from_millis(10));

        let mut ping_seq = 1u64;

        while running_probe.load(Ordering::Relaxed) {
            tokio::select! {
                _ = ping_ticker.tick() => {
                    let now_ms = current_time_ms();
                    let mut hdr_buf = [0u8; HEADER_LEN];
                    for (&pid, sock) in &sockets_probe {
                        let hdr = PacketHeader::new(MessageType::Ping, pid, PacketFlags::NONE, ping_seq, now_ms, 0);
                        if hdr.encode(&mut hdr_buf).is_ok() {
                            let _ = sock.send_to(&hdr_buf, server_addr).await;
                            health_probe.record_ping_sent(pid);
                        }
                    }
                    ping_seq += 1;
                }
                _ = speed_ticker.tick() => {
                    health_probe.tick();
                }
                _ = jitter_ticker.tick() => {
                    let timed_out = jb_flush.write().flush_timed_out();
                    for pkt in timed_out {
                        let _ = tun_flush.write_packet(&pkt);
                    }
                }
            }
        }
    });

    // Main Outbound Loop: TUN Read -> Scheduler -> Encrypt -> UDP Socket Send
    let tun_out = tun_device.clone();
    let running_out = running.clone();
    let sched_out = scheduler.clone();
    let health_out = health.clone();
    let crypto_out = crypto_tx.clone();
    let sockets_out = bound_sockets.clone();
    let tx_counters_out = path_tx_counters.clone();

    // Blocking TUN reading in dedicated OS thread for zero-latency Wintun ring interaction
    let (tun_tx, mut tun_rx) = tokio::sync::mpsc::channel::<Vec<u8>>(1024);
    std::thread::spawn(move || {
        while running_out.load(Ordering::Relaxed) {
            match tun_out.read_packet() {
                Ok(pkt) => {
                    if tun_tx.blocking_send(pkt).is_err() {
                        break;
                    }
                }
                Err(_) => {
                    std::thread::sleep(Duration::from_millis(2));
                }
            }
        }
    });

    while running.load(Ordering::Relaxed) {
        if let Some(packet) = tun_rx.recv().await {
            let metrics = health_out.get_path_metrics();
            let scheduled_paths = sched_out.read().schedule(&metrics);

            let seq = sched_out.read().next_seq();
            let now_ms = current_time_ms();

            for scheduled in scheduled_paths {
                if let Some(sock) = sockets_out.get(&scheduled.path_id) {
                    let payload_len = (packet.len() + TAG_LEN) as u16;
                    let hdr = PacketHeader::new(
                        MessageType::Data,
                        scheduled.path_id,
                        scheduled.flags,
                        seq,
                        now_ms,
                        payload_len,
                    );

                    let mut send_buf = vec![0u8; HEADER_LEN + packet.len() + TAG_LEN];
                    if hdr.encode(&mut send_buf[0..HEADER_LEN]).is_ok() {
                        let aad = &send_buf[0..HEADER_LEN].to_vec();
                        if let Ok(ciphertext) = crypto_out.encrypt(scheduled.path_id, seq, aad, &packet) {
                            send_buf[HEADER_LEN..HEADER_LEN + ciphertext.len()].copy_from_slice(&ciphertext);
                            let total_len = HEADER_LEN + ciphertext.len();

                            let _ = sock.send_to(&send_buf[0..total_len], server_addr).await;

                            if let Some(counter) = tx_counters_out.get(&scheduled.path_id) {
                                counter.fetch_add(total_len as u64, Ordering::Relaxed);
                            }
                        }
                    }
                }
            }
        } else {
            break;
        }
    }

    // Teardown: Routes and Adapter automatically drop and clean up
    route_mgr.cleanup_routes();
    tun_device.close();
    log("NetBond client tunnel successfully stopped and routes cleaned up.");

    Ok(())
}
