use thiserror::Error;

#[derive(Debug, Error)]
pub enum EtherError {
    #[error("invalid sandbox id: {0}")]
    InvalidSandboxId(String),
    #[error("invalid manifest: {0}")]
    InvalidManifest(String),
    #[error("failed to read manifest: {0}")]
    ManifestRead(String),
    #[error("failed to parse manifest: {0}")]
    ManifestParse(String),
    #[error("runtime error: {0}")]
    Runtime(String),
    #[error("state repository error: {0}")]
    State(String),
    #[error("event sink error: {0}")]
    Event(String),
    #[error("socket transport error: {0}")]
    Socket(String),
    #[error("port conflict: {0}")]
    PortConflict(String),
    #[error("socket permission denied: {0}")]
    SocketPermissionDenied(String),
    #[error("not implemented: {0}")]
    NotImplemented(String),
    #[error("workspace error: {0}")]
    Workspace(String),
}
