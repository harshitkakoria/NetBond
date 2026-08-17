use clap::Parser;

#[derive(Parser, Debug, Clone)]
#[command(
    name = "netbond",
    version = "0.1.0",
    about = "Windows Multi-WAN Network Bonding Application"
)]
pub struct CliArgs {
    #[arg(short, long, help = "Run in headless CLI client mode (no GUI)")]
    pub cli: bool,

    #[arg(short, long, help = "Run in Linux/VPS server mode")]
    pub server: bool,

    #[arg(short = 'l', long, help = "Run in Local Multi-WAN proxy mode (no VPS, headless CLI)")]
    pub local: bool,

    #[arg(long, help = "List all detected physical network interfaces and exit")]
    pub list_interfaces: bool,

    #[arg(long, help = "Remote VPS server host / IP")]
    pub host: Option<String>,

    #[arg(short, long, help = "Remote server UDP port")]
    pub port: Option<u16>,

    #[arg(short, long, help = "ChaCha20-Poly1305 encryption key")]
    pub key: Option<String>,

    #[arg(short, long, help = "Bonding mode: stripe, preferred, redundant")]
    pub mode: Option<String>,
}
