use std::convert::TryInto;
use std::fmt;

/// Magic bytes identifying NetBond packets: "NB"
pub const MAGIC_BYTES: [u8; 2] = [0x4E, 0x42];
pub const PROTOCOL_VERSION: u8 = 1;
pub const HEADER_LEN: usize = 24;
pub const TAG_LEN: usize = 16;
pub const MAX_PACKET_SIZE: usize = 2048;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum MessageType {
    /// IP data packet tunneled over UDP
    Data = 0x01,
    /// Keepalive / RTT probe ping from client
    Ping = 0x02,
    /// Keepalive / RTT response pong from server
    Pong = 0x03,
    /// Handshake init
    Handshake = 0x04,
    /// Handshake acknowledgment
    HandshakeAck = 0x05,
    /// Disconnect notice
    Disconnect = 0x06,
}

impl MessageType {
    pub fn from_u8(val: u8) -> Option<Self> {
        match val {
            0x01 => Some(MessageType::Data),
            0x02 => Some(MessageType::Ping),
            0x03 => Some(MessageType::Pong),
            0x04 => Some(MessageType::Handshake),
            0x05 => Some(MessageType::HandshakeAck),
            0x06 => Some(MessageType::Disconnect),
            _ => None,
        }
    }
}

impl fmt::Display for MessageType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MessageType::Data => write!(f, "DATA"),
            MessageType::Ping => write!(f, "PING"),
            MessageType::Pong => write!(f, "PONG"),
            MessageType::Handshake => write!(f, "HANDSHAKE"),
            MessageType::HandshakeAck => write!(f, "HANDSHAKE_ACK"),
            MessageType::Disconnect => write!(f, "DISCONNECT"),
        }
    }
}

/// Bit flags in header
pub struct PacketFlags;
impl PacketFlags {
    pub const NONE: u8 = 0x00;
    pub const REDUNDANT_COPY: u8 = 0x01; // Marker for redundant duplicate packet
    pub const COMPRESSED: u8 = 0x02;
}

/// NetBond wire header (24 bytes):
/// 0..2   : Magic ('N', 'B')
/// 2      : Version (1)
/// 3      : Message Type (1: Data, 2: Ping, 3: Pong, etc.)
/// 4      : Path/Interface ID (u8)
/// 5      : Flags (u8)
/// 6..8   : Payload Length (u16, big endian)
/// 8..16  : Monotonic Sequence Number (u64, big endian)
/// 16..24 : Timestamp in milliseconds (u64, big endian)
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PacketHeader {
    pub version: u8,
    pub msg_type: MessageType,
    pub path_id: u8,
    pub flags: u8,
    pub payload_len: u16,
    pub seq_num: u64,
    pub timestamp_ms: u64,
}

impl PacketHeader {
    pub fn new(msg_type: MessageType, path_id: u8, flags: u8, seq_num: u64, timestamp_ms: u64, payload_len: u16) -> Self {
        Self {
            version: PROTOCOL_VERSION,
            msg_type,
            path_id,
            flags,
            payload_len,
            seq_num,
            timestamp_ms,
        }
    }

    /// Serialize the header into a 24-byte buffer
    pub fn encode(&self, buf: &mut [u8]) -> Result<(), &'static str> {
        if buf.len() < HEADER_LEN {
            return Err("Buffer too small for header");
        }
        buf[0..2].copy_from_slice(&MAGIC_BYTES);
        buf[2] = self.version;
        buf[3] = self.msg_type as u8;
        buf[4] = self.path_id;
        buf[5] = self.flags;
        buf[6..8].copy_from_slice(&self.payload_len.to_be_bytes());
        buf[8..16].copy_from_slice(&self.seq_num.to_be_bytes());
        buf[16..24].copy_from_slice(&self.timestamp_ms.to_be_bytes());
        Ok(())
    }

    /// Deserialize header from buffer
    pub fn decode(buf: &[u8]) -> Result<Self, &'static str> {
        if buf.len() < HEADER_LEN {
            return Err("Buffer too small for NetBond header");
        }
        if buf[0..2] != MAGIC_BYTES {
            return Err("Invalid NetBond magic bytes");
        }
        let version = buf[2];
        if version != PROTOCOL_VERSION {
            return Err("Unsupported protocol version");
        }
        let msg_type = MessageType::from_u8(buf[3]).ok_or("Unknown message type")?;
        let path_id = buf[4];
        let flags = buf[5];
        let payload_len = u16::from_be_bytes(buf[6..8].try_into().unwrap());
        let seq_num = u64::from_be_bytes(buf[8..16].try_into().unwrap());
        let timestamp_ms = u64::from_be_bytes(buf[16..24].try_into().unwrap());

        Ok(Self {
            version,
            msg_type,
            path_id,
            flags,
            payload_len,
            seq_num,
            timestamp_ms,
        })
    }
}

/// Current epoch time in milliseconds
pub fn current_time_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_header_encode_decode() {
        let header = PacketHeader::new(MessageType::Data, 2, PacketFlags::REDUNDANT_COPY, 123456789, 987654321, 1420);
        let mut buf = [0u8; HEADER_LEN];
        header.encode(&mut buf).unwrap();

        let decoded = PacketHeader::decode(&buf).unwrap();
        assert_eq!(header, decoded);
    }
}
