pub mod application;
pub mod contract;
pub mod domain;
pub mod features;
pub mod infrastructure;
pub mod ports;

pub use application::{
    DoctorDiagnosis, DoctorReport, DoctorUseCase, DownUseCase, InitOutcome, InitUseCase,
    PruneScope, PruneUseCase, StatusUseCase, UpUseCase, ETHER_MANIFEST_TEMPLATE,
};
pub use contract::{EtherCliError, EtherCliResponse, SandboxEnvBindings};
pub use domain::{
    format_iso8601_utc, is_sandbox_container_name, managed_labels, ministack_container_name,
    ministack_endpoint_url, sandbox_id_from_container_name, sandbox_label_filter,
    sandbox_network_name, CloudConfig, ContainerInstance, ContainerSpec, ContainerStatus,
    EtherError, EtherManifest, ImageInfo, LifecycleEvent, LifecycleEventKind, Manifest,
    MiniStackConfig, NetworkId, PortBinding, PostgresConfig, PruneReport, RedisConfig,
    RuntimeCapabilities, RuntimeHealthReport, RuntimeStatus, SandboxConfig, SandboxId,
    SandboxRecord, SandboxState, SandboxStatusReport, ServicesConfig, SinkConfig, VolumeMount,
    LABEL_MANAGED_KEY, LABEL_ROLE_KEY, LABEL_SANDBOX_KEY, LEGACY_CONTAINER_PREFIX, MANAGED_LABEL,
    MANAGED_LABEL_VALUE, MINISTACK_CONTAINER_PORT, MINISTACK_CONTAINER_SUFFIX, ROLE_MINISTACK,
    ROLE_NETWORK, SANDBOX_CONTAINER_PREFIX,
};
pub use features::{build_edition, BuildEdition};
#[cfg(unix)]
pub use infrastructure::UnixSocketTransport;
pub use infrastructure::{
    backoff_delays_until_timeout, detect_container_runtime, detect_runtime_health,
    diagnose_runtime, next_backoff_ms, runtime_from_detected, sandbox_events_path,
    sandbox_state_path, DetectedRuntime, Endpoint, FileManifestLoader, FileSandboxStateRepository,
    HttpMinistackClient, JsonlEventSink, JsonlSandboxEventSink, RuntimeProvider,
    SocketContainerRuntime, SocketDetector, SocketTransport, SystemClock, SystemEnvironment,
    SystemWorkspaceFiles, WslcRuntime, WslcVersion,
};
pub use ports::{
    Clock, CloudProvisioner, ContainerRuntime, EventSink, SandboxStateRepository, WorkspaceFiles,
};

#[cfg(feature = "pro")]
pub mod pro {
    pub const PRO_HOOK_ENABLED: bool = true;

    pub fn swarm_enabled() -> bool {
        true
    }
}
