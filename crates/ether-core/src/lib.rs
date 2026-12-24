pub mod application;
pub mod contract;
pub mod domain;
pub mod features;
pub mod infrastructure;
pub mod ports;

pub use application::{
    DoctorDiagnosis, DoctorReport, DoctorUseCase, DownUseCase, InitOutcome, InitUseCase,
    PruneUseCase, StatusUseCase, UpUseCase, ETHER_MANIFEST_TEMPLATE,
};
pub use contract::{EtherCliError, EtherCliResponse, SandboxEnvBindings};
pub use domain::{
    CloudConfig, ContainerInstance, ContainerSpec, ContainerStatus, EtherError, EtherManifest,
    ImageInfo, LifecycleEvent, LifecycleEventKind, Manifest, MiniStackConfig, NetworkId,
    PostgresConfig, PruneReport, RedisConfig, RuntimeCapabilities, RuntimeHealthReport,
    RuntimeStatus, SandboxConfig, SandboxId, SandboxRecord, SandboxState, ServicesConfig,
    SinkConfig, VolumeMount,
};
pub use features::{build_edition, BuildEdition};
#[cfg(unix)]
pub use infrastructure::UnixSocketTransport;
pub use infrastructure::{
    detect_runtime_health, diagnose_runtime, DetectedRuntime, Endpoint, FileManifestLoader,
    JsonlEventSink, RuntimeProvider, SocketContainerRuntime, SocketDetector, SocketTransport,
    SystemEnvironment, SystemWorkspaceFiles, WslcRuntime, WslcVersion,
};
pub use ports::{ContainerRuntime, EventSink, SandboxStateRepository, WorkspaceFiles};

#[cfg(feature = "pro")]
pub mod pro {
    pub const PRO_HOOK_ENABLED: bool = true;

    pub fn swarm_enabled() -> bool {
        true
    }
}
