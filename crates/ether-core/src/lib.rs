#![deny(unused_must_use)]

pub mod application;
pub mod contract;
pub mod domain;
pub mod infrastructure;
pub mod ports;

pub use application::{
    manifest_secret_values, sandbox_has_nested_services, sweep_nested_resources,
    verify_nested_cleanup_after_ministack_stop, DoctorDiagnosis, DoctorUseCase, DownUseCase,
    InitOutcome, InitUseCase, NestedCleanupReport, NestedCleanupTarget, PruneScope, PruneUseCase,
    StatusUseCase, UpUseCase, ETHER_MANIFEST_TEMPLATE,
};
pub use contract::{
    api_gateway_environment_pairs, ecs_environment_pairs, lambda_environment_pairs,
    opensearch_environment_pairs, resource_environment_pairs, DatabaseEnvBindings, EtherCliError,
    EtherCliResponse, MemcachedEnvBindings, RedisEnvBindings, SandboxEnvBindings,
};
pub use domain::{
    api_gateway_base_url, api_gateway_id, api_gateway_name, build_edition, build_stored_zip,
    container_owned_by_sandbox, container_owned_by_sandbox_with_identifiers, ecs_cluster_name,
    ecs_default_security_group_id, ecs_default_subnet_id, format_iso8601_utc,
    is_sandbox_container_name, managed_labels, memcached_instance_identifier,
    ministack_container_name, ministack_endpoint_url, ministack_instance_label_value,
    network_owned_by_sandbox, network_owned_by_sandbox_with_identifiers, normalize_env_key,
    opensearch_domain_name, rds_instance_identifier, redis_instance_identifier,
    sandbox_id_from_container_name, sandbox_label_filter, sandbox_network_name,
    volume_owned_by_sandbox, volume_owned_by_sandbox_with_identifiers, ApiGatewayApiInstance,
    ApiGatewayConfig, ApiGatewayIntegrationInstance, ApiGatewayIntegrationRequest,
    ApiGatewayProvisionRequest, ApiGatewayRecord, ApiGatewayRouteConfig, ApiGatewayRouteInstance,
    ApiGatewayRouteRecord, ApiGatewayRouteRequest, ApiGatewayStageInstance, BuildEdition,
    CacheEndpoint, CacheEngine, CacheInstance, CacheInstanceRecord, CacheProvisionRequest,
    CacheStatusReport, CloudConfig, ContainerInstance, ContainerSpec, ContainerStatus,
    DatabaseEngine, DatabaseStatusReport, EcsClusterInstance, EcsClusterRecord, EcsConfig,
    EcsContainerConfig, EcsContainerDefinitionRequest, EcsContainerInstance, EcsContainerRecord,
    EcsHealthCheckConfig, EcsHealthCheckRequest, EcsLaunchMode, EcsLaunchRequest, EcsNetworkMode,
    EcsPortBinding, EcsPortRecord, EcsRecord, EcsServiceInstance, EcsServiceRecord,
    EcsTaskDefinitionConfig, EcsTaskDefinitionInstance, EcsTaskDefinitionRecord,
    EcsTaskDefinitionRequest, EcsTaskInstance, EcsTaskRecord, EtherError, EtherManifest,
    EventBusConfig, EventBusInstance, EventBusRecord, EventBusRequest, EventRuleConfig,
    EventRuleInstance, EventRuleRecord, EventRuleRequest, EventRuleState, EventTargetConfig,
    EventTargetInstance, EventTargetRecord, EventTargetRequest, EventTargetSource,
    ExecuteSqlRequest, ImageInfo, LambdaConfig, LambdaExecutor, LambdaFunctionConfig,
    LambdaFunctionInstance, LambdaFunctionRecord, LambdaFunctionRequest, LambdaInvokeResult,
    LambdaRecord, LifecycleEvent, LifecycleEventKind, Manifest, MemcachedConfig, MiniStackConfig,
    NestedContainerConfig, NestedContainerSupport, NetworkId, NetworkStatus, OpensearchConfig,
    OpensearchDomain, OpensearchDomainRecord, OpensearchProvisionRequest, OpensearchStatusReport,
    PortBinding, PostgresConfig, PruneReport, QueueConfig, QueueInstance, QueueRecord,
    QueueRequest, RdsInstance, RdsInstanceRecord, RdsProvisionRequest, RedisConfig,
    ResolvedCacheEndpoints, ResourcesConfig, ResourcesRecord, RuntimeCapabilities,
    RuntimeHealthReport, RuntimeSocketMount, RuntimeStatus, SandboxConfig, SandboxId,
    SandboxRecord, SandboxState, SandboxStatusReport, SecretConfig, SecretInstance, SecretRecord,
    SecretRequest, ServicesConfig, SinkConfig, SubscriptionConfig, SubscriptionInstance,
    SubscriptionRecord, SubscriptionRequest, TopicConfig, TopicInstance, TopicRecord, TopicRequest,
    VolumeMount, VolumeStatus, API_GATEWAY_METHODS, DEFAULT_API_GATEWAY_STAGE_NAME,
    DEFAULT_CACHE_AUTH_TOKEN, DEFAULT_CACHE_NODE_TYPE, DEFAULT_DATABASE_ALLOCATED_STORAGE,
    DEFAULT_DATABASE_ENGINE, DEFAULT_DATABASE_INSTANCE_CLASS, DEFAULT_DATABASE_NAME,
    DEFAULT_DATABASE_PASSWORD, DEFAULT_DATABASE_USER, DEFAULT_ECS_ASSIGN_PUBLIC_IP,
    DEFAULT_ECS_DESIRED_COUNT, DEFAULT_ECS_HEALTH_INTERVAL_SECONDS, DEFAULT_ECS_HEALTH_RETRIES,
    DEFAULT_ECS_HEALTH_START_PERIOD_SECONDS, DEFAULT_ECS_HEALTH_TIMEOUT_SECONDS,
    DEFAULT_ECS_LAUNCH, DEFAULT_ECS_NETWORK_MODE, DEFAULT_ELASTICACHE_BASE_PORT,
    DEFAULT_EVENT_RULE_STATE, DEFAULT_LAMBDA_EXECUTOR, DEFAULT_LAMBDA_HANDLER,
    DEFAULT_LAMBDA_MEMORY_MB, DEFAULT_LAMBDA_ROLE_ARN, DEFAULT_LAMBDA_RUNTIME,
    DEFAULT_LAMBDA_TIMEOUT_SECONDS, DEFAULT_MEMCACHED_ENGINE_VERSION,
    DEFAULT_MEMCACHED_NUM_CACHE_NODES, DEFAULT_MEMCACHED_PORT,
    DEFAULT_MESSAGING_SUBSCRIPTION_PROTOCOL, DEFAULT_MINISTACK_FULL_IMAGE, DEFAULT_MINISTACK_IMAGE,
    DEFAULT_MINISTACK_PORT, DEFAULT_MINISTACK_SERVICES, DEFAULT_MYSQL_DATABASE_PORT,
    DEFAULT_OPENSEARCH_BASE_PORT, DEFAULT_OPENSEARCH_DASHBOARDS_BASE_PORT,
    DEFAULT_OPENSEARCH_ENGINE_VERSION, DEFAULT_OPENSEARCH_INSTANCE_COUNT,
    DEFAULT_OPENSEARCH_INSTANCE_TYPE, DEFAULT_POSTGRES_DATABASE_PORT, DEFAULT_QUEUE_DELAY_SECONDS,
    DEFAULT_QUEUE_MAX_RECEIVE_COUNT, DEFAULT_QUEUE_MESSAGE_RETENTION_SECONDS,
    DEFAULT_QUEUE_RECEIVE_WAIT_TIME_SECONDS, DEFAULT_QUEUE_VISIBILITY_TIMEOUT_SECONDS,
    DEFAULT_RDS_BASE_PORT, DEFAULT_REDIS_ENGINE, DEFAULT_REDIS_ENGINE_VERSION,
    DEFAULT_REDIS_NUM_NODE_GROUPS, DEFAULT_REDIS_PORT, DEFAULT_SANDBOX_NAME,
    DEFAULT_STARTUP_TIMEOUT_MS, DEFAULT_VALKEY_ENGINE_VERSION, ECS_CLUSTER_LABEL_KEY,
    ECS_TASK_ARN_LABEL_KEY, ECS_TASK_FAMILY_LABEL_KEY, LABEL_MANAGED_KEY, LABEL_ROLE_KEY,
    LABEL_SANDBOX_KEY, LEGACY_CONTAINER_PREFIX, LOCAL_DUMMY_SECRET_VALUE, MANAGED_LABEL,
    MANAGED_LABEL_VALUE, MAX_ECS_CLUSTER_NAME_LEN, MAX_ECS_CONTAINER_NAME_LEN,
    MAX_ECS_DESIRED_COUNT, MAX_ECS_FAMILY_LEN, MAX_ECS_IMAGE_LEN, MAX_LAMBDA_MEMORY_MB,
    MAX_LAMBDA_NAME_LEN, MAX_LAMBDA_TIMEOUT_SECONDS, MAX_OPENSEARCH_DOMAIN_NAME_LEN,
    MAX_OPENSEARCH_INSTANCE_COUNT, MEMCACHED_INSTANCE_IDENTIFIER_FIELD, MINISTACK_CONTAINER_PORT,
    MINISTACK_CONTAINER_SUFFIX, MINISTACK_ECS_CONTAINER_PREFIX, MINISTACK_ECS_LABEL_KEY,
    MINISTACK_ECS_LABEL_VALUE, MINISTACK_INSTANCE_LABEL_KEY, MINISTACK_LABEL_KEY,
    MINISTACK_SOCKET_TARGET, MIN_LAMBDA_MEMORY_MB, MIN_LAMBDA_TIMEOUT_SECONDS,
    REDIS_INSTANCE_IDENTIFIER_FIELD, ROLE_MINISTACK, ROLE_NETWORK, SANDBOX_CONTAINER_PREFIX,
    SUPPORTED_LAMBDA_RUNTIMES,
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
