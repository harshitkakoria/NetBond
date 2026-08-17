use std::collections::BTreeMap;
use std::time::{Duration, Instant};

#[derive(Debug)]
struct BufferedPacket {
    seq_num: u64,
    payload: Vec<u8>,
    received_at: Instant,
}

#[derive(Debug)]
pub struct JitterBufferStats {
    pub in_order_count: u64,
    pub reordered_count: u64,
    pub duplicate_dropped: u64,
    pub timeout_gaps_skipped: u64,
    pub current_buffer_len: usize,
}

/// Jitter buffer that restores sequential packet ordering across multi-path connections,
/// eliminates duplicates (crucial for REDUNDANT mode), and prevents head-of-line blocking via adaptive timeout.
pub struct JitterBuffer {
    expected_seq: u64,
    initialized: bool,
    buffer: BTreeMap<u64, BufferedPacket>,
    max_capacity: usize,
    timeout: Duration,
    stats: JitterBufferStats,
    last_head_wait_start: Instant,
}

impl JitterBuffer {
    pub fn new(timeout_ms: u64, max_capacity: usize) -> Self {
        Self {
            expected_seq: 1,
            initialized: false,
            buffer: BTreeMap::new(),
            max_capacity,
            timeout: Duration::from_millis(timeout_ms),
            stats: JitterBufferStats {
                in_order_count: 0,
                reordered_count: 0,
                duplicate_dropped: 0,
                timeout_gaps_skipped: 0,
                current_buffer_len: 0,
            },
            last_head_wait_start: Instant::now(),
        }
    }

    /// Set timeout dynamically (e.g. based on RTT variance)
    pub fn set_timeout(&mut self, timeout: Duration) {
        self.timeout = timeout;
    }

    /// Reset buffer state
    pub fn reset(&mut self) {
        self.expected_seq = 1;
        self.initialized = false;
        self.buffer.clear();
        self.last_head_wait_start = Instant::now();
    }

    /// Insert a received packet and return ready, sequential packets
    pub fn push(&mut self, seq_num: u64, payload: Vec<u8>) -> Vec<Vec<u8>> {
        let now = Instant::now();

        // First packet initializes the sequence window
        if !self.initialized {
            self.expected_seq = seq_num;
            self.initialized = true;
            self.last_head_wait_start = now;
        }

        let mut ready = Vec::new();

        // 1. Packet is from the past (duplicate or very late)
        if seq_num < self.expected_seq {
            // Drop duplicate
            self.stats.duplicate_dropped += 1;
            return ready;
        }

        // 2. Exactly the expected packet
        if seq_num == self.expected_seq {
            self.stats.in_order_count += 1;
            ready.push(payload);
            self.expected_seq += 1;
            self.last_head_wait_start = now;

            // Drain any contiguous packets from buffer
            self.drain_contiguous(&mut ready);
            self.update_stats();
            return ready;
        }

        // 3. Out-of-order packet (seq_num > expected_seq)
        if self.buffer.contains_key(&seq_num) {
            // Already buffered (duplicate)
            self.stats.duplicate_dropped += 1;
            return ready;
        }

        // Check if buffer capacity exceeded or timeout has expired for the missing packet
        if self.buffer.len() >= self.max_capacity || now.duration_since(self.last_head_wait_start) >= self.timeout {
            // Gap skip: Advance expected_seq to oldest packet in buffer
            self.skip_gap_and_drain(&mut ready);
        }

        // Buffer the packet
        self.buffer.insert(
            seq_num,
            BufferedPacket {
                seq_num,
                payload,
                received_at: now,
            },
        );

        // If the inserted packet allows draining now
        if seq_num == self.expected_seq {
            if let Some(packet) = self.buffer.remove(&seq_num) {
                ready.push(packet.payload);
                self.expected_seq += 1;
                self.last_head_wait_start = now;
                self.drain_contiguous(&mut ready);
            }
        }

        self.update_stats();
        ready
    }

    /// Flush packets whose waiting deadline has passed
    pub fn flush_timed_out(&mut self) -> Vec<Vec<u8>> {
        let mut ready = Vec::new();
        if self.buffer.is_empty() {
            return ready;
        }

        let now = Instant::now();
        if now.duration_since(self.last_head_wait_start) >= self.timeout {
            self.skip_gap_and_drain(&mut ready);
        }

        self.update_stats();
        ready
    }

    fn drain_contiguous(&mut self, ready: &mut Vec<Vec<u8>>) {
        while let Some(entry) = self.buffer.first_entry() {
            if *entry.key() == self.expected_seq {
                let packet = entry.remove();
                self.stats.reordered_count += 1;
                ready.push(packet.payload);
                self.expected_seq += 1;
                self.last_head_wait_start = Instant::now();
            } else {
                break;
            }
        }
    }

    fn skip_gap_and_drain(&mut self, ready: &mut Vec<Vec<u8>>) {
        if let Some((&first_seq, _)) = self.buffer.iter().next() {
            if first_seq > self.expected_seq {
                self.stats.timeout_gaps_skipped += first_seq - self.expected_seq;
                self.expected_seq = first_seq;
                self.last_head_wait_start = Instant::now();
                self.drain_contiguous(ready);
            }
        }
    }

    fn update_stats(&mut self) {
        self.stats.current_buffer_len = self.buffer.len();
    }

    pub fn stats(&self) -> &JitterBufferStats {
        &self.stats
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_in_order_delivery() {
        let mut jb = JitterBuffer::new(50, 100);
        let p1 = jb.push(1, b"pkt1".to_vec());
        assert_eq!(p1, vec![b"pkt1".to_vec()]);

        let p2 = jb.push(2, b"pkt2".to_vec());
        assert_eq!(p2, vec![b"pkt2".to_vec()]);

        let p3 = jb.push(3, b"pkt3".to_vec());
        assert_eq!(p3, vec![b"pkt3".to_vec()]);
    }

    #[test]
    fn test_reordering_out_of_order() {
        let mut jb = JitterBuffer::new(50, 100);
        // Packets arrive in order: 1, 3, 4, 2
        let r1 = jb.push(1, b"pkt1".to_vec());
        assert_eq!(r1, vec![b"pkt1".to_vec()]);

        let r3 = jb.push(3, b"pkt3".to_vec());
        assert!(r3.is_empty()); // Buffered, waiting for 2

        let r4 = jb.push(4, b"pkt4".to_vec());
        assert!(r4.is_empty()); // Buffered, waiting for 2

        let r2 = jb.push(2, b"pkt2".to_vec());
        // 2 arrived -> drains 2, 3, 4!
        assert_eq!(r2, vec![b"pkt2".to_vec(), b"pkt3".to_vec(), b"pkt4".to_vec()]);
    }

    #[test]
    fn test_duplicate_dropping() {
        let mut jb = JitterBuffer::new(50, 100);
        let _ = jb.push(1, b"pkt1".to_vec());

        // Duplicate of 1
        let d1 = jb.push(1, b"pkt1_dup".to_vec());
        assert!(d1.is_empty());
        assert_eq!(jb.stats().duplicate_dropped, 1);

        // Duplicate of buffered future packet
        let _ = jb.push(3, b"pkt3".to_vec());
        let d3 = jb.push(3, b"pkt3_dup".to_vec());
        assert!(d3.is_empty());
        assert_eq!(jb.stats().duplicate_dropped, 2);
    }

    #[test]
    fn test_gap_timeout_skip() {
        let mut jb = JitterBuffer::new(10, 100); // 10ms timeout
        let _ = jb.push(1, b"pkt1".to_vec());

        // Packet 2 is lost! Packet 3 arrives
        let _ = jb.push(3, b"pkt3".to_vec());

        std::thread::sleep(Duration::from_millis(15));
        // Flush timed out packets
        let flushed = jb.flush_timed_out();
        assert_eq!(flushed, vec![b"pkt3".to_vec()]);
        assert_eq!(jb.stats().timeout_gaps_skipped, 1);
    }
}
