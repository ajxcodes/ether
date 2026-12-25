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
pub use contract::{
    ecs_environment_pairs, resource_environment_pairs, DatabaseEnvBindings, EtherCliError,
    EtherCliResponse, MemcachedEnvBindings, RedisEnvBindings, SandboxEnvBindings,
};
pub use domain::{
    build_edition, ecs_cluster_name, ecs_default_security_group_id, ecs_default_subnet_id,
    format_iso8601_utc, is_sandbox_container_name, managed_labels, memcached_instance_identifier,
    ministack_container_name, ministack_endpoint_url, normalize_env_key, rds_instance_identifier,
    redis_instance_identifier, sandbox_id_from_container_name, sandbox_label_filter,
    sandbox_network_name, BuildEdition, CacheEndpoint, CacheEngine, CacheInstance,
    CacheInstanceRecord, CacheProvisionRequest, CacheStatusReport, CloudConfig, ContainerInstance,
    ContainerSpec, ContainerStatus, DatabaseEngine, DatabaseStatusReport, EcsClusterInstance,
    EcsClusterRecord, EcsConfig, EcsContainerConfig, EcsContainerDefinitionRequest,
    EcsContainerInstance, EcsContainerRecord, EcsHealthCheckConfig, EcsHealthCheckRequest,
    EcsLaunchMode, EcsLaunchRequest, EcsNetworkMode, EcsPortBinding, EcsPortRecord, EcsRecord,
    EcsServiceInstance, EcsServiceRecord, EcsTaskDefinitionConfig, EcsTaskDefinitionInstance,
    EcsTaskDefinitionRecord, EcsTaskDefinitionRequest, EcsTaskInstance, EcsTaskRecord, EtherError,
    EtherManifest, EventBusConfig, EventBusInstance, EventBusRecord, EventBusRequest,
    EventRuleConfig, EventRuleInstance, EventRuleRecord, EventRuleRequest, EventRuleState,
    EventTargetConfig, EventTargetInstance, EventTargetRecord, EventTargetRequest,
    EventTargetSource, ExecuteSqlRequest, ImageInfo, LambdaExecutor, LifecycleEvent,
    LifecycleEventKind, Manifest, MemcachedConfig, MiniStackConfig, NestedContainerConfig,
    NestedContainerSupport, NetworkId, PortBinding, PostgresConfig, PruneReport, QueueConfig,
    QueueInstance, QueueRecord, QueueRequest, RdsInstance, RdsInstanceRecord, RdsProvisionRequest,
    RedisConfig, ResolvedCacheEndpoints, ResourcesConfig, ResourcesRecord, RuntimeCapabilities,
    RuntimeHealthReport, RuntimeSocketMount, RuntimeStatus, SandboxConfig, SandboxId,
    SandboxRecord, SandboxState, SandboxStatusReport, SecretConfig, SecretInstance, SecretRecord,
    SecretRequest, ServicesConfig, SinkConfig, SubscriptionConfig, SubscriptionInstance,
    SubscriptionRecord, SubscriptionRequest, TopicConfig, TopicInstance, TopicRecord, TopicRequest,
    VolumeMount, DEFAULT_CACHE_AUTH_TOKEN, DEFAULT_CACHE_NODE_TYPE,
    DEFAULT_DATABASE_ALLOCATED_STORAGE, DEFAULT_DATABASE_ENGINE, DEFAULT_DATABASE_INSTANCE_CLASS,
    DEFAULT_DATABASE_NAME, DEFAULT_DATABASE_PASSWORD, DEFAULT_DATABASE_USER,
    DEFAULT_ECS_ASSIGN_PUBLIC_IP, DEFAULT_ECS_DESIRED_COUNT, DEFAULT_ECS_HEALTH_INTERVAL_SECONDS,
    DEFAULT_ECS_HEALTH_RETRIES, DEFAULT_ECS_HEALTH_START_PERIOD_SECONDS,
    DEFAULT_ECS_HEALTH_TIMEOUT_SECONDS, DEFAULT_ECS_LAUNCH, DEFAULT_ECS_NETWORK_MODE,
    DEFAULT_ELASTICACHE_BASE_PORT, DEFAULT_EVENT_RULE_STATE, DEFAULT_LAMBDA_EXECUTOR,
    DEFAULT_MEMCACHED_ENGINE_VERSION, DEFAULT_MEMCACHED_NUM_CACHE_NODES, DEFAULT_MEMCACHED_PORT,
    DEFAULT_MESSAGING_SUBSCRIPTION_PROTOCOL, DEFAULT_MINISTACK_FULL_IMAGE, DEFAULT_MINISTACK_IMAGE,
    DEFAULT_MINISTACK_PORT, DEFAULT_MINISTACK_SERVICES, DEFAULT_MYSQL_DATABASE_PORT,
    DEFAULT_OPENSEARCH_BASE_PORT, DEFAULT_POSTGRES_DATABASE_PORT, DEFAULT_QUEUE_DELAY_SECONDS,
    DEFAULT_QUEUE_MAX_RECEIVE_COUNT, DEFAULT_QUEUE_MESSAGE_RETENTION_SECONDS,
    DEFAULT_QUEUE_RECEIVE_WAIT_TIME_SECONDS, DEFAULT_QUEUE_VISIBILITY_TIMEOUT_SECONDS,
    DEFAULT_RDS_BASE_PORT, DEFAULT_REDIS_ENGINE, DEFAULT_REDIS_ENGINE_VERSION,
    DEFAULT_REDIS_NUM_NODE_GROUPS, DEFAULT_REDIS_PORT, DEFAULT_SANDBOX_NAME,
    DEFAULT_STARTUP_TIMEOUT_MS, DEFAULT_VALKEY_ENGINE_VERSION, ECS_CLUSTER_LABEL_KEY,
    ECS_TASK_ARN_LABEL_KEY, ECS_TASK_FAMILY_LABEL_KEY, LABEL_MANAGED_KEY, LABEL_ROLE_KEY,
    LABEL_SANDBOX_KEY, LEGACY_CONTAINER_PREFIX, LOCAL_DUMMY_SECRET_VALUE, MANAGED_LABEL,
    MANAGED_LABEL_VALUE, MAX_ECS_CLUSTER_NAME_LEN, MAX_ECS_CONTAINER_NAME_LEN,
    MAX_ECS_DESIRED_COUNT, MAX_ECS_FAMILY_LEN, MAX_ECS_IMAGE_LEN,
    MEMCACHED_INSTANCE_IDENTIFIER_FIELD, MINISTACK_CONTAINER_PORT, MINISTACK_CONTAINER_SUFFIX,
    MINISTACK_ECS_CONTAINER_PREFIX, MINISTACK_ECS_LABEL_KEY, MINISTACK_ECS_LABEL_VALUE,
    MINISTACK_INSTANCE_LABEL_KEY, MINISTACK_SOCKET_TARGET, REDIS_INSTANCE_IDENTIFIER_FIELD,
    ROLE_MINISTACK, ROLE_NETWORK, SANDBOX_CONTAINER_PREFIX,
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
