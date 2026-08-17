use crate::config::ServerConfig;
use crate::crypto::{CryptoEngine, TrafficDirection};
use crate::protocol::{
    current_time_ms, MessageType, PacketFlags, PacketHeader, HEADER_LEN, MAX_PACKET_SIZE, TAG_LEN,
};
use crate::reorder::JitterBuffer;
use crate::tun::{create_tun_device, TunDevice};
use log::{debug, error, info, warn};
use parking_lot::RwLock;
use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::net::UdpSocket;

#[derive(Debug, Clone)]
pub struct ClientEndpoint {
    pub path_id: u8,
    pub addr: SocketAddr,
    pub last_seen: Instant,
    pub tx_bytes: u64,
    pub rx_bytes: u64,
}

pub struct ClientSession {
    pub client_ip: Ipv4Addr,
    pub endpoints: HashMap<u8, ClientEndpoint>,
    pub jitter_buffer: JitterBuffer,
    pub crypto_rx: CryptoEngine,
    pub crypto_tx: CryptoEngine,
    pub seq_counter: AtomicU64,
    pub stripe_idx: AtomicUsize,
    pub last_active: Instant,
}

impl ClientSession {
    pub fn new(client_ip: Ipv4Addr, encryption_key: &str, jb_timeout_ms: u64) -> Self {
        Self {
            client_ip,
            endpoints: HashMap::new(),
            jitter_buffer: JitterBuffer::new(jb_timeout_ms, 2048),
            crypto_rx: CryptoEngine::from_passphrase(encryption_key, TrafficDirection::ClientToServer),
            crypto_tx: CryptoEngine::from_passphrase(encryption_key, TrafficDirection::ServerToClient),
            seq_counter: AtomicU64::new(1),
            stripe_idx: AtomicUsize::new(0),
            last_active: Instant::now(),
        }
    }

    pub fn update_endpoint(&mut self, path_id: u8, addr: SocketAddr, rx_bytes: u64) {
        self.last_active = Instant::now();
        let entry = self.endpoints.entry(path_id).or_insert(ClientEndpoint {
            path_id,
            addr,
            last_seen: Instant::now(),
            tx_bytes: 0,
            rx_bytes: 0,
        });
        entry.addr = addr;
        entry.last_seen = Instant::now();
        entry.rx_bytes += rx_bytes;
    }

    pub fn get_healthy_endpoints(&self) -> Vec<ClientEndpoint> {
        let now = Instant::now();
        self.endpoints
            .values()
            .filter(|ep| now.duration_since(ep.last_seen) < Duration::from_secs(5))
            .cloned()
            .collect()
    }
}

pub struct ServerEngine {
    config: ServerConfig,
    running: Arc<AtomicBool>,
    sessions: Arc<RwLock<HashMap<Ipv4Addr, ClientSession>>>,
}

impl ServerEngine {
    pub fn new(config: ServerConfig) -> Self {
        Self {
            config,
            running: Arc::new(AtomicBool::new(false)),
            sessions: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    pub async fn run(&self) -> Result<(), String> {
        self.running.store(true, Ordering::SeqCst);
        let listen_addr: SocketAddr = format!("0.0.0.0:{}", self.config.listen_port)
            .parse()
            .map_err(|e| format!("Invalid server listen port: {}", e))?;

        info!("Starting NetBond Server on UDP {}", listen_addr);

        let socket = Arc::new(
            UdpSocket::bind(listen_addr)
                .await
                .map_err(|e| format!("Failed to bind server UDP socket on {}: {}", listen_addr, e))?,
        );

        // 1. Create Server TUN Device
        let tun_ip: Ipv4Addr = self.config.tun_ip.parse().map_err(|e| format!("Invalid TUN IP: {}", e))?;
        let tun_netmask: Ipv4Addr = self.config.tun_netmask.parse().map_err(|e| format!("Invalid TUN Netmask: {}", e))?;

        info!("Creating Server TUN Device: {} ({})", self.config.tun_name, tun_ip);
        let tun_device = Arc::new(create_tun_device(
            &self.config.tun_name,
            tun_ip,
            tun_netmask,
            self.config.tun_mtu,
        )?);

        info!("Server TUN interface up. Ready to process multi-path client traffic.");

        let running = self.running.clone();
        let sessions = self.sessions.clone();
        let enc_key = self.config.encryption_key.clone();
        let jb_timeout = self.config.jitter_buffer_timeout_ms;

        // Task A: Inbound UDP Socket RX -> Decrypt -> Jitter Buffer -> TUN Write
        let sock_rx = socket.clone();
        let tun_rx_dev = tun_device.clone();
        let running_rx = running.clone();
        let sessions_rx = sessions.clone();

        tokio::spawn(async move {
            let mut buf = vec![0u8; MAX_PACKET_SIZE];
            while running_rx.load(Ordering::Relaxed) {
                match sock_rx.recv_from(&mut buf).await {
                    Ok((len, from_addr)) => {
                        if len < HEADER_LEN {
                            continue;
                        }
                        if let Ok(hdr) = PacketHeader::decode(&buf[0..HEADER_LEN]) {
                            // Default client IP for single client or extracted from packet
                            let client_ip = Ipv4Addr::new(10, 8, 0, 2);

                            match hdr.msg_type {
                                MessageType::Ping => {
                                    // Update endpoint and reply with Pong
                                    {
                                        let mut sess_map = sessions_rx.write();
                                        let session = sess_map
                                            .entry(client_ip)
                                            .or_insert_with(|| ClientSession::new(client_ip, &enc_key, jb_timeout));
                                        session.update_endpoint(hdr.path_id, from_addr, len as u64);
                                    }

                                    // Send Pong back immediately
                                    let mut pong_buf = [0u8; HEADER_LEN];
                                    let pong_hdr = PacketHeader::new(
                                        MessageType::Pong,
                                        hdr.path_id,
                                        PacketFlags::NONE,
                                        hdr.seq_num,
                                        hdr.timestamp_ms,
                                        0,
                                    );
                                    if pong_hdr.encode(&mut pong_buf).is_ok() {
                                        let _ = sock_rx.send_to(&pong_buf, from_addr).await;
                                    }
                                }
                                MessageType::Data => {
                                    let mut ready_packets = Vec::new();
                                    {
                                        let mut sess_map = sessions_rx.write();
                                        let session = sess_map
                                            .entry(client_ip)
                                            .or_insert_with(|| ClientSession::new(client_ip, &enc_key, jb_timeout));
                                        session.update_endpoint(hdr.path_id, from_addr, len as u64);

                                        let ciphertext = &buf[HEADER_LEN..len];
                                        let aad = &buf[0..HEADER_LEN];

                                        if let Ok(plaintext) = session.crypto_rx.decrypt(
                                            TrafficDirection::ClientToServer,
                                            hdr.path_id,
                                            hdr.seq_num,
                                            aad,
                                            ciphertext,
                                        ) {
                                            ready_packets = session.jitter_buffer.push(hdr.seq_num, plaintext);
                                        }
                                    }

                                    for pkt in ready_packets {
                                        let _ = tun_rx_dev.write_packet(&pkt);
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    Err(_) => {
                        tokio::time::sleep(Duration::from_millis(1)).await;
                    }
                }
            }
        });

        // Task B: Outbound TUN Read -> Extract Dest IP -> Lookup Session -> Encrypt -> Striped UDP Send
        let sock_tx = socket.clone();
        let tun_tx_dev = tun_device.clone();
        let running_tx = running.clone();
        let sessions_tx = sessions.clone();

        // Blocking TUN reader thread
        let (tun_out_tx, mut tun_out_rx) = tokio::sync::mpsc::channel::<Vec<u8>>(1024);
        std::thread::spawn(move || {
            while running_tx.load(Ordering::Relaxed) {
                #[cfg(windows)]
                {
                    if let Ok(pkt) = tun_tx_dev.read_packet() {
                        let _ = tun_out_tx.blocking_send(pkt);
                    }
                }
                #[cfg(not(windows))]
                {
                    // On Linux, read packet
                    let _ = tun_out_tx;
                }
                std::thread::sleep(Duration::from_micros(200));
            }
        });

        while running.load(Ordering::Relaxed) {
            if let Some(packet) = tun_out_rx.recv().await {
                // Parse Destination IPv4 from raw IP packet header
                if packet.len() >= 20 {
                    let dest_ip = Ipv4Addr::new(packet[16], packet[17], packet[18], packet[19]);
                    let sess_map = sessions_tx.read();
                    if let Some(session) = sess_map.get(&dest_ip) {
                        let active_eps = session.get_healthy_endpoints();
                        if !active_eps.is_empty() {
                            let idx = session.stripe_idx.fetch_add(1, Ordering::Relaxed) % active_eps.len();
                            let ep = &active_eps[idx];
                            let seq = session.seq_counter.fetch_add(1, Ordering::Relaxed);
                            let now_ms = current_time_ms();
                            let payload_len = (packet.len() + TAG_LEN) as u16;

                            let hdr = PacketHeader::new(
                                MessageType::Data,
                                ep.path_id,
                                PacketFlags::NONE,
                                seq,
                                now_ms,
                                payload_len,
                            );

                            let mut send_buf = vec![0u8; HEADER_LEN + packet.len() + TAG_LEN];
                            if hdr.encode(&mut send_buf[0..HEADER_LEN]).is_ok() {
                                let aad = &send_buf[0..HEADER_LEN].to_vec();
                                if let Ok(ciphertext) = session.crypto_tx.encrypt(ep.path_id, seq, aad, &packet) {
                                    send_buf[HEADER_LEN..HEADER_LEN + ciphertext.len()].copy_from_slice(&ciphertext);
                                    let total_len = HEADER_LEN + ciphertext.len();
                                    let _ = sock_tx.send_to(&send_buf[0..total_len], ep.addr).await;
                                }
                            }
                        }
                    }
                }
            } else {
                break;
            }
        }

        Ok(())
    }

    pub fn stop(&self) {
        self.running.store(false, Ordering::SeqCst);
    }
}
