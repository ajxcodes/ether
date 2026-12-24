pub mod application;
pub mod domain;
pub mod features;
pub mod infrastructure;
pub mod ports;

pub use application::{
    DoctorReport, DoctorUseCase, DownUseCase, PruneUseCase, StatusUseCase, UpUseCase,
};
pub use domain::{
    EtherError, LifecycleEvent, LifecycleEventKind, Manifest, PruneReport, RuntimeCapabilities,
    SandboxId, SandboxRecord, SandboxState,
};
pub use features::{build_edition, BuildEdition};
#[cfg(unix)]
pub use infrastructure::UnixSocketTransport;
pub use infrastructure::{FileManifestLoader, JsonlEventSink, SocketTransport};
pub use ports::{ContainerRuntime, EventSink, SandboxStateRepository};

#[cfg(feature = "pro")]
pub mod pro {
    pub const PRO_HOOK_ENABLED: bool = true;

    pub fn swarm_enabled() -> bool {
        true
    }
}
