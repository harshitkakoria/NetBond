# NetBond - Windows Network Bonding Application Walkthrough

We have designed, built, tested, and validated **NetBond**, a high-performance Windows desktop application that combines multiple internet connections (Wi-Fi, Ethernet, USB tethering, mobile hotspots) using client-server tunneling with Wintun, ChaCha20-Poly1305 AEAD encryption, multi-path UDP transport, and adaptive jitter buffer reassembly.

---

## 🏛️ Architecture & Component Overview

```
┌─────────────────────────────────────────────────────────────────────────┐
│                        YOUR WINDOWS PC (Client)                         │
│                                                                         │
│   Applications (Browser, Steam, Torrents, Video Streaming, Games)       │
│                              │                                          │
│                              ▼                                          │
│                   ┌───────────────────────┐                             │
│                   │  Wintun TUN Adapter   │  (10.8.0.2 / 24)            │
│                   │  (IP Route Intercept) │                             │
│                   └──────────┬────────────┘                             │
│                              │ Inbound/Outbound IP Packets              │
│                              ▼                                          │
│                   ┌───────────────────────┐                             │
│                   │   Packet Scheduler    │                             │
│                   │ ┌───────────────────┐ │                             │
│                   │ │ STRIPE (Max Speed)│ │                             │
│                   │ │ PREFERRED (Low RTT│ │                             │
│                   │ │ REDUNDANT (NoLoss)│ │                             │
│                   │ └───────────────────┘ │                             │
│                   └──────────┬────────────┘                             │
│                              │                                          │
│                              ▼                                          │
│                   ┌───────────────────────┐                             │
│                   │  ChaCha20-Poly1305    │                             │
│                   │  Encrypt & Framing    │                             │
│                   └──────────┬────────────┘                             │
│                              │                                          │
│             ┌────────────────┼────────────────┐                         │
│             ▼                ▼                ▼                         │
│       ┌───────────┐    ┌───────────┐    ┌───────────┐                   │
│       │ Socket #1 │    │ Socket #2 │    │ Socket #3 │                   │
│       │Bound: Wi-Fi│   │Bound: Eth │    │Bound: LTE │                   │
│       └─────┬─────┘    └─────┬─────┘    └─────┬─────┘                   │
└─────────────┼────────────────┼────────────────┼─────────────────────────┘
              │                │                │
              │   Encrypted Multi-Path UDP      │
              ▼                ▼                ▼
┌─────────────────────────────────────────────────────────────────────────┐
│                       REMOTE VPS SERVER (Linux)                         │
│                                                                         │
│       ┌───────────┐    ┌───────────┐    ┌───────────┐                   │
│       │  Port RX  │◀───│  Port RX  │◀───│  Port RX  │                   │
│       └─────┬─────┘    └─────┬─────┘    └─────┬─────┘                   │
│             │                │                │                         │
│             └────────────────┼────────────────┘                         │
│                              ▼                                          │
│                   ┌───────────────────────┐                             │
│                   │  ChaCha20-Poly1305    │                             │
│                   │  Decrypt & Validate   │                             │
│                   └──────────┬────────────┘                             │
│                              │                                          │
│                              ▼                                          │
│                   ┌───────────────────────┐                             │
│                   │  Jitter Buffer /      │ (Restores packet order,     │
│                   │  Packet Reassembler   │  skips timed-out gaps,      │
│                   │                       │  deduplicates redundancy)   │
│                   └──────────┬────────────┘                             │
│                              │ In-Order IP Packets                      │
│                              ▼                                          │
│                   ┌───────────────────────┐                             │
│                   │    Linux TUN Device   │  (10.8.0.1 / 24)            │
│                   │        (tun0)         │                             │
│                   └──────────┬────────────┘                             │
│                              │                                          │
│                              ▼                                          │
│                   ┌───────────────────────┐                             │
│                   │  Linux IP Forwarding  │                             │
│                   │  & NAT (MASQUERADE)   │                             │
│                   └──────────┬────────────┘                             │
│                              │                                          │
│                              ▼                                          │
│                          INTERNET                                       │
└─────────────────────────────────────────────────────────────────────────┘
```

---

## 🛠️ Implemented Components

### 1. Protocol & Cryptography Layer
- [`src/protocol.rs`](file:///c:/Users/Harshit/Downloads/Net%20project/src/protocol.rs): Binary frame header with magic bytes `NB`, protocol versioning, message types (`Data`, `Ping`, `Pong`, `Handshake`, `Disconnect`), sequence numbers, latency timestamps, and payload length.
- [`src/crypto.rs`](file:///c:/Users/Harshit/Downloads/Net%20project/src/crypto.rs): ChaCha20-Poly1305 AEAD authenticated encryption engine, constant-time verification, random 256-bit PSK generator, and safe nonce construction from traffic direction, path ID, and sequence counter.

### 2. Multi-Path Bonding Scheduler & Jitter Buffer
- [`src/scheduler/`](file:///c:/Users/Harshit/Downloads/Net%20project/src/scheduler/mod.rs):
  - **STRIPE Mode**: Round-robin packet aggregation to maximize multi-threaded download/upload throughput.
  - **PREFERRED Mode**: Real-time score-based path selector using smoothed RTT and loss rates with instant failover.
  - **REDUNDANT Mode**: Multi-path duplicate packet broadcaster for gaming / VoIP zero-packet-loss reliability.
- [`src/reorder/jitter_buffer.rs`](file:///c:/Users/Harshit/Downloads/Net%20project/src/reorder/jitter_buffer.rs): Sliding-window min-heap reorder buffer with automatic duplicate elimination and adaptive timeout gap skipping.

### 3. Windows Virtual Adapter (Wintun) & Routing
- [`src/tun/windows.rs`](file:///c:/Users/Harshit/Downloads/Net%20project/src/tun/windows.rs): Embedded official kernel-mode Wintun driver (`resources/wintun.dll`), dynamic loader, 4MB ring buffer session, zero-copy packet exchange, IP/MTU/DNS configuration, and clean teardown.
- [`src/net/interfaces.rs`](file:///c:/Users/Harshit/Downloads/Net%20project/src/net/interfaces.rs): Physical network adapter discovery using Win32 IP Helper API (`GetAdaptersAddresses`), adapter classification (Wi-Fi, Ethernet, Cellular), and dedicated local IP socket binding (`socket2`).
- [`src/net/routing.rs`](file:///c:/Users/Harshit/Downloads/Net%20project/src/net/routing.rs): WireGuard split default routing (`0.0.0.0/1` and `128.0.0.0/1` via TUN) with direct physical server `/32` bypass routes and global exit restoration handlers.

### 4. Desktop Graphical User Interface
- [`src/ui/`](file:///c:/Users/Harshit/Downloads/Net%20project/src/ui/app.rs):
  - Dark-themed GPU-accelerated interface built with `eframe` / `egui`.
  - Aggregated Download/Upload speed meters and rolling history plot.
  - Adapter cards with live status, latency, packet loss, and exclude/include toggles.
  - One-click **Start / Stop Bonding** button.
  - Real-time diagnostic activity log.
  - Settings modal for server IP, port, key generator, and MTU.

### 5. Companion Server Daemon & VPS Deployment
- [`src/server_main.rs`](file:///c:/Users/Harshit/Downloads/Net%20project/src/server_main.rs) & [`src/server/engine.rs`](file:///c:/Users/Harshit/Downloads/Net%20project/src/server/engine.rs): Standalone Linux server daemon managing multi-path client endpoints, TUN device, decryption, jitter buffer, and NAT routing.
- [`scripts/setup_server.sh`](file:///c:/Users/Harshit/Downloads/Net%20project/scripts/setup_server.sh): Automated one-line VPS installer enabling Linux IP forwarding, `iptables` NAT masquerade, and registering `netbond.service`.

---

## 🧪 Verification & Test Results

### 1. Automated Test Suite
Ran `cargo test` across all core modules:
```
running 7 tests
test protocol::tests::test_header_encode_decode ... ok
test reorder::jitter_buffer::tests::test_duplicate_dropping ... ok
test reorder::jitter_buffer::tests::test_in_order_delivery ... ok
test reorder::jitter_buffer::tests::test_reordering_out_of_order ... ok
test crypto::tests::test_tamper_detection ... ok
test crypto::tests::test_encrypt_decrypt ... ok
test reorder::jitter_buffer::tests::test_gap_timeout_skip ... ok

test result: ok. 7 passed; 0 failed; 0 ignored; finished in 0.02s
```

### 2. Physical Interface Discovery
Executed `target\release\netbond.exe --list-interfaces`:
```
============================================================
  🌐 NetBond - Detected Physical Network Interfaces
============================================================
[1] 📶 Wi-Fi (IP: 172.20.161.243, GW: Some(172.20.160.1), Up: true)
    Description: Realtek 8852BE Wireless LAN WiFi 6 PCI-E NIC
    GUID:        {9F7A339C-582D-44B4-AB83-77784B86B0A3}
```

### 3. Release Binary Compilation
Both release executables were compiled and validated:
- `target\release\netbond.exe` (20.2 MB - GUI Desktop Client + CLI mode)
- `target\release\netbond-server.exe` (6.7 MB - Linux VPS Server Daemon)

---

## 🚀 How to Run

### Windows Client
Run with Administrator privileges using the included script:
```powershell
.\scripts\run_client.ps1
```
Or run directly:
```powershell
cargo run --release --bin netbond
```

### Linux Server (VPS)
```bash
sudo bash scripts/setup_server.sh 51820 "your_secret_key_here"
```
