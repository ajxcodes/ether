use ether_core::{
    api_gateway_environment_pairs, ecs_environment_pairs, lambda_environment_pairs,
    ministack_container_name, opensearch_environment_pairs, resource_environment_pairs,
    sandbox_network_name, ApiGatewayRecord, DatabaseEnvBindings, EcsRecord, EtherCliError,
    EtherCliResponse, EtherManifest, InitOutcome, LambdaRecord, MemcachedEnvBindings,
    OpensearchDomainRecord, OpensearchStatusReport, PruneReport, RedisEnvBindings, ResourcesRecord,
    RuntimeHealthReport, SandboxEnvBindings, SandboxRecord, SandboxStatusReport,
};
use serde::ser::SerializeMap;
use serde::{Serialize, Serializer};

#[derive(Debug)]
pub struct EnvData {
    pub aws_endpoint_url: String,
    pub aws_default_region: String,
    pub aws_region: String,
    pub aws_access_key_id: String,
    pub aws_secret_access_key: String,
    pub ether_sandbox_id: String,
    pub database_url: Option<String>,
    pub pg_host: Option<String>,
    pub pg_port: Option<String>,
    pub pg_user: Option<String>,
    pub pg_password: Option<String>,
    pub pg_database: Option<String>,
    pub mysql_host: Option<String>,
    pub mysql_tcp_port: Option<String>,
    pub mysql_user: Option<String>,
    pub mysql_password: Option<String>,
    pub mysql_database: Option<String>,
    pub redis_url: Option<String>,
    pub redis_host: Option<String>,
    pub redis_port: Option<String>,
    pub redis_password: Option<String>,
    pub redis_tls: Option<String>,
    pub memcached_servers: Option<String>,
    pub memcached_host: Option<String>,
    pub memcached_port: Option<String>,
    pub opensearch_pairs: Vec<(String, String)>,
    pub api_gateway_pairs: Vec<(String, String)>,
    pub lambda_pairs: Vec<(String, String)>,
    pub resource_pairs: Vec<(String, String)>,
    pub ecs_pairs: Vec<(String, String)>,
}

impl Serialize for EnvData {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let optional_count = [
            self.database_url.is_some(),
            self.pg_host.is_some(),
            self.pg_port.is_some(),
            self.pg_user.is_some(),
            self.pg_password.is_some(),
            self.pg_database.is_some(),
            self.mysql_host.is_some(),
            self.mysql_tcp_port.is_some(),
            self.mysql_user.is_some(),
            self.mysql_password.is_some(),
            self.mysql_database.is_some(),
            self.redis_url.is_some(),
            self.redis_host.is_some(),
            self.redis_port.is_some(),
            self.redis_password.is_some(),
            self.redis_tls.is_some(),
            self.memcached_servers.is_some(),
            self.memcached_host.is_some(),
            self.memcached_port.is_some(),
        ]
        .into_iter()
        .filter(|present| *present)
        .count();
        let mut map = serializer.serialize_map(Some(
            6 + optional_count
                + self.opensearch_pairs.len()
                + self.api_gateway_pairs.len()
                + self.lambda_pairs.len()
                + self.resource_pairs.len()
                + self.ecs_pairs.len(),
        ))?;
        map.serialize_entry("AWS_ENDPOINT_URL", &self.aws_endpoint_url)?;
        map.serialize_entry("AWS_DEFAULT_REGION", &self.aws_default_region)?;
        map.serialize_entry("AWS_REGION", &self.aws_region)?;
        map.serialize_entry("AWS_ACCESS_KEY_ID", &self.aws_access_key_id)?;
        map.serialize_entry("AWS_SECRET_ACCESS_KEY", &self.aws_secret_access_key)?;
        map.serialize_entry("ETHER_SANDBOX_ID", &self.ether_sandbox_id)?;
        let mut push_optional = |key: &str, value: &Option<String>| -> Result<(), S::Error> {
            if let Some(value) = value {
                map.serialize_entry(key, value)?;
            }
            Ok(())
        };
        push_optional("DATABASE_URL", &self.database_url)?;
        push_optional("PGHOST", &self.pg_host)?;
        push_optional("PGPORT", &self.pg_port)?;
        push_optional("PGUSER", &self.pg_user)?;
        push_optional("PGPASSWORD", &self.pg_password)?;
        push_optional("PGDATABASE", &self.pg_database)?;
        push_optional("MYSQL_HOST", &self.mysql_host)?;
        push_optional("MYSQL_TCP_PORT", &self.mysql_tcp_port)?;
        push_optional("MYSQL_USER", &self.mysql_user)?;
        push_optional("MYSQL_PASSWORD", &self.mysql_password)?;
        push_optional("MYSQL_DATABASE", &self.mysql_database)?;
        push_optional("REDIS_URL", &self.redis_url)?;
        push_optional("REDIS_HOST", &self.redis_host)?;
        push_optional("REDIS_PORT", &self.redis_port)?;
        push_optional("REDIS_PASSWORD", &self.redis_password)?;
        push_optional("REDIS_TLS", &self.redis_tls)?;
        push_optional("MEMCACHED_SERVERS", &self.memcached_servers)?;
        push_optional("MEMCACHED_HOST", &self.memcached_host)?;
        push_optional("MEMCACHED_PORT", &self.memcached_port)?;
        for (key, value) in &self.opensearch_pairs {
            map.serialize_entry(key, value)?;
        }
        for (key, value) in &self.api_gateway_pairs {
            map.serialize_entry(key, value)?;
        }
        for (key, value) in &self.lambda_pairs {
            map.serialize_entry(key, value)?;
        }
        for (key, value) in &self.resource_pairs {
            map.serialize_entry(key, value)?;
        }
        for (key, value) in &self.ecs_pairs {
            map.serialize_entry(key, value)?;
        }
        map.end()
    }
}

impl EnvData {
    #[allow(clippy::too_many_arguments)]
    pub fn from_bindings(
        bindings: &SandboxEnvBindings,
        database: Option<&DatabaseEnvBindings>,
        redis: Option<&RedisEnvBindings>,
        memcached: Option<&MemcachedEnvBindings>,
        resources: &ResourcesRecord,
        ecs: &EcsRecord,
        opensearch: Option<&OpensearchDomainRecord>,
        api_gateway: Option<&ApiGatewayRecord>,
        lambda: &LambdaRecord,
    ) -> Self {
        let mut data = Self {
            aws_endpoint_url: bindings.aws_endpoint_url.clone(),
            aws_default_region: bindings.aws_default_region.clone(),
            aws_region: bindings.aws_region.clone(),
            aws_access_key_id: bindings.aws_access_key_id.clone(),
            aws_secret_access_key: bindings.aws_secret_access_key.clone(),
            ether_sandbox_id: bindings.ether_sandbox_id.clone(),
            database_url: None,
            pg_host: None,
            pg_port: None,
            pg_user: None,
            pg_password: None,
            pg_database: None,
            mysql_host: None,
            mysql_tcp_port: None,
            mysql_user: None,
            mysql_password: None,
            mysql_database: None,
            redis_url: None,
            redis_host: None,
            redis_port: None,
            redis_password: None,
            redis_tls: None,
            memcached_servers: None,
            memcached_host: None,
            memcached_port: None,
            opensearch_pairs: opensearch
                .map(opensearch_environment_pairs)
                .unwrap_or_default(),
            api_gateway_pairs: api_gateway
                .map(api_gateway_environment_pairs)
                .unwrap_or_default(),
            lambda_pairs: lambda_environment_pairs(lambda),
            resource_pairs: resource_environment_pairs(resources),
            ecs_pairs: ecs_environment_pairs(ecs),
        };
        if let Some(database) = database {
            for (key, value) in database.env_pairs() {
                match key {
                    "DATABASE_URL" => data.database_url = Some(value),
                    "PGHOST" => data.pg_host = Some(value),
                    "PGPORT" => data.pg_port = Some(value),
                    "PGUSER" => data.pg_user = Some(value),
                    "PGPASSWORD" => data.pg_password = Some(value),
                    "PGDATABASE" => data.pg_database = Some(value),
                    "MYSQL_HOST" => data.mysql_host = Some(value),
                    "MYSQL_TCP_PORT" => data.mysql_tcp_port = Some(value),
                    "MYSQL_USER" => data.mysql_user = Some(value),
                    "MYSQL_PASSWORD" => data.mysql_password = Some(value),
                    "MYSQL_DATABASE" => data.mysql_database = Some(value),
                    _ => {}
                }
            }
        }
        if let Some(redis) = redis {
            for (key, value) in redis.env_pairs() {
                match key {
                    "REDIS_URL" => data.redis_url = Some(value),
                    "REDIS_HOST" => data.redis_host = Some(value),
                    "REDIS_PORT" => data.redis_port = Some(value),
                    "REDIS_PASSWORD" => data.redis_password = Some(value),
                    "REDIS_TLS" => data.redis_tls = Some(value),
                    _ => {}
                }
            }
        }
        if let Some(memcached) = memcached {
            for (key, value) in memcached.env_pairs() {
                match key {
                    "MEMCACHED_SERVERS" => data.memcached_servers = Some(value),
                    "MEMCACHED_HOST" => data.memcached_host = Some(value),
                    "MEMCACHED_PORT" => data.memcached_port = Some(value),
                    _ => {}
                }
            }
        }
        data
    }
}

#[derive(Debug, Serialize)]
pub struct PostgresServiceData {
    pub engine: String,
    pub engine_version: String,
    pub instance_class: String,
    pub allocated_storage: u16,
    pub instance_identifier: String,
    pub host: String,
    pub port: u16,
    pub database: String,
    pub user: String,
    pub password: String,
    pub local_dummy_credentials: bool,
    pub status: String,
    pub available: bool,
    pub extensions: Vec<String>,
    pub init_sql_applied: bool,
}

#[derive(Debug, Serialize)]
pub struct RedisServiceData {
    pub engine: String,
    pub engine_version: String,
    pub node_type: String,
    pub instance_identifier: String,
    pub host: String,
    pub port: u16,
    pub cluster_mode: bool,
    pub cluster_endpoints: Vec<String>,
    pub num_node_groups: u16,
    pub replicas_per_node_group: u16,
    pub auth_token_enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auth_token: Option<String>,
    pub local_dummy_credentials: bool,
    pub transit_encryption_enabled: bool,
    pub status: String,
    pub available: bool,
}

#[derive(Debug, Serialize)]
pub struct MemcachedServiceData {
    pub engine: String,
    pub engine_version: String,
    pub node_type: String,
    pub instance_identifier: String,
    pub host: String,
    pub port: u16,
    pub num_cache_nodes: u16,
    pub endpoints: Vec<String>,
    pub status: String,
    pub available: bool,
}

#[derive(Debug, Serialize)]
pub struct OpensearchServiceData {
    pub domain_name: String,
    pub engine_version: String,
    pub instance_type: String,
    pub instance_count: u16,
    pub endpoint_url: String,
    pub dashboards_url: Option<String>,
    pub endpoint: Option<String>,
    pub dashboard_endpoint: Option<String>,
    pub arn: Option<String>,
    pub status: String,
    pub available: bool,
}

impl OpensearchServiceData {
    fn from_record(record: &OpensearchDomainRecord) -> Self {
        Self {
            domain_name: record.domain_name.clone(),
            engine_version: record.engine_version.clone(),
            instance_type: record.instance_type.clone(),
            instance_count: record.instance_count,
            endpoint_url: record.endpoint_url.clone(),
            dashboards_url: record.dashboards_url.clone(),
            endpoint: record.endpoint.clone(),
            dashboard_endpoint: record.dashboard_endpoint.clone(),
            arn: record.arn.clone(),
            status: record.status.clone(),
            available: record.is_available(),
        }
    }

    fn from_status(report: &OpensearchStatusReport) -> Self {
        Self {
            domain_name: report.domain_name.clone(),
            engine_version: report.engine_version.clone(),
            instance_type: report.instance_type.clone(),
            instance_count: report.instance_count,
            endpoint_url: report.endpoint_url.clone(),
            dashboards_url: report.dashboards_url.clone(),
            endpoint: report.endpoint.clone(),
            dashboard_endpoint: report.dashboard_endpoint.clone(),
            arn: report.arn.clone(),
            status: report.status.clone(),
            available: report.available,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct ApiGatewayRouteData {
    pub route_key: String,
    pub path: String,
    pub url: String,
    pub lambda: Option<String>,
    pub uri: Option<String>,
    pub integration_id: String,
    pub route_id: String,
    pub status: String,
}

#[derive(Debug, Serialize)]
pub struct ApiGatewayServiceData {
    pub api_id: String,
    pub name: String,
    pub stage_name: String,
    pub base_url: String,
    pub api_endpoint: Option<String>,
    pub routes: Vec<ApiGatewayRouteData>,
    pub status: String,
    pub available: bool,
}

impl ApiGatewayServiceData {
    fn from_record(record: &ApiGatewayRecord) -> Self {
        Self {
            api_id: record.api_id.clone(),
            name: record.name.clone(),
            stage_name: record.stage_name.clone(),
            base_url: record.base_url.clone(),
            api_endpoint: record.api_endpoint.clone(),
            routes: record
                .routes
                .iter()
                .map(|route| ApiGatewayRouteData {
                    route_key: route.route_key.clone(),
                    path: route.path.clone(),
                    url: route.url.clone(),
                    lambda: route.lambda.clone(),
                    uri: route.uri.clone(),
                    integration_id: route.integration_id.clone(),
                    route_id: route.route_id.clone(),
                    status: route.status.clone(),
                })
                .collect(),
            status: record.status.clone(),
            available: record.is_available(),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct LambdaFunctionData {
    pub name: String,
    pub arn: String,
    pub package_type: String,
    pub runtime: Option<String>,
    pub handler: Option<String>,
    pub memory_mb: u16,
    pub timeout_seconds: u16,
    pub role_arn: String,
    pub status: String,
    pub available: bool,
}

#[derive(Debug, Serialize)]
pub struct LambdaServiceData {
    pub functions: Vec<LambdaFunctionData>,
}

impl LambdaServiceData {
    fn from_record(record: &LambdaRecord) -> Option<Self> {
        if record.is_empty() {
            return None;
        }
        Some(Self {
            functions: record
                .functions
                .iter()
                .map(|function| LambdaFunctionData {
                    name: function.name.clone(),
                    arn: function.arn.clone(),
                    package_type: function.package_type.clone(),
                    runtime: function.runtime.clone(),
                    handler: function.handler.clone(),
                    memory_mb: function.memory_mb,
                    timeout_seconds: function.timeout_seconds,
                    role_arn: function.role_arn.clone(),
                    status: function.status.clone(),
                    available: function.is_available(),
                })
                .collect(),
        })
    }
}

#[derive(Debug, Serialize)]
pub struct ServicesData {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub postgres: Option<PostgresServiceData>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub redis: Option<RedisServiceData>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memcached: Option<MemcachedServiceData>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub opensearch: Option<OpensearchServiceData>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api_gateway: Option<ApiGatewayServiceData>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lambda: Option<LambdaServiceData>,
}

#[derive(Debug, Serialize)]
pub struct NestedData {
    pub enabled: bool,
    pub runtime_socket: Option<String>,
    pub full_image: bool,
    pub image: String,
    pub docker_network: String,
    pub ministack_hostname: String,
    pub services: String,
    pub rds_base_port: u16,
    pub elasticache_base_port: u16,
    pub opensearch_base_port: u16,
    pub opensearch_dashboards_base_port: u16,
    pub opensearch_dataplane: bool,
    pub opensearch_dashboards: bool,
    pub lambda_executor: String,
    pub lambda_strict: bool,
    pub elasticache_cluster_mode_real: bool,
    pub ministack_rds_public_endpoint: bool,
}

#[derive(Debug, Serialize)]
pub struct SecretData {
    pub name: String,
    pub arn: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub local_dummy_credentials: bool,
    pub status: String,
}

#[derive(Debug, Serialize)]
pub struct QueueData {
    pub name: String,
    pub queue_url: String,
    pub queue_arn: String,
    pub fifo: bool,
    pub status: String,
}

#[derive(Debug, Serialize)]
pub struct TopicData {
    pub name: String,
    pub topic_arn: String,
    pub status: String,
}

#[derive(Debug, Serialize)]
pub struct SubscriptionData {
    pub topic: String,
    pub queue: String,
    pub subscription_arn: String,
    pub raw_message_delivery: bool,
    pub status: String,
}

#[derive(Debug, Serialize)]
pub struct EventBusData {
    pub name: String,
    pub status: String,
}

#[derive(Debug, Serialize)]
pub struct EventRuleData {
    pub bus: String,
    pub name: String,
    pub state: String,
    pub status: String,
}

#[derive(Debug, Serialize)]
pub struct EventTargetData {
    pub bus: String,
    pub rule: String,
    pub id: String,
    pub target_arn: String,
    pub status: String,
}

#[derive(Debug, Serialize)]
pub struct ResourcesData {
    pub secrets: Vec<SecretData>,
    pub queues: Vec<QueueData>,
    pub topics: Vec<TopicData>,
    pub subscriptions: Vec<SubscriptionData>,
    pub event_buses: Vec<EventBusData>,
    pub event_rules: Vec<EventRuleData>,
    pub event_targets: Vec<EventTargetData>,
}

impl ResourcesData {
    pub fn from_record(record: &ResourcesRecord) -> Option<Self> {
        if record.is_empty() {
            return None;
        }
        Some(Self {
            secrets: record
                .secrets
                .iter()
                .map(|secret| SecretData {
                    name: secret.name.clone(),
                    arn: secret.arn.clone(),
                    description: secret.description.clone(),
                    local_dummy_credentials: secret.local_dummy_credentials,
                    status: secret.status.clone(),
                })
                .collect(),
            queues: record
                .queues
                .iter()
                .map(|queue| QueueData {
                    name: queue.name.clone(),
                    queue_url: queue.queue_url.clone(),
                    queue_arn: queue.queue_arn.clone(),
                    fifo: queue.fifo,
                    status: queue.status.clone(),
                })
                .collect(),
            topics: record
                .topics
                .iter()
                .map(|topic| TopicData {
                    name: topic.name.clone(),
                    topic_arn: topic.topic_arn.clone(),
                    status: topic.status.clone(),
                })
                .collect(),
            subscriptions: record
                .subscriptions
                .iter()
                .map(|subscription| SubscriptionData {
                    topic: subscription.topic.clone(),
                    queue: subscription.queue.clone(),
                    subscription_arn: subscription.subscription_arn.clone(),
                    raw_message_delivery: subscription.raw_message_delivery,
                    status: subscription.status.clone(),
                })
                .collect(),
            event_buses: record
                .event_buses
                .iter()
                .map(|bus| EventBusData {
                    name: bus.name.clone(),
                    status: bus.status.clone(),
                })
                .collect(),
            event_rules: record
                .event_rules
                .iter()
                .map(|rule| EventRuleData {
                    bus: rule.bus.clone(),
                    name: rule.name.clone(),
                    state: rule.state.clone(),
                    status: rule.status.clone(),
                })
                .collect(),
            event_targets: record
                .event_targets
                .iter()
                .map(|target| EventTargetData {
                    bus: target.bus.clone(),
                    rule: target.rule.clone(),
                    id: target.id.clone(),
                    target_arn: target.target_arn.clone(),
                    status: target.status.clone(),
                })
                .collect(),
        })
    }
}

#[derive(Debug, Serialize)]
pub struct EcsPortData {
    pub container_port: u16,
    pub host_port: Option<u16>,
    pub url: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct EcsContainerData {
    pub name: String,
    pub image: String,
    pub arn: Option<String>,
    pub runtime_id: Option<String>,
    pub last_status: String,
    pub health_status: Option<String>,
    pub exit_code: Option<i32>,
    pub private_ip: Option<String>,
    pub ports: Vec<EcsPortData>,
    pub available: bool,
}

#[derive(Debug, Serialize)]
pub struct EcsTaskData {
    pub family: String,
    pub arn: String,
    pub task_definition: String,
    pub service_arn: Option<String>,
    pub last_status: String,
    pub desired_status: String,
    pub status: String,
    pub available: bool,
    pub containers: Vec<EcsContainerData>,
}

#[derive(Debug, Serialize)]
pub struct EcsServiceData {
    pub family: String,
    pub name: String,
    pub arn: String,
    pub task_definition: String,
    pub desired_count: u16,
    pub running_count: u16,
    pub pending_count: u16,
    pub status: String,
    pub available: bool,
}

#[derive(Debug, Serialize)]
pub struct EcsTaskDefinitionData {
    pub family: String,
    pub revision: u32,
    pub arn: String,
    pub status: String,
    pub available: bool,
}

#[derive(Debug, Serialize)]
pub struct EcsClusterData {
    pub name: String,
    pub arn: String,
    pub status: String,
    pub available: bool,
}

#[derive(Debug, Serialize)]
pub struct EcsData {
    pub cluster: Option<EcsClusterData>,
    pub task_definitions: Vec<EcsTaskDefinitionData>,
    pub services: Vec<EcsServiceData>,
    pub tasks: Vec<EcsTaskData>,
}

impl EcsData {
    pub fn from_record(record: &EcsRecord) -> Option<Self> {
        if record.is_empty() {
            return None;
        }
        Some(Self {
            cluster: record.cluster.as_ref().map(|cluster| EcsClusterData {
                name: cluster.name.clone(),
                arn: cluster.arn.clone(),
                status: cluster.status.clone(),
                available: cluster.is_available(),
            }),
            task_definitions: record
                .task_definitions
                .iter()
                .map(|definition| EcsTaskDefinitionData {
                    family: definition.family.clone(),
                    revision: definition.revision,
                    arn: definition.arn.clone(),
                    status: definition.status.clone(),
                    available: definition.is_available(),
                })
                .collect(),
            services: record
                .services
                .iter()
                .map(|service| EcsServiceData {
                    family: service.family.clone(),
                    name: service.name.clone(),
                    arn: service.arn.clone(),
                    task_definition: service.task_definition.clone(),
                    desired_count: service.desired_count,
                    running_count: service.running_count,
                    pending_count: service.pending_count,
                    status: service.status.clone(),
                    available: service.is_available(),
                })
                .collect(),
            tasks: record
                .tasks
                .iter()
                .map(|task| EcsTaskData {
                    family: task.family.clone(),
                    arn: task.arn.clone(),
                    task_definition: task.task_definition.clone(),
                    service_arn: task.service_arn.clone(),
                    last_status: task.last_status.clone(),
                    desired_status: task.desired_status.clone(),
                    status: task.status.clone(),
                    available: task.is_available(),
                    containers: task
                        .containers
                        .iter()
                        .map(|container| EcsContainerData {
                            name: container.name.clone(),
                            image: container.image.clone(),
                            arn: container.arn.clone(),
                            runtime_id: container.runtime_id.clone(),
                            last_status: container.last_status.clone(),
                            health_status: container.health_status.clone(),
                            exit_code: container.exit_code,
                            private_ip: container.private_ip.clone(),
                            ports: container
                                .ports
                                .iter()
                                .map(|port| EcsPortData {
                                    container_port: port.container_port,
                                    host_port: port.host_port,
                                    url: port.url.clone(),
                                })
                                .collect(),
                            available: container.is_available(),
                        })
                        .collect(),
                })
                .collect(),
        })
    }
}

#[derive(Debug, Serialize)]
pub struct UpData {
    pub status: String,
    pub worktree: Option<String>,
    pub edition: String,
    pub manifest_source: String,
    pub container_id: Option<String>,
    pub container_name: String,
    pub network_name: String,
    pub endpoint_url: String,
    pub port: u16,
    pub seeded_buckets: Vec<String>,
    pub seeded_tables: Vec<String>,
    pub env: EnvData,
    pub image: String,
    pub nested: NestedData,
    pub warnings: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub services: Option<ServicesData>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resources: Option<ResourcesData>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ecs: Option<EcsData>,
}

impl UpData {
    pub fn build(
        record: &SandboxRecord,
        manifest: &EtherManifest,
        bindings: &SandboxEnvBindings,
        worktree: Option<&str>,
        edition: &str,
        manifest_source: &str,
    ) -> Self {
        let image = record
            .image
            .clone()
            .unwrap_or_else(|| manifest.ministack().image().to_string());
        let network_name = record
            .network_name
            .clone()
            .unwrap_or_else(|| sandbox_network_name(&record.id));
        let nested = manifest.ministack().nested();
        let database_bindings = record.database.as_ref().and_then(|database| {
            let (password, local_dummy_credentials) = match manifest.services().postgres() {
                Some(postgres) => (
                    postgres.resolved_password().to_string(),
                    postgres.local_dummy_credentials(),
                ),
                None => ("<redacted>".to_string(), false),
            };
            DatabaseEnvBindings::new(
                database.engine,
                database.host.clone(),
                database.port,
                database.database.clone(),
                database.user.clone(),
                password,
                local_dummy_credentials,
            )
            .ok()
        });
        let redis_bindings = record.redis.as_ref().and_then(|redis| {
            let (token, local_dummy_credentials, tls) = match manifest.services().redis() {
                Some(config) => (
                    config.resolved_auth_token().map(str::to_string),
                    config.local_dummy_credentials(),
                    config.transit_encryption_enabled(),
                ),
                None => {
                    let token = if redis.auth_token_enabled {
                        Some("<redacted>".to_string())
                    } else {
                        None
                    };
                    (token, false, redis.transit_encryption_enabled)
                }
            };
            RedisEnvBindings::new(
                redis.engine,
                redis.host.clone(),
                redis.port,
                token.as_deref(),
                local_dummy_credentials,
                tls,
            )
            .ok()
        });
        let memcached_bindings = record.memcached.as_ref().and_then(|memcached| {
            MemcachedEnvBindings::new_from_endpoints(&memcached.endpoints).ok()
        });
        let postgres_service = record.database.as_ref().map(|database| {
            let (password, local_dummy_credentials) = match manifest.services().postgres() {
                Some(postgres) => (
                    if postgres.local_dummy_credentials() {
                        postgres.resolved_password().to_string()
                    } else {
                        "<redacted>".to_string()
                    },
                    postgres.local_dummy_credentials(),
                ),
                None => ("<redacted>".to_string(), false),
            };
            PostgresServiceData {
                engine: database.engine.as_str().to_string(),
                engine_version: database.engine_version.clone(),
                instance_class: database.instance_class.clone(),
                allocated_storage: database.allocated_storage,
                instance_identifier: database.instance_identifier.clone(),
                host: database.host.clone(),
                port: database.port,
                database: database.database.clone(),
                user: database.user.clone(),
                password,
                local_dummy_credentials,
                status: database.status.clone(),
                available: database.is_available(),
                extensions: database.extensions.clone(),
                init_sql_applied: database.init_sql_applied,
            }
        });
        let redis_service = record.redis.as_ref().map(|redis| {
            let (auth_token, local_dummy_credentials) = match manifest.services().redis() {
                Some(config) => {
                    let local_dummy_credentials = config.local_dummy_credentials();
                    let auth_token = if redis.auth_token_enabled {
                        if local_dummy_credentials {
                            config
                                .resolved_auth_token()
                                .map(str::to_string)
                                .or_else(|| Some("ether-local".to_string()))
                        } else {
                            Some("<redacted>".to_string())
                        }
                    } else {
                        None
                    };
                    (auth_token, local_dummy_credentials)
                }
                None => {
                    let auth_token = if redis.auth_token_enabled {
                        Some("<redacted>".to_string())
                    } else {
                        None
                    };
                    (auth_token, false)
                }
            };
            RedisServiceData {
                engine: redis.engine.as_str().to_string(),
                engine_version: redis.engine_version.clone(),
                node_type: redis.node_type.clone(),
                instance_identifier: redis.instance_identifier.clone(),
                host: redis.host.clone(),
                port: redis.port,
                cluster_mode: redis.cluster_mode,
                cluster_endpoints: redis
                    .cluster_endpoints
                    .iter()
                    .map(|endpoint| endpoint.authority())
                    .collect(),
                num_node_groups: redis.num_node_groups,
                replicas_per_node_group: redis.replicas_per_node_group,
                auth_token_enabled: redis.auth_token_enabled,
                auth_token,
                local_dummy_credentials,
                transit_encryption_enabled: redis.transit_encryption_enabled,
                status: redis.status.clone(),
                available: redis.is_available(),
            }
        });
        let memcached_service = record
            .memcached
            .as_ref()
            .map(|memcached| MemcachedServiceData {
                engine: memcached.engine.as_str().to_string(),
                engine_version: memcached.engine_version.clone(),
                node_type: memcached.node_type.clone(),
                instance_identifier: memcached.instance_identifier.clone(),
                host: memcached.host.clone(),
                port: memcached.port,
                num_cache_nodes: memcached.num_cache_nodes,
                endpoints: memcached
                    .endpoints
                    .iter()
                    .map(|endpoint| endpoint.authority())
                    .collect(),
                status: memcached.status.clone(),
                available: memcached.is_available(),
            });
        let opensearch_service = record
            .opensearch
            .as_ref()
            .map(OpensearchServiceData::from_record);
        let api_gateway_service = record
            .api_gateway
            .as_ref()
            .map(ApiGatewayServiceData::from_record);
        let lambda_service = LambdaServiceData::from_record(&record.lambda);
        let services = if postgres_service.is_none()
            && redis_service.is_none()
            && memcached_service.is_none()
            && opensearch_service.is_none()
            && api_gateway_service.is_none()
            && lambda_service.is_none()
        {
            None
        } else {
            Some(ServicesData {
                postgres: postgres_service,
                redis: redis_service,
                memcached: memcached_service,
                opensearch: opensearch_service,
                api_gateway: api_gateway_service,
                lambda: lambda_service,
            })
        };
        Self {
            status: record.state.as_str().to_string(),
            worktree: worktree.map(str::to_string),
            edition: edition.to_string(),
            manifest_source: manifest_source.to_string(),
            container_id: record.container_id.clone(),
            container_name: record
                .container_name
                .clone()
                .unwrap_or_else(|| ministack_container_name(&record.id)),
            network_name: network_name.clone(),
            endpoint_url: record
                .endpoint_url
                .clone()
                .unwrap_or_else(|| bindings.aws_endpoint_url.clone()),
            port: record.port.unwrap_or(0),
            seeded_buckets: record.seeded_buckets.clone(),
            seeded_tables: record.seeded_tables.clone(),
            env: EnvData::from_bindings(
                bindings,
                database_bindings.as_ref(),
                redis_bindings.as_ref(),
                memcached_bindings.as_ref(),
                &record.resources,
                &record.ecs,
                record.opensearch.as_ref(),
                record.api_gateway.as_ref(),
                &record.lambda,
            ),
            image: image.clone(),
            nested: NestedData {
                enabled: record.nested_containers,
                runtime_socket: record.runtime_socket.clone(),
                full_image: manifest.ministack().full_image(),
                image,
                docker_network: network_name,
                ministack_hostname: record.id.as_str().to_string(),
                services: manifest.ministack().services().join(","),
                rds_base_port: nested.rds_base_port(),
                elasticache_base_port: nested.elasticache_base_port(),
                opensearch_base_port: nested.opensearch_base_port(),
                opensearch_dashboards_base_port: nested.opensearch_dashboards_base_port(),
                opensearch_dataplane: manifest.effective_opensearch_dataplane(),
                opensearch_dashboards: manifest.effective_opensearch_dashboards(),
                lambda_executor: manifest.effective_lambda_executor().as_str().to_string(),
                lambda_strict: manifest.effective_lambda_strict(),
                elasticache_cluster_mode_real: manifest.effective_elasticache_cluster_mode_real(),
                ministack_rds_public_endpoint: nested.ministack_rds_public_endpoint(),
            },
            warnings: record.warnings.clone(),
            services,
            resources: ResourcesData::from_record(&record.resources),
            ecs: EcsData::from_record(&record.ecs),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct PortData {
    pub container_port: u16,
    pub host_port: u16,
}

#[derive(Debug, Serialize)]
pub struct StatusData {
    pub status: String,
    pub worktree: Option<String>,
    pub edition: String,
    pub sandbox_id: String,
    pub container_id: Option<String>,
    pub container_name: String,
    pub container_running: bool,
    pub container_state: String,
    pub health: String,
    pub uptime_seconds: Option<u64>,
    pub ports: Vec<PortData>,
    pub endpoint_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub database: Option<DatabaseData>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub redis: Option<RedisStatusData>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memcached: Option<MemcachedStatusData>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resources: Option<ResourcesData>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ecs: Option<EcsData>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub opensearch: Option<OpensearchServiceData>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api_gateway: Option<ApiGatewayServiceData>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lambda: Option<LambdaServiceData>,
}

#[derive(Debug, Serialize)]
pub struct RedisStatusData {
    pub engine: String,
    pub engine_version: String,
    pub node_type: String,
    pub instance_identifier: String,
    pub host: String,
    pub port: u16,
    pub cluster_mode: bool,
    pub cluster_endpoints: Vec<String>,
    pub num_node_groups: u16,
    pub replicas_per_node_group: u16,
    pub auth_token_enabled: bool,
    pub transit_encryption_enabled: bool,
    pub status: String,
    pub available: bool,
}

#[derive(Debug, Serialize)]
pub struct MemcachedStatusData {
    pub engine: String,
    pub engine_version: String,
    pub node_type: String,
    pub instance_identifier: String,
    pub host: String,
    pub port: u16,
    pub num_cache_nodes: u16,
    pub endpoints: Vec<String>,
    pub status: String,
    pub available: bool,
}

#[derive(Debug, Serialize)]
pub struct DatabaseData {
    pub engine: String,
    pub engine_version: String,
    pub instance_class: String,
    pub allocated_storage: u16,
    pub instance_identifier: String,
    pub host: String,
    pub port: u16,
    pub database: String,
    pub user: String,
    pub status: String,
    pub available: bool,
}

impl StatusData {
    pub fn build(report: &SandboxStatusReport, worktree: Option<&str>, edition: &str) -> Self {
        Self {
            status: report.state.as_str().to_string(),
            worktree: worktree.map(str::to_string),
            edition: edition.to_string(),
            sandbox_id: report.sandbox_id.as_str().to_string(),
            container_id: report.container_id.clone(),
            container_name: report.container_name.clone(),
            container_running: report.container_running,
            container_state: report.container_state.clone(),
            health: report.health.clone(),
            uptime_seconds: report.uptime_seconds,
            ports: report
                .ports
                .iter()
                .map(|port| PortData {
                    container_port: port.container_port,
                    host_port: port.host_port,
                })
                .collect(),
            endpoint_url: report.endpoint_url.clone(),
            database: report.database.as_ref().map(|database| DatabaseData {
                engine: database.engine.clone(),
                engine_version: database.engine_version.clone(),
                instance_class: database.instance_class.clone(),
                allocated_storage: database.allocated_storage,
                instance_identifier: database.instance_identifier.clone(),
                host: database.host.clone(),
                port: database.port,
                database: database.database.clone(),
                user: database.user.clone(),
                status: database.status.clone(),
                available: database.available,
            }),
            redis: report.redis.as_ref().map(|redis| RedisStatusData {
                engine: redis.engine.clone(),
                engine_version: redis.engine_version.clone(),
                node_type: redis.node_type.clone(),
                instance_identifier: redis.instance_identifier.clone(),
                host: redis.host.clone(),
                port: redis.port,
                cluster_mode: redis.cluster_mode,
                cluster_endpoints: redis.cluster_endpoints.clone(),
                num_node_groups: redis.num_node_groups,
                replicas_per_node_group: redis.replicas_per_node_group,
                auth_token_enabled: redis.auth_token_enabled,
                transit_encryption_enabled: redis.transit_encryption_enabled,
                status: redis.status.clone(),
                available: redis.available,
            }),
            memcached: report
                .memcached
                .as_ref()
                .map(|memcached| MemcachedStatusData {
                    engine: memcached.engine.clone(),
                    engine_version: memcached.engine_version.clone(),
                    node_type: memcached.node_type.clone(),
                    instance_identifier: memcached.instance_identifier.clone(),
                    host: memcached.host.clone(),
                    port: memcached.port,
                    num_cache_nodes: memcached.num_cache_nodes,
                    endpoints: memcached.endpoints.clone(),
                    status: memcached.status.clone(),
                    available: memcached.available,
                }),
            resources: ResourcesData::from_record(&report.resources),
            ecs: EcsData::from_record(&report.ecs),
            opensearch: report
                .opensearch
                .as_ref()
                .map(OpensearchServiceData::from_status),
            api_gateway: report
                .api_gateway
                .as_ref()
                .map(ApiGatewayServiceData::from_record),
            lambda: LambdaServiceData::from_record(&report.lambda),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct DownData {
    pub status: String,
    pub worktree: Option<String>,
    pub edition: String,
    pub sandbox_id: String,
    pub container_name: String,
    pub network_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rds_instance: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub redis_instance: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memcached_instance: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resources: Option<ResourcesData>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ecs: Option<EcsData>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub opensearch: Option<OpensearchServiceData>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api_gateway: Option<ApiGatewayServiceData>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lambda: Option<LambdaServiceData>,
}

impl DownData {
    pub fn build(record: &SandboxRecord, worktree: Option<&str>, edition: &str) -> Self {
        Self {
            status: record.state.as_str().to_string(),
            worktree: worktree.map(str::to_string),
            edition: edition.to_string(),
            sandbox_id: record.id.as_str().to_string(),
            container_name: record
                .container_name
                .clone()
                .unwrap_or_else(|| ministack_container_name(&record.id)),
            network_name: record
                .network_name
                .clone()
                .unwrap_or_else(|| sandbox_network_name(&record.id)),
            rds_instance: record
                .database
                .as_ref()
                .map(|database| database.instance_identifier.clone()),
            redis_instance: record
                .redis
                .as_ref()
                .map(|redis| redis.instance_identifier.clone()),
            memcached_instance: record
                .memcached
                .as_ref()
                .map(|memcached| memcached.instance_identifier.clone()),
            resources: ResourcesData::from_record(&record.resources),
            ecs: EcsData::from_record(&record.ecs),
            opensearch: record
                .opensearch
                .as_ref()
                .map(OpensearchServiceData::from_record),
            api_gateway: record
                .api_gateway
                .as_ref()
                .map(ApiGatewayServiceData::from_record),
            lambda: LambdaServiceData::from_record(&record.lambda),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct PruneData {
    pub worktree: Option<String>,
    pub edition: String,
    pub removed_sandboxes: Vec<String>,
    pub removed_networks: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub removed_rds_instances: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub removed_cache_instances: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub removed_secrets: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub removed_queues: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub removed_topics: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub removed_subscriptions: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub removed_event_buses: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub removed_event_rules: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub removed_event_targets: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub removed_ecs_clusters: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub removed_ecs_services: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub removed_ecs_tasks: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub removed_ecs_task_definitions: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub removed_opensearch_domains: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub removed_api_gateway_apis: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub removed_lambda_functions: Vec<String>,
}

impl PruneData {
    pub fn build(report: &PruneReport, worktree: Option<&str>, edition: &str) -> Self {
        Self {
            worktree: worktree.map(str::to_string),
            edition: edition.to_string(),
            removed_sandboxes: report
                .removed
                .iter()
                .map(|id| id.as_str().to_string())
                .collect(),
            removed_networks: report
                .removed_networks
                .iter()
                .map(|network| network.as_str().to_string())
                .collect(),
            removed_rds_instances: report.removed_rds_instances.clone(),
            removed_cache_instances: report.removed_cache_instances.clone(),
            removed_secrets: report.removed_secrets.clone(),
            removed_queues: report.removed_queues.clone(),
            removed_topics: report.removed_topics.clone(),
            removed_subscriptions: report.removed_subscriptions.clone(),
            removed_event_buses: report.removed_event_buses.clone(),
            removed_event_rules: report.removed_event_rules.clone(),
            removed_event_targets: report.removed_event_targets.clone(),
            removed_ecs_clusters: report.removed_ecs_clusters.clone(),
            removed_ecs_services: report.removed_ecs_services.clone(),
            removed_ecs_tasks: report.removed_ecs_tasks.clone(),
            removed_ecs_task_definitions: report.removed_ecs_task_definitions.clone(),
            removed_opensearch_domains: report.removed_opensearch_domains.clone(),
            removed_api_gateway_apis: report.removed_api_gateway_apis.clone(),
            removed_lambda_functions: report.removed_lambda_functions.clone(),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct DoctorData<'a> {
    pub edition: &'a str,
    pub status: &'a str,
    pub engine: &'a str,
    pub version: Option<&'a str>,
    pub socket_path: Option<&'a str>,
    pub rootless: bool,
    pub arch: &'a str,
    pub os: &'a str,
    pub warnings: &'a [String],
}

#[derive(Debug, Serialize)]
pub struct InitData<'a> {
    pub manifest: &'a str,
    pub gitignore: &'a str,
    pub manifest_written: bool,
    pub gitignore_updated: bool,
}

pub fn render_up_json(sandbox_id: &str, data: &UpData) -> String {
    EtherCliResponse::success("up", Some(sandbox_id.to_string()), data).to_json_line()
}

pub fn render_up_human(data: &UpData) -> String {
    let mut rendered = format!(
        "status: {}\nsandbox: {}\ncontainer: {}\nnetwork: {}\nendpoint: {}\n",
        data.status,
        data.env.ether_sandbox_id,
        data.container_name,
        data.network_name,
        data.endpoint_url
    );
    for warning in &data.warnings {
        rendered.push_str(&format!("warning: {warning}\n"));
    }
    if let Some(postgres) = data
        .services
        .as_ref()
        .and_then(|services| services.postgres.as_ref())
    {
        rendered.push_str(&format!(
            "database: {} {} {}:{}/{} user {}\n",
            postgres.engine,
            postgres.instance_identifier,
            postgres.host,
            postgres.port,
            postgres.database,
            postgres.user
        ));
    }
    if let Some(redis) = data
        .services
        .as_ref()
        .and_then(|services| services.redis.as_ref())
    {
        rendered.push_str(&format!(
            "redis: {} {} {}:{} ({})\n",
            redis.engine, redis.instance_identifier, redis.host, redis.port, redis.status
        ));
    }
    if let Some(memcached) = data
        .services
        .as_ref()
        .and_then(|services| services.memcached.as_ref())
    {
        rendered.push_str(&format!(
            "memcached: {} {} {}:{} ({})\n",
            memcached.engine,
            memcached.instance_identifier,
            memcached.host,
            memcached.port,
            memcached.status
        ));
    }
    if let Some(opensearch) = data
        .services
        .as_ref()
        .and_then(|services| services.opensearch.as_ref())
    {
        rendered.push_str(&format!(
            "opensearch: {} {} ({})\n",
            opensearch.domain_name, opensearch.endpoint_url, opensearch.status
        ));
    }
    if let Some(api_gateway) = data
        .services
        .as_ref()
        .and_then(|services| services.api_gateway.as_ref())
    {
        rendered.push_str(&format!(
            "api_gateway: {} {} ({})\n",
            api_gateway.name, api_gateway.base_url, api_gateway.status
        ));
        for route in &api_gateway.routes {
            rendered.push_str(&format!(
                "api_gateway_route: {} {} ({})\n",
                route.route_key, route.url, route.status
            ));
        }
    }
    if let Some(lambda) = data
        .services
        .as_ref()
        .and_then(|services| services.lambda.as_ref())
    {
        for function in &lambda.functions {
            rendered.push_str(&format!(
                "lambda_function: {} {} ({})\n",
                function.name, function.arn, function.status
            ));
        }
    }
    append_ecs_human(&mut rendered, data.ecs.as_ref());
    rendered
}

fn append_ecs_human(rendered: &mut String, ecs: Option<&EcsData>) {
    let Some(ecs) = ecs else {
        return;
    };
    if let Some(cluster) = &ecs.cluster {
        rendered.push_str(&format!(
            "ecs_cluster: {} ({})\n",
            cluster.name, cluster.status
        ));
    }
    for service in &ecs.services {
        rendered.push_str(&format!(
            "ecs_service: {} {} ({})\n",
            service.family, service.name, service.status
        ));
    }
    for task in &ecs.tasks {
        rendered.push_str(&format!(
            "ecs_task: {} {} {} ({})\n",
            task.family, task.arn, task.last_status, task.status
        ));
    }
}

pub fn render_status_json(data: &StatusData) -> String {
    EtherCliResponse::success("status", None, data).to_json_line()
}

pub fn render_status_human(data: &StatusData) -> String {
    let mut rendered = format!(
        "status: {}\nsandbox: {}\nhealth: {}\ncontainer: {} ({})\nuptime_seconds: {}\n",
        data.status,
        data.sandbox_id,
        data.health,
        data.container_name,
        data.container_state,
        data.uptime_seconds
            .map(|seconds| seconds.to_string())
            .unwrap_or_else(|| "none".to_string())
    );
    if let Some(database) = &data.database {
        rendered.push_str(&format!(
            "database: {} {} {}:{}/{} user {} ({})\n",
            database.engine,
            database.instance_identifier,
            database.host,
            database.port,
            database.database,
            database.user,
            database.status
        ));
    }
    if let Some(redis) = &data.redis {
        rendered.push_str(&format!(
            "redis: {} {} {}:{} ({})\n",
            redis.engine, redis.instance_identifier, redis.host, redis.port, redis.status
        ));
    }
    if let Some(memcached) = &data.memcached {
        rendered.push_str(&format!(
            "memcached: {} {} {}:{} ({})\n",
            memcached.engine,
            memcached.instance_identifier,
            memcached.host,
            memcached.port,
            memcached.status
        ));
    }
    if let Some(opensearch) = &data.opensearch {
        rendered.push_str(&format!(
            "opensearch: {} {} ({})\n",
            opensearch.domain_name, opensearch.endpoint_url, opensearch.status
        ));
    }
    if let Some(api_gateway) = &data.api_gateway {
        rendered.push_str(&format!(
            "api_gateway: {} {} ({})\n",
            api_gateway.name, api_gateway.base_url, api_gateway.status
        ));
        for route in &api_gateway.routes {
            rendered.push_str(&format!(
                "api_gateway_route: {} {} ({})\n",
                route.route_key, route.url, route.status
            ));
        }
    }
    if let Some(lambda) = &data.lambda {
        for function in &lambda.functions {
            rendered.push_str(&format!(
                "lambda_function: {} {} ({})\n",
                function.name, function.arn, function.status
            ));
        }
    }
    append_ecs_human(&mut rendered, data.ecs.as_ref());
    rendered
}

pub fn render_down_json(data: &DownData) -> String {
    EtherCliResponse::success("down", None, data).to_json_line()
}

pub fn render_down_human(data: &DownData) -> String {
    let mut rendered = format!(
        "status: {}\nsandbox: {}\ncontainer: {}\nnetwork: {}\n",
        data.status, data.sandbox_id, data.container_name, data.network_name
    );
    if let Some(rds_instance) = &data.rds_instance {
        rendered.push_str(&format!("rds_instance: {rds_instance}\n"));
    }
    if let Some(redis_instance) = &data.redis_instance {
        rendered.push_str(&format!("redis_instance: {redis_instance}\n"));
    }
    if let Some(memcached_instance) = &data.memcached_instance {
        rendered.push_str(&format!("memcached_instance: {memcached_instance}\n"));
    }
    if let Some(opensearch) = &data.opensearch {
        rendered.push_str(&format!(
            "opensearch: {} {} ({})\n",
            opensearch.domain_name, opensearch.endpoint_url, opensearch.status
        ));
    }
    if let Some(api_gateway) = &data.api_gateway {
        rendered.push_str(&format!(
            "api_gateway: {} {} ({})\n",
            api_gateway.name, api_gateway.base_url, api_gateway.status
        ));
        for route in &api_gateway.routes {
            rendered.push_str(&format!(
                "api_gateway_route: {} {} ({})\n",
                route.route_key, route.url, route.status
            ));
        }
    }
    if let Some(lambda) = &data.lambda {
        for function in &lambda.functions {
            rendered.push_str(&format!(
                "lambda_function: {} {} ({})\n",
                function.name, function.arn, function.status
            ));
        }
    }
    append_ecs_human(&mut rendered, data.ecs.as_ref());
    rendered
}

pub fn render_prune_json(data: &PruneData) -> String {
    EtherCliResponse::success("prune", None, data).to_json_line()
}

pub fn render_prune_human(data: &PruneData) -> String {
    let sandboxes = if data.removed_sandboxes.is_empty() {
        "none".to_string()
    } else {
        data.removed_sandboxes.join(", ")
    };
    let networks = if data.removed_networks.is_empty() {
        "none".to_string()
    } else {
        data.removed_networks.join(", ")
    };
    let mut rendered = format!("removed_sandboxes: {sandboxes}\nremoved_networks: {networks}\n");
    if !data.removed_rds_instances.is_empty() {
        rendered.push_str(&format!(
            "removed_rds_instances: {}\n",
            data.removed_rds_instances.join(", ")
        ));
    }
    if !data.removed_cache_instances.is_empty() {
        rendered.push_str(&format!(
            "removed_cache_instances: {}\n",
            data.removed_cache_instances.join(", ")
        ));
    }
    if !data.removed_ecs_clusters.is_empty() {
        rendered.push_str(&format!(
            "removed_ecs_clusters: {}\n",
            data.removed_ecs_clusters.join(", ")
        ));
    }
    if !data.removed_ecs_services.is_empty() {
        rendered.push_str(&format!(
            "removed_ecs_services: {}\n",
            data.removed_ecs_services.join(", ")
        ));
    }
    if !data.removed_opensearch_domains.is_empty() {
        rendered.push_str(&format!(
            "removed_opensearch_domains: {}\n",
            data.removed_opensearch_domains.join(", ")
        ));
    }
    if !data.removed_api_gateway_apis.is_empty() {
        rendered.push_str(&format!(
            "removed_api_gateway_apis: {}\n",
            data.removed_api_gateway_apis.join(", ")
        ));
    }
    if !data.removed_lambda_functions.is_empty() {
        rendered.push_str(&format!(
            "removed_lambda_functions: {}\n",
            data.removed_lambda_functions.join(", ")
        ));
    }
    rendered
}

pub fn render_init_json(outcome: &InitOutcome) -> String {
    let data = InitData {
        manifest: ".ether.toml",
        gitignore: ".gitignore",
        manifest_written: outcome.manifest_written,
        gitignore_updated: outcome.gitignore_updated,
    };
    EtherCliResponse::success("init", None, data).to_json_line()
}

pub fn render_doctor_json(report: &RuntimeHealthReport, edition: &str) -> String {
    let data = DoctorData {
        edition,
        status: report.status.as_str(),
        engine: &report.engine,
        version: report.version.as_deref(),
        socket_path: report.socket_path.as_deref(),
        rootless: report.rootless,
        arch: &report.arch,
        os: &report.os,
        warnings: &report.warnings,
    };
    EtherCliResponse::success("doctor", None, data).to_json_line()
}

pub fn render_error_json(command: &str, sandbox_id: Option<&str>, error: &EtherCliError) -> String {
    EtherCliResponse::<serde_json::Value>::failure(
        command,
        sandbox_id.map(str::to_string),
        error.clone(),
    )
    .to_json_line()
}

pub fn render_init_human(outcome: &InitOutcome) -> String {
    let manifest_state = if outcome.manifest_written {
        "written"
    } else {
        "unchanged"
    };
    let gitignore_state = if outcome.gitignore_updated {
        "updated"
    } else {
        "unchanged"
    };
    format!("init: .ether.toml {manifest_state}, .gitignore {gitignore_state}\n")
}

pub fn render_doctor_human(report: &RuntimeHealthReport, _edition: &str) -> String {
    let mut rendered = String::new();
    rendered.push_str(&format!("status: {}\n", report.status.as_str()));
    rendered.push_str(&format!("engine: {}\n", report.engine));
    rendered.push_str(&format!(
        "version: {}\n",
        report.version.as_deref().unwrap_or("none")
    ));
    rendered.push_str(&format!(
        "socket_path: {}\n",
        report.socket_path.as_deref().unwrap_or("none")
    ));
    rendered.push_str(&format!("rootless: {}\n", report.rootless));
    rendered.push_str(&format!("arch: {}\n", report.arch));
    rendered.push_str(&format!("os: {}\n", report.os));
    if report.warnings.is_empty() {
        rendered.push_str("warnings: none\n");
    } else {
        rendered.push_str("warnings:\n");
        for warning in &report.warnings {
            rendered.push_str(&format!("  - {warning}\n"));
        }
    }
    rendered
}
