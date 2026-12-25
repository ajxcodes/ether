use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::domain::{
    ApiGatewayRecord, ApiGatewayRouteRecord, CacheEndpoint, CacheEngine, CacheInstanceRecord,
    DatabaseEngine, EcsClusterRecord, EcsContainerRecord, EcsPortRecord, EcsRecord,
    EcsServiceRecord, EcsTaskDefinitionRecord, EcsTaskRecord, EtherError, EventBusRecord,
    EventRuleRecord, EventTargetRecord, LambdaFunctionRecord, LambdaRecord, OpensearchDomainRecord,
    QueueRecord, RdsInstanceRecord, ResourcesRecord, SandboxId, SandboxRecord, SandboxState,
    SecretRecord, SubscriptionRecord, TopicRecord,
};
use crate::infrastructure::state_paths::sandbox_state_path;
use crate::ports::SandboxStateRepository;

#[derive(Debug, Serialize, Deserialize)]
struct SandboxRecordDto {
    schema_version: u32,
    id: String,
    state: String,
    container_id: Option<String>,
    container_name: Option<String>,
    network_id: Option<String>,
    network_name: Option<String>,
    endpoint_url: Option<String>,
    port: Option<u16>,
    image: Option<String>,
    started_at_unix_secs: Option<u64>,
    updated_at_unix_secs: Option<u64>,
    seeded_buckets: Vec<String>,
    seeded_tables: Vec<String>,
    #[serde(default)]
    warnings: Vec<String>,
    #[serde(default)]
    nested_containers: bool,
    #[serde(default)]
    runtime_socket: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    database: Option<RdsInstanceRecordDto>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    redis: Option<CacheInstanceRecordDto>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    memcached: Option<CacheInstanceRecordDto>,
    #[serde(default, skip_serializing_if = "ResourcesRecordDto::is_empty")]
    resources: ResourcesRecordDto,
    #[serde(default, skip_serializing_if = "EcsRecordDto::is_empty")]
    ecs: EcsRecordDto,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    opensearch: Option<OpensearchDomainRecordDto>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    api_gateway: Option<ApiGatewayRecordDto>,
    #[serde(default, skip_serializing_if = "LambdaRecordDto::is_empty")]
    lambda: LambdaRecordDto,
}

#[derive(Debug, Serialize, Deserialize)]
struct OpensearchDomainRecordDto {
    domain_name: String,
    engine_version: String,
    instance_type: String,
    instance_count: u16,
    endpoint_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    dashboards_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    endpoint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    dashboard_endpoint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    arn: Option<String>,
    status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    nested_container_name: Option<String>,
}

impl OpensearchDomainRecordDto {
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
            nested_container_name: record.nested_container_name.clone(),
        }
    }

    fn into_record(self) -> OpensearchDomainRecord {
        OpensearchDomainRecord {
            domain_name: self.domain_name,
            engine_version: self.engine_version,
            instance_type: self.instance_type,
            instance_count: self.instance_count,
            endpoint_url: self.endpoint_url,
            dashboards_url: self.dashboards_url,
            endpoint: self.endpoint,
            dashboard_endpoint: self.dashboard_endpoint,
            arn: self.arn,
            status: self.status,
            nested_container_name: self.nested_container_name,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct ApiGatewayRouteRecordDto {
    route_key: String,
    path: String,
    url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    lambda: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    uri: Option<String>,
    integration_id: String,
    route_id: String,
    status: String,
}

impl ApiGatewayRouteRecordDto {
    fn from_record(record: &ApiGatewayRouteRecord) -> Self {
        Self {
            route_key: record.route_key.clone(),
            path: record.path.clone(),
            url: record.url.clone(),
            lambda: record.lambda.clone(),
            uri: record.uri.clone(),
            integration_id: record.integration_id.clone(),
            route_id: record.route_id.clone(),
            status: record.status.clone(),
        }
    }

    fn into_record(self) -> ApiGatewayRouteRecord {
        ApiGatewayRouteRecord {
            route_key: self.route_key,
            path: self.path,
            url: self.url,
            lambda: self.lambda,
            uri: self.uri,
            integration_id: self.integration_id,
            route_id: self.route_id,
            status: self.status,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct ApiGatewayRecordDto {
    api_id: String,
    name: String,
    stage_name: String,
    base_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    api_endpoint: Option<String>,
    #[serde(default)]
    routes: Vec<ApiGatewayRouteRecordDto>,
    status: String,
}

impl ApiGatewayRecordDto {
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
                .map(ApiGatewayRouteRecordDto::from_record)
                .collect(),
            status: record.status.clone(),
        }
    }

    fn into_record(self) -> ApiGatewayRecord {
        ApiGatewayRecord {
            api_id: self.api_id,
            name: self.name,
            stage_name: self.stage_name,
            base_url: self.base_url,
            api_endpoint: self.api_endpoint,
            routes: self
                .routes
                .into_iter()
                .map(ApiGatewayRouteRecordDto::into_record)
                .collect(),
            status: self.status,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct LambdaFunctionRecordDto {
    name: String,
    arn: String,
    package_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    runtime: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    handler: Option<String>,
    memory_mb: u16,
    timeout_seconds: u16,
    role_arn: String,
    status: String,
}

impl LambdaFunctionRecordDto {
    fn from_record(record: &LambdaFunctionRecord) -> Self {
        Self {
            name: record.name.clone(),
            arn: record.arn.clone(),
            package_type: record.package_type.clone(),
            runtime: record.runtime.clone(),
            handler: record.handler.clone(),
            memory_mb: record.memory_mb,
            timeout_seconds: record.timeout_seconds,
            role_arn: record.role_arn.clone(),
            status: record.status.clone(),
        }
    }

    fn into_record(self) -> LambdaFunctionRecord {
        LambdaFunctionRecord {
            name: self.name,
            arn: self.arn,
            package_type: self.package_type,
            runtime: self.runtime,
            handler: self.handler,
            memory_mb: self.memory_mb,
            timeout_seconds: self.timeout_seconds,
            role_arn: self.role_arn,
            status: self.status,
        }
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct LambdaRecordDto {
    #[serde(default)]
    functions: Vec<LambdaFunctionRecordDto>,
}

impl LambdaRecordDto {
    fn is_empty(&self) -> bool {
        self.functions.is_empty()
    }

    fn from_record(record: &LambdaRecord) -> Self {
        Self {
            functions: record
                .functions
                .iter()
                .map(LambdaFunctionRecordDto::from_record)
                .collect(),
        }
    }

    fn into_record(self) -> LambdaRecord {
        LambdaRecord {
            functions: self
                .functions
                .into_iter()
                .map(LambdaFunctionRecordDto::into_record)
                .collect(),
        }
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct EcsRecordDto {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cluster: Option<EcsClusterRecordDto>,
    #[serde(default)]
    task_definitions: Vec<EcsTaskDefinitionRecordDto>,
    #[serde(default)]
    services: Vec<EcsServiceRecordDto>,
    #[serde(default)]
    tasks: Vec<EcsTaskRecordDto>,
}

impl EcsRecordDto {
    fn is_empty(&self) -> bool {
        self.cluster.is_none()
            && self.task_definitions.is_empty()
            && self.services.is_empty()
            && self.tasks.is_empty()
    }

    fn from_record(record: &EcsRecord) -> Self {
        Self {
            cluster: record
                .cluster
                .as_ref()
                .map(EcsClusterRecordDto::from_record),
            task_definitions: record
                .task_definitions
                .iter()
                .map(EcsTaskDefinitionRecordDto::from_record)
                .collect(),
            services: record
                .services
                .iter()
                .map(EcsServiceRecordDto::from_record)
                .collect(),
            tasks: record
                .tasks
                .iter()
                .map(EcsTaskRecordDto::from_record)
                .collect(),
        }
    }

    fn into_record(self) -> EcsRecord {
        EcsRecord {
            cluster: self.cluster.map(EcsClusterRecordDto::into_record),
            task_definitions: self
                .task_definitions
                .into_iter()
                .map(EcsTaskDefinitionRecordDto::into_record)
                .collect(),
            services: self
                .services
                .into_iter()
                .map(EcsServiceRecordDto::into_record)
                .collect(),
            tasks: self
                .tasks
                .into_iter()
                .map(EcsTaskRecordDto::into_record)
                .collect(),
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct EcsClusterRecordDto {
    name: String,
    arn: String,
    status: String,
}

impl EcsClusterRecordDto {
    fn from_record(record: &EcsClusterRecord) -> Self {
        Self {
            name: record.name.clone(),
            arn: record.arn.clone(),
            status: record.status.clone(),
        }
    }

    fn into_record(self) -> EcsClusterRecord {
        EcsClusterRecord {
            name: self.name,
            arn: self.arn,
            status: self.status,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct EcsTaskDefinitionRecordDto {
    family: String,
    revision: u32,
    arn: String,
    status: String,
}

impl EcsTaskDefinitionRecordDto {
    fn from_record(record: &EcsTaskDefinitionRecord) -> Self {
        Self {
            family: record.family.clone(),
            revision: record.revision,
            arn: record.arn.clone(),
            status: record.status.clone(),
        }
    }

    fn into_record(self) -> EcsTaskDefinitionRecord {
        EcsTaskDefinitionRecord {
            family: self.family,
            revision: self.revision,
            arn: self.arn,
            status: self.status,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct EcsServiceRecordDto {
    family: String,
    name: String,
    arn: String,
    task_definition: String,
    desired_count: u16,
    running_count: u16,
    pending_count: u16,
    status: String,
}

impl EcsServiceRecordDto {
    fn from_record(record: &EcsServiceRecord) -> Self {
        Self {
            family: record.family.clone(),
            name: record.name.clone(),
            arn: record.arn.clone(),
            task_definition: record.task_definition.clone(),
            desired_count: record.desired_count,
            running_count: record.running_count,
            pending_count: record.pending_count,
            status: record.status.clone(),
        }
    }

    fn into_record(self) -> EcsServiceRecord {
        EcsServiceRecord {
            family: self.family,
            name: self.name,
            arn: self.arn,
            task_definition: self.task_definition,
            desired_count: self.desired_count,
            running_count: self.running_count,
            pending_count: self.pending_count,
            status: self.status,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct EcsTaskRecordDto {
    family: String,
    arn: String,
    task_definition: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    service_arn: Option<String>,
    last_status: String,
    desired_status: String,
    status: String,
    #[serde(default)]
    containers: Vec<EcsContainerRecordDto>,
}

impl EcsTaskRecordDto {
    fn from_record(record: &EcsTaskRecord) -> Self {
        Self {
            family: record.family.clone(),
            arn: record.arn.clone(),
            task_definition: record.task_definition.clone(),
            service_arn: record.service_arn.clone(),
            last_status: record.last_status.clone(),
            desired_status: record.desired_status.clone(),
            status: record.status.clone(),
            containers: record
                .containers
                .iter()
                .map(EcsContainerRecordDto::from_record)
                .collect(),
        }
    }

    fn into_record(self) -> EcsTaskRecord {
        EcsTaskRecord {
            family: self.family,
            arn: self.arn,
            task_definition: self.task_definition,
            service_arn: self.service_arn,
            last_status: self.last_status,
            desired_status: self.desired_status,
            status: self.status,
            containers: self
                .containers
                .into_iter()
                .map(EcsContainerRecordDto::into_record)
                .collect(),
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct EcsContainerRecordDto {
    name: String,
    image: String,
    #[serde(default)]
    arn: Option<String>,
    #[serde(default)]
    runtime_id: Option<String>,
    last_status: String,
    #[serde(default)]
    health_status: Option<String>,
    #[serde(default)]
    exit_code: Option<i32>,
    #[serde(default)]
    private_ip: Option<String>,
    #[serde(default)]
    ports: Vec<EcsPortRecordDto>,
}

impl EcsContainerRecordDto {
    fn from_record(record: &EcsContainerRecord) -> Self {
        Self {
            name: record.name.clone(),
            image: record.image.clone(),
            arn: record.arn.clone(),
            runtime_id: record.runtime_id.clone(),
            last_status: record.last_status.clone(),
            health_status: record.health_status.clone(),
            exit_code: record.exit_code,
            private_ip: record.private_ip.clone(),
            ports: record
                .ports
                .iter()
                .map(EcsPortRecordDto::from_record)
                .collect(),
        }
    }

    fn into_record(self) -> EcsContainerRecord {
        EcsContainerRecord {
            name: self.name,
            image: self.image,
            arn: self.arn,
            runtime_id: self.runtime_id,
            last_status: self.last_status,
            health_status: self.health_status,
            exit_code: self.exit_code,
            private_ip: self.private_ip,
            ports: self
                .ports
                .into_iter()
                .map(EcsPortRecordDto::into_record)
                .collect(),
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct EcsPortRecordDto {
    container_port: u16,
    #[serde(default)]
    host_port: Option<u16>,
    #[serde(default)]
    url: Option<String>,
}

impl EcsPortRecordDto {
    fn from_record(record: &EcsPortRecord) -> Self {
        Self {
            container_port: record.container_port,
            host_port: record.host_port,
            url: record.url.clone(),
        }
    }

    fn into_record(self) -> EcsPortRecord {
        EcsPortRecord {
            container_port: self.container_port,
            host_port: self.host_port,
            url: self.url,
        }
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct ResourcesRecordDto {
    #[serde(default)]
    secrets: Vec<SecretRecordDto>,
    #[serde(default)]
    queues: Vec<QueueRecordDto>,
    #[serde(default)]
    topics: Vec<TopicRecordDto>,
    #[serde(default)]
    subscriptions: Vec<SubscriptionRecordDto>,
    #[serde(default)]
    event_buses: Vec<EventBusRecordDto>,
    #[serde(default)]
    event_rules: Vec<EventRuleRecordDto>,
    #[serde(default)]
    event_targets: Vec<EventTargetRecordDto>,
}

impl ResourcesRecordDto {
    fn is_empty(&self) -> bool {
        self.secrets.is_empty()
            && self.queues.is_empty()
            && self.topics.is_empty()
            && self.subscriptions.is_empty()
            && self.event_buses.is_empty()
            && self.event_rules.is_empty()
            && self.event_targets.is_empty()
    }

    fn from_record(record: &ResourcesRecord) -> Self {
        Self {
            secrets: record
                .secrets
                .iter()
                .map(SecretRecordDto::from_record)
                .collect(),
            queues: record
                .queues
                .iter()
                .map(QueueRecordDto::from_record)
                .collect(),
            topics: record
                .topics
                .iter()
                .map(TopicRecordDto::from_record)
                .collect(),
            subscriptions: record
                .subscriptions
                .iter()
                .map(SubscriptionRecordDto::from_record)
                .collect(),
            event_buses: record
                .event_buses
                .iter()
                .map(EventBusRecordDto::from_record)
                .collect(),
            event_rules: record
                .event_rules
                .iter()
                .map(EventRuleRecordDto::from_record)
                .collect(),
            event_targets: record
                .event_targets
                .iter()
                .map(EventTargetRecordDto::from_record)
                .collect(),
        }
    }

    fn into_record(self) -> ResourcesRecord {
        ResourcesRecord {
            secrets: self
                .secrets
                .into_iter()
                .map(SecretRecordDto::into_record)
                .collect(),
            queues: self
                .queues
                .into_iter()
                .map(QueueRecordDto::into_record)
                .collect(),
            topics: self
                .topics
                .into_iter()
                .map(TopicRecordDto::into_record)
                .collect(),
            subscriptions: self
                .subscriptions
                .into_iter()
                .map(SubscriptionRecordDto::into_record)
                .collect(),
            event_buses: self
                .event_buses
                .into_iter()
                .map(EventBusRecordDto::into_record)
                .collect(),
            event_rules: self
                .event_rules
                .into_iter()
                .map(EventRuleRecordDto::into_record)
                .collect(),
            event_targets: self
                .event_targets
                .into_iter()
                .map(EventTargetRecordDto::into_record)
                .collect(),
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct SecretRecordDto {
    name: String,
    arn: String,
    #[serde(default)]
    description: Option<String>,
    local_dummy_credentials: bool,
    status: String,
}

impl SecretRecordDto {
    fn from_record(record: &SecretRecord) -> Self {
        Self {
            name: record.name.clone(),
            arn: record.arn.clone(),
            description: record.description.clone(),
            local_dummy_credentials: record.local_dummy_credentials,
            status: record.status.clone(),
        }
    }

    fn into_record(self) -> SecretRecord {
        SecretRecord {
            name: self.name,
            arn: self.arn,
            description: self.description,
            local_dummy_credentials: self.local_dummy_credentials,
            status: self.status,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct QueueRecordDto {
    name: String,
    queue_url: String,
    queue_arn: String,
    fifo: bool,
    status: String,
}

impl QueueRecordDto {
    fn from_record(record: &QueueRecord) -> Self {
        Self {
            name: record.name.clone(),
            queue_url: record.queue_url.clone(),
            queue_arn: record.queue_arn.clone(),
            fifo: record.fifo,
            status: record.status.clone(),
        }
    }

    fn into_record(self) -> QueueRecord {
        QueueRecord {
            name: self.name,
            queue_url: self.queue_url,
            queue_arn: self.queue_arn,
            fifo: self.fifo,
            status: self.status,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct TopicRecordDto {
    name: String,
    topic_arn: String,
    status: String,
}

impl TopicRecordDto {
    fn from_record(record: &TopicRecord) -> Self {
        Self {
            name: record.name.clone(),
            topic_arn: record.topic_arn.clone(),
            status: record.status.clone(),
        }
    }

    fn into_record(self) -> TopicRecord {
        TopicRecord {
            name: self.name,
            topic_arn: self.topic_arn,
            status: self.status,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct SubscriptionRecordDto {
    topic: String,
    queue: String,
    subscription_arn: String,
    raw_message_delivery: bool,
    status: String,
}

impl SubscriptionRecordDto {
    fn from_record(record: &SubscriptionRecord) -> Self {
        Self {
            topic: record.topic.clone(),
            queue: record.queue.clone(),
            subscription_arn: record.subscription_arn.clone(),
            raw_message_delivery: record.raw_message_delivery,
            status: record.status.clone(),
        }
    }

    fn into_record(self) -> SubscriptionRecord {
        SubscriptionRecord {
            topic: self.topic,
            queue: self.queue,
            subscription_arn: self.subscription_arn,
            raw_message_delivery: self.raw_message_delivery,
            status: self.status,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct EventBusRecordDto {
    name: String,
    status: String,
}

impl EventBusRecordDto {
    fn from_record(record: &EventBusRecord) -> Self {
        Self {
            name: record.name.clone(),
            status: record.status.clone(),
        }
    }

    fn into_record(self) -> EventBusRecord {
        EventBusRecord {
            name: self.name,
            status: self.status,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct EventRuleRecordDto {
    bus: String,
    name: String,
    state: String,
    status: String,
}

impl EventRuleRecordDto {
    fn from_record(record: &EventRuleRecord) -> Self {
        Self {
            bus: record.bus.clone(),
            name: record.name.clone(),
            state: record.state.clone(),
            status: record.status.clone(),
        }
    }

    fn into_record(self) -> EventRuleRecord {
        EventRuleRecord {
            bus: self.bus,
            name: self.name,
            state: self.state,
            status: self.status,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct EventTargetRecordDto {
    bus: String,
    rule: String,
    id: String,
    target_arn: String,
    status: String,
}

impl EventTargetRecordDto {
    fn from_record(record: &EventTargetRecord) -> Self {
        Self {
            bus: record.bus.clone(),
            rule: record.rule.clone(),
            id: record.id.clone(),
            target_arn: record.target_arn.clone(),
            status: record.status.clone(),
        }
    }

    fn into_record(self) -> EventTargetRecord {
        EventTargetRecord {
            bus: self.bus,
            rule: self.rule,
            id: self.id,
            target_arn: self.target_arn,
            status: self.status,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct CacheEndpointDto {
    host: String,
    port: u16,
}

#[derive(Debug, Serialize, Deserialize)]
struct CacheInstanceRecordDto {
    service: String,
    engine: String,
    engine_version: String,
    node_type: String,
    instance_identifier: String,
    host: String,
    port: u16,
    endpoints: Vec<CacheEndpointDto>,
    cluster_mode: bool,
    cluster_endpoints: Vec<CacheEndpointDto>,
    num_node_groups: u16,
    replicas_per_node_group: u16,
    num_cache_nodes: u16,
    auth_token_enabled: bool,
    transit_encryption_enabled: bool,
    status: String,
    nested_container_name: Option<String>,
}

impl CacheEndpointDto {
    fn from_endpoint(endpoint: &CacheEndpoint) -> Self {
        Self {
            host: endpoint.host.clone(),
            port: endpoint.port,
        }
    }

    fn into_endpoint(self) -> CacheEndpoint {
        CacheEndpoint::new(self.host, self.port)
    }
}

impl CacheInstanceRecordDto {
    fn from_record(record: &CacheInstanceRecord) -> Self {
        Self {
            service: record.service.clone(),
            engine: record.engine.as_str().to_string(),
            engine_version: record.engine_version.clone(),
            node_type: record.node_type.clone(),
            instance_identifier: record.instance_identifier.clone(),
            host: record.host.clone(),
            port: record.port,
            endpoints: record
                .endpoints
                .iter()
                .map(CacheEndpointDto::from_endpoint)
                .collect(),
            cluster_mode: record.cluster_mode,
            cluster_endpoints: record
                .cluster_endpoints
                .iter()
                .map(CacheEndpointDto::from_endpoint)
                .collect(),
            num_node_groups: record.num_node_groups,
            replicas_per_node_group: record.replicas_per_node_group,
            num_cache_nodes: record.num_cache_nodes,
            auth_token_enabled: record.auth_token_enabled,
            transit_encryption_enabled: record.transit_encryption_enabled,
            status: record.status.clone(),
            nested_container_name: record.nested_container_name.clone(),
        }
    }

    fn into_record(self) -> Result<CacheInstanceRecord, EtherError> {
        let engine = CacheEngine::parse(&self.engine)
            .map_err(|error| EtherError::State(format!("invalid checkpoint engine: {error}")))?;
        Ok(CacheInstanceRecord {
            service: self.service,
            engine,
            engine_version: self.engine_version,
            node_type: self.node_type,
            instance_identifier: self.instance_identifier,
            host: self.host,
            port: self.port,
            endpoints: self
                .endpoints
                .into_iter()
                .map(CacheEndpointDto::into_endpoint)
                .collect(),
            cluster_mode: self.cluster_mode,
            cluster_endpoints: self
                .cluster_endpoints
                .into_iter()
                .map(CacheEndpointDto::into_endpoint)
                .collect(),
            num_node_groups: self.num_node_groups,
            replicas_per_node_group: self.replicas_per_node_group,
            num_cache_nodes: self.num_cache_nodes,
            auth_token_enabled: self.auth_token_enabled,
            transit_encryption_enabled: self.transit_encryption_enabled,
            status: self.status,
            nested_container_name: self.nested_container_name,
        })
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct RdsInstanceRecordDto {
    service: String,
    engine: String,
    engine_version: String,
    instance_class: String,
    allocated_storage: u16,
    instance_identifier: String,
    host: String,
    port: u16,
    database: String,
    user: String,
    status: String,
    nested_container_name: Option<String>,
    #[serde(default)]
    extensions: Vec<String>,
    #[serde(default)]
    init_sql_applied: bool,
}

impl RdsInstanceRecordDto {
    fn from_record(record: &RdsInstanceRecord) -> Self {
        Self {
            service: record.service.clone(),
            engine: record.engine.as_str().to_string(),
            engine_version: record.engine_version.clone(),
            instance_class: record.instance_class.clone(),
            allocated_storage: record.allocated_storage,
            instance_identifier: record.instance_identifier.clone(),
            host: record.host.clone(),
            port: record.port,
            database: record.database.clone(),
            user: record.user.clone(),
            status: record.status.clone(),
            nested_container_name: record.nested_container_name.clone(),
            extensions: record.extensions.clone(),
            init_sql_applied: record.init_sql_applied,
        }
    }

    fn into_record(self) -> Result<RdsInstanceRecord, EtherError> {
        let engine = DatabaseEngine::parse(&self.engine)
            .map_err(|error| EtherError::State(format!("invalid checkpoint engine: {error}")))?;
        Ok(RdsInstanceRecord {
            service: self.service,
            engine,
            engine_version: self.engine_version,
            instance_class: self.instance_class,
            allocated_storage: self.allocated_storage,
            instance_identifier: self.instance_identifier,
            host: self.host,
            port: self.port,
            database: self.database,
            user: self.user,
            status: self.status,
            nested_container_name: self.nested_container_name,
            extensions: self.extensions,
            init_sql_applied: self.init_sql_applied,
        })
    }
}

impl SandboxRecordDto {
    fn from_record(record: &SandboxRecord) -> Self {
        Self {
            schema_version: 1,
            id: record.id.as_str().to_string(),
            state: record.state.as_str().to_string(),
            container_id: record.container_id.clone(),
            container_name: record.container_name.clone(),
            network_id: record.network_id.clone(),
            network_name: record.network_name.clone(),
            endpoint_url: record.endpoint_url.clone(),
            port: record.port,
            image: record.image.clone(),
            started_at_unix_secs: record.started_at_unix_secs,
            updated_at_unix_secs: record.updated_at_unix_secs,
            seeded_buckets: record.seeded_buckets.clone(),
            seeded_tables: record.seeded_tables.clone(),
            warnings: record.warnings.clone(),
            nested_containers: record.nested_containers,
            runtime_socket: record.runtime_socket.clone(),
            database: record
                .database
                .as_ref()
                .map(RdsInstanceRecordDto::from_record),
            redis: record
                .redis
                .as_ref()
                .map(CacheInstanceRecordDto::from_record),
            memcached: record
                .memcached
                .as_ref()
                .map(CacheInstanceRecordDto::from_record),
            resources: ResourcesRecordDto::from_record(&record.resources),
            ecs: EcsRecordDto::from_record(&record.ecs),
            opensearch: record
                .opensearch
                .as_ref()
                .map(OpensearchDomainRecordDto::from_record),
            api_gateway: record
                .api_gateway
                .as_ref()
                .map(ApiGatewayRecordDto::from_record),
            lambda: LambdaRecordDto::from_record(&record.lambda),
        }
    }

    fn into_record(self) -> Result<SandboxRecord, EtherError> {
        let id = SandboxId::new(self.id)?;
        let state = parse_state(&self.state)?;
        let mut record = SandboxRecord::new(id, state);
        record.container_id = self.container_id;
        record.container_name = self.container_name;
        record.network_id = self.network_id;
        record.network_name = self.network_name;
        record.endpoint_url = self.endpoint_url;
        record.port = self.port;
        record.image = self.image;
        record.started_at_unix_secs = self.started_at_unix_secs;
        record.updated_at_unix_secs = self.updated_at_unix_secs;
        record.seeded_buckets = self.seeded_buckets;
        record.seeded_tables = self.seeded_tables;
        record.warnings = self.warnings;
        record.nested_containers = self.nested_containers;
        record.runtime_socket = self.runtime_socket;
        record.database = match self.database {
            Some(database) => Some(database.into_record()?),
            None => None,
        };
        record.redis = match self.redis {
            Some(redis) => Some(redis.into_record()?),
            None => None,
        };
        record.memcached = match self.memcached {
            Some(memcached) => Some(memcached.into_record()?),
            None => None,
        };
        record.resources = self.resources.into_record();
        record.ecs = self.ecs.into_record();
        record.opensearch = self.opensearch.map(OpensearchDomainRecordDto::into_record);
        record.api_gateway = self.api_gateway.map(ApiGatewayRecordDto::into_record);
        record.lambda = self.lambda.into_record();
        Ok(record)
    }
}

fn parse_state(raw: &str) -> Result<SandboxState, EtherError> {
    match raw {
        "DEFINED" => Ok(SandboxState::Defined),
        "RUNNING" => Ok(SandboxState::Running),
        "DEGRADED" => Ok(SandboxState::Degraded),
        "STOPPED" => Ok(SandboxState::Stopped),
        "FAILED" => Ok(SandboxState::Failed),
        other => Err(EtherError::State(format!(
            "unknown sandbox state in checkpoint: {other}"
        ))),
    }
}

pub struct FileSandboxStateRepository {
    root: PathBuf,
}

impl FileSandboxStateRepository {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    fn path(&self, id: &SandboxId) -> PathBuf {
        sandbox_state_path(&self.root, id)
    }
}

impl SandboxStateRepository for FileSandboxStateRepository {
    fn load(&self, id: &SandboxId) -> Result<Option<SandboxRecord>, EtherError> {
        let path = self.path(id);
        match fs::read_to_string(&path) {
            Ok(contents) => {
                let dto: SandboxRecordDto = serde_json::from_str(&contents)
                    .map_err(|error| EtherError::State(format!("{}: {error}", path.display())))?;
                dto.into_record().map(Some)
            }
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
            Err(error) => Err(EtherError::State(format!("{}: {error}", path.display()))),
        }
    }

    fn save(&mut self, record: &SandboxRecord) -> Result<(), EtherError> {
        let path = self.path(&record.id);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| EtherError::State(format!("{}: {error}", parent.display())))?;
        }
        let dto = SandboxRecordDto::from_record(record);
        let serialized =
            serde_json::to_string(&dto).map_err(|error| EtherError::State(error.to_string()))?;
        let temp_path = path.with_extension("json.tmp");
        fs::write(&temp_path, serialized.as_bytes())
            .map_err(|error| EtherError::State(format!("{}: {error}", temp_path.display())))?;
        fs::rename(&temp_path, &path)
            .map_err(|error| EtherError::State(format!("{}: {error}", path.display())))?;
        Ok(())
    }

    fn remove(&mut self, id: &SandboxId) -> Result<(), EtherError> {
        let path = self.path(id);
        match fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
            Err(error) => Err(EtherError::State(format!("{}: {error}", path.display()))),
        }
    }

    fn list(&self) -> Result<Vec<SandboxRecord>, EtherError> {
        let dir = self.root.join(".ether").join("sandboxes");
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(EtherError::State(format!("{}: {error}", dir.display()))),
        };
        let mut records = Vec::new();
        for entry in entries {
            let entry =
                entry.map_err(|error| EtherError::State(format!("{}: {error}", dir.display())))?;
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
                continue;
            }
            let contents = fs::read_to_string(&path)
                .map_err(|error| EtherError::State(format!("{}: {error}", path.display())))?;
            let dto: SandboxRecordDto = serde_json::from_str(&contents)
                .map_err(|error| EtherError::State(format!("{}: {error}", path.display())))?;
            records.push(dto.into_record()?);
        }
        records.sort_by(|left, right| left.id.as_str().cmp(right.id.as_str()));
        Ok(records)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::SandboxState;

    #[test]
    fn file_repository_round_trips_checkpoint_and_lists_sorted() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut repository = FileSandboxStateRepository::new(dir.path());
        let sbx_1 = SandboxId::new("sbx-1").expect("id");
        let sbx_2 = SandboxId::new("sbx-2").expect("id");

        let record = SandboxRecord::new(sbx_1.clone(), SandboxState::Running)
            .with_container("ctr-1", "ether-sandbox-sbx-1-ministack")
            .with_network("net-1", "ether-net-sbx-1")
            .with_endpoint("http://localhost:4566", 4566)
            .with_image("ministackorg/ministack:latest")
            .with_seeding(vec!["bucket".to_string()], vec!["table".to_string()])
            .with_timestamps(Some(10), Some(20));

        repository.save(&record).expect("save record");
        let path = dir.path().join(".ether/sandboxes/sbx-1.json");
        assert!(path.exists());
        let raw = fs::read_to_string(&path).expect("read checkpoint");
        assert!(raw.contains("\"state\":\"RUNNING\""), "{raw}");
        for key in [
            "\"schema_version\":1",
            "\"container_id\":\"ctr-1\"",
            "\"container_name\":\"ether-sandbox-sbx-1-ministack\"",
            "\"network_id\":\"net-1\"",
            "\"network_name\":\"ether-net-sbx-1\"",
            "\"endpoint_url\":\"http://localhost:4566\"",
            "\"port\":4566",
            "\"image\":\"ministackorg/ministack:latest\"",
            "\"started_at_unix_secs\":10",
            "\"updated_at_unix_secs\":20",
            "\"seeded_buckets\":[\"bucket\"]",
            "\"seeded_tables\":[\"table\"]",
        ] {
            assert!(raw.contains(key), "missing {key} in {raw}");
        }

        assert_eq!(repository.load(&sbx_1).expect("load"), Some(record));
        repository
            .save(&SandboxRecord::new(sbx_2.clone(), SandboxState::Stopped))
            .expect("save sbx-2");
        let ids: Vec<String> = repository
            .list()
            .expect("list")
            .into_iter()
            .map(|record| record.id.as_str().to_string())
            .collect();
        assert_eq!(ids, vec!["sbx-1".to_string(), "sbx-2".to_string()]);

        repository.remove(&sbx_1).expect("remove");
        assert!(!path.exists());
        repository.remove(&sbx_1).expect("idempotent remove");
    }

    #[test]
    fn file_repository_round_trips_nested_runtime_fields() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut repository = FileSandboxStateRepository::new(dir.path());
        let record =
            SandboxRecord::new(SandboxId::new("sbx-1").expect("id"), SandboxState::Running)
                .with_nested_runtime(true, Some("/var/run/docker.sock".to_string()))
                .with_warnings(vec!["fallback warning".to_string()]);

        repository.save(&record).expect("save record");
        let path = dir.path().join(".ether/sandboxes/sbx-1.json");
        let raw = fs::read_to_string(&path).expect("read checkpoint");
        assert!(raw.contains("\"nested_containers\":true"), "{raw}");
        assert!(
            raw.contains("\"runtime_socket\":\"/var/run/docker.sock\""),
            "{raw}"
        );
        assert!(raw.contains("\"warnings\":[\"fallback warning\"]"), "{raw}");
        assert_eq!(repository.load(&record.id).expect("load"), Some(record));
    }

    #[test]
    fn file_repository_round_trips_database_record_and_loads_legacy_checkpoint() {
        use crate::domain::DatabaseEngine;

        let dir = tempfile::tempdir().expect("temp dir");
        let mut repository = FileSandboxStateRepository::new(dir.path());
        let id = SandboxId::new("sbx-1").expect("id");
        let database = RdsInstanceRecord {
            service: "postgres".to_string(),
            engine: DatabaseEngine::Postgres,
            engine_version: "16".to_string(),
            instance_class: "db.t3.micro".to_string(),
            allocated_storage: 20,
            instance_identifier: "ether-sbx-1-postgres".to_string(),
            host: "127.0.0.1".to_string(),
            port: 15432,
            database: "ether".to_string(),
            user: "ether".to_string(),
            status: "available".to_string(),
            nested_container_name: Some("ether-rds-ether-sbx-1-postgres".to_string()),
            extensions: vec!["vector".to_string()],
            init_sql_applied: true,
        };
        let record = SandboxRecord::new(id.clone(), SandboxState::Running)
            .with_database(Some(database.clone()));

        repository.save(&record).expect("save record");
        let path = dir.path().join(".ether/sandboxes/sbx-1.json");
        let raw = fs::read_to_string(&path).expect("read checkpoint");
        assert!(raw.contains("\"database\":{"), "{raw}");
        let database_start = raw.find("\"database\":").expect("database key");
        let database_slice = &raw[database_start..];
        let mut cursor = 0usize;
        for key in [
            "\"service\":",
            "\"engine\":",
            "\"engine_version\":",
            "\"instance_class\":",
            "\"allocated_storage\":",
            "\"instance_identifier\":",
            "\"host\":",
            "\"port\":",
            "\"database\":",
            "\"user\":",
            "\"status\":",
            "\"nested_container_name\":",
            "\"extensions\":",
            "\"init_sql_applied\":",
        ] {
            let position = database_slice[cursor..]
                .find(key)
                .unwrap_or_else(|| panic!("missing database key {key} in {database_slice}"));
            cursor += position + key.len();
        }
        assert_eq!(repository.load(&id).expect("load"), Some(record));

        let no_database =
            SandboxRecord::new(SandboxId::new("sbx-2").expect("id"), SandboxState::Running);
        repository.save(&no_database).expect("save no database");
        let raw = fs::read_to_string(dir.path().join(".ether/sandboxes/sbx-2.json"))
            .expect("read checkpoint");
        assert!(!raw.contains("\"database\""), "{raw}");

        let legacy_dir = tempfile::tempdir().expect("legacy dir");
        let legacy_path = legacy_dir.path().join(".ether/sandboxes/sbx-1.json");
        fs::create_dir_all(legacy_path.parent().expect("parent")).expect("create dir");
        fs::write(
            &legacy_path,
            "{\"schema_version\":1,\"id\":\"sbx-1\",\"state\":\"RUNNING\",\"container_id\":null,\"container_name\":null,\"network_id\":null,\"network_name\":null,\"endpoint_url\":null,\"port\":null,\"image\":null,\"started_at_unix_secs\":null,\"updated_at_unix_secs\":null,\"seeded_buckets\":[],\"seeded_tables\":[]}",
        )
        .expect("write legacy");
        let legacy_repository = FileSandboxStateRepository::new(legacy_dir.path());
        let loaded = legacy_repository
            .load(&id)
            .expect("load legacy")
            .expect("legacy record");
        assert_eq!(loaded.database, None);
    }

    #[test]
    fn file_repository_round_trips_cache_records_and_loads_legacy_checkpoint() {
        use crate::domain::{CacheEndpoint, CacheEngine, CacheInstanceRecord};

        let dir = tempfile::tempdir().expect("temp dir");
        let mut repository = FileSandboxStateRepository::new(dir.path());
        let id = SandboxId::new("sbx-1").expect("id");
        let redis = CacheInstanceRecord {
            service: "redis".to_string(),
            engine: CacheEngine::Valkey,
            engine_version: "8.0".to_string(),
            node_type: "cache.t3.micro".to_string(),
            instance_identifier: "ether-sbx-1-redis".to_string(),
            host: "127.0.0.1".to_string(),
            port: 16379,
            endpoints: vec![CacheEndpoint::new("127.0.0.1", 16379)],
            cluster_mode: false,
            cluster_endpoints: Vec::new(),
            num_node_groups: 1,
            replicas_per_node_group: 0,
            num_cache_nodes: 1,
            auth_token_enabled: false,
            transit_encryption_enabled: false,
            status: "available".to_string(),
            nested_container_name: Some("ministack-elasticache-ether-sbx-1-redis".to_string()),
        };
        let memcached = CacheInstanceRecord {
            service: "memcached".to_string(),
            engine: CacheEngine::Memcached,
            engine_version: "1.6.17".to_string(),
            node_type: "cache.t3.micro".to_string(),
            instance_identifier: "ether-sbx-1-memcached".to_string(),
            host: "127.0.0.1".to_string(),
            port: 16380,
            endpoints: vec![CacheEndpoint::new("127.0.0.1", 16380)],
            cluster_mode: false,
            cluster_endpoints: Vec::new(),
            num_node_groups: 1,
            replicas_per_node_group: 0,
            num_cache_nodes: 1,
            auth_token_enabled: false,
            transit_encryption_enabled: false,
            status: "available".to_string(),
            nested_container_name: None,
        };
        let record = SandboxRecord::new(id.clone(), SandboxState::Running)
            .with_redis(Some(redis.clone()))
            .with_memcached(Some(memcached.clone()));

        repository.save(&record).expect("save record");
        let path = dir.path().join(".ether/sandboxes/sbx-1.json");
        let raw = fs::read_to_string(&path).expect("read checkpoint");
        assert!(raw.contains("\"redis\":{"), "{raw}");
        assert!(raw.contains("\"memcached\":{"), "{raw}");
        let redis_start = raw.find("\"redis\":").expect("redis key");
        let redis_slice = &raw[redis_start..];
        let mut cursor = 0usize;
        for key in [
            "\"service\":",
            "\"engine\":",
            "\"engine_version\":",
            "\"node_type\":",
            "\"instance_identifier\":",
            "\"host\":",
            "\"port\":",
            "\"endpoints\":",
            "\"cluster_mode\":",
            "\"cluster_endpoints\":",
            "\"num_node_groups\":",
            "\"replicas_per_node_group\":",
            "\"num_cache_nodes\":",
            "\"auth_token_enabled\":",
            "\"transit_encryption_enabled\":",
            "\"status\":",
            "\"nested_container_name\":",
        ] {
            let position = redis_slice[cursor..]
                .find(key)
                .unwrap_or_else(|| panic!("missing cache key {key} in {redis_slice}"));
            cursor += position + key.len();
        }
        assert_eq!(repository.load(&id).expect("load"), Some(record));

        let no_cache =
            SandboxRecord::new(SandboxId::new("sbx-2").expect("id"), SandboxState::Running);
        repository.save(&no_cache).expect("save no cache");
        let raw = fs::read_to_string(dir.path().join(".ether/sandboxes/sbx-2.json"))
            .expect("read no-cache checkpoint");
        assert!(!raw.contains("\"redis\""), "{raw}");
        assert!(!raw.contains("\"memcached\""), "{raw}");

        let legacy_dir = tempfile::tempdir().expect("legacy dir");
        let legacy_path = legacy_dir.path().join(".ether/sandboxes/sbx-1.json");
        fs::create_dir_all(legacy_path.parent().expect("parent")).expect("create dir");
        fs::write(
            &legacy_path,
            "{\"schema_version\":1,\"id\":\"sbx-1\",\"state\":\"RUNNING\",\"container_id\":null,\"container_name\":null,\"network_id\":null,\"network_name\":null,\"endpoint_url\":null,\"port\":null,\"image\":null,\"started_at_unix_secs\":null,\"updated_at_unix_secs\":null,\"seeded_buckets\":[],\"seeded_tables\":[]}",
        )
        .expect("write legacy");
        let legacy_repository = FileSandboxStateRepository::new(legacy_dir.path());
        let loaded = legacy_repository
            .load(&id)
            .expect("load legacy")
            .expect("legacy record");
        assert_eq!(loaded.redis, None);
        assert_eq!(loaded.memcached, None);
    }

    #[test]
    fn file_repository_round_trips_resource_records_without_secret_values() {
        use crate::domain::{
            EventBusRecord, EventRuleRecord, EventTargetRecord, QueueRecord, ResourcesRecord,
            SecretRecord, SubscriptionRecord, TopicRecord,
        };

        let dir = tempfile::tempdir().expect("temp dir");
        let mut repository = FileSandboxStateRepository::new(dir.path());
        let id = SandboxId::new("sbx-1").expect("id");
        let resources = ResourcesRecord {
            secrets: vec![SecretRecord {
                name: "app/secret".to_string(),
                arn: "arn:aws:secretsmanager:us-east-1:0:secret:app/secret".to_string(),
                description: Some("desc".to_string()),
                local_dummy_credentials: false,
                status: "available".to_string(),
            }],
            queues: vec![QueueRecord {
                name: "q".to_string(),
                queue_url: "http://localhost:4566/0/q".to_string(),
                queue_arn: "arn:aws:sqs:us-east-1:0:q".to_string(),
                fifo: false,
                status: "available".to_string(),
            }],
            topics: vec![TopicRecord {
                name: "t".to_string(),
                topic_arn: "arn:aws:sns:us-east-1:0:t".to_string(),
                status: "available".to_string(),
            }],
            subscriptions: vec![SubscriptionRecord {
                topic: "t".to_string(),
                queue: "q".to_string(),
                subscription_arn: "arn:aws:sns:us-east-1:0:t:1".to_string(),
                raw_message_delivery: true,
                status: "available".to_string(),
            }],
            event_buses: vec![EventBusRecord {
                name: "b".to_string(),
                status: "available".to_string(),
            }],
            event_rules: vec![EventRuleRecord {
                bus: "b".to_string(),
                name: "r".to_string(),
                state: "ENABLED".to_string(),
                status: "available".to_string(),
            }],
            event_targets: vec![EventTargetRecord {
                bus: "b".to_string(),
                rule: "r".to_string(),
                id: "id".to_string(),
                target_arn: "arn:aws:sqs:us-east-1:0:q".to_string(),
                status: "available".to_string(),
            }],
        };
        let record =
            SandboxRecord::new(id.clone(), SandboxState::Running).with_resources(resources.clone());
        repository.save(&record).expect("save record");
        let path = dir.path().join(".ether/sandboxes/sbx-1.json");
        let raw = fs::read_to_string(&path).expect("read checkpoint");
        assert!(raw.contains("\"resources\":{"), "{raw}");
        let resources_start = raw.find("\"resources\":").expect("resources key");
        let slice = &raw[resources_start..];
        let mut cursor = 0usize;
        for key in [
            "\"secrets\":",
            "\"queues\":",
            "\"topics\":",
            "\"subscriptions\":",
            "\"event_buses\":",
            "\"event_rules\":",
            "\"event_targets\":",
        ] {
            let position = slice[cursor..]
                .find(key)
                .unwrap_or_else(|| panic!("missing resources key {key} in {slice}"));
            cursor += position + key.len();
        }
        for key in [
            "\"name\":",
            "\"arn\":",
            "\"description\":",
            "\"local_dummy_credentials\":",
            "\"status\":",
            "\"queue_url\":",
            "\"queue_arn\":",
            "\"fifo\":",
            "\"topic_arn\":",
            "\"raw_message_delivery\":",
            "\"bus\":",
            "\"state\":",
            "\"rule\":",
            "\"id\":",
            "\"target_arn\":",
        ] {
            assert!(slice.contains(key), "missing resource key {key} in {slice}");
        }
        assert_eq!(repository.load(&id).expect("load"), Some(record));

        let mut deleted = resources.clone();
        deleted.mark_deleted();
        let deleted_record =
            SandboxRecord::new(id.clone(), SandboxState::Running).with_resources(deleted);
        repository.save(&deleted_record).expect("save deleted");
        let loaded = repository.load(&id).expect("load").expect("record");
        assert!(loaded.resources.secrets[0].status == "deleted");
        assert!(loaded.resources.event_targets[0].status == "deleted");

        let empty = SandboxRecord::new(SandboxId::new("sbx-2").expect("id"), SandboxState::Stopped);
        repository.save(&empty).expect("save empty");
        let raw = fs::read_to_string(dir.path().join(".ether/sandboxes/sbx-2.json"))
            .expect("read empty checkpoint");
        assert!(!raw.contains("\"resources\""), "{raw}");

        let legacy_dir = tempfile::tempdir().expect("legacy dir");
        let legacy_path = legacy_dir.path().join(".ether/sandboxes/sbx-1.json");
        fs::create_dir_all(legacy_path.parent().expect("parent")).expect("create dir");
        fs::write(
            &legacy_path,
            "{\"schema_version\":1,\"id\":\"sbx-1\",\"state\":\"RUNNING\",\"container_id\":null,\"container_name\":null,\"network_id\":null,\"network_name\":null,\"endpoint_url\":null,\"port\":null,\"image\":null,\"started_at_unix_secs\":null,\"updated_at_unix_secs\":null,\"seeded_buckets\":[],\"seeded_tables\":[]}",
        )
        .expect("write legacy");
        let legacy_repository = FileSandboxStateRepository::new(legacy_dir.path());
        let loaded = legacy_repository
            .load(&id)
            .expect("load legacy")
            .expect("legacy record");
        assert!(loaded.resources.is_empty());
    }

    #[test]
    fn file_repository_round_trips_ecs_records_and_legacy_shape() {
        use crate::domain::{
            EcsClusterRecord, EcsContainerRecord, EcsPortRecord, EcsRecord, EcsServiceRecord,
            EcsTaskDefinitionRecord, EcsTaskRecord,
        };
        let dir = tempfile::tempdir().expect("temp dir");
        let mut repository = FileSandboxStateRepository::new(dir.path());
        let id = SandboxId::new("sbx-1").expect("id");
        let ecs = EcsRecord {
            cluster: Some(EcsClusterRecord {
                name: "cluster".to_string(),
                arn: "cluster-arn".to_string(),
                status: "available".to_string(),
            }),
            task_definitions: vec![EcsTaskDefinitionRecord {
                family: "web".to_string(),
                revision: 2,
                arn: "td-arn".to_string(),
                status: "available".to_string(),
            }],
            services: vec![EcsServiceRecord {
                family: "web".to_string(),
                name: "web".to_string(),
                arn: "svc-arn".to_string(),
                task_definition: "td-arn".to_string(),
                desired_count: 1,
                running_count: 1,
                pending_count: 0,
                status: "available".to_string(),
            }],
            tasks: vec![EcsTaskRecord {
                family: "web".to_string(),
                arn: "task-arn".to_string(),
                task_definition: "td-arn".to_string(),
                service_arn: Some("svc-arn".to_string()),
                last_status: "RUNNING".to_string(),
                desired_status: "RUNNING".to_string(),
                status: "available".to_string(),
                containers: vec![EcsContainerRecord {
                    name: "web".to_string(),
                    image: "redis:7-alpine".to_string(),
                    arn: Some("container-arn".to_string()),
                    runtime_id: Some("runtime-1".to_string()),
                    last_status: "RUNNING".to_string(),
                    health_status: Some("UNKNOWN".to_string()),
                    exit_code: None,
                    private_ip: None,
                    ports: vec![EcsPortRecord {
                        container_port: 18080,
                        host_port: Some(18080),
                        url: Some("http://127.0.0.1:18080".to_string()),
                    }],
                }],
            }],
        };
        let record = SandboxRecord::new(id.clone(), SandboxState::Running).with_ecs(ecs.clone());
        repository.save(&record).expect("save");
        let raw = fs::read_to_string(dir.path().join(".ether/sandboxes/sbx-1.json"))
            .expect("read checkpoint");
        assert!(raw.contains("\"ecs\":{"), "{raw}");
        assert!(raw.contains("\"cluster\":{\"name\":\"cluster\",\"arn\":\"cluster-arn\",\"status\":\"available\"}"), "{raw}");
        assert!(raw.contains("\"task_definitions\":[{\"family\":\"web\",\"revision\":2,\"arn\":\"td-arn\",\"status\":\"available\"}]"), "{raw}");
        assert!(raw.contains("\"services\":[{\"family\":\"web\",\"name\":\"web\",\"arn\":\"svc-arn\",\"task_definition\":\"td-arn\",\"desired_count\":1,\"running_count\":1,\"pending_count\":0,\"status\":\"available\"}]"), "{raw}");
        assert!(raw.contains("\"tasks\":[{\"family\":\"web\",\"arn\":\"task-arn\",\"task_definition\":\"td-arn\",\"service_arn\":\"svc-arn\",\"last_status\":\"RUNNING\",\"desired_status\":\"RUNNING\",\"status\":\"available\",\"containers\":[{\"name\":\"web\",\"image\":\"redis:7-alpine\",\"arn\":\"container-arn\",\"runtime_id\":\"runtime-1\",\"last_status\":\"RUNNING\",\"health_status\":\"UNKNOWN\",\"exit_code\":null,\"private_ip\":null,\"ports\":[{\"container_port\":18080,\"host_port\":18080,\"url\":\"http://127.0.0.1:18080\"}]}]}]"), "{raw}");
        assert_eq!(repository.load(&id).expect("load"), Some(record));

        let mut deleted = ecs.clone();
        deleted.mark_deleted();
        let deleted_record =
            SandboxRecord::new(id.clone(), SandboxState::Stopped).with_ecs(deleted);
        repository.save(&deleted_record).expect("save deleted");
        let loaded = repository.load(&id).expect("load").expect("record");
        assert_eq!(
            loaded.ecs.cluster.as_ref().map(|c| c.status.as_str()),
            Some("deleted")
        );
        assert_eq!(loaded.ecs.tasks[0].status, "deleted");

        let mut failed = ecs;
        failed.mark_failed();
        let failed_record =
            SandboxRecord::new(SandboxId::new("sbx-2").expect("id"), SandboxState::Failed)
                .with_ecs(failed);
        repository.save(&failed_record).expect("save failed");
        let loaded = repository
            .load(&SandboxId::new("sbx-2").expect("id"))
            .expect("load")
            .expect("record");
        assert_eq!(
            loaded.ecs.cluster.as_ref().map(|c| c.status.as_str()),
            Some("failed")
        );

        let empty_id = SandboxId::new("sbx-3").expect("id");
        repository
            .save(&SandboxRecord::new(empty_id.clone(), SandboxState::Stopped))
            .expect("save empty");
        let raw =
            fs::read_to_string(dir.path().join(".ether/sandboxes/sbx-3.json")).expect("read empty");
        assert!(!raw.contains("\"ecs\""), "{raw}");

        let legacy_dir = tempfile::tempdir().expect("legacy dir");
        let legacy_path = legacy_dir.path().join(".ether/sandboxes/sbx-1.json");
        fs::create_dir_all(legacy_path.parent().expect("parent")).expect("create dir");
        fs::write(
            &legacy_path,
            "{\"schema_version\":1,\"id\":\"sbx-1\",\"state\":\"RUNNING\",\"container_id\":null,\"container_name\":null,\"network_id\":null,\"network_name\":null,\"endpoint_url\":null,\"port\":null,\"image\":null,\"started_at_unix_secs\":null,\"updated_at_unix_secs\":null,\"seeded_buckets\":[],\"seeded_tables\":[]}",
        )
        .expect("write legacy");
        let legacy_repository = FileSandboxStateRepository::new(legacy_dir.path());
        let loaded = legacy_repository
            .load(&id)
            .expect("load legacy")
            .expect("legacy record");
        assert!(loaded.ecs.is_empty());
    }

    #[test]
    fn file_repository_round_trips_service_mesh_records_and_legacy_checkpoint() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut repository = FileSandboxStateRepository::new(dir.path());
        let sbx = SandboxId::new("svcmesh").expect("id");
        let secret_value = "secret-lambda-env-value";
        let zip_bytes = b"PK\x03\x04zip-bytes-payload";
        let mut record = SandboxRecord::new(sbx.clone(), SandboxState::Running);
        record.opensearch = Some(OpensearchDomainRecord {
            domain_name: "ether-svcmesh-search".to_string(),
            engine_version: "OpenSearch_2.15".to_string(),
            instance_type: "t3.small.search".to_string(),
            instance_count: 1,
            endpoint_url: "http://127.0.0.1:14771".to_string(),
            dashboards_url: Some("http://127.0.0.1:15801".to_string()),
            endpoint: Some("127.0.0.1:9200".to_string()),
            dashboard_endpoint: Some("127.0.0.1:5601".to_string()),
            arn: Some("arn:aws:es:us-east-1:000000000000:domain/ether-svcmesh-search".to_string()),
            status: "available".to_string(),
            nested_container_name: Some("ministack-opensearch-ether-svcmesh-search".to_string()),
        });
        record.api_gateway = Some(ApiGatewayRecord {
            api_id: "0123abcd".to_string(),
            name: "ether-svcmesh-api".to_string(),
            stage_name: "dev".to_string(),
            base_url: "http://localhost:4566/_aws/execute-api/0123abcd/dev".to_string(),
            api_endpoint: Some("http://localhost:4566".to_string()),
            routes: vec![ApiGatewayRouteRecord {
                route_key: "GET /hello".to_string(),
                path: "/hello".to_string(),
                url: "http://localhost:4566/_aws/execute-api/0123abcd/dev/hello".to_string(),
                lambda: Some("echo".to_string()),
                uri: None,
                integration_id: "integ-1".to_string(),
                route_id: "route-1".to_string(),
                status: "available".to_string(),
            }],
            status: "available".to_string(),
        });
        record.lambda = LambdaRecord {
            functions: vec![LambdaFunctionRecord {
                name: "echo".to_string(),
                arn: "arn:aws:lambda:us-east-1:000000000000:function:echo".to_string(),
                package_type: "Zip".to_string(),
                runtime: Some("python3.12".to_string()),
                handler: Some("index.handler".to_string()),
                memory_mb: 128,
                timeout_seconds: 3,
                role_arn: "arn:aws:iam::000000000000:role/ether-lambda".to_string(),
                status: "available".to_string(),
            }],
        };
        repository.save(&record).expect("save");
        let path = dir.path().join(".ether/sandboxes/svcmesh.json");
        let raw = fs::read_to_string(&path).expect("read raw");
        assert!(raw.contains("\"opensearch\":{"), "{raw}");
        assert!(raw.contains("\"api_gateway\":{"), "{raw}");
        assert!(raw.contains("\"lambda\":{"), "{raw}");
        assert!(!raw.contains(secret_value), "{raw}");
        let zip_text = String::from_utf8_lossy(zip_bytes).into_owned();
        assert!(!raw.contains(&zip_text), "{raw}");
        assert!(!raw.contains("zip-bytes-payload"), "{raw}");
        let loaded = repository.load(&sbx).expect("load").expect("record");
        assert_eq!(loaded, record);

        let legacy_dir = tempfile::tempdir().expect("legacy dir");
        let legacy_path = legacy_dir.path().join(".ether/sandboxes/legacy.json");
        fs::create_dir_all(legacy_path.parent().expect("parent")).expect("create dir");
        fs::write(
            &legacy_path,
            "{\"schema_version\":1,\"id\":\"legacy\",\"state\":\"STOPPED\",\"container_id\":null,\"container_name\":null,\"network_id\":null,\"network_name\":null,\"endpoint_url\":null,\"port\":null,\"image\":null,\"started_at_unix_secs\":null,\"updated_at_unix_secs\":null,\"seeded_buckets\":[],\"seeded_tables\":[]}",
        )
        .expect("write legacy");
        let legacy_repository = FileSandboxStateRepository::new(legacy_dir.path());
        let loaded = legacy_repository
            .load(&SandboxId::new("legacy").expect("legacy id"))
            .expect("load legacy")
            .expect("legacy record");
        assert!(loaded.opensearch.is_none());
        assert!(loaded.api_gateway.is_none());
        assert!(loaded.lambda.is_empty());

        let empty_dir = tempfile::tempdir().expect("empty dir");
        let mut empty_repository = FileSandboxStateRepository::new(empty_dir.path());
        let empty_id = SandboxId::new("empty").expect("id");
        empty_repository
            .save(&SandboxRecord::new(empty_id, SandboxState::Stopped))
            .expect("save empty");
        let raw = fs::read_to_string(empty_dir.path().join(".ether/sandboxes/empty.json"))
            .expect("read empty");
        assert!(!raw.contains("\"opensearch\""), "{raw}");
        assert!(!raw.contains("\"api_gateway\""), "{raw}");
        assert!(!raw.contains("\"lambda\""), "{raw}");
    }
}
