use std::path::Path;

use aes_gcm::{
    Aes256Gcm, Nonce,
    aead::{Aead, Generate, Key, KeyInit, Payload},
};
use anyhow::{Context, Result, bail};
use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zeroize::{Zeroize, Zeroizing};

const KEYRING_SERVICE: &str = "wol-popup-secrets-to-ai";
const STORE_VERSION: u8 = 1;

#[derive(Debug, Serialize, Deserialize)]
pub struct EncryptedSecretFile {
    version: u8,
    nonce: String,
    ciphertext: String,
}

pub fn encrypt(project_root: &Path, plaintext: &mut Vec<u8>) -> Result<EncryptedSecretFile> {
    let credential = credential_name(project_root);
    let key = master_key(&credential, true)?;
    let cipher = Aes256Gcm::new_from_slice(key.as_slice())
        .map_err(|_| anyhow::anyhow!("invalid master key length"))?;
    let nonce = Nonce::generate();
    let ciphertext = cipher
        .encrypt(
            &nonce,
            Payload {
                msg: plaintext.as_slice(),
                aad: credential.as_bytes(),
            },
        )
        .map_err(|_| anyhow::anyhow!("cannot encrypt the secret store"))?;
    plaintext.zeroize();
    Ok(EncryptedSecretFile {
        version: STORE_VERSION,
        nonce: BASE64.encode(nonce),
        ciphertext: BASE64.encode(ciphertext),
    })
}

pub fn decrypt(project_root: &Path, bytes: &[u8]) -> Result<Option<Vec<u8>>> {
    let value: serde_json::Value =
        serde_json::from_slice(bytes).context("cannot decode the secret store metadata")?;
    if value.get("ciphertext").is_none() {
        // Legacy plaintext store. It is migrated on the next successful write.
        return Ok(None);
    }
    let encrypted: EncryptedSecretFile =
        serde_json::from_value(value).context("cannot decode the encrypted secret store")?;
    if encrypted.version != STORE_VERSION {
        bail!("unsupported secret store version {}", encrypted.version);
    }
    let credential = credential_name(project_root);
    let key = master_key(&credential, false)?;
    let cipher = Aes256Gcm::new_from_slice(key.as_slice())
        .map_err(|_| anyhow::anyhow!("invalid master key length"))?;
    let nonce_bytes = BASE64.decode(&encrypted.nonce).context("invalid nonce")?;
    let ciphertext = BASE64
        .decode(&encrypted.ciphertext)
        .context("invalid ciphertext")?;
    let nonce = Nonce::try_from(nonce_bytes.as_slice())
        .map_err(|_| anyhow::anyhow!("invalid nonce length"))?;
    let plaintext = cipher
        .decrypt(
            &nonce,
            Payload {
                msg: ciphertext.as_slice(),
                aad: credential.as_bytes(),
            },
        )
        .map_err(|_| anyhow::anyhow!("cannot decrypt the secret store"))?;
    Ok(Some(plaintext))
}

pub fn delete_master_key(project_root: &Path) -> Result<()> {
    ensure_platform_store()?;
    let entry = new_entry(&credential_name(project_root))?;
    match entry.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(error) => Err(error).context("cannot delete the project master key"),
    }
}

#[cfg(target_os = "linux")]
fn secret_service_socket_available() -> bool {
    let Some(address) = std::env::var_os("DBUS_SESSION_BUS_ADDRESS") else {
        return false;
    };
    address.to_string_lossy().split(',').any(|entry| {
        if let Some(path) = entry.strip_prefix("unix:path=") {
            Path::new(path).exists()
        } else {
            entry.starts_with("unix:abstract=")
        }
    })
}

#[cfg(target_os = "linux")]
fn ensure_platform_store() -> Result<()> {
    static INIT: std::sync::OnceLock<Result<(), String>> = std::sync::OnceLock::new();
    if secret_service_socket_available() {
        return Ok(());
    }
    INIT.get_or_init(|| {
        let store = linux_keyutils_keyring_store::Store::new()
            .map_err(|error| format!("cannot initialize the Linux kernel keyring: {error}"))?;
        keyring_core::set_default_store(store);
        Ok(())
    })
    .clone()
    .map_err(|error| anyhow::anyhow!(error))
}

#[cfg(not(target_os = "linux"))]
fn ensure_platform_store() -> Result<()> {
    Ok(())
}

fn credential_name(project_root: &Path) -> String {
    let digest = Sha256::digest(project_root.to_string_lossy().as_bytes());
    format!("project:{}", hex::encode(digest))
}

fn new_entry(credential: &str) -> Result<keyring_core::Entry> {
    #[cfg(target_os = "linux")]
    {
        keyring_core::Entry::new(KEYRING_SERVICE, credential)
            .context("cannot initialize the operating system keyring")
    }
    #[cfg(not(target_os = "linux"))]
    {
        keyring::Entry::new(KEYRING_SERVICE, credential)
            .map(|entry| entry.inner)
            .context("cannot initialize the operating system keyring")
    }
}

fn master_key(credential: &str, create_if_missing: bool) -> Result<Zeroizing<Vec<u8>>> {
    ensure_platform_store()?;
    #[cfg(target_os = "linux")]
    {
        if let Ok(key) = master_key_inner(credential, create_if_missing) {
            return Ok(key);
        }
        let store = linux_keyutils_keyring_store::Store::new()
            .map_err(|error| anyhow::anyhow!(error.to_string()))?;
        keyring_core::set_default_store(store);
    }
    master_key_inner(credential, create_if_missing)
}

fn master_key_inner(credential: &str, create_if_missing: bool) -> Result<Zeroizing<Vec<u8>>> {
    let entry = new_entry(credential)?;
    match entry.get_secret() {
        Ok(key) if key.len() == 32 => Ok(Zeroizing::new(key)),
        Ok(_) => bail!("the project master key has an invalid length"),
        Err(keyring::Error::NoEntry) if !create_if_missing => {
            bail!("the project master key is unavailable; unlock or restore the OS keyring")
        }
        Err(keyring::Error::NoEntry) => {
            let key = Key::<Aes256Gcm>::generate();
            let bytes = Zeroizing::new(key.to_vec());
            entry
                .set_secret(bytes.as_slice())
                .context("cannot save the project master key in the operating system keyring")?;
            Ok(bytes)
        }
        Err(error) => Err(error).context("cannot read the project master key"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_credentials_are_stable_and_project_specific() {
        let first = credential_name(Path::new("/project/one"));
        assert_eq!(first, credential_name(Path::new("/project/one")));
        assert_ne!(first, credential_name(Path::new("/project/two")));
        assert!(!first.contains("/project/one"));
    }
}
