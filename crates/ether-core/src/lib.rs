#![deny(unused_must_use)]

pub mod application;
pub mod contract;
pub mod domain;
pub mod infrastructure;
pub mod ports;

pub use application::{
    DoctorDiagnosis, DoctorUseCase, DownUseCase, InitOutcome, InitUseCase, PruneScope,
    PruneUseCase, StatusUseCase, UpUseCase, ETHER_MANIFEST_TEMPLATE,
};
pub use contract::{DatabaseEnvBindings, EtherCliError, EtherCliResponse, SandboxEnvBindings};
pub use domain::{
    build_edition, format_iso8601_utc, is_sandbox_container_name, managed_labels,
    ministack_container_name, ministack_endpoint_url, rds_instance_identifier,
    sandbox_id_from_container_name, sandbox_label_filter, sandbox_network_name, BuildEdition,
    CloudConfig, ContainerInstance, ContainerSpec, ContainerStatus, DatabaseEngine,
    DatabaseStatusReport, EtherError, EtherManifest, ExecuteSqlRequest, ImageInfo, LambdaExecutor,
    LifecycleEvent, LifecycleEventKind, Manifest, MiniStackConfig, NestedContainerConfig,
    NestedContainerSupport, NetworkId, PortBinding, PostgresConfig, PruneReport, RdsInstance,
    RdsInstanceRecord, RdsProvisionRequest, RedisConfig, RuntimeCapabilities, RuntimeHealthReport,
    RuntimeSocketMount, RuntimeStatus, SandboxConfig, SandboxId, SandboxRecord, SandboxState,
    SandboxStatusReport, ServicesConfig, SinkConfig, VolumeMount,
    DEFAULT_DATABASE_ALLOCATED_STORAGE, DEFAULT_DATABASE_ENGINE, DEFAULT_DATABASE_INSTANCE_CLASS,
    DEFAULT_DATABASE_NAME, DEFAULT_DATABASE_PASSWORD, DEFAULT_DATABASE_USER,
    DEFAULT_ELASTICACHE_BASE_PORT, DEFAULT_LAMBDA_EXECUTOR, DEFAULT_MINISTACK_FULL_IMAGE,
    DEFAULT_MINISTACK_IMAGE, DEFAULT_MINISTACK_PORT, DEFAULT_MINISTACK_SERVICES,
    DEFAULT_MYSQL_DATABASE_PORT, DEFAULT_OPENSEARCH_BASE_PORT, DEFAULT_POSTGRES_DATABASE_PORT,
    DEFAULT_RDS_BASE_PORT, DEFAULT_SANDBOX_NAME, DEFAULT_STARTUP_TIMEOUT_MS, LABEL_MANAGED_KEY,
    LABEL_ROLE_KEY, LABEL_SANDBOX_KEY, LEGACY_CONTAINER_PREFIX, MANAGED_LABEL, MANAGED_LABEL_VALUE,
    MINISTACK_CONTAINER_PORT, MINISTACK_CONTAINER_SUFFIX, MINISTACK_SOCKET_TARGET, ROLE_MINISTACK,
    ROLE_NETWORK, SANDBOX_CONTAINER_PREFIX,
};
#[cfg(unix)]
pub use infrastructure::UnixSocketTransport;
#[cfg(windows)]
pub use infrastructure::WindowsPipeTransport;
pub use infrastructure::{
    backoff_delays_until_timeout, detect_container_runtime, diagnose_runtime, next_backoff_ms,
    runtime_from_detected, sandbox_events_path, sandbox_state_path, CommandOutput, CommandRunner,
    CommandSpec, DetectedRuntime, DetectionOutcome, Endpoint, FileManifestLoader,
    FileSandboxStateRepository, HttpMinistackClient, JsonlSandboxEventSink, RuntimeProvider,
    SocketContainerRuntime, SocketDetector, SocketEnvironment, SocketTransport, SupportedOs,
    SystemClock, SystemCommandRunner, SystemEnvironment, SystemWorkspaceFiles, WslcRuntime,
    WslcVersion,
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
