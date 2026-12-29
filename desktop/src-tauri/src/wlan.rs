use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct WlanJoinResult {
    pub ok: bool,
    pub ssid: String,
    pub message: String,
    pub output: String,
}

/// Escape characters that are special in XML element text.
pub fn xml_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Validate a WPA2-PSK passphrase or 64-hex-char raw key.
fn classify_key_type(passphrase: &str) -> Result<&'static str, String> {
    if passphrase.len() == 64 && passphrase.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Ok("networkKey");
    }
    let bytes = passphrase.as_bytes();
    if bytes.len() < 8 || bytes.len() > 63 {
        return Err("Passphrase must be 8-63 characters (or 64 hex chars).".into());
    }
    if !bytes.iter().all(|b| (0x20..=0x7E).contains(b)) {
        return Err("Passphrase must contain printable ASCII characters.".into());
    }
    Ok("passPhrase")
}

/// Build a Windows WLAN Profile XML string for WPA2-PSK / AES Direct AP joining.
pub fn build_wpa2_profile_xml(ssid: &str, passphrase: &str) -> Result<String, String> {
    let ssid_bytes = ssid.as_bytes();
    if ssid_bytes.is_empty() || ssid_bytes.len() > 32 {
        return Err("SSID must be between 1 and 32 UTF-8 bytes.".into());
    }
    let key_type = classify_key_type(passphrase)?;
    let ssid_hex = hex::encode_upper(ssid_bytes);
    let ssid_xml = xml_escape(ssid);
    let key_xml = xml_escape(passphrase);

    Ok(format!(
        r#"<?xml version="1.0"?>
<WLANProfile xmlns="http://www.microsoft.com/networking/WLAN/profile/v1">
    <name>{ssid_xml}</name>
    <SSIDConfig>
        <SSID>
            <hex>{ssid_hex}</hex>
            <name>{ssid_xml}</name>
        </SSID>
    </SSIDConfig>
    <connectionType>ESS</connectionType>
    <connectionMode>manual</connectionMode>
    <MSM>
        <security>
            <authEncryption>
                <authentication>WPA2PSK</authentication>
                <encryption>AES</encryption>
                <useOneX>false</useOneX>
            </authEncryption>
            <sharedKey>
                <keyType>{key_type}</keyType>
                <protected>false</protected>
                <keyMaterial>{key_xml}</keyMaterial>
            </sharedKey>
        </security>
    </MSM>
</WLANProfile>"#
    ))
}

struct TempFileGuard(PathBuf);

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Join a peer Direct AP Wi-Fi network using `netsh wlan` with a current-user profile.
/// Requires zero UAC/administrator elevation on Windows 10/11.
#[cfg(target_os = "windows")]
pub async fn join_direct_ap(ssid: &str, passphrase: &str) -> Result<WlanJoinResult, String> {
    use tokio::process::Command;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let ssid = ssid.trim();
    let passphrase = passphrase.trim();
    let xml = build_wpa2_profile_xml(ssid, passphrase)?;

    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let temp_path = std::env::temp_dir().join(format!(
        "railpipe-wlan-{}-{stamp}.xml",
        std::process::id()
    ));
    std::fs::write(&temp_path, xml.as_bytes())
        .map_err(|e| format!("Failed to write temporary WLAN profile: {e}"))?;
    let _cleanup = TempFileGuard(temp_path.clone());

    let filename_arg = format!("filename={}", temp_path.to_string_lossy());
    let add_out = Command::new("netsh")
        .args(["wlan", "add", "profile", &filename_arg, "user=current"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .await
        .map_err(|e| format!("Failed to invoke netsh wlan add profile: {e}"))?;

    let add_text = format!(
        "{}{}",
        String::from_utf8_lossy(&add_out.stdout),
        String::from_utf8_lossy(&add_out.stderr)
    )
    .trim()
    .to_string();

    if !add_out.status.success() {
        return Err(if add_text.is_empty() {
            "netsh wlan add profile failed".into()
        } else {
            add_text
        });
    }

    let name_arg = format!("name={ssid}");
    let ssid_arg = format!("ssid={ssid}");
    let conn_out = Command::new("netsh")
        .args(["wlan", "connect", &name_arg, &ssid_arg])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .await
        .map_err(|e| format!("Failed to invoke netsh wlan connect: {e}"))?;

    let conn_text = format!(
        "{}{}",
        String::from_utf8_lossy(&conn_out.stdout),
        String::from_utf8_lossy(&conn_out.stderr)
    )
    .trim()
    .to_string();

    let combined = [add_text, conn_text.clone()]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n");

    if !conn_out.status.success() {
        return Err(if conn_text.is_empty() {
            format!("netsh wlan connect failed for {ssid}")
        } else {
            conn_text
        });
    }

    Ok(WlanJoinResult {
        ok: true,
        ssid: ssid.to_string(),
        message: format!("Connection request sent for {ssid}"),
        output: combined,
    })
}

#[cfg(not(target_os = "windows"))]
pub async fn join_direct_ap(ssid: &str, _passphrase: &str) -> Result<WlanJoinResult, String> {
    let _ = (SystemTime::now(), UNIX_EPOCH, PathBuf::new(), TempFileGuard);
    Err(format!(
        "Direct AP auto-join via netsh is only supported on Windows (requested SSID: {ssid})"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_xml_special_chars() {
        assert_eq!(xml_escape("A&B<C>\"D'"), "A&amp;B&lt;C&gt;&quot;D&apos;");
    }

    #[test]
    fn builds_valid_wpa2_profile() {
        let xml = build_wpa2_profile_xml("DIRECT-RP-Pixel 9", "Pass&Word<123>").unwrap();
        assert!(xml.contains("<name>DIRECT-RP-Pixel 9</name>"));
        assert!(xml.contains("<keyType>passPhrase</keyType>"));
        assert!(xml.contains("<keyMaterial>Pass&amp;Word&lt;123&gt;</keyMaterial>"));
        assert!(xml.contains("<authentication>WPA2PSK</authentication>"));
        assert!(xml.contains("<encryption>AES</encryption>"));
    }

    #[test]
    fn rejects_short_passphrase() {
        assert!(build_wpa2_profile_xml("Test", "short").is_err());
    }
}
