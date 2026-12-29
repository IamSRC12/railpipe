use thiserror::Error;

#[derive(Debug, Error)]
pub enum RailPipeError {
    #[error("frame error: {0}")]
    Frame(#[from] railpipe_proto::FrameError),
    #[error("metadata error: {0}")]
    Meta(#[from] railpipe_proto::meta::MetaError),
    #[error("pairing error: {0}")]
    Pairing(#[from] railpipe_proto::pairing::PairingError),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("serialization error: {0}")]
    Serde(#[from] serde_json::Error),
    #[error("crypto error: {0}")]
    Crypto(String),
    #[error("compression error: {0}")]
    Compression(String),
    #[error("protocol error: {0}")]
    Protocol(String),
    #[error("authentication failed: {0}")]
    AuthFailed(String),
    #[error("pipe closed: {0}")]
    PipeClosed(String),
    #[error("timeout: {0}")]
    Timeout(String),
    #[error("cancelled")]
    Cancelled,
    #[error("integrity verification failed for {path}: expected {expected}, got {actual}")]
    IntegrityFailed {
        path: String,
        expected: String,
        actual: String,
    },
    #[error("invalid path (traversal rejected): {0}")]
    InvalidPath(String),
    #[error("adb error: {0}")]
    Adb(String),
}

pub type Result<T> = std::result::Result<T, RailPipeError>;
