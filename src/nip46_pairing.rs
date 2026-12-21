use anyhow::{Context, Result, bail};
use nostr_sdk::prelude::*;
use qrcode::{Color as QrColor, QrCode};

use super::{
    APP_ICON_URL, APP_NAME, APP_URL, CONNECT_PERMISSIONS, DEFAULT_RELAYS, normalize_relays,
    public_key_from_hex_strict,
};

/// One-shot pairing state shown to the user as a QR code.
#[derive(Clone)]
pub struct PairingAttempt {
    pub uri: String,
    pub client_secret_hex: String,
    #[allow(dead_code)]
    pub client_pubkey_hex: String,
    pub secret: String,
    pub relays: Vec<String>,
    #[allow(dead_code)]
    pub created_at: u64,
}

impl PairingAttempt {
    pub fn new(relays: &[String]) -> Result<Self> {
        let keys = Keys::generate();
        let client_secret_hex = keys.secret_key().to_secret_hex();
        let client_pubkey_hex = keys.public_key().to_hex();
        let secret = SecretKey::generate().to_secret_hex();

        let mut relays = normalize_relays(relays)?;
        if relays.is_empty() {
            relays = DEFAULT_RELAYS.iter().map(|r| (*r).to_owned()).collect();
        }

        let uri = build_connect_uri(&client_pubkey_hex, &relays, &secret)?;
        Ok(Self {
            uri,
            client_secret_hex,
            client_pubkey_hex,
            secret,
            relays,
            created_at: Timestamp::now().as_secs(),
        })
    }
}

/// Builds the `nostrconnect://` URI scanned by the remote signer.
pub fn build_connect_uri(
    client_pubkey_hex: &str,
    relays: &[String],
    secret: &str,
) -> Result<String> {
    let client = public_key_from_hex_strict(client_pubkey_hex)
        .context("invalid client pubkey for nostrconnect URI")?;
    if secret.trim().is_empty() {
        bail!("missing secret for nostrconnect URI");
    }
    let relays = normalize_relays(relays)?;
    if relays.is_empty() {
        bail!("at least one relay is required for nostrconnect URI");
    }

    let permissions = CONNECT_PERMISSIONS.join(",");
    let mut params = url::form_urlencoded::Serializer::new(String::new());
    params
        .append_pair("secret", secret)
        .append_pair("name", APP_NAME)
        .append_pair("url", APP_URL)
        .append_pair("image", APP_ICON_URL)
        .append_pair("perms", &permissions);
    for relay in &relays {
        params.append_pair("relay", relay);
    }

    Ok(format!(
        "nostrconnect://{}?{}",
        client.to_hex(),
        params.finish()
    ))
}

/// Renders `uri` as a crisp QR code in BGRA pixel order (white background,
/// black modules, 4-module quiet zone) with an integer scale of at least
/// `target_px` pixels on each side.
pub fn qr_bgra(uri: &str, target_px: u32) -> Result<(u32, u32, Vec<u8>)> {
    let code = QrCode::new(uri.as_bytes()).context("failed to encode NIP-46 URI as QR code")?;
    let colors = code.to_colors();
    let modules = code.width() as u32;
    debug_assert_eq!(colors.len(), (modules * modules) as usize);

    const QUIET_ZONE: u32 = 4;
    let total_modules = modules + QUIET_ZONE * 2;
    let scale = target_px.max(1).div_ceil(total_modules).max(1);
    let size = total_modules * scale;

    // Opaque white background.
    let mut pixels = vec![255u8; size as usize * size as usize * 4];
    for (index, color) in colors.iter().enumerate() {
        if *color != QrColor::Dark {
            continue;
        }
        let module_x = index as u32 % modules;
        let module_y = index as u32 / modules;
        let x0 = (QUIET_ZONE + module_x) * scale;
        let y0 = (QUIET_ZONE + module_y) * scale;
        for y in y0..y0 + scale {
            for x in x0..x0 + scale {
                let offset = (y as usize * size as usize + x as usize) * 4;
                pixels[offset..offset + 3].fill(0);
            }
        }
    }

    Ok((size, size, pixels))
}
