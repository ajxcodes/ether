pub mod application;
pub mod domain;
pub mod features;
pub mod infrastructure;
pub mod ports;

pub use application::{
    DoctorDiagnosis, DoctorReport, DoctorUseCase, DownUseCase, PruneUseCase, StatusUseCase,
    UpUseCase,
};
pub use domain::{
    ContainerInstance, ContainerSpec, ContainerStatus, EtherError, ImageInfo, LifecycleEvent,
    LifecycleEventKind, Manifest, NetworkId, PruneReport, RuntimeCapabilities, RuntimeHealthReport,
    RuntimeStatus, SandboxId, SandboxRecord, SandboxState, VolumeMount,
};
pub use features::{build_edition, BuildEdition};
#[cfg(unix)]
pub use infrastructure::UnixSocketTransport;
pub use infrastructure::{
    detect_runtime_health, diagnose_runtime, DetectedRuntime, Endpoint, FileManifestLoader,
    JsonlEventSink, RuntimeProvider, SocketContainerRuntime, SocketDetector, SocketTransport,
    SystemEnvironment, WslcRuntime, WslcVersion,
};
pub use ports::{ContainerRuntime, EventSink, SandboxStateRepository};

#[cfg(feature = "pro")]
pub mod pro {
    pub const PRO_HOOK_ENABLED: bool = true;

    pub fn swarm_enabled() -> bool {
        true
    }
}
