#![deny(unused_must_use)]

#[test]
fn core_public_api_reexports_codedeck_surface() {
    #[cfg(unix)]
    #[allow(unused_imports)]
    use ether_core::UnixSocketTransport;
    #[cfg(windows)]
    #[allow(unused_imports)]
    use ether_core::WindowsPipeTransport;
    #[allow(unused_imports)]
    use ether_core::{
        backoff_delays_until_timeout, build_edition, detect_container_runtime, diagnose_runtime,
        format_iso8601_utc, is_sandbox_container_name, managed_labels, ministack_container_name,
        ministack_endpoint_url, next_backoff_ms, rds_instance_identifier, runtime_from_detected,
        sandbox_events_path, sandbox_id_from_container_name, sandbox_label_filter,
        sandbox_network_name, sandbox_state_path, BuildEdition, Clock, CloudConfig,
        CloudProvisioner, CommandOutput, CommandRunner, CommandSpec, ContainerInstance,
        ContainerRuntime, ContainerSpec, ContainerStatus, DatabaseEngine, DatabaseEnvBindings,
        DatabaseStatusReport, DetectedRuntime, DetectionOutcome, DoctorDiagnosis, DoctorUseCase,
        DownUseCase, Endpoint, EtherCliError, EtherCliResponse, EtherError, EtherManifest,
        EventSink, ExecuteSqlRequest, FileManifestLoader, FileSandboxStateRepository,
        HttpMinistackClient, ImageInfo, InitOutcome, InitUseCase, JsonlSandboxEventSink,
        LambdaExecutor, LifecycleEvent, LifecycleEventKind, Manifest, MiniStackConfig,
        NestedContainerConfig, NestedContainerSupport, NetworkId, PortBinding, PostgresConfig,
        PruneReport, PruneScope, PruneUseCase, RdsInstance, RdsInstanceRecord, RdsProvisionRequest,
        RedisConfig, RuntimeCapabilities, RuntimeHealthReport, RuntimeProvider, RuntimeSocketMount,
        RuntimeStatus, SandboxConfig, SandboxEnvBindings, SandboxId, SandboxRecord, SandboxState,
        SandboxStateRepository, SandboxStatusReport, ServicesConfig, SinkConfig,
        SocketContainerRuntime, SocketDetector, SocketEnvironment, SocketTransport, StatusUseCase,
        SupportedOs, SystemClock, SystemCommandRunner, SystemEnvironment, SystemWorkspaceFiles,
        UpUseCase, VolumeMount, WorkspaceFiles, WslcRuntime, WslcVersion,
        DEFAULT_DATABASE_ALLOCATED_STORAGE, DEFAULT_DATABASE_ENGINE,
        DEFAULT_DATABASE_INSTANCE_CLASS, DEFAULT_DATABASE_NAME, DEFAULT_DATABASE_PASSWORD,
        DEFAULT_DATABASE_USER, DEFAULT_ELASTICACHE_BASE_PORT, DEFAULT_LAMBDA_EXECUTOR,
        DEFAULT_MINISTACK_FULL_IMAGE, DEFAULT_MINISTACK_IMAGE, DEFAULT_MINISTACK_PORT,
        DEFAULT_MINISTACK_SERVICES, DEFAULT_MYSQL_DATABASE_PORT, DEFAULT_OPENSEARCH_BASE_PORT,
        DEFAULT_POSTGRES_DATABASE_PORT, DEFAULT_RDS_BASE_PORT, DEFAULT_SANDBOX_NAME,
        DEFAULT_STARTUP_TIMEOUT_MS, ETHER_MANIFEST_TEMPLATE, LABEL_MANAGED_KEY, LABEL_ROLE_KEY,
        LABEL_SANDBOX_KEY, LEGACY_CONTAINER_PREFIX, MANAGED_LABEL, MANAGED_LABEL_VALUE,
        MINISTACK_CONTAINER_PORT, MINISTACK_CONTAINER_SUFFIX, MINISTACK_SOCKET_TARGET,
        ROLE_MINISTACK, ROLE_NETWORK, SANDBOX_CONTAINER_PREFIX,
    };

    assert!(matches!(build_edition().as_str(), "oss" | "pro"));
}
