use std::path::PathBuf;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum DevpruneError {
    #[error("I/O error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("Configuration error: {0}")]
    Config(String),

    #[error("External command `{cmd}` failed: {message}")]
    Command { cmd: String, message: String },

    #[error("Scheduler error: {0}")]
    Scheduler(String),
}

pub type Result<T> = std::result::Result<T, DevpruneError>;
