pub mod preferred;
pub mod redundant;
pub mod stripe;

use crate::config::BondingMode;
use crate::protocol::PacketFlags;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Debug, Clone)]
pub struct PathMetric {
    pub path_id: u8,
    pub name: String,
    pub is_active: bool,
    pub is_healthy: bool,
    pub rtt_ms: f64,
    pub loss_pct: f64,
    pub tx_bytes_sec: f64,
    pub rx_bytes_sec: f64,
    pub weight: u32,
}

impl PathMetric {
    pub fn new(path_id: u8, name: String) -> Self {
        Self {
            path_id,
            name,
            is_active: true,
            is_healthy: true,
            rtt_ms: 0.0,
            loss_pct: 0.0,
            tx_bytes_sec: 0.0,
            rx_bytes_sec: 0.0,
            weight: 100,
        }
    }
}

pub struct ScheduledPacket {
    pub path_id: u8,
    pub flags: u8,
}

pub struct PacketScheduler {
    mode: BondingMode,
    seq_counter: AtomicU64,
    stripe_idx: std::sync::atomic::AtomicUsize,
}

impl PacketScheduler {
    pub fn new(mode: BondingMode) -> Self {
        Self {
            mode,
            seq_counter: AtomicU64::new(1),
            stripe_idx: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    pub fn set_mode(&mut self, mode: BondingMode) {
        self.mode = mode;
    }

    pub fn mode(&self) -> BondingMode {
        self.mode
    }

    /// Next monotonic sequence number
    pub fn next_seq(&self) -> u64 {
        self.seq_counter.fetch_add(1, Ordering::Relaxed)
    }

    /// Determine which path(s) to send an outbound packet through
    pub fn schedule(&self, paths: &[PathMetric]) -> Vec<ScheduledPacket> {
        let healthy_paths: Vec<&PathMetric> = paths.iter().filter(|p| p.is_active && p.is_healthy).collect();

        if healthy_paths.is_empty() {
            // Fallback to any active path if none are strictly healthy
            let active_paths: Vec<&PathMetric> = paths.iter().filter(|p| p.is_active).collect();
            if active_paths.is_empty() {
                return Vec::new();
            }
            return vec![ScheduledPacket {
                path_id: active_paths[0].path_id,
                flags: PacketFlags::NONE,
            }];
        }

        match self.mode {
            BondingMode::Stripe => stripe::schedule_stripe(&healthy_paths, &self.stripe_idx),
            BondingMode::Preferred => preferred::schedule_preferred(&healthy_paths),
            BondingMode::Redundant => redundant::schedule_redundant(&healthy_paths),
        }
    }
}
