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
        api_gateway_base_url, api_gateway_environment_pairs, api_gateway_id, api_gateway_name,
        build_stored_zip, lambda_environment_pairs, opensearch_domain_name,
        opensearch_environment_pairs, ApiGatewayApiInstance, ApiGatewayConfig,
        ApiGatewayIntegrationInstance, ApiGatewayIntegrationRequest, ApiGatewayProvisionRequest,
        ApiGatewayRecord, ApiGatewayRouteConfig, ApiGatewayRouteInstance, ApiGatewayRouteRecord,
        ApiGatewayRouteRequest, ApiGatewayStageInstance, LambdaConfig, LambdaFunctionConfig,
        LambdaFunctionInstance, LambdaFunctionRecord, LambdaFunctionRequest, LambdaInvokeResult,
        LambdaRecord, OpensearchConfig, OpensearchDomain, OpensearchDomainRecord,
        OpensearchProvisionRequest, OpensearchStatusReport, API_GATEWAY_METHODS,
        DEFAULT_API_GATEWAY_STAGE_NAME, DEFAULT_LAMBDA_HANDLER, DEFAULT_LAMBDA_MEMORY_MB,
        DEFAULT_LAMBDA_ROLE_ARN, DEFAULT_LAMBDA_RUNTIME, DEFAULT_LAMBDA_TIMEOUT_SECONDS,
        DEFAULT_OPENSEARCH_DASHBOARDS_BASE_PORT, DEFAULT_OPENSEARCH_ENGINE_VERSION,
        DEFAULT_OPENSEARCH_INSTANCE_COUNT, DEFAULT_OPENSEARCH_INSTANCE_TYPE, MAX_LAMBDA_MEMORY_MB,
        MAX_LAMBDA_NAME_LEN, MAX_LAMBDA_TIMEOUT_SECONDS, MAX_OPENSEARCH_DOMAIN_NAME_LEN,
        MAX_OPENSEARCH_INSTANCE_COUNT, MIN_LAMBDA_MEMORY_MB, MIN_LAMBDA_TIMEOUT_SECONDS,
        SUPPORTED_LAMBDA_RUNTIMES,
    };
    #[allow(unused_imports)]
    use ether_core::{
        backoff_delays_until_timeout, build_edition, detect_container_runtime, diagnose_runtime,
        ecs_cluster_name, ecs_default_security_group_id, ecs_default_subnet_id,
        ecs_environment_pairs, format_iso8601_utc, is_sandbox_container_name, managed_labels,
        memcached_instance_identifier, ministack_container_name, ministack_endpoint_url,
        next_backoff_ms, normalize_env_key, rds_instance_identifier, redis_instance_identifier,
        resource_environment_pairs, runtime_from_detected, sandbox_events_path,
        sandbox_id_from_container_name, sandbox_label_filter, sandbox_network_name,
        sandbox_state_path, BuildEdition, CacheEndpoint, CacheEngine, CacheInstance,
        CacheInstanceRecord, CacheProvisionRequest, CacheStatusReport, Clock, CloudConfig,
        CloudProvisioner, CommandOutput, CommandRunner, CommandSpec, ContainerInstance,
        ContainerRuntime, ContainerSpec, ContainerStatus, DatabaseEngine, DatabaseEnvBindings,
        DatabaseStatusReport, DetectedRuntime, DetectionOutcome, DoctorDiagnosis, DoctorUseCase,
        DownUseCase, EcsClusterInstance, EcsClusterRecord, EcsConfig, EcsContainerConfig,
        EcsContainerDefinitionRequest, EcsContainerInstance, EcsContainerRecord,
        EcsHealthCheckConfig, EcsHealthCheckRequest, EcsLaunchMode, EcsLaunchRequest,
        EcsNetworkMode, EcsPortBinding, EcsPortRecord, EcsRecord, EcsServiceInstance,
        EcsServiceRecord, EcsTaskDefinitionConfig, EcsTaskDefinitionInstance,
        EcsTaskDefinitionRecord, EcsTaskDefinitionRequest, EcsTaskInstance, EcsTaskRecord,
        Endpoint, EtherCliError, EtherCliResponse, EtherError, EtherManifest, EventBusConfig,
        EventBusInstance, EventBusRecord, EventBusRequest, EventRuleConfig, EventRuleInstance,
        EventRuleRecord, EventRuleRequest, EventRuleState, EventSink, EventTargetConfig,
        EventTargetInstance, EventTargetRecord, EventTargetRequest, EventTargetSource,
        ExecuteSqlRequest, FileManifestLoader, FileSandboxStateRepository, HttpMinistackClient,
        ImageInfo, InitOutcome, InitUseCase, JsonlSandboxEventSink, LambdaExecutor, LifecycleEvent,
        LifecycleEventKind, Manifest, MemcachedConfig, MemcachedEnvBindings, MiniStackConfig,
        NestedContainerConfig, NestedContainerSupport, NetworkId, PortBinding, PostgresConfig,
        PruneReport, PruneScope, PruneUseCase, QueueConfig, QueueInstance, QueueRecord,
        QueueRequest, RdsInstance, RdsInstanceRecord, RdsProvisionRequest, RedisConfig,
        RedisEnvBindings, ResolvedCacheEndpoints, ResourcesConfig, ResourcesRecord,
        RuntimeCapabilities, RuntimeHealthReport, RuntimeProvider, RuntimeSocketMount,
        RuntimeStatus, SandboxConfig, SandboxEnvBindings, SandboxId, SandboxRecord, SandboxState,
        SandboxStateRepository, SandboxStatusReport, SecretConfig, SecretInstance, SecretRecord,
        SecretRequest, ServicesConfig, SinkConfig, SocketContainerRuntime, SocketDetector,
        SocketEnvironment, SocketTransport, StatusUseCase, SubscriptionConfig,
        SubscriptionInstance, SubscriptionRecord, SubscriptionRequest, SupportedOs, SystemClock,
        SystemCommandRunner, SystemEnvironment, SystemWorkspaceFiles, TopicConfig, TopicInstance,
        TopicRecord, TopicRequest, UpUseCase, VolumeMount, WorkspaceFiles, WslcRuntime,
        WslcVersion, DEFAULT_CACHE_AUTH_TOKEN, DEFAULT_CACHE_NODE_TYPE,
        DEFAULT_DATABASE_ALLOCATED_STORAGE, DEFAULT_DATABASE_ENGINE,
        DEFAULT_DATABASE_INSTANCE_CLASS, DEFAULT_DATABASE_NAME, DEFAULT_DATABASE_PASSWORD,
        DEFAULT_DATABASE_USER, DEFAULT_ECS_ASSIGN_PUBLIC_IP, DEFAULT_ECS_DESIRED_COUNT,
        DEFAULT_ECS_HEALTH_INTERVAL_SECONDS, DEFAULT_ECS_HEALTH_RETRIES,
        DEFAULT_ECS_HEALTH_START_PERIOD_SECONDS, DEFAULT_ECS_HEALTH_TIMEOUT_SECONDS,
        DEFAULT_ECS_LAUNCH, DEFAULT_ECS_NETWORK_MODE, DEFAULT_ELASTICACHE_BASE_PORT,
        DEFAULT_EVENT_RULE_STATE, DEFAULT_LAMBDA_EXECUTOR, DEFAULT_MEMCACHED_ENGINE_VERSION,
        DEFAULT_MEMCACHED_NUM_CACHE_NODES, DEFAULT_MEMCACHED_PORT,
        DEFAULT_MESSAGING_SUBSCRIPTION_PROTOCOL, DEFAULT_MINISTACK_FULL_IMAGE,
        DEFAULT_MINISTACK_IMAGE, DEFAULT_MINISTACK_PORT, DEFAULT_MINISTACK_SERVICES,
        DEFAULT_MYSQL_DATABASE_PORT, DEFAULT_OPENSEARCH_BASE_PORT, DEFAULT_POSTGRES_DATABASE_PORT,
        DEFAULT_QUEUE_DELAY_SECONDS, DEFAULT_QUEUE_MAX_RECEIVE_COUNT,
        DEFAULT_QUEUE_MESSAGE_RETENTION_SECONDS, DEFAULT_QUEUE_RECEIVE_WAIT_TIME_SECONDS,
        DEFAULT_QUEUE_VISIBILITY_TIMEOUT_SECONDS, DEFAULT_RDS_BASE_PORT, DEFAULT_REDIS_ENGINE,
        DEFAULT_REDIS_ENGINE_VERSION, DEFAULT_REDIS_NUM_NODE_GROUPS, DEFAULT_REDIS_PORT,
        DEFAULT_SANDBOX_NAME, DEFAULT_STARTUP_TIMEOUT_MS, DEFAULT_VALKEY_ENGINE_VERSION,
        ECS_CLUSTER_LABEL_KEY, ECS_TASK_ARN_LABEL_KEY, ECS_TASK_FAMILY_LABEL_KEY,
        ETHER_MANIFEST_TEMPLATE, LABEL_MANAGED_KEY, LABEL_ROLE_KEY, LABEL_SANDBOX_KEY,
        LEGACY_CONTAINER_PREFIX, LOCAL_DUMMY_SECRET_VALUE, MANAGED_LABEL, MANAGED_LABEL_VALUE,
        MAX_ECS_CLUSTER_NAME_LEN, MAX_ECS_CONTAINER_NAME_LEN, MAX_ECS_DESIRED_COUNT,
        MAX_ECS_FAMILY_LEN, MAX_ECS_IMAGE_LEN, MEMCACHED_INSTANCE_IDENTIFIER_FIELD,
        MINISTACK_CONTAINER_PORT, MINISTACK_CONTAINER_SUFFIX, MINISTACK_ECS_CONTAINER_PREFIX,
        MINISTACK_ECS_LABEL_KEY, MINISTACK_ECS_LABEL_VALUE, MINISTACK_INSTANCE_LABEL_KEY,
        MINISTACK_SOCKET_TARGET, REDIS_INSTANCE_IDENTIFIER_FIELD, ROLE_MINISTACK, ROLE_NETWORK,
        SANDBOX_CONTAINER_PREFIX,
    };

    assert!(matches!(build_edition().as_str(), "oss" | "pro"));
}
