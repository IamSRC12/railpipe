use serde::{Deserialize, Serialize};
use thiserror::Error;
use url::Url;

use crate::constants::DEFAULT_TCP_PORT;
use crate::messages::SecurityMode;

#[derive(Debug, Error)]
pub enum PairingError {
    #[error("invalid pairing URI: {0}")]
    InvalidUri(String),
    #[error("invalid hex field: {0}")]
    InvalidHex(#[from] hex::FromHexError),
    #[error("missing required field: {0}")]
    MissingField(&'static str),
}

/// QR pairing payload (`railpipe://pair?...`) for Direct AP & Shared LAN modes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairingInfo {
    pub session_id_hex: String,
    /// 256-bit (32-byte) secret encoded as 64 hex chars
    pub secret_hex: String,
    pub host_ip: String,
    pub port: u16,
    pub ssid: Option<String>,
    pub passphrase: Option<String>,
    pub band_ghz: Option<String>,
    pub security_mode: SecurityMode,
    pub device_name: String,
}

impl PairingInfo {
    pub fn to_qr_uri(&self) -> String {
        let mut url = Url::parse("railpipe://pair").expect("static URI valid");
        {
            let mut q = url.query_pairs_mut();
            q.append_pair("sid", &self.session_id_hex);
            q.append_pair("sec", &self.secret_hex);
            q.append_pair("host", &self.host_ip);
            q.append_pair("port", &self.port.to_string());
            q.append_pair("name", &self.device_name);
            let mode = match self.security_mode {
                SecurityMode::DirectApNoEncrypt => "ap_plain",
                SecurityMode::DirectApEncrypted => "ap_enc",
                SecurityMode::SharedLanEncrypted => "lan_enc",
            };
            q.append_pair("mode", mode);
            if let Some(ssid) = &self.ssid {
                q.append_pair("ssid", ssid);
            }
            if let Some(pw) = &self.passphrase {
                q.append_pair("pw", pw);
            }
            if let Some(band) = &self.band_ghz {
                q.append_pair("band", band);
            }
        }
        url.to_string()
    }

    pub fn from_qr_uri(uri: &str) -> Result<Self, PairingError> {
        let url = Url::parse(uri).map_err(|e| PairingError::InvalidUri(e.to_string()))?;
        if url.scheme() != "railpipe" || url.host_str() != Some("pair") {
            return Err(PairingError::InvalidUri("expected railpipe://pair".into()));
        }
        let get = |k: &str| -> Option<String> {
            url.query_pairs()
                .find(|(key, _)| key == k)
                .map(|(_, v)| v.into_owned())
        };
        let session_id_hex = get("sid").ok_or(PairingError::MissingField("sid"))?;
        let secret_hex = get("sec").ok_or(PairingError::MissingField("sec"))?;
        let host_ip = get("host").ok_or(PairingError::MissingField("host"))?;
        let port = get("port")
            .and_then(|s| s.parse::<u16>().ok())
            .unwrap_or(DEFAULT_TCP_PORT);
        let device_name = get("name").unwrap_or_else(|| "RailPipe Peer".into());
        let security_mode = match get("mode").as_deref() {
            Some("ap_plain") => SecurityMode::DirectApNoEncrypt,
            Some("ap_enc") => SecurityMode::DirectApEncrypted,
            _ => SecurityMode::SharedLanEncrypted,
        };
        // Validate hex lengths
        if hex::decode(&session_id_hex)?.len() != 16 {
            return Err(PairingError::InvalidUri("sid must be 16 bytes hex".into()));
        }
        if hex::decode(&secret_hex)?.len() != 32 {
            return Err(PairingError::InvalidUri("sec must be 32 bytes hex".into()));
        }

        Ok(Self {
            session_id_hex,
            secret_hex,
            host_ip,
            port,
            ssid: get("ssid"),
            passphrase: get("pw"),
            band_ghz: get("band"),
            security_mode,
            device_name,
        })
    }

    pub fn session_id_bytes(&self) -> Result<[u8; 16], PairingError> {
        let bytes = hex::decode(&self.session_id_hex)?;
        bytes
            .try_into()
            .map_err(|_| PairingError::InvalidUri("sid must be 16 bytes".into()))
    }

    /// Human-friendly 6-digit pairing code derived deterministically from `session_id_hex`.
    pub fn pairing_code(&self) -> String {
        pairing_code_from_session_hex(&self.session_id_hex)
    }

    pub fn secret_bytes(&self) -> Result<[u8; 32], PairingError> {
        let bytes = hex::decode(&self.secret_hex)?;
        bytes
            .try_into()
            .map_err(|_| PairingError::InvalidUri("sec must be 32 bytes".into()))
    }
}


/// Strip non-digit characters from user-entered pairing codes (e.g. "482-917" -> "482917").
pub fn normalize_pairing_code(input: &str) -> String {
    input.chars().filter(|c| c.is_ascii_digit()).collect()
}

/// Derive a deterministic human-friendly 6-digit pairing code ("XXX-XXX") from a session ID hex.
pub fn pairing_code_from_session_hex(session_id_hex: &str) -> String {
    let bytes = hex::decode(session_id_hex).unwrap_or_default();
    let val = if bytes.len() >= 4 {
        u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
    } else {
        let mut h: u32 = 2166136261;
        for b in session_id_hex.as_bytes() {
            h ^= *b as u32;
            h = h.wrapping_mul(16777619);
        }
        h
    };
    let code = val % 1_000_000;
    format!("{:03}-{:03}", code / 1000, code % 1000)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qr_uri_roundtrip() {
        let info = PairingInfo {
            session_id_hex: "00112233445566778899aabbccddeeff".into(),
            secret_hex: "aa".repeat(32),
            host_ip: "192.168.49.1".into(),
            port: 47200,
            ssid: Some("DIRECT-RP-Pixel".into()),
            passphrase: Some("Passw0rd123".into()),
            band_ghz: Some("5".into()),
            security_mode: SecurityMode::DirectApNoEncrypt,
            device_name: "Pixel 9".into(),
        };
        let uri = info.to_qr_uri();
        let parsed = PairingInfo::from_qr_uri(&uri).unwrap();
        assert_eq!(parsed, info);
    }
}
