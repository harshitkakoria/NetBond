#!/usr/bin/env bash
# ==============================================================================
# NetBond Server Setup & Deployment Script
# Supports: Ubuntu, Debian, CentOS, AlmaLinux, RockyLinux, Fedora
# ==============================================================================

set -e

echo "============================================================"
echo "  🌐 NetBond Linux VPS Server Setup"
echo "============================================================"

# Ensure root privileges
if [ "$EUID" -ne 0 ]; then
  echo "[-] Please run this script as root (sudo ./setup_server.sh)"
  exit 1
fi

PORT=${1:-51820}
SECRET_KEY=${2:-"netbond_secret_key_change_me_to_random_32_bytes"}

echo "[+] Target UDP Port: $PORT"
echo "[+] Configuring Linux Kernel IPv4 Forwarding..."

# 1. Enable IPv4 Forwarding
sysctl -w net.ipv4.ip_forward=1
if ! grep -q "net.ipv4.ip_forward=1" /etc/sysctl.conf; then
    echo "net.ipv4.ip_forward=1" >> /etc/sysctl.conf
fi

# 2. Detect default WAN interface
WAN_IFACE=$(ip route show default | awk '/default/ {print $5}' | head -n1)
if [ -z "$WAN_IFACE" ]; then
    WAN_IFACE="eth0"
fi
echo "[+] Detected default WAN egress interface: $WAN_IFACE"

# 3. Configure Firewall & NAT Masquerade
echo "[+] Configuring iptables NAT rules for subnet 10.8.0.0/24..."
iptables -t nat -C POSTROUTING -s 10.8.0.0/24 -o "$WAN_IFACE" -j MASQUERADE 2>/dev/null || \
    iptables -t nat -A POSTROUTING -s 10.8.0.0/24 -o "$WAN_IFACE" -j MASQUERADE

iptables -C FORWARD -i tun0 -j ACCEPT 2>/dev/null || iptables -A FORWARD -i tun0 -j ACCEPT
iptables -C FORWARD -o tun0 -m state --state RELATED,ESTABLISHED -j ACCEPT 2>/dev/null || \
    iptables -A FORWARD -o tun0 -m state --state RELATED,ESTABLISHED -j ACCEPT

# Save iptables rules if iptables-save exists
if command -v iptables-save >/dev/null 2>&1; then
    mkdir -p /etc/iptables
    iptables-save > /etc/iptables/rules.v4 || true
fi

# 4. Check for Rust / Cargo build environment
if ! command -v cargo >/dev/null 2>&1; then
    echo "[+] Installing Rust toolchain..."
    curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
    source "$HOME/.cargo/env"
fi

# 5. Build NetBond Server
echo "[+] Compiling NetBond Server binary in release mode..."
cargo build --release --bin netbond-server

mkdir -p /usr/local/bin
cp target/release/netbond-server /usr/local/bin/netbond-server
chmod +x /usr/local/bin/netbond-server

# 6. Install Systemd Service
echo "[+] Creating systemd service /etc/systemd/system/netbond.service..."
cat <<EOF > /etc/systemd/system/netbond.service
[Unit]
Description=NetBond Multi-WAN Bonding Server Daemon
After=network.target

[Service]
Type=simple
User=root
ExecStart=/usr/local/bin/netbond-server --port ${PORT} --key "${SECRET_KEY}" --tun-ip 10.8.0.1 --tun-name tun0
Restart=always
RestartSec=3
LimitNOFILE=65535

[Install]
WantedBy=multi-user.target
EOF

systemctl daemon-reload
systemctl enable netbond
systemctl restart netbond

SERVER_IP=$(curl -s -4 https://ifconfig.me || curl -s -4 https://api.ipify.org || echo "<YOUR_VPS_IP>")

echo ""
echo "============================================================"
echo "  🎉 NetBond Server is running and active!"
echo "============================================================"
echo "  Server IP:       $SERVER_IP"
echo "  UDP Port:        $PORT"
echo "  Encryption Key:  $SECRET_KEY"
echo "  Service Status:  systemctl status netbond"
echo "============================================================"
