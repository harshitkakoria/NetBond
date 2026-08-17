use crate::net::{discover_physical_interfaces, NetworkInterface};
use crossbeam_channel::{unbounded, Receiver, Sender};
use log::{debug, error, info, warn};
use parking_lot::RwLock;
use socket2::{Domain, Protocol, Socket, Type};
use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

#[derive(Debug, Clone)]
pub struct InterfaceProxyStats {
    pub path_id: u8,
    pub name: String,
    pub ip_addr: Ipv4Addr,
    pub active_connections: usize,
    pub total_connections: u64,
    pub tx_bytes_sec: f64,
    pub rx_bytes_sec: f64,
    pub total_tx_bytes: u64,
    pub total_rx_bytes: u64,
}

#[derive(Debug, Clone)]
pub struct ProxyStats {
    pub is_running: bool,
    pub listen_port: u16,
    pub total_active_connections: usize,
    pub total_connections_serviced: u64,
    pub total_tx_bytes_sec: f64,
    pub total_rx_bytes_sec: f64,
    pub interfaces: Vec<InterfaceProxyStats>,
}

struct InterfaceTracker {
    path_id: u8,
    name: String,
    ip_addr: Ipv4Addr,
    active_conns: Arc<AtomicUsize>,
    total_conns: Arc<AtomicU64>,
    tx_bytes: Arc<AtomicU64>,
    rx_bytes: Arc<AtomicU64>,
    last_tx_snapshot: u64,
    last_rx_snapshot: u64,
    tx_bytes_sec: f64,
    rx_bytes_sec: f64,
}

pub struct LocalMultiWanEngine {
    listen_port: u16,
    running: Arc<AtomicBool>,
    trackers: Arc<RwLock<HashMap<u8, InterfaceTracker>>>,
    physical_interfaces: Arc<RwLock<Vec<NetworkInterface>>>,
    excluded_interfaces: Arc<RwLock<Vec<String>>>,
    round_robin_idx: Arc<AtomicUsize>,
    log_sender: Sender<String>,
    log_receiver: Receiver<String>,
    last_speed_tick: Arc<RwLock<Instant>>,
}

impl LocalMultiWanEngine {
    pub fn new(listen_port: u16, excluded_interfaces: Vec<String>) -> Self {
        let (log_tx, log_rx) = unbounded();
        Self {
            listen_port,
            running: Arc::new(AtomicBool::new(false)),
            trackers: Arc::new(RwLock::new(HashMap::new())),
            physical_interfaces: Arc::new(RwLock::new(Vec::new())),
            excluded_interfaces: Arc::new(RwLock::new(excluded_interfaces)),
            round_robin_idx: Arc::new(AtomicUsize::new(0)),
            log_sender: log_tx,
            log_receiver: log_rx,
            last_speed_tick: Arc::new(RwLock::new(Instant::now())),
        }
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    pub fn log_receiver(&self) -> &Receiver<String> {
        &self.log_receiver
    }

    pub fn set_excluded_interfaces(&self, excluded: Vec<String>) {
        *self.excluded_interfaces.write() = excluded;
    }

    fn log(&self, msg: String) {
        info!("{}", msg);
        let timestamp = chrono::Local::now().format("%H:%M:%S").to_string();
        let _ = self.log_sender.send(format!("[{}] {}", timestamp, msg));
    }

    /// Refresh physical interfaces and register trackers
    pub fn refresh_interfaces(&self) {
        let ifaces = discover_physical_interfaces();
        let excluded = self.excluded_interfaces.read().clone();
        let mut valid_ifaces = Vec::new();
        let mut trackers = self.trackers.write();

        for iface in &ifaces {
            if excluded.contains(&iface.guid) {
                continue;
            }

            // Ignore adapters that are down or have no default gateway.
            if !iface.is_up || iface.gateway.is_none() {
                continue;
            }
            if !trackers.contains_key(&iface.id) {
                trackers.insert(
                    iface.id,
                    InterfaceTracker {
                        path_id: iface.id,
                        name: iface.name.clone(),
                        ip_addr: iface.ip_addr,
                        active_conns: Arc::new(AtomicUsize::new(0)),
                        total_conns: Arc::new(AtomicU64::new(0)),
                        tx_bytes: Arc::new(AtomicU64::new(0)),
                        rx_bytes: Arc::new(AtomicU64::new(0)),
                        last_tx_snapshot: 0,
                        last_rx_snapshot: 0,
                        tx_bytes_sec: 0.0,
                        rx_bytes_sec: 0.0,
                    },
                );
            }
            valid_ifaces.push(iface.clone());
        }

        // If all interfaces were excluded, fall back to including all healthy physical interfaces
        if valid_ifaces.is_empty() {
            for iface in &ifaces {
                if iface.is_up && iface.gateway.is_some() {
                    if !trackers.contains_key(&iface.id) {
                        trackers.insert(
                            iface.id,
                            InterfaceTracker {
                                path_id: iface.id,
                                name: iface.name.clone(),
                                ip_addr: iface.ip_addr,
                                active_conns: Arc::new(AtomicUsize::new(0)),
                                total_conns: Arc::new(AtomicU64::new(0)),
                                tx_bytes: Arc::new(AtomicU64::new(0)),
                                rx_bytes: Arc::new(AtomicU64::new(0)),
                                last_tx_snapshot: 0,
                                last_rx_snapshot: 0,
                                tx_bytes_sec: 0.0,
                                rx_bytes_sec: 0.0,
                            },
                        );
                    }
                    valid_ifaces.push(iface.clone());
                }
            }
        }

        *self.physical_interfaces.write() = valid_ifaces;
    }

    /// Periodic tick to compute speed per interface
    pub fn tick(&self) {
        let mut trackers = self.trackers.write();
        let now = Instant::now();
        let mut last_tick = self.last_speed_tick.write();
        let elapsed = now.duration_since(*last_tick).as_secs_f64();
        if elapsed < 0.2 {
            return;
        }
        *last_tick = now;

        for (_, t) in trackers.iter_mut() {
            let curr_tx = t.tx_bytes.load(Ordering::Relaxed);
            let curr_rx = t.rx_bytes.load(Ordering::Relaxed);

            let diff_tx = curr_tx.saturating_sub(t.last_tx_snapshot);
            let diff_rx = curr_rx.saturating_sub(t.last_rx_snapshot);

            t.last_tx_snapshot = curr_tx;
            t.last_rx_snapshot = curr_rx;

            t.tx_bytes_sec = (diff_tx as f64) / elapsed;
            t.rx_bytes_sec = (diff_rx as f64) / elapsed;
        }
    }

    pub fn stats(&self) -> ProxyStats {
        self.tick();
        let trackers = self.trackers.read();
        let mut iface_stats = Vec::new();
        let mut total_active = 0;
        let mut total_serviced = 0;
        let mut total_tx_sec = 0.0;
        let mut total_rx_sec = 0.0;

        for t in trackers.values() {
            let active = t.active_conns.load(Ordering::Relaxed);
            let serviced = t.total_conns.load(Ordering::Relaxed);
            let tx_total = t.tx_bytes.load(Ordering::Relaxed);
            let rx_total = t.rx_bytes.load(Ordering::Relaxed);

            total_active += active;
            total_serviced += serviced;
            total_tx_sec += t.tx_bytes_sec;
            total_rx_sec += t.rx_bytes_sec;

            iface_stats.push(InterfaceProxyStats {
                path_id: t.path_id,
                name: t.name.clone(),
                ip_addr: t.ip_addr,
                active_connections: active,
                total_connections: serviced,
                tx_bytes_sec: t.tx_bytes_sec,
                rx_bytes_sec: t.rx_bytes_sec,
                total_tx_bytes: tx_total,
                total_rx_bytes: rx_total,
            });
        }

        ProxyStats {
            is_running: self.is_running(),
            listen_port: self.listen_port,
            total_active_connections: total_active,
            total_connections_serviced: total_serviced,
            total_tx_bytes_sec: total_tx_sec,
            total_rx_bytes_sec: total_rx_sec,
            interfaces: iface_stats,
        }
    }

    /// Start the Local Multi-WAN SOCKS5 & HTTP Proxy server
    pub fn start(&self) -> Result<(), String> {
        if self.running.load(Ordering::SeqCst) {
            return Ok(());
        }

        self.refresh_interfaces();
        let ifaces = self.physical_interfaces.read().clone();
        if ifaces.is_empty() {
            return Err("No active physical network adapters found to distribute connections.".to_string());
        }

        self.running.store(true, Ordering::SeqCst);
        let listen_port = self.listen_port;
        self.log(format!(
            "Starting Local Multi-WAN Proxy on 127.0.0.1:{} across {} physical adapters...",
            listen_port,
            ifaces.len()
        ));

        for iface in &ifaces {
            self.log(format!(
                "  -> Link #{} [{}] {} (IP: {})",
                iface.id,
                iface.interface_type.display_icon(),
                iface.name,
                iface.ip_addr
            ));
        }

        let running = self.running.clone();
        let trackers = self.trackers.clone();
        let physical_interfaces = self.physical_interfaces.clone();
        let round_robin = self.round_robin_idx.clone();
        let log_tx = self.log_sender.clone();

        std::thread::spawn(move || {
            let rt = match tokio::runtime::Builder::new_multi_thread()
                .worker_threads(4)
                .enable_all()
                .build()
            {
                Ok(r) => r,
                Err(e) => {
                    error!("Failed to create local proxy runtime: {}", e);
                    running.store(false, Ordering::SeqCst);
                    return;
                }
            };

            rt.block_on(async move {
                let bind_addr = format!("127.0.0.1:{}", listen_port);
                let listener = match TcpListener::bind(&bind_addr).await {
                    Ok(l) => l,
                    Err(e) => {
                        let err_msg = format!("Failed to bind local proxy listener on {}: {}", bind_addr, e);
                        error!("{}", err_msg);
                        let _ = log_tx.send(format!("[ERROR] {}", err_msg));
                        running.store(false, Ordering::SeqCst);
                        return;
                    }
                };

                info!("Local Multi-WAN Proxy server listening on {}", bind_addr);
                let _ = log_tx.send(format!("Proxy listening on {}. Distributing connections across all links.", bind_addr));

                while running.load(Ordering::Relaxed) {
                    tokio::select! {
                        accept_res = listener.accept() => {
                            match accept_res {
                                Ok((client_stream, client_addr)) => {
                                    let ifaces_guard = physical_interfaces.read().clone();
                                    if ifaces_guard.is_empty() {
                                        continue;
                                    }

                                    // Round-Robin Scheduler across healthy physical interfaces
                                    let idx = round_robin.fetch_add(1, Ordering::Relaxed) % ifaces_guard.len();
                                    let selected_iface = ifaces_guard[idx].clone();

                                    // Fetch tracker counters
                                    let (active_conns, total_conns, tx_bytes, rx_bytes) = {
                                        let trs = trackers.read();
                                        if let Some(t) = trs.get(&selected_iface.id) {
                                            (t.active_conns.clone(), t.total_conns.clone(), t.tx_bytes.clone(), t.rx_bytes.clone())
                                        } else {
                                            (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicU64::new(0)), Arc::new(AtomicU64::new(0)), Arc::new(AtomicU64::new(0)))
                                        }
                                    };

                                    tokio::spawn(async move {
                                        active_conns.fetch_add(1, Ordering::Relaxed);
                                        total_conns.fetch_add(1, Ordering::Relaxed);

                                        if let Err(e) = handle_proxy_client(
                                            client_stream,
                                            client_addr,
                                            selected_iface.clone(),
                                            tx_bytes.clone(),
                                            rx_bytes.clone(),
                                        ).await {
                                            error!(
                                                "Proxy connection from {} via {} ({}): {}",
                                                client_addr,
                                                selected_iface.name,
                                                selected_iface.ip_addr,
                                                e
                                            );
                                        }

                                        active_conns.fetch_sub(1, Ordering::Relaxed);
                                    });
                                }
                                Err(e) => {
                                    debug!("Accept error: {}", e);
                                    tokio::time::sleep(Duration::from_millis(5)).await;
                                }
                            }
                        }
                        _ = tokio::time::sleep(Duration::from_millis(100)) => {
                            if !running.load(Ordering::Relaxed) {
                                break;
                            }
                        }
                    }
                }

                info!("Local Multi-WAN Proxy stopped.");
            });
        });

        Ok(())
    }

    pub fn stop(&self) {
        self.log("Stopping Local Multi-WAN Proxy...".to_string());
        self.running.store(false, Ordering::SeqCst);
    }
}

/// Handle incoming client connection: auto-detects SOCKS5 vs HTTP CONNECT
async fn handle_proxy_client(
    client: TcpStream,
    _client_addr: SocketAddr,
    iface: NetworkInterface,
    tx_counter: Arc<AtomicU64>,
    rx_counter: Arc<AtomicU64>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let mut peek_buf = [0u8; 1];
    client.peek(&mut peek_buf).await?;

    if peek_buf[0] == 0x05 {
        // SOCKS5 Protocol
        handle_socks5(client, iface, tx_counter, rx_counter).await
    } else {
        // HTTP / HTTP CONNECT Protocol
        handle_http_proxy(client, iface, tx_counter, rx_counter).await
    }
}

/// SOCKS5 Handshake & Connection Handler (RFC 1928)
async fn handle_socks5(
    mut client: TcpStream,
    iface: NetworkInterface,
    tx_counter: Arc<AtomicU64>,
    rx_counter: Arc<AtomicU64>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    // 1. Version & Auth Negotiation
    let mut header = [0u8; 2];
    client.read_exact(&mut header).await?;
    let ver = header[0];
    let nmethods = header[1] as usize;

    if ver != 0x05 {
        return Err("Unsupported SOCKS version".into());
    }

    let mut methods = vec![0u8; nmethods];
    client.read_exact(&mut methods).await?;

    // Respond: SOCKS5, NO_AUTH (0x00)
    client.write_all(&[0x05, 0x00]).await?;

    // 2. Request Details
    let mut req_header = [0u8; 4];
    client.read_exact(&mut req_header).await?;
    let cmd = req_header[1];
    let atyp = req_header[3];

    if cmd != 0x01 {
        // 0x01 = CONNECT
        client.write_all(&[0x05, 0x07, 0x00, 0x01, 0, 0, 0, 0, 0, 0]).await?;
        return Err("Unsupported SOCKS5 command".into());
    }

    let (target_host, target_port) = match atyp {
        0x01 => {
            // IPv4
            let mut ip_bytes = [0u8; 4];
            client.read_exact(&mut ip_bytes).await?;
            let mut port_bytes = [0u8; 2];
            client.read_exact(&mut port_bytes).await?;
            let ip = Ipv4Addr::from(ip_bytes);
            let port = u16::from_be_bytes(port_bytes);
            (ip.to_string(), port)
        }
        0x03 => {
            // Domain name
            let mut len_buf = [0u8; 1];
            client.read_exact(&mut len_buf).await?;
            let domain_len = len_buf[0] as usize;
            let mut domain_bytes = vec![0u8; domain_len];
            client.read_exact(&mut domain_bytes).await?;
            let mut port_bytes = [0u8; 2];
            client.read_exact(&mut port_bytes).await?;
            let domain = String::from_utf8_lossy(&domain_bytes).to_string();
            let port = u16::from_be_bytes(port_bytes);
            (domain, port)
        }
        0x04 => {
            // IPv6
            let mut ip_bytes = [0u8; 16];
            client.read_exact(&mut ip_bytes).await?;
            let mut port_bytes = [0u8; 2];
            client.read_exact(&mut port_bytes).await?;
            let ip = std::net::Ipv6Addr::from(ip_bytes);
            let port = u16::from_be_bytes(port_bytes);
            (ip.to_string(), port)
        }
        _ => {
            client.write_all(&[0x05, 0x08, 0x00, 0x01, 0, 0, 0, 0, 0, 0]).await?;
            return Err("Unsupported address type".into());
        }
    };

    // 3. Bind Outbound Socket to Selected Physical Interface with IP_UNICAST_IF and Connect
    let outbound = match connect_bound_to_interface(&iface, &target_host, target_port).await {
        Ok(s) => s,
        Err(e) => {
            debug!("Failed to connect to {}:{} via {}: {}", target_host, target_port, iface.name, e);
            client.write_all(&[0x05, 0x04, 0x00, 0x01, 0, 0, 0, 0, 0, 0]).await?;
            return Err(e.into());
        }
    };

    // 4. Send Success Response
    client.write_all(&[0x05, 0x00, 0x00, 0x01, 0, 0, 0, 0, 0, 0]).await?;

    // 5. Bidirectional Relay with Byte Counter Tracking
    relay_bidirectional(client, outbound, tx_counter, rx_counter).await;

    Ok(())
}

/// HTTP CONNECT / HTTP Proxy Handler
async fn handle_http_proxy(
    mut client: TcpStream,
    iface: NetworkInterface,
    tx_counter: Arc<AtomicU64>,
    rx_counter: Arc<AtomicU64>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let mut buf = [0u8; 4096];
    let mut total_read = 0;

    // Read HTTP request header
    while total_read < buf.len() {
        let n = client.read(&mut buf[total_read..]).await?;
        if n == 0 {
            return Err("Client closed connection".into());
        }
        total_read += n;
        if buf[..total_read].windows(4).any(|w| w == b"\r\n\r\n") {
            break;
        }
    }

    let req_str = String::from_utf8_lossy(&buf[..total_read]);
    let first_line = req_str.lines().next().unwrap_or("");
    let parts: Vec<&str> = first_line.split_whitespace().collect();

    if parts.len() < 2 {
        return Err("Invalid HTTP request line".into());
    }

    let method = parts[0];
    let target = parts[1];

    let (target_host, target_port) = if method.eq_ignore_ascii_case("CONNECT") {
        // CONNECT example.com:443 HTTP/1.1
        let host_port: Vec<&str> = target.split(':').collect();
        let host = host_port[0].to_string();
        let port = host_port.get(1).and_then(|p| p.parse().ok()).unwrap_or(443);
        (host, port)
    } else {
        // Standard GET http://example.com/path HTTP/1.1 or GET /path HTTP/1.1 with Host: header
        if let Ok(parsed_url) = url::Url::parse(target) {
            let host = parsed_url.host_str().unwrap_or("127.0.0.1").to_string();
            let port = parsed_url.port_or_known_default().unwrap_or(80);
            (host, port)
        } else if let Some(host_line) = req_str.lines().find(|l| l.to_lowercase().starts_with("host:")) {
            let host_val = host_line.split(':').skip(1).collect::<Vec<&str>>().join(":").trim().to_string();
            let hp: Vec<&str> = host_val.split(':').collect();
            let host = hp[0].trim().to_string();
            let port = hp.get(1).and_then(|p| p.parse().ok()).unwrap_or(80);
            (host, port)
        } else {
            return Err("Unable to parse HTTP proxy target URL".into());
        }
    };

    // Connect outbound bound to the selected physical adapter with IP_UNICAST_IF
    let mut outbound = connect_bound_to_interface(&iface, &target_host, target_port).await?;

    if method.eq_ignore_ascii_case("CONNECT") {
        // Reply 200 Connection Established
        client.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n").await?;
    } else {
        // Forward the initial HTTP request buffer to remote server
        outbound.write_all(&buf[..total_read]).await?;
    }

    // Bidirectional Relay
    relay_bidirectional(client, outbound, tx_counter, rx_counter).await;

    Ok(())
}

/// Create an outbound TCP socket, bind it to a physical adapter's local IP and interface index, and connect
async fn connect_bound_to_interface(
    iface: &NetworkInterface,
    target_host: &str,
    target_port: u16,
) -> Result<TcpStream, std::io::Error> {
    let iface = iface.clone();
    let target_host = target_host.to_string();

    tokio::task::spawn_blocking(move || {
        let target_addr_str = format!("{}:{}", target_host, target_port);

        let target_addrs: Vec<SocketAddr> = target_addr_str
            .to_socket_addrs()?
            .filter(|addr| addr.is_ipv4())
            .collect();

        if target_addrs.is_empty() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::AddrNotAvailable,
                format!(
                    "No IPv4 address found for {}:{}",
                    target_host, target_port
                ),
            ));
        }

        let bind_addr = SocketAddrV4::new(iface.ip_addr, 0);
        let mut last_error = None;

        for target_addr in target_addrs {
            let socket = match Socket::new(Domain::IPV4, Type::STREAM, Some(Protocol::TCP)) {
                Ok(s) => s,
                Err(e) => {
                    last_error = Some(e);
                    continue;
                }
            };

            let _ = socket.set_recv_buffer_size(1024 * 1024);
            let _ = socket.set_send_buffer_size(1024 * 1024);
            let _ = socket.set_nodelay(true);

            // 1. Bind to physical adapter's local IP
            if let Err(e) = socket.bind(&bind_addr.into()) {
                last_error = Some(e);
                continue;
            }

            // 2. On Windows: Set IP_UNICAST_IF to strictly force egress through this physical adapter
            #[cfg(windows)]
            {
                use std::os::windows::io::AsRawSocket;
                use windows_sys::Win32::Networking::WinSock::{setsockopt, IPPROTO_IP};
                const IP_UNICAST_IF: i32 = 31;
                let if_idx_be = iface.if_index.to_be();
                unsafe {
                    let _ = setsockopt(
                        socket.as_raw_socket() as _,
                        IPPROTO_IP,
                        IP_UNICAST_IF,
                        &if_idx_be as *const u32 as *const _,
                        std::mem::size_of::<u32>() as i32,
                    );
                }
            }

            // 3. Connect to destination
            match socket.connect_timeout(&target_addr.into(), Duration::from_secs(10)) {
                Ok(()) => {
                    socket.set_nonblocking(true)?;
                    let std_stream: std::net::TcpStream = socket.into();
                    return TcpStream::from_std(std_stream);
                }
                Err(e) => {
                    last_error = Some(e);
                }
            }
        }

        Err(last_error.unwrap_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::ConnectionRefused,
                "Failed to connect to target",
            )
        }))
    })
    .await
    .map_err(|e| {
        std::io::Error::new(
            std::io::ErrorKind::Other,
            e,
        )
    })?
}

/// Bidirectional async copy with real-time transfer tracking
async fn relay_bidirectional(
    mut client: TcpStream,
    mut server: TcpStream,
    tx_counter: Arc<AtomicU64>,
    rx_counter: Arc<AtomicU64>,
) {
    let (mut client_read, mut client_write) = client.split();
    let (mut server_read, mut server_write) = server.split();

    let tx_cnt = tx_counter.clone();
    let rx_cnt = rx_counter.clone();

    // Client -> Server (Upload)
    let client_to_server = async {
        let mut buf = vec![0u8; 16384];
        loop {
            match client_read.read(&mut buf).await {
                Ok(0) => break,
                Ok(n) => {
                    tx_cnt.fetch_add(n as u64, Ordering::Relaxed);
                    if server_write.write_all(&buf[..n]).await.is_err() {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
        let _ = server_write.shutdown().await;
    };

    // Server -> Client (Download)
    let server_to_client = async {
        let mut buf = vec![0u8; 16384];
        loop {
            match server_read.read(&mut buf).await {
                Ok(0) => break,
                Ok(n) => {
                    rx_cnt.fetch_add(n as u64, Ordering::Relaxed);
                    if client_write.write_all(&buf[..n]).await.is_err() {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
        let _ = client_write.shutdown().await;
    };

    tokio::join!(client_to_server, server_to_client);
}
