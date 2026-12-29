use std::sync::atomic::{AtomicU64, Ordering};

use chacha20poly1305::{
    aead::{Aead, KeyInit, Payload},
    ChaCha20Poly1305, Nonce,
};
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use rand::rngs::OsRng;
use rand::RngCore;
use sha2::Sha256;
use x25519_dalek::{PublicKey, StaticSecret};

use railpipe_proto::{
    frame::constant_time_eq, PipeKind, SecurityMode, AEAD_NONCE_LEN, FRAME_HEADER_LEN,
};

use crate::error::{RailPipeError, Result};

type HmacSha256 = Hmac<Sha256>;

/// Ephemeral X25519 keypair generated per session handshake.
pub struct EphemeralKeyPair {
    secret: StaticSecret,
    pub public: PublicKey,
}

impl Default for EphemeralKeyPair {
    fn default() -> Self {
        Self::generate()
    }
}

impl EphemeralKeyPair {
    pub fn generate() -> Self {
        let mut raw = [0u8; 32];
        OsRng.fill_bytes(&mut raw);
        let secret = StaticSecret::from(raw);
        let public = PublicKey::from(&secret);
        Self { secret, public }
    }

    pub fn public_bytes(&self) -> [u8; 32] {
        self.public.to_bytes()
    }

    pub fn diffie_hellman(self, peer_public: [u8; 32]) -> [u8; 32] {
        let peer = PublicKey::from(peer_public);
        self.secret.diffie_hellman(&peer).to_bytes()
    }
}

/// Session cryptographic state supporting Direct AP (default off) and Shared LAN (X25519 + ChaCha20-Poly1305).
pub struct SessionCrypto {
    pub mode: SecurityMode,
    tx_cipher: Option<ChaCha20Poly1305>,
    rx_cipher: Option<ChaCha20Poly1305>,
    pub attach_secret: [u8; 32],
    tx_direction: u8,
    tx_seq: AtomicU64,
}

impl SessionCrypto {
    /// Derive session keys from X25519 shared secret + handshake nonces (+ optional QR secret).
    pub fn derive(
        mode: SecurityMode,
        shared_secret: [u8; 32],
        client_nonce: [u8; 16],
        host_nonce: [u8; 16],
        qr_secret: Option<[u8; 32]>,
        is_host: bool,
    ) -> Self {
        let mut salt = Vec::with_capacity(64);
        salt.extend_from_slice(&client_nonce);
        salt.extend_from_slice(&host_nonce);
        if let Some(sec) = qr_secret {
            salt.extend_from_slice(&sec);
        }

        let hk = Hkdf::<Sha256>::new(Some(&salt), &shared_secret);
        let mut okm = [0u8; 96];
        hk.expand(b"railpipe-v1-session-keys", &mut okm)
            .expect("96 bytes is valid HKDF-SHA256 output");

        let mut c2h_key = [0u8; 32];
        let mut h2c_key = [0u8; 32];
        let mut attach_secret = [0u8; 32];
        c2h_key.copy_from_slice(&okm[0..32]);
        h2c_key.copy_from_slice(&okm[32..64]);
        attach_secret.copy_from_slice(&okm[64..96]);

        let (tx_key, rx_key, tx_direction) = if is_host {
            (h2c_key, c2h_key, 0x02)
        } else {
            (c2h_key, h2c_key, 0x01)
        };

        let (tx_cipher, rx_cipher) = if mode.encrypts_payload() {
            (
                Some(ChaCha20Poly1305::new((&tx_key).into())),
                Some(ChaCha20Poly1305::new((&rx_key).into())),
            )
        } else {
            (None, None)
        };

        Self {
            mode,
            tx_cipher,
            rx_cipher,
            attach_secret,
            tx_direction,
            tx_seq: AtomicU64::new(1),
        }
    }

    pub fn is_encrypting(&self) -> bool {
        self.tx_cipher.is_some()
    }

    /// Encrypt payload with ChaCha20-Poly1305 using the 18-byte frame header as AAD.
    /// Output format: `[12B nonce][ciphertext + 16B tag]`.
    pub fn encrypt(
        &self,
        pipe_id: u64,
        header: &[u8; FRAME_HEADER_LEN],
        plaintext: &[u8],
    ) -> Result<Vec<u8>> {
        let cipher = match &self.tx_cipher {
            Some(c) => c,
            None => return Ok(plaintext.to_vec()),
        };
        let seq = self.tx_seq.fetch_add(1, Ordering::Relaxed);
        let mut nonce_bytes = [0u8; AEAD_NONCE_LEN];
        nonce_bytes[0] = self.tx_direction;
        nonce_bytes[1..4].copy_from_slice(&(pipe_id as u32).to_le_bytes()[0..3]);
        nonce_bytes[4..12].copy_from_slice(&seq.to_le_bytes());
        let nonce = Nonce::from_slice(&nonce_bytes);

        let ciphertext = cipher
            .encrypt(
                nonce,
                Payload {
                    msg: plaintext,
                    aad: header,
                },
            )
            .map_err(|e| RailPipeError::Crypto(format!("encrypt failed: {e}")))?;

        let mut out = Vec::with_capacity(AEAD_NONCE_LEN + ciphertext.len());
        out.extend_from_slice(&nonce_bytes);
        out.extend_from_slice(&ciphertext);
        Ok(out)
    }

    /// Decrypt payload encrypted by `encrypt()`.
    pub fn decrypt(&self, header: &[u8; FRAME_HEADER_LEN], data: &[u8]) -> Result<Vec<u8>> {
        let cipher = match &self.rx_cipher {
            Some(c) => c,
            None => return Ok(data.to_vec()),
        };
        if data.len() < AEAD_NONCE_LEN + 16 {
            return Err(RailPipeError::Crypto("ciphertext truncated".into()));
        }
        let nonce = Nonce::from_slice(&data[..AEAD_NONCE_LEN]);
        let ciphertext = &data[AEAD_NONCE_LEN..];
        cipher
            .decrypt(
                nonce,
                Payload {
                    msg: ciphertext,
                    aad: header,
                },
            )
            .map_err(|_| RailPipeError::Crypto("AEAD authentication failed".into()))
    }

    pub fn attach_proof(&self, session_id: &[u8; 16], pipe_kind: PipeKind) -> [u8; 32] {
        compute_attach_hmac(&self.attach_secret, session_id, pipe_kind)
    }

    pub fn verify_attach_proof(
        &self,
        session_id: &[u8; 16],
        pipe_kind: PipeKind,
        proof: &[u8; 32],
    ) -> bool {
        let expected = compute_attach_hmac(&self.attach_secret, session_id, pipe_kind);
        constant_time_eq(&expected, proof)
    }
}

/// Compute `HMAC-SHA256(attach_secret, session_id || pipe_kind_byte)`.
pub fn compute_attach_hmac(
    attach_secret: &[u8; 32],
    session_id: &[u8; 16],
    pipe_kind: PipeKind,
) -> [u8; 32] {
    let mut mac =
        <HmacSha256 as Mac>::new_from_slice(attach_secret).expect("HMAC accepts any key length");
    mac.update(session_id);
    mac.update(&[pipe_kind as u8]);
    let result = mac.finalize().into_bytes();
    let mut out = [0u8; 32];
    out.copy_from_slice(&result);
    out
}

pub fn random_bytes<const N: usize>() -> [u8; N] {
    let mut buf = [0u8; N];
    OsRng.fill_bytes(&mut buf);
    buf
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn x25519_chacha_roundtrip_and_aad_protection() {
        let c_kp = EphemeralKeyPair::generate();
        let h_kp = EphemeralKeyPair::generate();
        let c_pub = c_kp.public_bytes();
        let h_pub = h_kp.public_bytes();
        let c_shared = c_kp.diffie_hellman(h_pub);
        let h_shared = h_kp.diffie_hellman(c_pub);
        assert_eq!(c_shared, h_shared);

        let cn = [1u8; 16];
        let hn = [2u8; 16];
        let client = SessionCrypto::derive(
            SecurityMode::SharedLanEncrypted,
            c_shared,
            cn,
            hn,
            None,
            false,
        );
        let host = SessionCrypto::derive(
            SecurityMode::SharedLanEncrypted,
            h_shared,
            cn,
            hn,
            None,
            true,
        );

        let header = [0x42u8; FRAME_HEADER_LEN];
        let plain = b"zero-cloud multi-path chunk payload";
        let ct = client.encrypt(1, &header, plain).unwrap();
        assert_ne!(ct, plain);
        let dec = host.decrypt(&header, &ct).unwrap();
        assert_eq!(dec, plain);

        let mut bad_header = header;
        bad_header[5] ^= 0x01;
        assert!(host.decrypt(&bad_header, &ct).is_err());

        let sid = [9u8; 16];
        let proof = client.attach_proof(&sid, PipeKind::UsbAdb);
        assert!(host.verify_attach_proof(&sid, PipeKind::UsbAdb, &proof));
        assert!(!host.verify_attach_proof(&sid, PipeKind::Wifi24, &proof));
    }
}
