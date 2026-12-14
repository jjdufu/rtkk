//! `AES-256-GCM` random-nonce envelope encryption and master key management.

use crate::error::RtkkError;
use aes_gcm::aead::{Aead as _, KeyInit as _};
use aes_gcm::{Aes256Gcm, Nonce};
use rand::RngCore as _;
use rand::rngs::OsRng;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use std::fmt;
use std::path::Path;

/// Canonical encryption algorithm tag recorded in `cluster_secrets.enc_alg`.
pub const ENC_ALG_AES_256_GCM: &str = "aes-256-gcm";

/// Key in `system_settings` storing the encrypted master-key verification canary.
pub const CIPHER_CANARY_SETTING_KEY: &str = "cipher_canary";

const CIPHER_CANARY_PLAINTEXT: &[u8] = b"rtkk-v1-aes256gcm-canary-verified";
const MASTER_KEY_LEN: usize = 32;
const NONCE_LEN: usize = 12;

/// Encrypted blob paired with its random 12-byte nonce and plaintext `SHA-256` fingerprint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncryptedPayload {
    /// `AES-256-GCM` ciphertext including authentication tag.
    pub ciphertext: Vec<u8>,
    /// Freshly generated 12-byte random nonce.
    pub nonce: [u8; NONCE_LEN],
    /// First 12 lowercase hex characters of `SHA-256(plaintext)`.
    pub fingerprint: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct CipherCanaryDoc {
    nonce_hex: String,
    ciphertext_hex: String,
}

/// Envelope cipher backed by a 32-byte `AES-256-GCM` master key.
#[derive(Clone)]
pub struct SecretCipher {
    key: [u8; MASTER_KEY_LEN],
}

impl fmt::Debug for SecretCipher {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretCipher([REDACTED])")
    }
}

impl SecretCipher {
    /// Creates a [`SecretCipher`] directly from a 32-byte key array.
    #[must_use]
    pub const fn from_bytes(key: [u8; MASTER_KEY_LEN]) -> Self {
        Self { key }
    }

    /// Loads an existing master key from `path`, or atomically generates a fresh 32-byte
    /// CSPRNG key with `0600` permissions if `path` does not exist yet.
    ///
    /// Supported existing key encodings:
    /// - Raw 32 binary bytes
    /// - 64 hexadecimal characters (optional surrounding whitespace)
    /// - Standard Base64 decoding to exactly 32 bytes (optional surrounding whitespace)
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Crypto`] if reading, decoding, generating, or permission hardening fails.
    pub fn load_or_generate(path: &Path) -> Result<Self, RtkkError> {
        if path.exists() {
            let raw = std::fs::read(path).map_err(|e| {
                RtkkError::Crypto(format!("failed to read master key {}: {e}", path.display()))
            })?;
            let key = parse_master_key_bytes(&raw, path)?;
            set_file_mode_0600(path)?;
            return Ok(Self { key });
        }

        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).map_err(|e| {
                RtkkError::Crypto(format!(
                    "failed to create master key parent directory {}: {e}",
                    parent.display()
                ))
            })?;
        }

        let mut key = [0_u8; MASTER_KEY_LEN];
        OsRng.fill_bytes(&mut key);

        let pid = std::process::id();
        let suffix: u64 = rand::random();
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("master.key");
        let tmp_path = path.with_file_name(format!(".{file_name}.tmp.{pid}.{suffix:016x}"));

        std::fs::write(&tmp_path, key).map_err(|e| {
            RtkkError::Crypto(format!(
                "failed to write temporary master key {}: {e}",
                tmp_path.display()
            ))
        })?;
        set_file_mode_0600(&tmp_path)?;

        if path.exists() {
            let _ = std::fs::remove_file(&tmp_path);
            let raw = std::fs::read(path).map_err(|e| {
                RtkkError::Crypto(format!("failed to read master key {}: {e}", path.display()))
            })?;
            let existing = parse_master_key_bytes(&raw, path)?;
            set_file_mode_0600(path)?;
            return Ok(Self { key: existing });
        }

        std::fs::rename(&tmp_path, path).map_err(|e| {
            let _ = std::fs::remove_file(&tmp_path);
            RtkkError::Crypto(format!(
                "failed to persist master key {}: {e}",
                path.display()
            ))
        })?;
        set_file_mode_0600(path)?;
        Ok(Self { key })
    }

    /// Encrypts `plaintext` with a fresh CSPRNG 12-byte nonce using `AES-256-GCM`.
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Crypto`] if cipher initialization or encryption fails.
    pub fn encrypt(&self, plaintext: &[u8]) -> Result<EncryptedPayload, RtkkError> {
        let cipher = Aes256Gcm::new_from_slice(&self.key)
            .map_err(|e| RtkkError::Crypto(format!("failed to initialize AES-256-GCM: {e}")))?;

        let mut nonce = [0_u8; NONCE_LEN];
        OsRng.fill_bytes(&mut nonce);

        let ciphertext = cipher
            .encrypt(Nonce::from_slice(&nonce), plaintext)
            .map_err(|e| RtkkError::Crypto(format!("AES-256-GCM encryption failed: {e}")))?;

        Ok(EncryptedPayload {
            ciphertext,
            nonce,
            fingerprint: fingerprint_hex(plaintext),
        })
    }

    /// Decrypts `ciphertext` using the provided 12-byte `nonce`.
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Crypto`] if `nonce` is not 12 bytes or authentication fails.
    pub fn decrypt(&self, ciphertext: &[u8], nonce: &[u8]) -> Result<Vec<u8>, RtkkError> {
        if nonce.len() != NONCE_LEN {
            return Err(RtkkError::Crypto(format!(
                "invalid AES-256-GCM nonce length: expected {NONCE_LEN}, got {}",
                nonce.len()
            )));
        }

        let cipher = Aes256Gcm::new_from_slice(&self.key)
            .map_err(|e| RtkkError::Crypto(format!("failed to initialize AES-256-GCM: {e}")))?;

        cipher
            .decrypt(Nonce::from_slice(nonce), ciphertext)
            .map_err(|_| {
                RtkkError::Crypto(
                    "AES-256-GCM decryption failed: master key mismatch or corrupted ciphertext"
                        .to_owned(),
                )
            })
    }

    /// Creates a JSON-serialized encrypted verification canary for `system_settings`.
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Crypto`] if encryption or serialization fails.
    pub fn create_canary_json(&self) -> Result<String, RtkkError> {
        let encrypted = self.encrypt(CIPHER_CANARY_PLAINTEXT)?;
        let doc = CipherCanaryDoc {
            nonce_hex: encode_hex(&encrypted.nonce),
            ciphertext_hex: encode_hex(&encrypted.ciphertext),
        };
        serde_json::to_string(&doc)
            .map_err(|e| RtkkError::Crypto(format!("failed to serialize cipher canary: {e}")))
    }

    /// Verifies that the stored canary decrypts cleanly to the expected sentinel bytes.
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Crypto`] if the canary JSON is malformed, fails authentication,
    /// or decrypts to unexpected bytes.
    pub fn verify_canary_json(&self, raw_json: &str) -> Result<(), RtkkError> {
        let doc: CipherCanaryDoc = serde_json::from_str(raw_json)
            .map_err(|e| RtkkError::Crypto(format!("malformed cipher canary JSON: {e}")))?;
        let nonce = decode_hex(&doc.nonce_hex)?;
        let ciphertext = decode_hex(&doc.ciphertext_hex)?;
        let plaintext = self.decrypt(&ciphertext, &nonce)?;
        if plaintext.as_slice() != CIPHER_CANARY_PLAINTEXT {
            return Err(RtkkError::Crypto(
                "cipher canary plaintext mismatch: master key does not match database".to_owned(),
            ));
        }
        Ok(())
    }
}

/// Computes the full 64-character lowercase hexadecimal `SHA-256` digest of `bytes`.
#[must_use]
pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    encode_hex(digest.as_slice())
}

/// Computes the first 12 lowercase hexadecimal characters of `SHA-256(plaintext)`.
#[must_use]
pub fn fingerprint_hex(plaintext: &[u8]) -> String {
    let full = sha256_hex(plaintext);
    full.get(..12).unwrap_or(full.as_str()).to_owned()
}

/// Encodes raw bytes as lowercase hexadecimal characters.
#[must_use]
pub fn encode_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len().saturating_mul(2));
    for &byte in bytes {
        let hi = usize::from(byte >> 4);
        let lo = usize::from(byte & 0x0f);
        if let Some(&c_hi) = HEX.get(hi) {
            out.push(char::from(c_hi));
        }
        if let Some(&c_lo) = HEX.get(lo) {
            out.push(char::from(c_lo));
        }
    }
    out
}

/// Decodes a hexadecimal string into bytes.
///
/// # Errors
///
/// Returns [`RtkkError::Crypto`] if the string has odd length or non-hex characters.
pub fn decode_hex(input: &str) -> Result<Vec<u8>, RtkkError> {
    let bytes = input.as_bytes();
    if !bytes.len().is_multiple_of(2) {
        return Err(RtkkError::Crypto(
            "invalid hex string: odd number of characters".to_owned(),
        ));
    }
    let mut out = Vec::with_capacity(bytes.len() / 2);
    let (pairs, _) = bytes.as_chunks::<2>();
    for &[hi_ch, lo_ch] in pairs {
        let hi = hex_nibble(hi_ch)?;
        let lo = hex_nibble(lo_ch)?;
        out.push((hi << 4) | lo);
    }
    Ok(out)
}

fn hex_nibble(ch: u8) -> Result<u8, RtkkError> {
    match ch {
        b'0'..=b'9' => Ok(ch - b'0'),
        b'a'..=b'f' => Ok(ch - b'a' + 10),
        b'A'..=b'F' => Ok(ch - b'A' + 10),
        _ => Err(RtkkError::Crypto(format!(
            "invalid hex character byte 0x{ch:02x}"
        ))),
    }
}

fn parse_master_key_bytes(raw: &[u8], path: &Path) -> Result<[u8; MASTER_KEY_LEN], RtkkError> {
    if let Ok(exact) = <[u8; MASTER_KEY_LEN]>::try_from(raw) {
        return Ok(exact);
    }

    if let Ok(text) = std::str::from_utf8(raw) {
        let trimmed = text.trim();
        if trimmed.len() == MASTER_KEY_LEN * 2
            && let Ok(decoded) = decode_hex(trimmed)
            && let Ok(exact) = <[u8; MASTER_KEY_LEN]>::try_from(decoded.as_slice())
        {
            return Ok(exact);
        }
        if let Ok(decoded) = decode_base64_standard(trimmed)
            && let Ok(exact) = <[u8; MASTER_KEY_LEN]>::try_from(decoded.as_slice())
        {
            return Ok(exact);
        }
    }

    Err(RtkkError::Crypto(format!(
        "invalid master key in {}: expected exactly 32 raw bytes, 64-char hex, or 32-byte base64 (got {} bytes)",
        path.display(),
        raw.len()
    )))
}

fn decode_base64_standard(input: &str) -> Result<Vec<u8>, RtkkError> {
    let bytes = input.as_bytes();
    if bytes.is_empty() || !bytes.len().is_multiple_of(4) {
        return Err(RtkkError::Crypto("invalid base64 length".to_owned()));
    }

    let mut out = Vec::with_capacity((bytes.len() / 4) * 3);
    let (chunks, _) = bytes.as_chunks::<4>();
    let total_chunks = chunks.len();
    for (idx, &[b0, b1, b2, b3]) in chunks.iter().enumerate() {
        let is_last = idx + 1 == total_chunks;
        let v0 = b64_val(b0)?;
        let v1 = b64_val(b1)?;

        if b2 == b'=' {
            if !is_last || b3 != b'=' {
                return Err(RtkkError::Crypto("invalid base64 padding".to_owned()));
            }
            out.push((v0 << 2) | (v1 >> 4));
            break;
        }

        let v2 = b64_val(b2)?;
        if b3 == b'=' {
            if !is_last {
                return Err(RtkkError::Crypto("invalid base64 padding".to_owned()));
            }
            out.push((v0 << 2) | (v1 >> 4));
            out.push((v1 << 4) | (v2 >> 2));
            break;
        }

        let v3 = b64_val(b3)?;
        out.push((v0 << 2) | (v1 >> 4));
        out.push((v1 << 4) | (v2 >> 2));
        out.push((v2 << 6) | v3);
    }

    Ok(out)
}

fn b64_val(ch: u8) -> Result<u8, RtkkError> {
    match ch {
        b'A'..=b'Z' => Ok(ch - b'A'),
        b'a'..=b'z' => Ok(ch - b'a' + 26),
        b'0'..=b'9' => Ok(ch - b'0' + 52),
        b'+' => Ok(62),
        b'/' => Ok(63),
        _ => Err(RtkkError::Crypto(format!(
            "invalid base64 character byte 0x{ch:02x}"
        ))),
    }
}

#[cfg(unix)]
pub(crate) fn set_file_mode_0600(path: &Path) -> Result<(), RtkkError> {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).map_err(|e| {
        RtkkError::Crypto(format!(
            "failed to set 0600 mode on {}: {e}",
            path.display()
        ))
    })
}

#[cfg(not(unix))]
pub(crate) fn set_file_mode_0600(_path: &Path) -> Result<(), RtkkError> {
    Ok(())
}
