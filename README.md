# 🌐 NetBond - Windows Network Bonding Application

**NetBond** is a high-performance Windows desktop application that combines multiple internet connections (Wi-Fi, Ethernet, 4G/5G USB tethering, mobile hotspots) into a single, high-speed unified virtual network connection.

By utilizing a **client-server multi-path tunneling architecture** with **Wintun**, **ChaCha20-Poly1305 AEAD encryption**, and **adaptive jitter buffer reassembly**, NetBond enables simultaneous multi-WAN bandwidth aggregation, ultra-low latency path selection, and seamless zero-packet-loss failover.

---

## 🏛️ System Architecture

```
┌─────────────────────────────────────────────────────────────────────────┐
│                        YOUR WINDOWS PC (Client)                         │
│                                                                         │
│   Applications (Browser, Steam, Torrents, Games, Video Streaming)       │
│                              │                                          │
│                              ▼                                          │
│                   ┌───────────────────────┐                             │
│                   │  Wintun TUN Adapter   │  (10.8.0.2 / 24)            │
│                   │  (IP Route Intercept) │                             │
│                   └──────────┬────────────┘                             │
│                              │ IP Packets                               │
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

## ✨ Features

- **⚡ Multi-WAN Bandwidth Aggregation**: Combines Wi-Fi + Ethernet + USB Tethering / 4G/5G hotspots to boost download/upload speeds.
- **🛡️ Wintun Virtual Driver**: Embeds the official signed kernel-mode Wintun driver (`wintun.dll`) for high-throughput zero-copy packet exchange.
- **🔒 ChaCha20-Poly1305 AEAD Encryption**: End-to-end authenticated encryption ensuring total privacy and tamper protection.
- **🔄 Sliding-Window Jitter Buffer**: Dynamically reorders out-of-sequence packets caused by latency differences across links, with adaptive gap skipping to prevent TCP stalls.
- **🎛️ 3 Intelligent Bonding Modes**:
  1. **STRIPE (Max Throughput)**: Round-robin distribution of packets across all healthy connections.
  2. **PREFERRED (Lowest Latency)**: Smart real-time routing to the lowest-ping, zero-loss link with instant failover.
  3. **REDUNDANT (Zero Packet Loss)**: Broadcasts identical packets simultaneously over all links for competitive gaming and video conferencing.
- **📊 Real-time GPU-Accelerated GUI**: Beautiful dark-mode dashboard built with `egui` featuring rolling bandwidth graphs, per-interface latency/loss gauges, and diagnostic event logs.
- **🔄 Auto-Routing & Clean Teardown**: Intercepts default traffic via WireGuard-style split default routing (`0.0.0.0/1` & `128.0.0.0/1`) and safely restores all original routing tables on exit.

---

## 🚀 Quick Start Guide

### Prerequisites
- **Windows 10 / 11** (64-bit)
- **Administrator Privileges** (required for virtual adapter creation and route management)
- **2 or more independent Internet connections**:
  - *Example 1*: Home Wi-Fi Router + Mobile 5G Phone connected via USB Tethering
  - *Example 2*: Office Ethernet LAN + Mobile Hotspot Wi-Fi
  - *(Note: Connecting to the same router over Wi-Fi and Ethernet simultaneously shares the same ISP gateway and will not increase WAN bandwidth).*

---

### Step 1: Deploy Companion Server on a Linux VPS

Deploy the companion server on any Linux VPS (Ubuntu / Debian / AlmaLinux / CentOS):

```bash
# 1. Clone or copy project to your VPS
git clone <repo_url> netbond
cd netbond

# 2. Run the automated server installer (as root)
sudo bash scripts/setup_server.sh 51820 "your_secret_encryption_key_here"
```

The script will:
1. Enable Linux IPv4 forwarding (`sysctl -w net.ipv4.ip_forward=1`)
2. Configure `iptables` NAT Masquerade
3. Compile and install `netbond-server`
4. Register and start the `netbond.service` systemd service

---

### Step 2: Run NetBond on Windows

#### Option A: One-Click PowerShell Launcher (Recommended)
Right-click `scripts/run_client.ps1` and select **Run with PowerShell** (or run in PowerShell with Admin privileges):
```powershell
.\scripts\run_client.ps1
```

#### Option B: Build and Run with Cargo
```powershell
# Build release binaries
cargo build --release

# Run GUI application
cargo run --release --bin netbond
```

---

## 🖥️ User Interface Overview

```
╔══════════════════════════════════════════════════════════════╗
║  🌐 NetBond  Multi-WAN Bonding             [⚙ Settings] [❓] ║
╠══════════════════════════════════════════════════════════════╣
║                                                              ║
║  ═══ COMBINED THROUGHPUT ═══                                 ║
║     ↓ 174.5 Mbps          ↑ 38.2 Mbps        3 Links Bonded  ║
║     [ ~~~~~~~~~~~~~~~~~~ Real-Time Speed Graph ~~~~~~~~~~~ ] ║
║                                                              ║
║  Bonding Mode:  [STRIPE (Max Throughput) ▼]                  ║
║  Distributes packets across all connections for max speed.   ║
║                                                              ║
║  ┌──────────────────────────────────────────────────────────┐ ║
║  │                  [▶ START BONDING]                       │ ║
║  └──────────────────────────────────────────────────────────┘ ║
║                                                              ║
║  Available Physical Connections (3 detected):                ║
║  ┌──────────────────────────────────────────────────────────┐ ║
║  │ 📶 Wi-Fi 6 (192.168.1.102)     24ms  0.0%  ↓45M  ↑8M   ☑│ ║
║  │ 🔌 Realtek LAN (192.168.0.50)  18ms  0.0%  ↓85M  ↑22M  ☑│ ║
║  │ 📱 5G Hotspot (172.20.10.3)    42ms  0.0%  ↓44M  ↑8M   ☑│ ║
║  └──────────────────────────────────────────────────────────┘ ║
║                                                              ║
║  📋 Activity & Status Log:                                   ║
║  [16:42:01] Found physical link: Wi-Fi 6 [192.168.1.102]     ║
║  [16:42:02] Wintun virtual adapter created (10.8.0.2/24)     ║
║  [16:42:02] Windows IP routes configured successfully        ║
║  [16:42:03] >>> NetBond Active! Traffic is now bonded <<<    ║
╚══════════════════════════════════════════════════════════════╝
```

---

## ⚙️ Configuration & Options

In the **Settings** modal, you can configure:
- **Server Host / IP**: Remote Linux VPS IP address or hostname.
- **Server UDP Port**: Port where `netbond-server` is listening (default: `51820`).
- **Encryption Key**: 256-bit secret key for ChaCha20-Poly1305.
- **Virtual IP / Netmask**: TUN client subnet (default: `10.8.0.2 / 255.255.255.0`).
- **MTU**: Virtual adapter MTU (default: `1420` to prevent fragmentation over physical 1500 MTU).
- **Jitter Buffer Timeout**: Maximum reordering wait time (default: `35ms`).

---

## 🧪 Testing & Validation Guide

1. **Verify Speed Increase**:
   - Run multi-threaded downloads (e.g. Steam download, torrent client, or multi-connection speedtest like `speedtest.net` with multi-connection mode).
   - Watch the aggregated speed counter reach the combined sum of your links!
2. **Verify Dynamic Link Failover**:
   - While downloading, disconnect one of the physical connections (e.g., unplug Ethernet or turn off Hotspot).
   - Observe the traffic shifting to the remaining active connection without dropping the session.
3. **Verify Jitter Buffer**:
   - Inspect the logs to observe out-of-order packets automatically sorted and duplicate frames dropped.

---

## 📁 Repository Structure

```
netbond/
├── Cargo.toml                  # Rust dependencies & build configuration
├── resources/
│   ├── wintun.dll              # Official signed Wintun x64 driver
│   ├── wintun_x64.dll          # x86_64 Wintun binary
│   └── wintun_arm64.dll        # ARM64 Wintun binary
├── scripts/
│   ├── build.ps1               # Windows release build script
│   ├── run_client.ps1          # Windows elevated UAC launcher
│   └── setup_server.sh         # Linux VPS automated setup & service installer
├── src/
│   ├── main.rs                 # Client GUI & CLI entry point
│   ├── server_main.rs          # Linux Server binary entry point
│   ├── cli.rs                  # Command line argument parser
│   ├── config.rs               # Configuration structs & JSON persistence
│   ├── crypto.rs               # ChaCha20-Poly1305 AEAD engine
│   ├── protocol.rs             # Binary framing & packet header
│   ├── tun/                    # Virtual TUN adapter abstraction
│   │   ├── mod.rs
│   │   ├── windows.rs          # Wintun driver dynamic loader & ring buffer I/O
│   │   └── linux.rs            # Linux /dev/net/tun driver
│   ├── net/                    # Physical interface discovery & routing
│   │   ├── mod.rs
│   │   ├── interfaces.rs       # Win32 IP Helper interface discovery
│   │   └── routing.rs          # Split default IP routing manager
│   ├── scheduler/              # Bonding schedulers
│   │   ├── mod.rs
│   │   ├── stripe.rs           # Round-robin / bandwidth striping
│   │   ├── preferred.rs        # Lowest-latency / zero-loss path selector
│   │   └── redundant.rs        # Multi-path duplicate broadcaster
│   ├── reorder/                # Jitter buffer
│   │   ├── mod.rs
│   │   └── jitter_buffer.rs    # Min-heap sequence reorderer & gap skipper
│   ├── health/                 # Connection health & bandwidth monitor
│   │   ├── mod.rs
│   │   └── monitor.rs          # RTT pinging & bandwidth metrics
│   ├── client/                 # Client tunnel engine
│   │   ├── mod.rs
│   │   └── engine.rs           # Multi-threaded client orchestration
│   ├── server/                 # Server tunnel engine
│   │   ├── mod.rs
│   │   └── engine.rs           # UDP multi-client listener & NAT forwarder
│   └── ui/                     # egui / eframe Modern GUI
│       ├── mod.rs
│       ├── app.rs              # Main window layout & state
│       ├── components.rs       # Interface cards & speed counters
│       └── theme.rs            # Dark theme color palette & styles
└── README.md
```

---

## 📄 License
MIT License. Built with Rust and Wintun.
