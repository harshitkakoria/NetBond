use super::{PathMetric, ScheduledPacket};
use crate::protocol::PacketFlags;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Distribute packets round-robin / weighted across healthy connections
pub fn schedule_stripe(paths: &[&PathMetric], stripe_idx: &AtomicUsize) -> Vec<ScheduledPacket> {
    if paths.is_empty() {
        return Vec::new();
    }

    let idx = stripe_idx.fetch_add(1, Ordering::Relaxed) % paths.len();
    let selected = paths[idx];

    vec![ScheduledPacket {
        path_id: selected.path_id,
        flags: PacketFlags::NONE,
    }]
}
