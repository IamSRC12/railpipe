use railpipe_proto::{PairingInfo, SecurityMode};

use crate::crypto::random_bytes;

/// Generate a fresh Direct AP or Shared LAN pairing payload with a 256-bit secret.
#[allow(clippy::too_many_arguments)]
pub fn generate_pairing_info(
    host_ip: String,
    port: u16,
    device_name: String,
    ssid: Option<String>,
    passphrase: Option<String>,
    band_ghz: Option<String>,
    direct_ap: bool,
    encrypt_direct_ap: bool,
) -> PairingInfo {
    let session_id = random_bytes::<16>();
    let secret = random_bytes::<32>();
    let security_mode = if direct_ap {
        if encrypt_direct_ap {
            SecurityMode::DirectApEncrypted
        } else {
            SecurityMode::DirectApNoEncrypt
        }
    } else {
        SecurityMode::SharedLanEncrypted
    };
    PairingInfo {
        session_id_hex: hex::encode(session_id),
        secret_hex: hex::encode(secret),
        host_ip,
        port,
        ssid,
        passphrase,
        band_ghz,
        security_mode,
        device_name,
    }
}
