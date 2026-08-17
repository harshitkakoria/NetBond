use crate::protocol::{current_time_ms, MessageType, PacketHeader, HEADER_LEN};
use crate::scheduler::PathMetric;
use log::debug;
use parking_lot::RwLock;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Debug)]
pub struct InterfaceTracker {
    pub path_id: u8,
    pub name: String,
    pub is_active: bool,
    pub is_healthy: bool,
    pub rtt_ms: f64,
    pub min_rtt_ms: f64,
    pub loss_pct: f64,
    pub tx_bytes: Arc<AtomicU64>,
    pub rx_bytes: Arc<AtomicU64>,
    pub tx_bytes_sec: f64,
    pub rx_bytes_sec: f64,
    pub last_tx_snapshot: u64,
    pub last_rx_snapshot: u64,
    pub last_pong_time: Instant,
    pub pings_sent_window: u32,
    pub pongs_recv_window: u32,
}

impl InterfaceTracker {
    pub fn new(path_id: u8, name: String) -> Self {
        Self {
            path_id,
            name,
            is_active: true,
            is_healthy: true,
            rtt_ms: 0.0,
            min_rtt_ms: 9999.0,
            loss_pct: 0.0,
            tx_bytes: Arc::new(AtomicU64::new(0)),
            rx_bytes: Arc::new(AtomicU64::new(0)),
            tx_bytes_sec: 0.0,
            rx_bytes_sec: 0.0,
            last_tx_snapshot: 0,
            last_rx_snapshot: 0,
            last_pong_time: Instant::now(),
            pings_sent_window: 0,
            pongs_recv_window: 0,
        }
    }
}

pub struct HealthMonitor {
    trackers: Arc<RwLock<HashMap<u8, InterfaceTracker>>>,
    last_speed_tick: RwLock<Instant>,
}

impl HealthMonitor {
    pub fn new() -> Self {
        Self {
            trackers: Arc::new(RwLock::new(HashMap::new())),
            last_speed_tick: RwLock::new(Instant::now()),
        }
    }

    pub fn register_path(&self, path_id: u8, name: String) -> (Arc<AtomicU64>, Arc<AtomicU64>) {
        let mut trackers = self.trackers.write();
        let tracker = InterfaceTracker::new(path_id, name);
        let tx = tracker.tx_bytes.clone();
        let rx = tracker.rx_bytes.clone();
        trackers.insert(path_id, tracker);
        (tx, rx)
    }

    pub fn record_ping_sent(&self, path_id: u8) {
        let mut trackers = self.trackers.write();
        if let Some(t) = trackers.get_mut(&path_id) {
            t.pings_sent_window += 1;
        }
    }

    pub fn record_pong_received(&self, path_id: u8, sent_time_ms: u64) {
        let now_ms = current_time_ms();
        let rtt = if now_ms >= sent_time_ms {
            (now_ms - sent_time_ms) as f64
        } else {
            0.0
        };

        let mut trackers = self.trackers.write();
        if let Some(t) = trackers.get_mut(&path_id) {
            t.pongs_recv_window += 1;
            t.last_pong_time = Instant::now();
            t.is_healthy = true;

            // EWMA smoothing
            if t.rtt_ms == 0.0 {
                t.rtt_ms = rtt;
            } else {
                t.rtt_ms = t.rtt_ms * 0.75 + rtt * 0.25;
            }

            if rtt < t.min_rtt_ms {
                t.min_rtt_ms = rtt;
            }
            debug!("Path {} Pong RTT: {:.1}ms (smoothed: {:.1}ms)", path_id, rtt, t.rtt_ms);
        }
    }

    /// Periodic tick (called every 1s) to compute transfer rates, packet loss, and liveness
    pub fn tick(&self) {
        let mut trackers = self.trackers.write();
        let now = Instant::now();
        let mut last_tick = self.last_speed_tick.write();
        let elapsed = now.duration_since(*last_tick).as_secs_f64();
        if elapsed <= 0.1 {
            return;
        }
        *last_tick = now;

        for (_, t) in trackers.iter_mut() {
            let current_tx = t.tx_bytes.load(Ordering::Relaxed);
            let current_rx = t.rx_bytes.load(Ordering::Relaxed);

            let diff_tx = current_tx.saturating_sub(t.last_tx_snapshot);
            let diff_rx = current_rx.saturating_sub(t.last_rx_snapshot);

            t.last_tx_snapshot = current_tx;
            t.last_rx_snapshot = current_rx;

            t.tx_bytes_sec = (diff_tx as f64) / elapsed;
            t.rx_bytes_sec = (diff_rx as f64) / elapsed;

            // Compute packet loss in window
            if t.pings_sent_window > 0 {
                let lost = t.pings_sent_window.saturating_sub(t.pongs_recv_window);
                t.loss_pct = (lost as f64 / t.pings_sent_window as f64) * 100.0;
            } else {
                t.loss_pct = 0.0;
            }

            // Check liveness: if no pong received for 3.5s, mark degraded/unhealthy
            if now.duration_since(t.last_pong_time) > Duration::from_millis(3500) {
                t.is_healthy = false;
                t.loss_pct = 100.0;
            }

            // Reset ping/pong window counters for next second
            t.pings_sent_window = 0;
            t.pongs_recv_window = 0;
        }
    }

    /// Snapshot path metrics for scheduler decision making
    pub fn get_path_metrics(&self) -> Vec<PathMetric> {
        let trackers = self.trackers.read();
        trackers
            .values()
            .map(|t| PathMetric {
                path_id: t.path_id,
                name: t.name.clone(),
                is_active: t.is_active,
                is_healthy: t.is_healthy,
                rtt_ms: t.rtt_ms,
                loss_pct: t.loss_pct,
                tx_bytes_sec: t.tx_bytes_sec,
                rx_bytes_sec: t.rx_bytes_sec,
                weight: 100,
            })
            .collect()
    }
}
