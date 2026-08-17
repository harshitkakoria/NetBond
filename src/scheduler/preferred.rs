use super::{PathMetric, ScheduledPacket};
use crate::protocol::PacketFlags;

/// Smart path selection: Picks the best path based on composite score: RTT + (loss_pct * 10.0)
pub fn schedule_preferred(paths: &[&PathMetric]) -> Vec<ScheduledPacket> {
    if paths.is_empty() {
        return Vec::new();
    }

    let mut best_path = paths[0];
    let mut lowest_score = f64::MAX;

    for &path in paths {
        // Lower score is better: RTT in ms + heavy penalty for packet loss
        let score = path.rtt_ms + (path.loss_pct * 15.0);
        if score < lowest_score {
            lowest_score = score;
            best_path = path;
        }
    }

    vec![ScheduledPacket {
        path_id: best_path.path_id,
        flags: PacketFlags::NONE,
    }]
}
