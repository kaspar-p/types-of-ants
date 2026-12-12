use bytes::Bytes;
use futures::stream::BoxStream;

use crate::{
    AntArchiveError, AntArchiveState,
    chunker::{fixed_size::FixedSize, no_chunk::NoChunk},
};

mod crypto;
pub mod fixed_size;
pub mod no_chunk;

#[derive(Debug, thiserror::Error)]
pub enum ChunkError {
    #[error("encryption failed: {0}")]
    Crypto(#[from] aes_gcm::Error),

    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}

/// A chunk of the input data stream that has been independently encrypted.
pub struct EncryptedChunk {
    pub index: u64,
    pub ciphertext: Bytes,
    pub plaintext_len: usize,
}

pub trait Chunker: Send + Sync + 'static {
    /// Stable string id, e.g. "whole", "fixed:4194304" — persisted on the object row.
    fn id(&self) -> &'static str;

    /// The size of each chunk's ciphertext that `encrypt_stream` produces from
    /// `plaintext_len` bytes, in order.
    fn ciphertext_sizes(&self, plaintext_len: usize) -> Vec<usize>;

    /// Reads plaintext, encrypts it into a stream of chunks.
    /// Handles nonce derivation and last-chunk lookahead internally.
    fn encrypt_stream(
        &self,
        dek: [u8; 32],
        nonce_prefix: [u8; 4],
        plaintext: BoxStream<'static, std::io::Result<Bytes>>,
    ) -> BoxStream<'static, Result<EncryptedChunk, ChunkError>>;

    /// Decrypts one chunk's ciphertext. chunk_idx/is_last_chunk are supplied
    /// by the caller (derived from chunk_idx == object.chunk_count - 1) since
    /// this method reconstructs one chunk at a time.
    fn decrypt_chunk(
        &self,
        dek: &[u8; 32],
        nonce_prefix: &[u8; 4],
        chunk_idx: u64,
        is_last_chunk: bool,
        ciphertext: Bytes,
    ) -> Result<Bytes, ChunkError>;
}

pub fn from_id(
    state: &AntArchiveState,
    chunk_strategy: &str,
) -> Result<Box<dyn Chunker>, AntArchiveError> {
    let chunker: Box<dyn Chunker> = match chunk_strategy {
        "no_chunk" => Box::new(NoChunk {}),
        "fixed_size" => Box::new(FixedSize {
            size: state.chunk_size,
        }),
        other => {
            return Err(AntArchiveError::InternalServerError(
                "ANT-ERR-132",
                Some(anyhow::anyhow!(
                    "No valid chunk strategy for chunk strategy: {other}"
                )),
            ));
        }
    };

    Ok(chunker)
}
