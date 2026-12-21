//! The publisher signs the exact UTF-8 bytes of UnSynapsed-release.json.
//! Its detached Ed25519 signature does not depend on GitHub's credentials.
use super::{LIMIT, Offer};
use anyhow::{Context, Result, anyhow, ensure};
use ring::signature::{ED25519, UnparsedPublicKey};
use serde::Deserialize;
use std::collections::BTreeSet;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    schema: u8,
    product: String,
    version: String,
    assets: Vec<File>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    name: String,
    size: u64,
    sha256: String,
}

pub(super) fn hex32(text: &str) -> Option<[u8; 32]> {
    if text.len() != 64 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut bytes = [0; 32];
    for (i, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(bytes)
}

pub(super) fn public_key(text: &str) -> Option<[u8; 32]> {
    let key = hex32(text)?;
    // Reject obvious placeholder keys, including all zeroes and the identity.
    if key.iter().all(|&b| b == key[0]) || key[1..].iter().all(|&b| b == 0) {
        return None;
    }
    Some(key)
}

pub(super) fn verify(
    key: &[u8; 32],
    bytes: &[u8],
    signature: &[u8],
    target: &str,
    offer: &Offer,
) -> Result<()> {
    UnparsedPublicKey::new(&ED25519, key)
        .verify(bytes, signature)
        .map_err(|_| anyhow!("The release signature is invalid. The update was stopped."))?;
    let manifest: Manifest =
        serde_json::from_slice(bytes).context("Could not read the signed release manifest.")?;
    ensure!(
        manifest.schema == 1
            && manifest.product == crate::APP_NAME
            && manifest.version == offer.version.to_string(),
        "The signed manifest does not match this release."
    );
    let mut names = BTreeSet::new();
    for file in &manifest.assets {
        ensure!(
            !file.name.is_empty()
                && names.insert(file.name.as_str())
                && (1..=LIMIT).contains(&file.size),
            "The signed manifest contains invalid or duplicate files."
        );
        let hash = hex32(&file.sha256).context("Invalid SHA-256 in the signed manifest.")?;
        if file.name == target {
            ensure!(
                file.size == offer.size && hash == offer.hash,
                "The download does not match the signed release manifest."
            );
        }
    }
    ensure!(
        names.contains(target),
        "The signed manifest has no build for this platform."
    );
    Ok(())
}
