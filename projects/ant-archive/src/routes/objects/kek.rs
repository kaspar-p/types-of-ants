use aes_gcm::{
    Aes256Gcm, KeyInit, Nonce,
    aead::{Aead, Generate},
};
use ant_library::secret::{format::AliasKeys, load_secret};

use crate::AntArchiveError;

pub(super) fn load_kek(kek_id: &str, kek_alias: Option<&str>) -> Result<[u8; 32], AntArchiveError> {
    let keks = load_secret("ant_archive_kek")?.parse::<AliasKeys>()?;
    keks.0
        .into_iter()
        .find(|k| kek_alias.is_none() || k.alias == kek_id || Some(k.alias.as_str()) == kek_alias)
        .map(|k| k.key)
        .ok_or_else(|| {
            AntArchiveError::InternalServerError(
                "ANT-ERR-093",
                Some(anyhow::anyhow!(
                    "ant_archive_kek has no entry for kek_id '{kek_alias:?}' or '{kek_id}'"
                )),
            )
        })
}

pub(super) struct EncryptedDek {
    pub dek_nonce: Vec<u8>,
    pub dek_ciphertext: Vec<u8>,
}

fn kek_cipher(kek: &[u8]) -> Result<Aes256Gcm, AntArchiveError> {
    Aes256Gcm::new_from_slice(kek).map_err(|_| {
        AntArchiveError::InternalServerError(
            "ANT-ERR-170",
            Some(anyhow::anyhow!("KEK is {} bytes, not 32", kek.len())),
        )
    })
}

pub(super) fn encrypt_dek(kek: &[u8], dek: &[u8]) -> Result<EncryptedDek, AntArchiveError> {
    let dek_nonce = Nonce::generate();
    let kek_cipher = kek_cipher(kek)?;
    let encrypted_dek = kek_cipher.encrypt(&dek_nonce, dek.as_ref()).map_err(|e| {
        AntArchiveError::InternalServerError(
            "ANT-ERR-097",
            Some(anyhow::Error::new(e).context("DEK encryption failed")),
        )
    })?;

    Ok(EncryptedDek {
        dek_ciphertext: encrypted_dek,
        dek_nonce: dek_nonce.into_iter().collect(),
    })
}

pub(super) fn decrypt_dek(
    kek: &[u8],
    encrypted_dek: &EncryptedDek,
) -> Result<[u8; 32], AntArchiveError> {
    let cipher = kek_cipher(kek)?;
    let nonce = Nonce::try_from(encrypted_dek.dek_nonce.as_slice()).map_err(|_| {
        AntArchiveError::InternalServerError(
            "ANT-ERR-171",
            Some(anyhow::anyhow!(
                "DEK nonce is {} bytes, not 12",
                encrypted_dek.dek_nonce.len()
            )),
        )
    })?;

    let dek = cipher
        .decrypt(&nonce, encrypted_dek.dek_ciphertext.as_ref())
        .map_err(|e| {
            AntArchiveError::InternalServerError(
                "ANT-ERR-102",
                Some(anyhow::Error::new(e).context("DEK decryption failed")),
            )
        })?;

    let dek_len = dek.len();
    dek.try_into().map_err(|_| {
        AntArchiveError::InternalServerError(
            "ANT-ERR-103",
            Some(anyhow::anyhow!(
                "DEK wrong length: expected 32 bytes, got {dek_len}"
            )),
        )
    })
}
