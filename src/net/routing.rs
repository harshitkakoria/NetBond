use log::{debug, error, info, warn};
use std::net::Ipv4Addr;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

static ROUTES_CONFIGURED: AtomicBool = AtomicBool::new(false);

pub struct RouteManager {
    server_ip: Ipv4Addr,
    tun_gateway: Ipv4Addr,
    tun_if_index: u32,
    physical_routes: Vec<(Ipv4Addr, Ipv4Addr, u32)>, // (Server_IP, Gateway_IP, IfIndex)
    active: bool,
}

impl RouteManager {
    pub fn new(server_ip: Ipv4Addr, tun_gateway: Ipv4Addr, tun_if_index: u32) -> Self {
        Self {
            server_ip,
            tun_gateway,
            tun_if_index,
            physical_routes: Vec::new(),
            active: false,
        }
    }

    /// Add direct physical routes to VPS server IP so multi-path UDP packets bypass TUN
    pub fn add_physical_bypass_route(&mut self, gateway: Ipv4Addr, if_index: u32) {
        self.physical_routes.push((self.server_ip, gateway, if_index));
    }

    /// Apply bonding routes on Windows:
    /// 1. Direct host route for Server IP via physical adapters
    /// 2. Split default routes: 0.0.0.0/1 and 128.0.0.0/1 via Wintun adapter (WireGuard method)
    pub fn apply_routes(&mut self) -> Result<(), String> {
        #[cfg(windows)]
        {
            info!("Configuring Windows IP routing table for NetBond...");

            // 1. Direct bypass routes for VPS IP via physical gateways
            for (srv, gw, if_idx) in &self.physical_routes {
                info!("Adding bypass route: {} via gateway {} (if {})", srv, gw, if_idx);
                let _ = run_route_cmd(&[
                    "add",
                    &srv.to_string(),
                    "mask",
                    "255.255.255.255",
                    &gw.to_string(),
                    "metric",
                    "5",
                    "if",
                    &if_idx.to_string(),
                ]);
            }

            // 2. WireGuard split default routes: 0.0.0.0/1 and 128.0.0.0/1 via TUN
            let tun_gw = self.tun_gateway.to_string();
            let tun_idx = self.tun_if_index.to_string();

            info!("Redirecting default traffic into Wintun adapter ({})", tun_gw);

            let r1 = run_route_cmd(&[
                "add",
                "0.0.0.0",
                "mask",
                "128.0.0.0",
                &tun_gw,
                "metric",
                "5",
                "if",
                &tun_idx,
            ]);

            let r2 = run_route_cmd(&[
                "add",
                "128.0.0.0",
                "mask",
                "128.0.0.0",
                &tun_gw,
                "metric",
                "5",
                "if",
                &tun_idx,
            ]);

            if r1.is_err() && r2.is_err() {
                warn!("Split default route setup had warnings: {:?}, {:?}", r1, r2);
            }

            ROUTES_CONFIGURED.store(true, Ordering::SeqCst);
            self.active = true;
            info!("NetBond IP routes successfully configured!");
            Ok(())
        }
        #[cfg(not(windows))]
        {
            Ok(())
        }
    }

    /// Restore original routing table
    pub fn cleanup_routes(&mut self) {
        if !self.active {
            return;
        }

        info!("Restoring original Windows IP routes...");

        #[cfg(windows)]
        {
            let tun_gw = self.tun_gateway.to_string();

            // Remove split default routes
            let _ = run_route_cmd(&["delete", "0.0.0.0", "mask", "128.0.0.0", &tun_gw]);
            let _ = run_route_cmd(&["delete", "128.0.0.0", "mask", "128.0.0.0", &tun_gw]);

            // Remove server host bypass routes
            for (srv, gw, _) in &self.physical_routes {
                let _ = run_route_cmd(&["delete", &srv.to_string(), "mask", "255.255.255.255", &gw.to_string()]);
            }
        }

        ROUTES_CONFIGURED.store(false, Ordering::SeqCst);
        self.active = false;
        info!("Windows IP routes successfully restored.");
    }
}

impl Drop for RouteManager {
    fn drop(&mut self) {
        self.cleanup_routes();
    }
}

/// Global safety hook to ensure routes are removed if app exits or is terminated
pub fn register_exit_route_cleanup(tun_gateway: Ipv4Addr, server_ip: Option<Ipv4Addr>) {
    let gw_str = tun_gateway.to_string();
    let srv_str = server_ip.map(|s| s.to_string());

    let _ = ctrlc::set_handler(move || {
        warn!("Process interrupted (Ctrl+C). Cleaning up network routes...");
        #[cfg(windows)]
        {
            let _ = run_route_cmd(&["delete", "0.0.0.0", "mask", "128.0.0.0", &gw_str]);
            let _ = run_route_cmd(&["delete", "128.0.0.0", "mask", "128.0.0.0", &gw_str]);
            if let Some(ref srv) = srv_str {
                let _ = run_route_cmd(&["delete", srv, "mask", "255.255.255.255"]);
            }
        }
        std::process::exit(0);
    });
}

fn run_route_cmd(args: &[&str]) -> Result<(), String> {
    #[cfg(windows)]
    {
        let output = Command::new("route")
            .args(args)
            .output()
            .map_err(|e| format!("Failed to execute route.exe: {}", e))?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let stdout = String::from_utf8_lossy(&output.stdout);
            debug!("route command {:?} returned: {} {}", args, stdout, stderr);
        }
    }
    Ok(())
}
