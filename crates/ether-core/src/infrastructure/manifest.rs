use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use serde::Deserialize;

use std::collections::BTreeMap;

use crate::domain::{
    ApiGatewayConfig, ApiGatewayRouteConfig, CloudConfig, EcsConfig, EcsContainerConfig,
    EcsHealthCheckConfig, EcsTaskDefinitionConfig, EtherError, EtherManifest, EventBusConfig,
    EventRuleConfig, EventRuleState, EventTargetConfig, LambdaConfig, LambdaFunctionConfig,
    Manifest, MemcachedConfig, MiniStackConfig, NestedContainerConfig, OpensearchConfig,
    PostgresConfig, QueueConfig, RedisConfig, ResourcesConfig, SandboxConfig, SecretConfig,
    ServicesConfig, SinkConfig, SubscriptionConfig, TopicConfig, DEFAULT_DATABASE_ENGINE,
    DEFAULT_ELASTICACHE_BASE_PORT, DEFAULT_LAMBDA_EXECUTOR, DEFAULT_MINISTACK_IMAGE,
    DEFAULT_MINISTACK_PORT, DEFAULT_MINISTACK_SERVICES, DEFAULT_OPENSEARCH_BASE_PORT,
    DEFAULT_OPENSEARCH_DASHBOARDS_BASE_PORT, DEFAULT_RDS_BASE_PORT, DEFAULT_REDIS_ENGINE,
    DEFAULT_STARTUP_TIMEOUT_MS,
};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ManifestDto {
    name: String,
    image: String,
    #[serde(default)]
    worktree: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct EtherManifestDto {
    sandbox: SandboxDto,
    #[serde(default)]
    cloud: CloudDto,
    #[serde(default)]
    services: ServicesDto,
    #[serde(default)]
    sink: Option<SinkDto>,
    #[serde(default)]
    secrets: Vec<SecretDto>,
    #[serde(default)]
    queues: Vec<QueueDto>,
    #[serde(default)]
    topics: Vec<TopicDto>,
    #[serde(default)]
    subscriptions: Vec<SubscriptionDto>,
    #[serde(default)]
    event_buses: Vec<EventBusDto>,
    #[serde(default)]
    event_rules: Vec<EventRuleDto>,
    #[serde(default)]
    event_targets: Vec<EventTargetDto>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SecretDto {
    name: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    value: Option<String>,
    #[serde(default)]
    value_env: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct QueueDto {
    name: String,
    #[serde(default)]
    fifo: bool,
    #[serde(default)]
    content_based_deduplication: bool,
    #[serde(default)]
    visibility_timeout_seconds: Option<i64>,
    #[serde(default)]
    message_retention_seconds: Option<i64>,
    #[serde(default)]
    delay_seconds: Option<i64>,
    #[serde(default)]
    receive_wait_time_seconds: Option<i64>,
    #[serde(default)]
    dead_letter_queue: Option<String>,
    #[serde(default)]
    max_receive_count: Option<i64>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct TopicDto {
    name: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SubscriptionDto {
    topic: String,
    queue: String,
    #[serde(default)]
    raw_message_delivery: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct EventBusDto {
    name: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct EventRuleDto {
    bus: String,
    name: String,
    event_pattern: String,
    #[serde(default)]
    state: Option<String>,
    #[serde(default)]
    description: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct EventTargetDto {
    bus: String,
    rule: String,
    id: String,
    #[serde(default)]
    queue: Option<String>,
    #[serde(default)]
    topic: Option<String>,
    #[serde(default)]
    arn: Option<String>,
    #[serde(default)]
    input: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SandboxDto {
    name: String,
    #[serde(default)]
    airgap: bool,
    #[serde(default = "default_startup_timeout_ms")]
    startup_timeout_ms: u64,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct CloudDto {
    #[serde(default)]
    ministack: MiniStackDto,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct MiniStackDto {
    #[serde(default = "default_true")]
    enabled: bool,
    #[serde(default)]
    image: Option<String>,
    #[serde(default = "default_ministack_port")]
    port: i64,
    #[serde(default = "default_ministack_services")]
    services: Vec<String>,
    #[serde(default)]
    init_buckets: Vec<String>,
    #[serde(default)]
    init_tables: Vec<String>,
    #[serde(default)]
    full_image: bool,
    #[serde(default = "default_true")]
    nested_containers: bool,
    #[serde(default = "default_rds_base_port")]
    rds_base_port: i64,
    #[serde(default = "default_elasticache_base_port")]
    elasticache_base_port: i64,
    #[serde(default = "default_opensearch_base_port")]
    opensearch_base_port: i64,
    #[serde(default = "default_opensearch_dashboards_base_port")]
    opensearch_dashboards_base_port: i64,
    #[serde(default)]
    opensearch_dataplane: bool,
    #[serde(default)]
    opensearch_dashboards: bool,
    #[serde(default = "default_lambda_executor")]
    lambda_executor: String,
    #[serde(default)]
    lambda_strict: bool,
    #[serde(default)]
    elasticache_cluster_mode_real: bool,
    #[serde(default)]
    ministack_rds_public_endpoint: bool,
}

impl Default for MiniStackDto {
    fn default() -> Self {
        Self {
            enabled: true,
            image: None,
            port: default_ministack_port(),
            services: default_ministack_services(),
            init_buckets: Vec::new(),
            init_tables: Vec::new(),
            full_image: false,
            nested_containers: true,
            rds_base_port: default_rds_base_port(),
            elasticache_base_port: default_elasticache_base_port(),
            opensearch_base_port: default_opensearch_base_port(),
            opensearch_dashboards_base_port: default_opensearch_dashboards_base_port(),
            opensearch_dataplane: false,
            opensearch_dashboards: false,
            lambda_executor: default_lambda_executor(),
            lambda_strict: false,
            elasticache_cluster_mode_real: false,
            ministack_rds_public_endpoint: false,
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct ServicesDto {
    #[serde(default)]
    postgres: Option<PostgresDto>,
    #[serde(default)]
    redis: Option<RedisDto>,
    #[serde(default)]
    memcached: Option<MemcachedDto>,
    #[serde(default)]
    ecs: Option<EcsDto>,
    #[serde(default)]
    opensearch: Option<OpenSearchDto>,
    #[serde(default)]
    api_gateway: Option<ApiGatewayDto>,
    #[serde(default)]
    lambda: Option<LambdaDto>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct OpenSearchDto {
    #[serde(default = "default_true")]
    enabled: bool,
    #[serde(default)]
    domain_name: Option<String>,
    #[serde(default)]
    engine_version: Option<String>,
    #[serde(default)]
    instance_type: Option<String>,
    #[serde(default)]
    instance_count: Option<i64>,
    #[serde(default)]
    dashboards: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct LambdaDto {
    #[serde(default = "default_true")]
    enabled: bool,
    #[serde(default)]
    functions: Vec<LambdaFunctionDto>,
    #[serde(default)]
    strict: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct LambdaFunctionDto {
    name: String,
    #[serde(default)]
    runtime: Option<String>,
    #[serde(default)]
    handler: Option<String>,
    #[serde(default)]
    inline_code: Option<String>,
    #[serde(default)]
    zip_path: Option<String>,
    #[serde(default)]
    image_uri: Option<String>,
    #[serde(default)]
    memory_mb: Option<i64>,
    #[serde(default)]
    timeout_seconds: Option<i64>,
    #[serde(default)]
    env: BTreeMap<String, String>,
    #[serde(default)]
    role_arn: Option<String>,
    #[serde(default)]
    warm: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ApiGatewayDto {
    #[serde(default = "default_true")]
    enabled: bool,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    stage_name: Option<String>,
    #[serde(default)]
    routes: Vec<ApiGatewayRouteDto>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ApiGatewayRouteDto {
    route_key: String,
    #[serde(default)]
    lambda: Option<String>,
    #[serde(default)]
    uri: Option<String>,
    #[serde(default)]
    integration_type: Option<String>,
    #[serde(default)]
    integration_method: Option<String>,
    #[serde(default)]
    payload_format_version: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct EcsDto {
    #[serde(default = "default_true")]
    enabled: bool,
    #[serde(default)]
    cluster_name: Option<String>,
    #[serde(default)]
    subnets: Vec<String>,
    #[serde(default)]
    security_groups: Vec<String>,
    #[serde(default)]
    task_definitions: Vec<EcsTaskDefinitionDto>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct EcsTaskDefinitionDto {
    family: String,
    #[serde(default)]
    launch: Option<String>,
    #[serde(default)]
    desired_count: Option<i64>,
    #[serde(default)]
    network_mode: Option<String>,
    #[serde(default)]
    cpu: Option<i64>,
    #[serde(default)]
    memory: Option<i64>,
    #[serde(default)]
    containers: Vec<EcsContainerDefinitionDto>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct EcsContainerDefinitionDto {
    name: String,
    image: String,
    #[serde(default)]
    command: Vec<String>,
    #[serde(default)]
    env: BTreeMap<String, String>,
    #[serde(default)]
    secrets: BTreeMap<String, String>,
    #[serde(default)]
    ports: Vec<i64>,
    #[serde(default = "default_true")]
    essential: bool,
    #[serde(default)]
    health_check: Option<EcsHealthCheckDto>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct EcsHealthCheckDto {
    command: Vec<String>,
    #[serde(default)]
    interval_seconds: Option<i64>,
    #[serde(default)]
    timeout_seconds: Option<i64>,
    #[serde(default)]
    retries: Option<i64>,
    #[serde(default)]
    start_period_seconds: Option<i64>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PostgresDto {
    #[serde(default = "default_true")]
    enabled: bool,
    #[serde(default)]
    image: Option<String>,
    #[serde(default)]
    port: Option<i64>,
    #[serde(default)]
    database: Option<String>,
    #[serde(default)]
    user: Option<String>,
    #[serde(default = "default_database_engine")]
    engine: String,
    #[serde(default)]
    engine_version: Option<String>,
    #[serde(default)]
    instance_class: Option<String>,
    #[serde(default)]
    allocated_storage: Option<i64>,
    #[serde(default)]
    password: Option<String>,
    #[serde(default)]
    instance_identifier: Option<String>,
    #[serde(default)]
    init_sql: Option<String>,
    #[serde(default)]
    extensions: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RedisDto {
    #[serde(default = "default_true")]
    enabled: bool,
    #[serde(default)]
    image: Option<String>,
    #[serde(default)]
    port: Option<i64>,
    #[serde(default = "default_redis_engine")]
    engine: String,
    #[serde(default)]
    engine_version: Option<String>,
    #[serde(default)]
    node_type: Option<String>,
    #[serde(default)]
    instance_identifier: Option<String>,
    #[serde(default)]
    auth_token: Option<String>,
    #[serde(default)]
    transit_encryption_enabled: bool,
    #[serde(default)]
    cluster_mode: bool,
    #[serde(default)]
    num_node_groups: Option<i64>,
    #[serde(default)]
    replicas_per_node_group: Option<i64>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct MemcachedDto {
    #[serde(default = "default_true")]
    enabled: bool,
    #[serde(default)]
    port: Option<i64>,
    #[serde(default)]
    engine_version: Option<String>,
    #[serde(default)]
    node_type: Option<String>,
    #[serde(default)]
    num_cache_nodes: Option<i64>,
    #[serde(default)]
    instance_identifier: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SinkDto {
    #[serde(default = "default_true")]
    enabled: bool,
    #[serde(default)]
    webhook_url: Option<String>,
    #[serde(default)]
    smtp_host: Option<String>,
    #[serde(default)]
    smtp_port: Option<i64>,
    #[serde(default)]
    smtp_from: Option<String>,
    #[serde(default)]
    smtp_to: Vec<String>,
}

fn default_true() -> bool {
    true
}

fn default_startup_timeout_ms() -> u64 {
    DEFAULT_STARTUP_TIMEOUT_MS
}

fn default_ministack_port() -> i64 {
    i64::from(DEFAULT_MINISTACK_PORT)
}

fn default_ministack_services() -> Vec<String> {
    DEFAULT_MINISTACK_SERVICES
        .iter()
        .map(|service| (*service).to_string())
        .collect()
}

fn default_rds_base_port() -> i64 {
    i64::from(DEFAULT_RDS_BASE_PORT)
}

fn default_elasticache_base_port() -> i64 {
    i64::from(DEFAULT_ELASTICACHE_BASE_PORT)
}

fn default_opensearch_base_port() -> i64 {
    i64::from(DEFAULT_OPENSEARCH_BASE_PORT)
}

fn default_opensearch_dashboards_base_port() -> i64 {
    i64::from(DEFAULT_OPENSEARCH_DASHBOARDS_BASE_PORT)
}

fn default_lambda_executor() -> String {
    DEFAULT_LAMBDA_EXECUTOR.to_string()
}

fn default_database_engine() -> String {
    DEFAULT_DATABASE_ENGINE.to_string()
}

fn default_redis_engine() -> String {
    DEFAULT_REDIS_ENGINE.to_string()
}

impl EtherManifestDto {
    fn try_into_domain(self, base_root: &Path) -> Result<EtherManifest, EtherError> {
        let sandbox = SandboxConfig::new(
            self.sandbox.name,
            self.sandbox.airgap,
            self.sandbox.startup_timeout_ms,
        )?;

        let ministack_dto = self.cloud.ministack;
        let nested = NestedContainerConfig::new(
            ministack_dto.nested_containers,
            ministack_dto.rds_base_port,
            ministack_dto.elasticache_base_port,
            ministack_dto.opensearch_base_port,
            ministack_dto.opensearch_dataplane,
            ministack_dto.opensearch_dashboards,
            ministack_dto.lambda_executor,
            ministack_dto.lambda_strict,
            ministack_dto.elasticache_cluster_mode_real,
            ministack_dto.ministack_rds_public_endpoint,
        )?
        .with_opensearch_dashboards_base_port(ministack_dto.opensearch_dashboards_base_port)?;
        let image = ministack_dto
            .image
            .unwrap_or_else(|| DEFAULT_MINISTACK_IMAGE.to_string());
        let ministack = MiniStackConfig::new(
            ministack_dto.enabled,
            image,
            ministack_dto.port,
            ministack_dto.services,
            ministack_dto.init_buckets,
            ministack_dto.init_tables,
        )?
        .with_full_image(ministack_dto.full_image)
        .with_nested(nested);
        let cloud = CloudConfig::new(ministack);

        let postgres = match self.services.postgres {
            Some(dto) => Some(PostgresConfig::from_parts(
                dto.enabled,
                dto.image,
                dto.port,
                dto.database,
                dto.user,
                dto.engine,
                dto.engine_version,
                dto.instance_class,
                dto.allocated_storage,
                dto.password,
                dto.instance_identifier,
                dto.init_sql,
                dto.extensions,
            )?),
            None => None,
        };
        let redis = match self.services.redis {
            Some(dto) => Some(RedisConfig::from_parts(
                dto.enabled,
                dto.image,
                dto.port,
                dto.engine,
                dto.engine_version,
                dto.node_type,
                dto.instance_identifier,
                dto.auth_token,
                dto.transit_encryption_enabled,
                dto.cluster_mode,
                dto.num_node_groups,
                dto.replicas_per_node_group,
            )?),
            None => None,
        };
        let memcached = match self.services.memcached {
            Some(dto) => Some(MemcachedConfig::from_parts(
                dto.enabled,
                dto.port,
                dto.engine_version,
                dto.node_type,
                dto.num_cache_nodes,
                dto.instance_identifier,
            )?),
            None => None,
        };
        let ecs = match self.services.ecs {
            Some(dto) => {
                let mut containers_by_task = Vec::with_capacity(dto.task_definitions.len());
                let mut task_inputs = Vec::with_capacity(dto.task_definitions.len());
                for task in dto.task_definitions {
                    let mut containers = Vec::with_capacity(task.containers.len());
                    for container in task.containers {
                        let health_check = match container.health_check {
                            Some(health) => Some(EcsHealthCheckConfig::new(
                                health.command,
                                health.interval_seconds,
                                health.timeout_seconds,
                                health.retries,
                                health.start_period_seconds,
                            )?),
                            None => None,
                        };
                        containers.push(EcsContainerConfig::from_parts(
                            container.name,
                            container.image,
                            container.command,
                            container.env,
                            container.secrets,
                            container.ports,
                            container.essential,
                            health_check,
                        )?);
                    }
                    containers_by_task.push(containers);
                    task_inputs.push((
                        task.family,
                        task.launch,
                        task.desired_count,
                        task.network_mode,
                        task.cpu,
                        task.memory,
                    ));
                }
                let mut task_definitions = Vec::with_capacity(task_inputs.len());
                for (input, containers) in task_inputs.into_iter().zip(containers_by_task) {
                    task_definitions.push(EcsTaskDefinitionConfig::from_parts(
                        input.0, input.1, input.2, input.3, input.4, input.5, containers,
                    )?);
                }
                Some(EcsConfig::new(
                    dto.enabled,
                    dto.cluster_name,
                    dto.subnets,
                    dto.security_groups,
                    task_definitions,
                )?)
            }
            None => None,
        };
        let services = ServicesConfig::new(postgres, redis)
            .with_memcached(memcached)
            .with_ecs(ecs);

        let opensearch = match self.services.opensearch {
            Some(dto) => Some(OpensearchConfig::from_parts(
                dto.enabled,
                dto.domain_name,
                dto.engine_version,
                dto.instance_type,
                dto.instance_count,
                dto.dashboards,
            )?),
            None => None,
        };
        let lambda = match self.services.lambda {
            Some(dto) => {
                let mut functions = Vec::with_capacity(dto.functions.len());
                for function in dto.functions {
                    let zip_bytes = match function.zip_path {
                        Some(raw) => {
                            let trimmed = raw.trim().to_string();
                            if trimmed.is_empty() {
                                return Err(EtherError::InvalidManifest(format!(
                                    "[services.lambda].functions[{}].zip_path must not be empty when provided",
                                    function.name
                                )));
                            }
                            let candidate = Path::new(&trimmed);
                            let resolved = if candidate.is_absolute() {
                                candidate.to_path_buf()
                            } else {
                                base_root.join(candidate)
                            };
                            let bytes = fs::read(&resolved).map_err(|error| {
                                EtherError::ManifestRead(format!("{}: {error}", resolved.display()))
                            })?;
                            if bytes.is_empty() {
                                return Err(EtherError::InvalidManifest(format!(
                                    "[services.lambda].functions[{}].zip_path resolved to an empty file",
                                    function.name
                                )));
                            }
                            Some(bytes)
                        }
                        None => None,
                    };
                    functions.push(LambdaFunctionConfig::from_parts(
                        function.name,
                        function.runtime,
                        function.handler,
                        function.inline_code,
                        zip_bytes,
                        function.image_uri,
                        function.memory_mb,
                        function.timeout_seconds,
                        function.env,
                        function.role_arn,
                        function.warm,
                    )?);
                }
                Some(LambdaConfig::new(dto.enabled, dto.strict, functions)?)
            }
            None => None,
        };
        let api_gateway = match self.services.api_gateway {
            Some(dto) => {
                let mut routes = Vec::with_capacity(dto.routes.len());
                for route in dto.routes {
                    routes.push(ApiGatewayRouteConfig::from_parts(
                        route.route_key,
                        route.lambda,
                        route.uri,
                        route.integration_type,
                        route.integration_method,
                        route.payload_format_version,
                    )?);
                }
                Some(ApiGatewayConfig::from_parts(
                    dto.enabled,
                    dto.name,
                    dto.stage_name,
                    routes,
                )?)
            }
            None => None,
        };
        let services = services
            .with_opensearch(opensearch)
            .with_lambda(lambda)
            .with_api_gateway(api_gateway);

        let sink = match self.sink {
            Some(dto) => Some(SinkConfig::new(
                dto.enabled,
                dto.webhook_url,
                dto.smtp_host,
                dto.smtp_port,
                dto.smtp_from,
                dto.smtp_to,
            )?),
            None => None,
        };

        let mut secrets = Vec::with_capacity(self.secrets.len());
        for dto in self.secrets {
            secrets.push(secret_config_from_dto(dto)?);
        }
        let mut queues = Vec::with_capacity(self.queues.len());
        for dto in self.queues {
            queues.push(QueueConfig::from_parts(
                dto.name,
                dto.fifo,
                dto.content_based_deduplication,
                dto.visibility_timeout_seconds,
                dto.message_retention_seconds,
                dto.delay_seconds,
                dto.receive_wait_time_seconds,
                dto.dead_letter_queue,
                dto.max_receive_count,
            )?);
        }
        let mut topics = Vec::with_capacity(self.topics.len());
        for dto in self.topics {
            topics.push(TopicConfig::new(dto.name)?);
        }
        let mut subscriptions = Vec::with_capacity(self.subscriptions.len());
        for dto in self.subscriptions {
            subscriptions.push(SubscriptionConfig::new(
                dto.topic,
                dto.queue,
                dto.raw_message_delivery,
            )?);
        }
        let mut event_buses = Vec::with_capacity(self.event_buses.len());
        for dto in self.event_buses {
            event_buses.push(EventBusConfig::new(dto.name)?);
        }
        let mut event_rules = Vec::with_capacity(self.event_rules.len());
        for dto in self.event_rules {
            let state = match dto.state {
                Some(raw) => EventRuleState::parse(&raw)?,
                None => EventRuleState::default(),
            };
            event_rules.push(EventRuleConfig::new(
                dto.bus,
                dto.name,
                dto.event_pattern,
                state,
                dto.description,
            )?);
        }
        let mut event_targets = Vec::with_capacity(self.event_targets.len());
        for dto in self.event_targets {
            event_targets.push(EventTargetConfig::from_parts(
                dto.bus, dto.rule, dto.id, dto.queue, dto.topic, dto.arn, dto.input,
            )?);
        }
        let resources = ResourcesConfig::new(
            secrets,
            queues,
            topics,
            subscriptions,
            event_buses,
            event_rules,
            event_targets,
        )?;

        if let Some(api_gateway) = services.api_gateway() {
            api_gateway.validate_lambda_references(services.lambda())?;
        }
        if let Some(ecs) = services.ecs() {
            ecs.validate_secret_references(&resources)?;
        }
        Ok(EtherManifest::new(sandbox, cloud, services, sink).with_resources(resources))
    }
}

fn valid_env_var_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == '_') {
        return false;
    }
    chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
}

fn secret_config_from_dto(dto: SecretDto) -> Result<SecretConfig, EtherError> {
    let name = dto.name.trim().to_string();
    match (dto.value, dto.value_env) {
        (Some(_), Some(_)) => Err(EtherError::InvalidManifest(format!(
            "[secrets] {name:?} must set exactly one of [secrets].value or [secrets].value_env"
        ))),
        (None, None) => Err(EtherError::InvalidManifest(format!(
            "[secrets] {name:?} must set exactly one of [secrets].value or [secrets].value_env"
        ))),
        (Some(value), None) => SecretConfig::new(name, dto.description, value),
        (None, Some(variable)) => {
            let variable = variable.trim().to_string();
            if !valid_env_var_name(&variable) {
                return Err(EtherError::InvalidManifest(format!(
                    "[secrets].value_env for secret {name:?} must be a valid environment variable name (got {variable:?})"
                )));
            }
            match std::env::var(&variable) {
                Ok(value) if !value.is_empty() => {
                    SecretConfig::new(name, dto.description, value)
                }
                Ok(_) => Err(EtherError::InvalidManifest(format!(
                    "[secrets].value_env for secret {name:?} resolved environment variable {variable} to an empty value"
                ))),
                Err(_) => Err(EtherError::InvalidManifest(format!(
                    "[secrets].value_env for secret {name:?} references missing environment variable {variable}"
                ))),
            }
        }
    }
}

fn parse_ether_manifest(content: &str, base_root: &Path) -> Result<EtherManifest, EtherError> {
    let dto: EtherManifestDto =
        toml::from_str(content).map_err(|error| EtherError::ManifestParse(error.to_string()))?;
    dto.try_into_domain(base_root)
}

pub struct FileManifestLoader;

impl FileManifestLoader {
    pub fn load(path: impl AsRef<Path>) -> Result<Manifest, EtherError> {
        let path = path.as_ref();
        let content = fs::read_to_string(path)
            .map_err(|error| EtherError::ManifestRead(format!("{}: {error}", path.display())))?;

        let dto: ManifestDto = toml::from_str(&content)
            .map_err(|error| EtherError::ManifestParse(error.to_string()))?;

        Manifest::new(dto.name, dto.image, dto.worktree)
    }

    pub fn load_ether_manifest(path: impl AsRef<Path>) -> Result<EtherManifest, EtherError> {
        let path = path.as_ref();
        let content = fs::read_to_string(path)
            .map_err(|error| EtherError::ManifestRead(format!("{}: {error}", path.display())))?;
        let base_root = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        parse_ether_manifest(&content, base_root)
    }

    pub fn load_from_workspace(root: impl AsRef<Path>) -> Result<EtherManifest, EtherError> {
        let root = root.as_ref();
        let path = root.join(".ether.toml");
        match fs::read_to_string(&path) {
            Ok(content) => parse_ether_manifest(&content, root),
            Err(error) if error.kind() == ErrorKind::NotFound => {
                Ok(EtherManifest::zero_file_default())
            }
            Err(error) => Err(EtherError::ManifestRead(format!(
                "{}: {error}",
                path.display()
            ))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::EtherError;
    use std::io::Write;

    fn write_manifest(contents: &str) -> tempfile::NamedTempFile {
        let mut file = tempfile::NamedTempFile::new().expect("temp manifest");
        file.write_all(contents.as_bytes()).expect("write manifest");
        file
    }

    #[test]
    fn loads_valid_ether_toml_manifest() {
        let file = write_manifest(
            "name = \"demo\"\nimage = \"ghcr.io/example/demo:1\"\nworktree = \"wt-demo\"\n",
        );

        let manifest = FileManifestLoader::load(file.path()).expect("valid manifest");
        assert_eq!(manifest.name(), "demo");
        assert_eq!(manifest.image(), "ghcr.io/example/demo:1");
        assert_eq!(manifest.worktree(), Some("wt-demo"));
    }

    #[test]
    fn rejects_invalid_manifest_values() {
        let invalid_values = write_manifest("name = \"   \"\nimage = \"ghcr.io/example/demo:1\"\n");
        let error = FileManifestLoader::load(invalid_values.path()).expect_err("invalid manifest");
        assert!(matches!(error, EtherError::InvalidManifest(_)));

        let malformed = write_manifest("name = [\n");
        let error = FileManifestLoader::load(malformed.path()).expect_err("malformed manifest");
        assert!(matches!(error, EtherError::ManifestParse(_)));

        let unknown =
            write_manifest("name = \"demo\"\nimage = \"ghcr.io/example/demo:1\"\nextra = true\n");
        let error = FileManifestLoader::load(unknown.path()).expect_err("unknown field");
        assert!(matches!(error, EtherError::ManifestParse(_)));
    }

    #[test]
    fn loads_minimal_manifest_and_applies_declared_defaults() {
        let file = write_manifest("[sandbox]\nname = \"demo\"\n");
        let manifest = FileManifestLoader::load_ether_manifest(file.path()).expect("valid");

        assert_eq!(manifest.sandbox().name(), "demo");
        assert!(!manifest.sandbox().airgap());
        assert_eq!(manifest.sandbox().startup_timeout_ms(), 15000);

        let ministack = manifest.ministack();
        assert!(ministack.enabled());
        assert_eq!(ministack.image(), "ministackorg/ministack:latest");
        assert_eq!(ministack.port(), 4566);
        assert_eq!(
            ministack.services(),
            &[
                "s3".to_string(),
                "dynamodb".to_string(),
                "sqs".to_string(),
                "eventbridge".to_string(),
                "lambda".to_string()
            ]
        );
        assert!(ministack.init_buckets().is_empty());
        assert!(ministack.init_tables().is_empty());
        assert!(manifest.services().postgres().is_none());
        assert!(manifest.services().redis().is_none());
        assert!(manifest.sink().is_none());
    }

    #[test]
    fn rejects_unknown_toml_keys_with_manifest_parse_error() {
        let sandbox_unknown = write_manifest("[sandbox]\nname = \"demo\"\nbogus_key = true\n");
        let error = FileManifestLoader::load_ether_manifest(sandbox_unknown.path())
            .expect_err("unknown sandbox key");
        assert!(matches!(error, EtherError::ManifestParse(_)));
        assert!(error.to_string().contains("bogus_key"), "{error}");

        let top_level_unknown =
            write_manifest("[sandbox]\nname = \"demo\"\n\n[mystery]\nkey = 1\n");
        let error = FileManifestLoader::load_ether_manifest(top_level_unknown.path())
            .expect_err("unknown top-level key");
        assert!(matches!(error, EtherError::ManifestParse(_)));
        assert!(error.to_string().contains("mystery"), "{error}");
    }

    #[test]
    fn rejects_malformed_service_names_and_invalid_port_ranges() {
        let bad_service = write_manifest(
            "[sandbox]\nname = \"demo\"\n\n[cloud.ministack]\nservices = [\"s3\", \"S3!\"]\n",
        );
        let error = FileManifestLoader::load_ether_manifest(bad_service.path())
            .expect_err("invalid service");
        assert!(matches!(error, EtherError::InvalidManifest(_)));
        let message = error.to_string();
        assert!(message.contains("services"), "{message}");
        assert!(message.contains("S3!"), "{message}");

        let bad_port =
            write_manifest("[sandbox]\nname = \"demo\"\n\n[cloud.ministack]\nport = 70000\n");
        let error =
            FileManifestLoader::load_ether_manifest(bad_port.path()).expect_err("invalid port");
        assert!(matches!(error, EtherError::InvalidManifest(_)));
        let message = error.to_string();
        assert!(message.contains("[cloud.ministack].port"), "{message}");
        assert!(message.contains("65535"), "{message}");
    }

    #[test]
    fn loads_forward_compatible_postgres_redis_and_sink_sections() {
        let file = write_manifest(
            "[sandbox]\nname = \"demo\"\n\
             \n[services.postgres]\nimage = \"postgres:16\"\nport = 5432\ndatabase = \"ether\"\nuser = \"ether\"\n\
             \n[services.redis]\nport = 6379\n\
             \n[sink]\nwebhook_url = \"https://example.invalid/hook\"\nsmtp_host = \"localhost\"\nsmtp_port = 1025\nsmtp_from = \"ether@example.invalid\"\nsmtp_to = [\"dev@example.invalid\"]\n",
        );
        let manifest = FileManifestLoader::load_ether_manifest(file.path()).expect("valid");
        let services = manifest.services();

        let postgres = services.postgres().expect("postgres config");
        assert!(postgres.enabled());
        assert_eq!(postgres.image(), Some("postgres:16"));
        assert_eq!(postgres.port(), Some(5432));
        assert_eq!(postgres.database(), Some("ether"));
        assert_eq!(postgres.user(), Some("ether"));

        let redis = services.redis().expect("redis config");
        assert!(redis.enabled());
        assert_eq!(redis.image(), None);
        assert_eq!(redis.port(), Some(6379));

        let sink = manifest.sink().expect("sink config");
        assert!(sink.enabled());
        assert_eq!(sink.webhook_url(), Some("https://example.invalid/hook"));
        assert_eq!(sink.smtp_host(), Some("localhost"));
        assert_eq!(sink.smtp_port(), Some(1025));
        assert_eq!(sink.smtp_from(), Some("ether@example.invalid"));
        assert_eq!(sink.smtp_to(), &["dev@example.invalid".to_string()]);
    }

    #[test]
    fn loads_nested_container_and_full_image_manifest_configuration() {
        let file = write_manifest(
            "[sandbox]\nname = \"demo\"\n\
             \n[cloud.ministack]\nfull_image = true\nnested_containers = true\n\
             rds_base_port = 25432\nelasticache_base_port = 26379\nopensearch_base_port = 24571\n\
             opensearch_dataplane = true\nopensearch_dashboards = true\n\
             lambda_executor = \"docker\"\nlambda_strict = true\n\
             elasticache_cluster_mode_real = true\nministack_rds_public_endpoint = true\n",
        );
        let manifest = FileManifestLoader::load_ether_manifest(file.path()).expect("valid");
        let ministack = manifest.ministack();
        assert_eq!(ministack.image(), "ministackorg/ministack:full");
        assert!(ministack.full_image());
        let nested = ministack.nested();
        assert!(nested.nested_containers());
        assert_eq!(nested.rds_base_port(), 25432);
        assert_eq!(nested.elasticache_base_port(), 26379);
        assert_eq!(nested.opensearch_base_port(), 24571);
        assert!(nested.opensearch_dataplane());
        assert!(nested.opensearch_dashboards());
        assert_eq!(
            nested.lambda_executor(),
            crate::domain::LambdaExecutor::Docker
        );
        assert!(nested.lambda_strict());
        assert!(nested.elasticache_cluster_mode_real());
        assert!(nested.ministack_rds_public_endpoint());

        let bad_port =
            write_manifest("[sandbox]\nname = \"demo\"\n\n[cloud.ministack]\nrds_base_port = 0\n");
        let error =
            FileManifestLoader::load_ether_manifest(bad_port.path()).expect_err("invalid rds port");
        assert!(matches!(error, EtherError::InvalidManifest(_)));
        assert!(error
            .to_string()
            .contains("[cloud.ministack].rds_base_port"));

        let unknown_key = write_manifest(
            "[sandbox]\nname = \"demo\"\n\n[cloud.ministack]\nbogus_nested = true\n",
        );
        let error = FileManifestLoader::load_ether_manifest(unknown_key.path())
            .expect_err("unknown nested key");
        assert!(matches!(error, EtherError::ManifestParse(_)));

        let minimal = write_manifest("[sandbox]\nname = \"demo\"\n");
        let manifest = FileManifestLoader::load_ether_manifest(minimal.path()).expect("valid");
        let nested = manifest.ministack().nested();
        assert!(nested.nested_containers());
        assert_eq!(nested.rds_base_port(), 15432);
        assert_eq!(nested.elasticache_base_port(), 16379);
        assert_eq!(nested.opensearch_base_port(), 14571);
        assert!(!nested.opensearch_dataplane());
        assert!(!nested.opensearch_dashboards());
        assert_eq!(nested.lambda_executor().as_str(), "local");
        assert!(!nested.lambda_strict());
        assert!(!nested.elasticache_cluster_mode_real());
        assert!(!nested.ministack_rds_public_endpoint());
    }

    #[test]
    fn generated_template_parses_to_zero_file_default() {
        let file = write_manifest(crate::application::ETHER_MANIFEST_TEMPLATE);
        let manifest =
            FileManifestLoader::load_ether_manifest(file.path()).expect("valid template");
        assert_eq!(manifest, EtherManifest::zero_file_default());
    }

    #[test]
    fn missing_manifest_in_workspace_root_returns_zero_file_default() {
        let dir = tempfile::tempdir().expect("tempdir");
        let manifest = FileManifestLoader::load_from_workspace(dir.path()).expect("default");
        assert_eq!(manifest, EtherManifest::zero_file_default());
        assert!(!dir.path().join(".ether.toml").exists());

        let missing_path = dir.path().join(".ether.toml");
        let error =
            FileManifestLoader::load_ether_manifest(&missing_path).expect_err("missing file");
        assert!(matches!(error, EtherError::ManifestRead(_)));
    }

    #[test]
    fn loads_postgres_database_options_engines_and_rejects_invalid_values() {
        let file = write_manifest(
            "[sandbox]\nname = \"demo\"\n\n[services.postgres]\nenabled = true\n\
             engine = \"mysql\"\nengine_version = \"8.0\"\ninstance_class = \"db.t3.small\"\n\
             allocated_storage = 40\ndatabase = \"app\"\nuser = \"appuser\"\npassword = \"secret\"\n\
             instance_identifier = \"custom-db\"\ninit_sql = \"SELECT 1\"\nextensions = []\n",
        );
        let manifest = FileManifestLoader::load_ether_manifest(file.path()).expect("valid");
        let postgres = manifest.services().postgres().expect("postgres config");
        assert!(postgres.enabled());
        assert_eq!(postgres.engine().as_str(), "mysql");
        assert_eq!(postgres.engine_version(), "8.0");
        assert_eq!(postgres.instance_class(), "db.t3.small");
        assert_eq!(postgres.allocated_storage(), 40);
        assert_eq!(postgres.resolved_database(), "app");
        assert_eq!(postgres.resolved_user(), "appuser");
        assert_eq!(postgres.password(), Some("secret"));
        assert_eq!(postgres.resolved_password(), "secret");
        assert!(!postgres.local_dummy_credentials());
        assert_eq!(postgres.instance_identifier(), Some("custom-db"));
        assert_eq!(postgres.init_sql(), "SELECT 1");
        assert!(postgres.extensions().is_empty());

        let vector = write_manifest(
            "[sandbox]\nname = \"demo\"\n\n[services.postgres]\nenabled = true\nextensions = [\"vector\"]\n",
        );
        let manifest = FileManifestLoader::load_ether_manifest(vector.path()).expect("vector");
        let postgres = manifest.services().postgres().expect("postgres config");
        assert_eq!(postgres.extensions(), &["vector".to_string()]);

        let bad_storage = write_manifest(
            "[sandbox]\nname = \"demo\"\n\n[services.postgres]\nallocated_storage = 0\n",
        );
        let error = FileManifestLoader::load_ether_manifest(bad_storage.path())
            .expect_err("invalid storage");
        assert!(matches!(error, EtherError::InvalidManifest(_)));
        assert!(error
            .to_string()
            .contains("[services.postgres].allocated_storage"));

        let bad_engine = write_manifest(
            "[sandbox]\nname = \"demo\"\n\n[services.postgres]\nengine = \"bogus\"\n",
        );
        let error =
            FileManifestLoader::load_ether_manifest(bad_engine.path()).expect_err("invalid engine");
        assert!(matches!(error, EtherError::InvalidManifest(_)));
        assert!(error.to_string().contains("[services.postgres].engine"));
        assert!(error.to_string().contains("bogus"));

        let mysql_vector = write_manifest(
            "[sandbox]\nname = \"demo\"\n\n[services.postgres]\nengine = \"mysql\"\nextensions = [\"vector\"]\n",
        );
        let error = FileManifestLoader::load_ether_manifest(mysql_vector.path())
            .expect_err("vector on mysql");
        assert!(matches!(error, EtherError::InvalidManifest(_)));
        assert!(error.to_string().contains("[services.postgres].extensions"));

        let unknown =
            write_manifest("[sandbox]\nname = \"demo\"\n\n[services.postgres]\nbogus = true\n");
        let error =
            FileManifestLoader::load_ether_manifest(unknown.path()).expect_err("unknown field");
        assert!(matches!(error, EtherError::ManifestParse(_)));
    }

    #[test]
    fn loads_redis_valkey_and_memcached_options_and_rejects_invalid_values() {
        let file = write_manifest(
            "[sandbox]\nname = \"demo\"\n\n[services.redis]\nenabled = true\n\
             engine = \"valkey\"\nengine_version = \"8.0\"\nnode_type = \"cache.t3.small\"\n\
             port = 6380\ninstance_identifier = \"custom-redis\"\n\
             auth_token = \"token-123\"\ntransit_encryption_enabled = true\n\
             cluster_mode = true\nnum_node_groups = 3\nreplicas_per_node_group = 1\n\
             \n[services.memcached]\nport = 11212\nengine_version = \"1.6.18\"\n\
             node_type = \"cache.t3.micro\"\nnum_cache_nodes = 3\n\
             instance_identifier = \"custom-memcached\"\n",
        );
        let manifest = FileManifestLoader::load_ether_manifest(file.path()).expect("valid");
        let redis = manifest.services().redis().expect("redis config");
        assert_eq!(redis.engine(), crate::domain::CacheEngine::Valkey);
        assert_eq!(redis.engine_version(), "8.0");
        assert_eq!(redis.node_type(), "cache.t3.small");
        assert_eq!(redis.port(), Some(6380));
        assert_eq!(redis.engine_port(), 6380);
        assert_eq!(redis.instance_identifier(), Some("custom-redis"));
        assert_eq!(redis.auth_token(), Some("token-123"));
        assert!(redis.transit_encryption_enabled());
        assert!(redis.cluster_mode());
        assert_eq!(redis.num_node_groups(), 3);
        assert_eq!(redis.replicas_per_node_group(), 1);
        assert!(!redis.local_dummy_credentials());

        let memcached = manifest.services().memcached().expect("memcached config");
        assert!(memcached.enabled());
        assert_eq!(memcached.port(), Some(11212));
        assert_eq!(memcached.engine_port(), 11212);
        assert_eq!(memcached.engine_version(), "1.6.18");
        assert_eq!(memcached.node_type(), "cache.t3.micro");
        assert_eq!(memcached.num_cache_nodes(), 3);
        assert_eq!(memcached.instance_identifier(), Some("custom-memcached"));

        let omitted = write_manifest("[sandbox]\nname = \"demo\"\n");
        let manifest = FileManifestLoader::load_ether_manifest(omitted.path()).expect("omitted");
        assert!(manifest.services().redis().is_none());
        assert!(manifest.services().memcached().is_none());

        for (body, field) in [
            (
                "[services.redis]\nenabled = true\nengine = \"bogus\"\n",
                "[services.redis].engine",
            ),
            ("[services.redis]\nport = 0\n", "[services.redis].port"),
            (
                "[services.redis]\ncluster_mode = true\nnum_node_groups = 2\n",
                "[services.redis].num_node_groups",
            ),
            (
                "[services.redis]\nauth_token = \"token\"\ntransit_encryption_enabled = false\n",
                "transit_encryption_enabled",
            ),
            (
                "[services.memcached]\nnum_cache_nodes = 0\n",
                "[services.memcached].num_cache_nodes",
            ),
        ] {
            let manifest_text = format!("[sandbox]\nname = \"demo\"\n\n{body}");
            let file = write_manifest(&manifest_text);
            let error =
                FileManifestLoader::load_ether_manifest(file.path()).expect_err("invalid config");
            assert!(matches!(error, EtherError::InvalidManifest(_)), "{error}");
            assert!(error.to_string().contains(field), "{error}");
        }

        for unknown in [
            "[sandbox]\nname = \"demo\"\n\n[services.redis]\nbogus = true\n",
            "[sandbox]\nname = \"demo\"\n\n[services.memcached]\nauth_token = \"x\"\n",
        ] {
            let file = write_manifest(unknown);
            let error =
                FileManifestLoader::load_ether_manifest(file.path()).expect_err("unknown key");
            assert!(matches!(error, EtherError::ManifestParse(_)), "{error}");
        }
    }

    #[test]
    fn loads_messaging_resource_sections_and_resolves_value_env() {
        let env_name = "ETHER_TEST_MANIFEST_SECRET_19";
        std::env::set_var(env_name, "env-secret-value");
        let manifest_text = r#"
[sandbox]
name = "demo"

[[secrets]]
name = "app/from-env"
value_env = "ETHER_TEST_MANIFEST_SECRET_19"

[[secrets]]
name = "app/dummy"
description = "local dummy"
value = "ether-local"

[[secrets]]
name = "app/custom"
value = "literal-secret-value"

[[queues]]
name = "b-queue"
dead_letter_queue = "z-dlq"
max_receive_count = 3

[[queues]]
name = "z-dlq"

[[queues]]
name = "fifo.fifo"
fifo = true
content_based_deduplication = true

[[topics]]
name = "smoke-topic"

[[subscriptions]]
topic = "smoke-topic"
queue = "b-queue"
raw_message_delivery = true

[[event_buses]]
name = "smoke-bus"

[[event_rules]]
bus = "smoke-bus"
name = "smoke-rule"
event_pattern = '{"source":["test"]}'
description = "rule description"

[[event_targets]]
bus = "smoke-bus"
rule = "smoke-rule"
id = "smoke-target"
queue = "b-queue"
input = '{"constant":true}'
"#;
        let file = write_manifest(manifest_text);
        let manifest = FileManifestLoader::load_ether_manifest(file.path()).expect("valid");
        let resources = manifest.resources();
        assert_eq!(
            resources
                .secrets()
                .iter()
                .map(|secret| secret.name())
                .collect::<Vec<_>>(),
            vec!["app/custom", "app/dummy", "app/from-env"]
        );
        assert_eq!(resources.secrets()[0].value(), "literal-secret-value");
        assert!(!resources.secrets()[0].local_dummy_credentials());
        assert!(resources.secrets()[1].local_dummy_credentials());
        assert_eq!(resources.secrets()[1].description(), Some("local dummy"));
        assert_eq!(resources.secrets()[2].value(), "env-secret-value");
        assert!(!resources.secrets()[2].local_dummy_credentials());
        assert_eq!(
            resources
                .queues()
                .iter()
                .map(|queue| queue.name())
                .collect::<Vec<_>>(),
            vec!["fifo.fifo", "z-dlq", "b-queue"]
        );
        let b_queue = &resources.queues()[2];
        assert_eq!(b_queue.dead_letter_queue(), Some("z-dlq"));
        assert_eq!(b_queue.max_receive_count(), Some(3));
        assert_eq!(b_queue.visibility_timeout_seconds(), 30);
        assert!(resources.queues()[0].fifo());
        assert!(resources.queues()[0].content_based_deduplication());
        assert_eq!(resources.topics()[0].name(), "smoke-topic");
        assert_eq!(resources.subscriptions()[0].topic(), "smoke-topic");
        assert_eq!(resources.subscriptions()[0].queue(), "b-queue");
        assert!(resources.subscriptions()[0].raw_message_delivery());
        assert_eq!(resources.event_buses()[0].name(), "smoke-bus");
        assert_eq!(resources.event_rules()[0].state(), EventRuleState::Enabled);
        assert_eq!(
            resources.event_rules()[0].description(),
            Some("rule description")
        );
        assert_eq!(resources.event_targets()[0].id(), "smoke-target");
        assert_eq!(
            resources.event_targets()[0].input(),
            Some("{\"constant\":true}")
        );

        std::env::remove_var(env_name);
        let missing = write_manifest(
            "[sandbox]\nname = \"demo\"\n\n[[secrets]]\nname = \"app/missing\"\nvalue_env = \"ETHER_TEST_MANIFEST_SECRET_19\"\n",
        );
        let error =
            FileManifestLoader::load_ether_manifest(missing.path()).expect_err("missing env var");
        assert!(matches!(error, EtherError::InvalidManifest(_)), "{error}");
        let message = error.to_string();
        assert!(message.contains("value_env"), "{message}");
        assert!(message.contains(env_name), "{message}");
        assert!(message.contains("app/missing"), "{message}");

        std::env::set_var(env_name, "");
        let empty = write_manifest(
            "[sandbox]\nname = \"demo\"\n\n[[secrets]]\nname = \"app/empty\"\nvalue_env = \"ETHER_TEST_MANIFEST_SECRET_19\"\n",
        );
        let error =
            FileManifestLoader::load_ether_manifest(empty.path()).expect_err("empty env var");
        assert!(error.to_string().contains("value_env"), "{error}");
        std::env::remove_var(env_name);

        let both = "[sandbox]\nname = \"demo\"\n\n[[secrets]]\nname = \"app/both\"\nvalue = \"sentinel-secret-value\"\nvalue_env = \"PATH\"\n";
        let file = write_manifest(both);
        let error = FileManifestLoader::load_ether_manifest(file.path()).expect_err("both values");
        assert!(matches!(error, EtherError::InvalidManifest(_)), "{error}");
        let message = error.to_string();
        assert!(message.contains("value"), "{message}");
        assert!(message.contains("value_env"), "{message}");
        assert!(!message.contains("sentinel-secret-value"), "{message}");

        let neither =
            write_manifest("[sandbox]\nname = \"demo\"\n\n[[secrets]]\nname = \"app/neither\"\n");
        let error =
            FileManifestLoader::load_ether_manifest(neither.path()).expect_err("neither value");
        assert!(error.to_string().contains("value"), "{error}");
        assert!(error.to_string().contains("value_env"), "{error}");

        let invalid_var = write_manifest(
            "[sandbox]\nname = \"demo\"\n\n[[secrets]]\nname = \"app/bad\"\nvalue_env = \"9BAD-NAME\"\n",
        );
        let error =
            FileManifestLoader::load_ether_manifest(invalid_var.path()).expect_err("bad env var");
        assert!(error.to_string().contains("value_env"), "{error}");

        let duplicate = write_manifest(
            "[sandbox]\nname = \"demo\"\n\n[[secrets]]\nname = \"app/dup\"\nvalue = \"a\"\n\n[[secrets]]\nname = \"app/dup\"\nvalue = \"b\"\n",
        );
        let error =
            FileManifestLoader::load_ether_manifest(duplicate.path()).expect_err("duplicate");
        assert!(error.to_string().contains("secrets"), "{error}");
        assert!(!error.to_string().contains("\"a\""), "{error}");

        let unknown = write_manifest(
            "[sandbox]\nname = \"demo\"\n\n[[queues]]\nname = \"q\"\nbogus = true\n",
        );
        let error =
            FileManifestLoader::load_ether_manifest(unknown.path()).expect_err("unknown key");
        assert!(matches!(error, EtherError::ManifestParse(_)), "{error}");

        let bad_ref = write_manifest(
            "[sandbox]\nname = \"demo\"\n\n[[queues]]\nname = \"q\"\ndead_letter_queue = \"missing-dlq\"\n",
        );
        let error =
            FileManifestLoader::load_ether_manifest(bad_ref.path()).expect_err("bad reference");
        assert!(matches!(error, EtherError::InvalidManifest(_)), "{error}");
        assert!(error.to_string().contains("dead_letter_queue"), "{error}");

        let no_resources = write_manifest("[sandbox]\nname = \"demo\"\n");
        let manifest =
            FileManifestLoader::load_ether_manifest(no_resources.path()).expect("default");
        assert!(manifest.resources().is_empty());

        let template = write_manifest(crate::application::ETHER_MANIFEST_TEMPLATE);
        let manifest = FileManifestLoader::load_ether_manifest(template.path()).expect("template");
        assert_eq!(manifest, EtherManifest::zero_file_default());
        assert!(manifest.resources().is_empty());
    }

    #[test]
    fn loads_ecs_service_section_with_task_definitions_containers_and_secrets() {
        let valid = write_manifest(
            r#"
[sandbox]
name = "ecs-demo"

[[secrets]]
name = "app/known"
value = "secret-value"

[services.ecs]
cluster_name = "demo-cluster"
subnets = ["subnet-a"]
security_groups = ["sg-a"]

[[services.ecs.task_definitions]]
family = "worker"
launch = "run"
network_mode = "awsvpc"
cpu = 256
memory = 512

[[services.ecs.task_definitions.containers]]
name = "worker"
image = "redis:7-alpine"
command = ["redis-server", "--save", ""]
ports = [18081, 6379]
env = { ZED = "z", APP = "a" }
secrets = { KNOWN = "app/known" }
essential = false
health_check = { command = ["CMD-SHELL", "true"], interval_seconds = 10, timeout_seconds = 2, retries = 4, start_period_seconds = 1 }

[[services.ecs.task_definitions]]
family = "web"
launch = "service"
desired_count = 2
network_mode = "bridge"

[[services.ecs.task_definitions.containers]]
name = "web"
image = "redis:7-alpine"
ports = [18080]
"#,
        );
        let manifest = FileManifestLoader::load_ether_manifest(valid.path()).expect("valid ecs");
        let ecs = manifest.services().ecs().expect("ecs");
        assert!(ecs.enabled());
        assert_eq!(ecs.cluster_name(), Some("demo-cluster"));
        assert_eq!(ecs.subnets(), ["subnet-a"]);
        assert_eq!(ecs.security_groups(), ["sg-a"]);
        assert_eq!(
            ecs.task_definitions()
                .iter()
                .map(|item| item.family())
                .collect::<Vec<_>>(),
            vec!["web", "worker"]
        );
        let web = &ecs.task_definitions()[0];
        assert_eq!(web.launch(), crate::domain::EcsLaunchMode::Service);
        assert_eq!(web.desired_count(), 2);
        assert_eq!(web.network_mode(), crate::domain::EcsNetworkMode::Bridge);
        assert_eq!(web.containers()[0].ports(), &[18080]);
        let worker = &ecs.task_definitions()[1];
        assert_eq!(worker.launch(), crate::domain::EcsLaunchMode::RunTask);
        assert_eq!(worker.network_mode(), crate::domain::EcsNetworkMode::Awsvpc);
        assert_eq!(worker.cpu(), Some(256));
        assert_eq!(worker.memory(), Some(512));
        let container = &worker.containers()[0];
        assert_eq!(container.command(), ["redis-server", "--save", ""]);
        assert_eq!(container.ports(), &[6379, 18081]);
        assert!(!container.essential());
        assert_eq!(container.env().get("APP").map(String::as_str), Some("a"));
        assert_eq!(
            container.secrets().get("KNOWN").map(String::as_str),
            Some("app/known")
        );
        let health = container.health_check().expect("health");
        assert_eq!(health.interval_seconds(), 10);
        assert_eq!(health.timeout_seconds(), 2);
        assert_eq!(health.retries(), 4);
        assert_eq!(health.start_period_seconds(), 1);
        let sandbox = crate::domain::SandboxId::new("ecs-demo").expect("id");
        assert_eq!(ecs.resolved_subnets(&sandbox), ["subnet-a"]);
        assert_eq!(ecs.resolved_security_groups(&sandbox), ["sg-a"]);

        let defaults = write_manifest(
            "[sandbox]\nname = \"demo\"\n\n[services.ecs]\n\n[[services.ecs.task_definitions]]\nfamily = \"web\"\n\n[[services.ecs.task_definitions.containers]]\nname = \"web\"\nimage = \"redis:7-alpine\"\n",
        );
        let manifest = FileManifestLoader::load_ether_manifest(defaults.path()).expect("defaults");
        let ecs = manifest.services().ecs().expect("ecs");
        assert_eq!(ecs.cluster_name(), None);
        assert!(ecs.subnets().is_empty());
        assert!(ecs.security_groups().is_empty());
        assert_eq!(ecs.resolved_subnets(&sandbox), ["subnet-ether-ecs-demo"]);
        assert_eq!(
            ecs.resolved_security_groups(&sandbox),
            ["sg-ether-ecs-demo"]
        );

        let missing_secret = write_manifest(
            r#"
[sandbox]
name = "demo"
[[secrets]]
name = "app/known"
value = "super-secret-value"
[services.ecs]
[[services.ecs.task_definitions]]
family = "bad-secret"
[[services.ecs.task_definitions.containers]]
name = "c"
image = "redis:7-alpine"
secrets = { MISSING = "app/missing" }
"#,
        );
        let error = FileManifestLoader::load_ether_manifest(missing_secret.path())
            .expect_err("missing secret");
        assert!(matches!(error, EtherError::InvalidManifest(_)), "{error:?}");
        let message = error.to_string();
        assert!(
            message.contains("[services.ecs].task_definitions.bad-secret.containers.c.secrets"),
            "{message}"
        );
        assert!(message.contains("app/missing"), "{message}");
        assert!(!message.contains("super-secret-value"), "{message}");

        for (toml, token) in [
            (
                "[sandbox]\nname=\"d\"\n[services.ecs]\n[[services.ecs.task_definitions]]\nfamily=\"bad\"\nlaunch=\"daemon\"\n[[services.ecs.task_definitions.containers]]\nname=\"c\"\nimage=\"img\"\n",
                "launch",
            ),
            (
                "[sandbox]\nname=\"d\"\n[services.ecs]\n[[services.ecs.task_definitions]]\nfamily=\"bad\"\ndesired_count=0\n[[services.ecs.task_definitions.containers]]\nname=\"c\"\nimage=\"img\"\n",
                "desired_count",
            ),
            (
                "[sandbox]\nname=\"d\"\n[services.ecs]\n[[services.ecs.task_definitions]]\nfamily=\"bad\"\nnetwork_mode=\"host\"\n[[services.ecs.task_definitions.containers]]\nname=\"c\"\nimage=\"img\"\n",
                "network_mode",
            ),
            (
                "[sandbox]\nname=\"d\"\n[services.ecs]\n[[services.ecs.task_definitions]]\nfamily=\"bad\"\n[[services.ecs.task_definitions.containers]]\nname=\"c\"\nimage=\"img\"\nports=[18080, 18080]\n",
                "ports",
            ),
            (
                "[sandbox]\nname=\"d\"\n[services.ecs]\n[[services.ecs.task_definitions]]\nfamily=\"bad\"\n[[services.ecs.task_definitions.containers]]\nname=\"c\"\nimage=\"img\"\nhealth_check={ command=[\"NONE\"] }\n",
                "health_check",
            ),
            (
                "[sandbox]\nname=\"d\"\n[services.ecs]\n[[services.ecs.task_definitions]]\nfamily=\"bad\"\n[[services.ecs.task_definitions.containers]]\nname=\"c\"\nimage=\"img\"\nenv={ \"BAD-KEY\"=\"v\" }\n",
                "env",
            ),
            (
                "[sandbox]\nname=\"d\"\n[services.ecs]\n[[services.ecs.task_definitions]]\nfamily=\"dup\"\n[[services.ecs.task_definitions.containers]]\nname=\"c\"\nimage=\"img\"\n[[services.ecs.task_definitions]]\nfamily=\"dup\"\n[[services.ecs.task_definitions.containers]]\nname=\"c\"\nimage=\"img\"\n",
                "dup",
            ),
        ] {
            let path = write_manifest(toml);
            let error = FileManifestLoader::load_ether_manifest(path.path()).expect_err("invalid");
            assert!(error.to_string().contains(token), "{error}");
        }
        for toml in [
            "[sandbox]\nname=\"d\"\n[services.ecs]\nbogus=true\n",
            "[sandbox]\nname=\"d\"\n[services.ecs]\n[[services.ecs.task_definitions]]\nfamily=\"f\"\nbogus=true\n",
            "[sandbox]\nname=\"d\"\n[services.ecs]\n[[services.ecs.task_definitions]]\nfamily=\"f\"\n[[services.ecs.task_definitions.containers]]\nname=\"c\"\nimage=\"img\"\nbogus=true\n",
            "[sandbox]\nname=\"d\"\n[services.ecs]\n[[services.ecs.task_definitions]]\nfamily=\"f\"\n[[services.ecs.task_definitions.containers]]\nname=\"c\"\nimage=\"img\"\nhealth_check={ command=[\"CMD\",\"true\"], bogus=true }\n",
        ] {
            let path = write_manifest(toml);
            let error = FileManifestLoader::load_ether_manifest(path.path()).expect_err("unknown");
            assert!(
                matches!(error, EtherError::ManifestParse(_) | EtherError::InvalidManifest(_)),
                "{error:?}"
            );
            assert!(error.to_string().contains("bogus"), "{error}");
        }

        let no_ecs = write_manifest("[sandbox]\nname = \"demo\"\n");
        let manifest = FileManifestLoader::load_ether_manifest(no_ecs.path()).expect("no ecs");
        assert!(manifest.services().ecs().is_none());
        assert!(EtherManifest::zero_file_default()
            .services()
            .ecs()
            .is_none());
        let template = write_manifest(crate::application::ETHER_MANIFEST_TEMPLATE);
        let manifest = FileManifestLoader::load_ether_manifest(template.path()).expect("template");
        assert_eq!(manifest, EtherManifest::zero_file_default());
        assert!(manifest.services().ecs().is_none());
    }

    #[test]
    fn loads_opensearch_api_gateway_and_lambda_sections_and_zip_path() {
        let dir = tempfile::tempdir().expect("temp dir");
        let zip_bytes = b"PK\x03\x04zip-payload";
        fs::write(dir.path().join("function.zip"), zip_bytes).expect("write zip");
        let manifest_path = dir.path().join(".ether.toml");
        fs::write(
            &manifest_path,
            r#"
[sandbox]
name = "svcmesh"
startup_timeout_ms = 30000

[cloud.ministack]
port = 4566
services = ["s3"]
opensearch_base_port = 14771
opensearch_dashboards_base_port = 15801

[services.opensearch]
enabled = true
domain_name = "ether-svcmesh-search"
engine_version = "OpenSearch_2.15"
instance_type = "t3.small.search"
instance_count = 2
dashboards = true

[services.lambda]
strict = true

[[services.lambda.functions]]
name = "zeta"
runtime = "nodejs20.x"
handler = "index.handler"
inline_code = "exports.handler = async () => 'z'"
warm = true

[[services.lambda.functions]]
name = "echo"
runtime = "python3.12"
handler = "index.handler"
zip_path = "function.zip"
memory_mb = 256
timeout_seconds = 10
env = { ETHER_SMOKE = "ok" }

[services.api_gateway]
enabled = true
name = "ether-svcmesh-api"
stage_name = "dev"

[[services.api_gateway.routes]]
route_key = "GET /zeta"
lambda = "zeta"

[[services.api_gateway.routes]]
route_key = "POST /echo"
lambda = "echo"

[[services.api_gateway.routes]]
route_key = "GET /proxy"
uri = "https://example.invalid/proxy"
integration_method = "GET"
"#,
        )
        .expect("write manifest");

        let manifest =
            FileManifestLoader::load_ether_manifest(&manifest_path).expect("valid manifest");
        let opensearch = manifest.services().opensearch().expect("opensearch");
        assert!(opensearch.enabled());
        assert!(opensearch.dashboards());
        assert_eq!(opensearch.instance_count(), 2);
        assert_eq!(
            manifest
                .ministack()
                .nested()
                .opensearch_dashboards_base_port(),
            15801
        );
        let lambda = manifest.services().lambda().expect("lambda");
        assert!(lambda.enabled());
        assert!(lambda.strict());
        assert_eq!(
            lambda
                .functions()
                .iter()
                .map(|function| function.name())
                .collect::<Vec<_>>(),
            vec!["echo", "zeta"]
        );
        let echo = &lambda.functions()[0];
        assert_eq!(echo.zip_bytes(), Some(zip_bytes.as_slice()));
        assert_eq!(echo.memory_mb(), 256);
        assert_eq!(echo.timeout_seconds(), 10);
        assert_eq!(
            echo.env().get("ETHER_SMOKE").map(String::as_str),
            Some("ok")
        );
        let api_gateway = manifest.services().api_gateway().expect("api gateway");
        assert!(api_gateway.enabled());
        assert_eq!(api_gateway.stage_name(), "dev");
        assert_eq!(
            api_gateway
                .routes()
                .iter()
                .map(|route| route.route_key())
                .collect::<Vec<_>>(),
            vec!["GET /proxy", "GET /zeta", "POST /echo"]
        );
        assert_eq!(api_gateway.routes()[0].integration_type(), "HTTP_PROXY");
        assert_eq!(api_gateway.routes()[2].integration_type(), "AWS_PROXY");

        for (toml, expected) in [
            (
                "[sandbox]\nname=\"d\"\n[services.lambda]\n[[services.lambda.functions]]\nname=\"echo\"\nruntime=\"python3.12\"\nhandler=\"index.handler\"\ninline_code=\"code\"\n[services.api_gateway]\n[[services.api_gateway.routes]]\nroute_key=\"GET /hello\"\nlambda=\"missing\"\n",
                "undeclared",
            ),
            (
                "[sandbox]\nname=\"d\"\n[services.opensearch]\nbogus = true\n",
                "bogus",
            ),
            (
                "[sandbox]\nname=\"d\"\n[cloud.ministack]\nopensearch_dashboards_base_port = 70000\n",
                "port",
            ),
            (
                "[sandbox]\nname=\"d\"\n[services.opensearch]\ninstance_count = 0\n",
                "instance_count",
            ),
            (
                "[sandbox]\nname=\"d\"\n[services.lambda]\n[[services.lambda.functions]]\nname=\"echo\"\nzip_path=\"missing.zip\"\n",
                "missing.zip",
            ),
        ] {
            let path = dir.path().join("invalid.toml");
            fs::write(&path, toml).expect("write invalid");
            let error = FileManifestLoader::load_ether_manifest(&path).expect_err("invalid");
            assert!(
                matches!(
                    error,
                    EtherError::InvalidManifest(_)
                        | EtherError::ManifestParse(_)
                        | EtherError::ManifestRead(_)
                ),
                "{error:?}"
            );
            assert!(error.to_string().contains(expected), "{error}");
        }

        fs::write(dir.path().join("empty.zip"), b"").expect("write empty zip");
        let empty_path = dir.path().join("empty.toml");
        fs::write(
            &empty_path,
            "[sandbox]\nname=\"d\"\n[services.lambda]\n[[services.lambda.functions]]\nname=\"echo\"\nzip_path=\"empty.zip\"\n",
        )
        .expect("write empty zip manifest");
        let error = FileManifestLoader::load_ether_manifest(&empty_path).expect_err("empty zip");
        assert!(matches!(error, EtherError::InvalidManifest(_)), "{error:?}");
    }
}
