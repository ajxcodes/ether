mod doctor_runtime;
mod events;
mod manifest;
mod runtime_client;
mod socket;
mod socket_detection;
mod workspace_files;
mod wslc;

pub use doctor_runtime::{detect_runtime_health, diagnose_runtime};
pub use events::JsonlEventSink;
pub use manifest::FileManifestLoader;
pub use runtime_client::{
    CommandOutput, CommandRunner, SocketContainerRuntime, SystemCommandRunner,
};
pub use socket::SocketTransport;
#[cfg(unix)]
pub use socket::UnixSocketTransport;
#[cfg(windows)]
pub use socket::WindowsPipeTransport;
pub use socket_detection::{
    DetectedRuntime, DetectionOutcome, Endpoint, RuntimeProvider, SocketDetector,
    SocketEnvironment, SupportedOs, SystemEnvironment,
};
pub use workspace_files::SystemWorkspaceFiles;
pub use wslc::{CommandSpec, WslcRuntime, WslcVersion};
