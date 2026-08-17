use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use sha2::{Digest, Sha256};
use std::fmt;

pub const KEY_LEN: usize = 32;
pub const NONCE_LEN: usize = 12;
pub const TAG_LEN: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum TrafficDirection {
    ClientToServer = 0x01,
    ServerToClient = 0x02,
}

#[derive(Clone)]
pub struct CryptoEngine {
    cipher: ChaCha20Poly1305,
    key_bytes: [u8; KEY_LEN],
    direction: TrafficDirection,
}

impl CryptoEngine {
    /// Create a new CryptoEngine with a 32-byte key and traffic direction
    pub fn new(key_bytes: [u8; KEY_LEN], direction: TrafficDirection) -> Self {
        let key = Key::from_slice(&key_bytes);
        let cipher = ChaCha20Poly1305::new(key);
        Self {
            cipher,
            key_bytes,
            direction,
        }
    }

    /// Derive a 32-byte key from a passphrase or hex string
    pub fn from_passphrase(passphrase: &str, direction: TrafficDirection) -> Self {
        let key_bytes = if passphrase.len() == 64 && hex::decode(passphrase).is_ok() {
            let decoded = hex::decode(passphrase).unwrap();
            let mut k = [0u8; KEY_LEN];
            k.copy_from_slice(&decoded);
            k
        } else {
            let mut hasher = Sha256::new();
            hasher.update(passphrase.as_bytes());
            let result = hasher.finalize();
            let mut k = [0u8; KEY_LEN];
            k.copy_from_slice(&result);
            k
        };
        Self::new(key_bytes, direction)
    }

    /// Generate a cryptographically secure random 32-byte key as a hex string
    pub fn generate_key_hex() -> String {
        use rand::RngCore;
        let mut key = [0u8; KEY_LEN];
        rand::thread_rng().fill_bytes(&mut key);
        hex::encode(key)
    }

    /// Construct a 96-bit nonce:
    /// byte 0    : direction (0x01 client->server, 0x02 server->client)
    /// byte 1    : path_id
    /// byte 2..10: seq_num (8 bytes, big-endian)
    /// byte 10..12: salt/counter (2 bytes)
    pub fn construct_nonce(direction: TrafficDirection, path_id: u8, seq_num: u64, salt: u16) -> [u8; NONCE_LEN] {
        let mut nonce = [0u8; NONCE_LEN];
        nonce[0] = direction as u8;
        nonce[1] = path_id;
        nonce[2..10].copy_from_slice(&seq_num.to_be_bytes());
        nonce[10..12].copy_from_slice(&salt.to_be_bytes());
        nonce
    }

    /// Encrypt plaintext with associated authenticated data (header)
    /// Appends the 16-byte Poly1305 auth tag to the ciphertext
    pub fn encrypt(&self, path_id: u8, seq_num: u64, aad: &[u8], plaintext: &[u8]) -> Result<Vec<u8>, &'static str> {
        let nonce_bytes = Self::construct_nonce(self.direction, path_id, seq_num, 0);
        let nonce = Nonce::from_slice(&nonce_bytes);

        let payload = Payload {
            msg: plaintext,
            aad,
        };

        self.cipher
            .encrypt(nonce, payload)
            .map_err(|_| "AEAD Encryption failed")
    }

    /// Decrypt ciphertext using associated authenticated data (header)
    pub fn decrypt(
        &self,
        sender_direction: TrafficDirection,
        path_id: u8,
        seq_num: u64,
        aad: &[u8],
        ciphertext: &[u8],
    ) -> Result<Vec<u8>, &'static str> {
        let nonce_bytes = Self::construct_nonce(sender_direction, path_id, seq_num, 0);
        let nonce = Nonce::from_slice(&nonce_bytes);

        let payload = Payload {
            msg: ciphertext,
            aad,
        };

        self.cipher
            .decrypt(nonce, payload)
            .map_err(|_| "AEAD Decryption / Authentication failed")
    }

    pub fn key_hex(&self) -> String {
        hex::encode(self.key_bytes)
    }
}

impl fmt::Debug for CryptoEngine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CryptoEngine")
            .field("direction", &self.direction)
            .field("key_hex", &"***REDACTED***")
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_encrypt_decrypt() {
        let key = CryptoEngine::generate_key_hex();
        let client_crypto = CryptoEngine::from_passphrase(&key, TrafficDirection::ClientToServer);
        let server_crypto = CryptoEngine::from_passphrase(&key, TrafficDirection::ServerToClient);

        let plaintext = b"Hello NetBond High Speed Tunnel!";
        let aad = b"header_data_aad";
        let seq = 42;
        let path_id = 1;

        // Client encrypts
        let ciphertext = client_crypto.encrypt(path_id, seq, aad, plaintext).unwrap();

        // Server decrypts with sender direction ClientToServer
        let decrypted = server_crypto
            .decrypt(TrafficDirection::ClientToServer, path_id, seq, aad, &ciphertext)
            .unwrap();

        assert_eq!(plaintext.as_slice(), decrypted.as_slice());
    }

    #[test]
    fn test_tamper_detection() {
        let key = "my_super_secret_key_12345";
        let client_crypto = CryptoEngine::from_passphrase(key, TrafficDirection::ClientToServer);
        let server_crypto = CryptoEngine::from_passphrase(key, TrafficDirection::ServerToClient);

        let plaintext = b"Tamper test";
        let aad = b"aad";
        let seq = 1;
        let path_id = 0;

        let mut ciphertext = client_crypto.encrypt(path_id, seq, aad, plaintext).unwrap();
        // Tamper with ciphertext
        ciphertext[0] ^= 0xFF;

        let res = server_crypto.decrypt(TrafficDirection::ClientToServer, path_id, seq, aad, &ciphertext);
        assert!(res.is_err());
    }
}
