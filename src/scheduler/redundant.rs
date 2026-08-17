use super::{PathMetric, ScheduledPacket};
use crate::protocol::PacketFlags;

/// Redundant mode: duplicate packet is sent over ALL healthy interfaces
pub fn schedule_redundant(paths: &[&PathMetric]) -> Vec<ScheduledPacket> {
    if paths.is_empty() {
        return Vec::new();
    }

    paths
        .iter()
        .enumerate()
        .map(|(i, &p)| ScheduledPacket {
            path_id: p.path_id,
            flags: if i == 0 { PacketFlags::NONE } else { PacketFlags::REDUNDANT_COPY },
        })
        .collect()
}
