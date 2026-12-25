use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crate::domain::{
    ApiGatewayApiInstance, ApiGatewayIntegrationInstance, ApiGatewayIntegrationRequest,
    ApiGatewayProvisionRequest, ApiGatewayRouteInstance, ApiGatewayRouteRequest,
    ApiGatewayStageInstance, CacheEndpoint, CacheInstance, CacheProvisionRequest,
    ContainerInstance, ContainerSpec, ContainerStatus, EcsClusterInstance,
    EcsContainerDefinitionRequest, EcsContainerInstance, EcsLaunchRequest, EcsNetworkMode,
    EcsPortBinding, EcsServiceInstance, EcsTaskDefinitionInstance, EcsTaskDefinitionRequest,
    EcsTaskInstance, EtherError, EventBusInstance, EventBusRequest, EventRuleInstance,
    EventRuleRequest, EventTargetInstance, EventTargetRequest, ExecuteSqlRequest, ImageInfo,
    LambdaFunctionInstance, LambdaFunctionRequest, LambdaInvokeResult, LifecycleEvent,
    LifecycleEventKind, NestedContainerSupport, NetworkId, NetworkStatus, OpensearchDomain,
    OpensearchProvisionRequest, PruneReport, QueueInstance, QueueRequest, RdsInstance,
    RdsProvisionRequest, RuntimeCapabilities, RuntimeHealthReport, RuntimeSocketMount,
    RuntimeStatus, SandboxId, SandboxRecord, SecretInstance, SecretRequest, SubscriptionInstance,
    SubscriptionRequest, TopicInstance, TopicRequest, VolumeStatus, MINISTACK_SOCKET_TARGET,
};
use crate::ports::{
    Clock, CloudProvisioner, ContainerRuntime, EventSink, SandboxStateRepository, WorkspaceFiles,
};

pub fn block_on<F: std::future::Future>(future: F) -> F::Output {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .expect("current-thread runtime")
        .block_on(future)
}

#[derive(Debug, Clone, Default)]
pub struct CallLog {
    calls: Arc<Mutex<Vec<String>>>,
}

impl CallLog {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&self, call: impl Into<String>) {
        self.calls
            .lock()
            .expect("call log mutex poisoned")
            .push(call.into());
    }

    pub fn snapshot(&self) -> Vec<String> {
        self.calls.lock().expect("call log mutex poisoned").clone()
    }
}

#[derive(Debug, Clone)]
enum NestedSupportFixture {
    Supported(RuntimeSocketMount),
    Unsupported(String),
    SocketPermissionDenied(String),
    Runtime(String),
}

pub struct RecordingRuntime {
    calls: CallLog,
    capabilities: RuntimeCapabilities,
    health: RuntimeHealthReport,
    network_id: NetworkId,
    inspect_status: Option<ContainerStatus>,
    list_statuses: Arc<Mutex<Vec<ContainerStatus>>>,
    network_statuses: Arc<Mutex<Vec<NetworkStatus>>>,
    volume_statuses: Arc<Mutex<Vec<VolumeStatus>>>,
    prune_report: PruneReport,
    prune_network_ids: Vec<NetworkId>,
    nested_support: NestedSupportFixture,
    list_error_call: Option<usize>,
    list_calls: Arc<Mutex<usize>>,
    list_networks_error: Option<String>,
    list_volumes_error: Option<String>,
    remove_container_error: Option<String>,
    remove_network_error: Option<String>,
    remove_volume_error: Option<String>,
    captured_spec: Arc<Mutex<Option<ContainerSpec>>>,
    captured_network_labels: Arc<Mutex<Option<BTreeMap<String, String>>>>,
}

impl RecordingRuntime {
    pub fn new(calls: CallLog) -> Self {
        let health = RuntimeHealthReport::new(
            RuntimeStatus::Ok,
            "fake-runtime",
            Some("1.2.3".to_string()),
            Some("/tmp/fake-runtime.sock".to_string()),
            true,
            "x86_64",
            "linux",
            Vec::new(),
        )
        .expect("valid default runtime health");
        Self {
            calls,
            capabilities: RuntimeCapabilities::new("fake-runtime", Some("1.2.3".to_string()), true)
                .expect("valid default capabilities"),
            health,
            network_id: NetworkId::new("fake-network-id").expect("valid network id"),
            inspect_status: None,
            list_statuses: Arc::new(Mutex::new(Vec::new())),
            network_statuses: Arc::new(Mutex::new(Vec::new())),
            volume_statuses: Arc::new(Mutex::new(Vec::new())),
            prune_report: PruneReport::new(Vec::new()),
            prune_network_ids: Vec::new(),
            nested_support: NestedSupportFixture::Supported(
                RuntimeSocketMount::new("/tmp/fake-runtime.sock", MINISTACK_SOCKET_TARGET, false)
                    .expect("valid default nested socket mount"),
            ),
            list_error_call: None,
            list_calls: Arc::new(Mutex::new(0)),
            list_networks_error: None,
            list_volumes_error: None,
            remove_container_error: None,
            remove_network_error: None,
            remove_volume_error: None,
            captured_spec: Arc::new(Mutex::new(None)),
            captured_network_labels: Arc::new(Mutex::new(None)),
        }
    }

    pub fn with_list_error_on_call(mut self, call_index: usize) -> Self {
        self.list_error_call = Some(call_index);
        self
    }

    pub fn with_list_networks_error(mut self, error: impl Into<String>) -> Self {
        self.list_networks_error = Some(error.into());
        self
    }

    pub fn with_list_volumes_error(mut self, error: impl Into<String>) -> Self {
        self.list_volumes_error = Some(error.into());
        self
    }

    pub fn with_remove_container_error(mut self, error: impl Into<String>) -> Self {
        self.remove_container_error = Some(error.into());
        self
    }

    pub fn with_remove_network_error(mut self, error: impl Into<String>) -> Self {
        self.remove_network_error = Some(error.into());
        self
    }

    pub fn with_remove_volume_error(mut self, error: impl Into<String>) -> Self {
        self.remove_volume_error = Some(error.into());
        self
    }

    pub fn with_nested_mount(mut self, mount: RuntimeSocketMount) -> Self {
        self.nested_support = NestedSupportFixture::Supported(mount);
        self
    }

    pub fn with_unsupported_nested(mut self, warning: impl Into<String>) -> Self {
        self.nested_support = NestedSupportFixture::Unsupported(warning.into());
        self
    }

    pub fn with_nested_error(mut self, error: EtherError) -> Self {
        self.nested_support = match error {
            EtherError::SocketPermissionDenied(detail) => {
                NestedSupportFixture::SocketPermissionDenied(detail)
            }
            other => NestedSupportFixture::Runtime(other.to_string()),
        };
        self
    }

    pub fn with_inspect(mut self, status: Option<ContainerStatus>) -> Self {
        self.inspect_status = status;
        self
    }

    pub fn with_list_containers(mut self, statuses: Vec<ContainerStatus>) -> Self {
        self.list_statuses = Arc::new(Mutex::new(statuses));
        self
    }

    pub fn with_list_networks(mut self, networks: Vec<NetworkStatus>) -> Self {
        self.network_statuses = Arc::new(Mutex::new(networks));
        self
    }

    pub fn with_list_volumes(mut self, volumes: Vec<VolumeStatus>) -> Self {
        self.volume_statuses = Arc::new(Mutex::new(volumes));
        self
    }

    pub fn with_prune_report(mut self, report: PruneReport) -> Self {
        self.prune_report = report;
        self
    }

    pub fn with_prune_networks(mut self, networks: Vec<NetworkId>) -> Self {
        self.prune_network_ids = networks;
        self
    }

    pub fn captured_spec(&self) -> Option<ContainerSpec> {
        self.captured_spec
            .lock()
            .expect("spec mutex poisoned")
            .clone()
    }

    pub fn captured_network_labels(&self) -> Option<BTreeMap<String, String>> {
        self.captured_network_labels
            .lock()
            .expect("network labels mutex poisoned")
            .clone()
    }
}

#[async_trait::async_trait]
impl ContainerRuntime for RecordingRuntime {
    fn capabilities(&self) -> Result<RuntimeCapabilities, EtherError> {
        Ok(self.capabilities.clone())
    }

    async fn probe_health(&self) -> Result<RuntimeHealthReport, EtherError> {
        self.calls.push("runtime.probe_health");
        Ok(self.health.clone())
    }

    fn nested_container_support(&self) -> Result<NestedContainerSupport, EtherError> {
        match &self.nested_support {
            NestedSupportFixture::Supported(mount) => {
                Ok(NestedContainerSupport::Supported(mount.clone()))
            }
            NestedSupportFixture::Unsupported(warning) => {
                Ok(NestedContainerSupport::unsupported(warning.clone()))
            }
            NestedSupportFixture::SocketPermissionDenied(detail) => {
                Err(EtherError::SocketPermissionDenied(detail.clone()))
            }
            NestedSupportFixture::Runtime(detail) => Err(EtherError::Runtime(detail.clone())),
        }
    }

    async fn ensure_image(&self, image: &str) -> Result<ImageInfo, EtherError> {
        self.calls.push(format!("runtime.ensure_image:{image}"));
        Ok(ImageInfo::new(image, Some("fake-image-id".to_string())))
    }

    async fn ensure_network(
        &self,
        name: &str,
        labels: &BTreeMap<String, String>,
    ) -> Result<NetworkId, EtherError> {
        self.calls.push(format!("runtime.ensure_network:{name}"));
        *self
            .captured_network_labels
            .lock()
            .expect("network labels mutex poisoned") = Some(labels.clone());
        Ok(self.network_id.clone())
    }

    async fn remove_network(&self, name: &str) -> Result<(), EtherError> {
        self.calls.push(format!("runtime.remove_network:{name}"));
        if let Some(error) = &self.remove_network_error {
            return Err(EtherError::Runtime(error.clone()));
        }
        self.network_statuses
            .lock()
            .expect("networks mutex poisoned")
            .retain(|network| network.name != name && network.id != name);
        Ok(())
    }

    async fn start_container(&self, spec: &ContainerSpec) -> Result<ContainerInstance, EtherError> {
        self.calls
            .push(format!("runtime.start_container:{}", spec.name));
        *self.captured_spec.lock().expect("spec mutex poisoned") = Some(spec.clone());
        Ok(ContainerInstance::new(
            "fake-container-id",
            spec.name.clone(),
            spec.image.clone(),
        ))
    }

    async fn inspect_container(
        &self,
        name_or_id: &str,
    ) -> Result<Option<ContainerStatus>, EtherError> {
        self.calls
            .push(format!("runtime.inspect_container:{name_or_id}"));
        Ok(self.inspect_status.clone())
    }

    async fn list_containers(&self) -> Result<Vec<ContainerStatus>, EtherError> {
        self.calls.push("runtime.list_containers");
        let index = {
            let mut guard = self.list_calls.lock().expect("list calls mutex poisoned");
            let index = *guard;
            *guard += 1;
            index
        };
        if self.list_error_call == Some(index) {
            return Err(EtherError::Runtime("list containers failed".to_string()));
        }
        Ok(self
            .list_statuses
            .lock()
            .expect("containers mutex poisoned")
            .clone())
    }

    async fn stop_and_remove_container(&self, name_or_id: &str) -> Result<(), EtherError> {
        self.calls
            .push(format!("runtime.stop_and_remove_container:{name_or_id}"));
        if let Some(error) = &self.remove_container_error {
            return Err(EtherError::Runtime(error.clone()));
        }
        self.list_statuses
            .lock()
            .expect("containers mutex poisoned")
            .retain(|status| {
                let normalized = status.name.trim_start_matches('/');
                normalized != name_or_id.trim_start_matches('/') && status.id != name_or_id
            });
        Ok(())
    }

    async fn prune_by_label(&self, label_filter: &str) -> Result<PruneReport, EtherError> {
        self.calls
            .push(format!("runtime.prune_by_label:{label_filter}"));
        Ok(self.prune_report.clone())
    }

    async fn prune_networks_by_label(
        &self,
        label_filter: &str,
    ) -> Result<Vec<NetworkId>, EtherError> {
        self.calls
            .push(format!("runtime.prune_networks_by_label:{label_filter}"));
        Ok(self.prune_network_ids.clone())
    }

    async fn list_networks(&self) -> Result<Vec<NetworkStatus>, EtherError> {
        self.calls.push("runtime.list_networks");
        if let Some(error) = &self.list_networks_error {
            return Err(EtherError::Runtime(error.clone()));
        }
        Ok(self
            .network_statuses
            .lock()
            .expect("networks mutex poisoned")
            .clone())
    }

    async fn list_volumes(&self) -> Result<Vec<VolumeStatus>, EtherError> {
        self.calls.push("runtime.list_volumes");
        if let Some(error) = &self.list_volumes_error {
            return Err(EtherError::Runtime(error.clone()));
        }
        Ok(self
            .volume_statuses
            .lock()
            .expect("volumes mutex poisoned")
            .clone())
    }

    async fn remove_volume(&self, name: &str) -> Result<(), EtherError> {
        self.calls.push(format!("runtime.remove_volume:{name}"));
        if let Some(error) = &self.remove_volume_error {
            return Err(EtherError::Runtime(error.clone()));
        }
        self.volume_statuses
            .lock()
            .expect("volumes mutex poisoned")
            .retain(|volume| volume.name != name);
        Ok(())
    }
}

pub struct RecordingRepository {
    calls: CallLog,
    records: Vec<SandboxRecord>,
}

impl RecordingRepository {
    pub fn new(calls: CallLog) -> Self {
        Self {
            calls,
            records: Vec::new(),
        }
    }

    pub fn with_records(mut self, records: Vec<SandboxRecord>) -> Self {
        self.records = records;
        self
    }
}

impl SandboxStateRepository for RecordingRepository {
    fn load(&self, id: &SandboxId) -> Result<Option<SandboxRecord>, EtherError> {
        Ok(self.records.iter().find(|record| &record.id == id).cloned())
    }

    fn save(&mut self, record: &SandboxRecord) -> Result<(), EtherError> {
        self.calls.push("repo.save");
        self.records.retain(|existing| existing.id != record.id);
        self.records.push(record.clone());
        Ok(())
    }

    fn remove(&mut self, id: &SandboxId) -> Result<(), EtherError> {
        self.calls.push(format!("repo.remove:{}", id.as_str()));
        self.records.retain(|record| &record.id != id);
        Ok(())
    }

    fn list(&self) -> Result<Vec<SandboxRecord>, EtherError> {
        Ok(self.records.clone())
    }
}

pub struct RecordingEventSink {
    calls: CallLog,
    events: Arc<Mutex<Vec<LifecycleEvent>>>,
}

impl RecordingEventSink {
    pub fn new(calls: CallLog) -> Self {
        Self {
            calls,
            events: Arc::new(Mutex::new(Vec::new())),
        }
    }

    pub fn events(&self) -> Vec<LifecycleEvent> {
        self.events.lock().expect("events mutex poisoned").clone()
    }
}

impl EventSink for RecordingEventSink {
    fn emit(&mut self, event: &LifecycleEvent) -> Result<(), EtherError> {
        self.events
            .lock()
            .expect("events mutex poisoned")
            .push(event.clone());
        let call = if event.kind == LifecycleEventKind::SandboxPruned {
            format!("events.emit:SANDBOX_PRUNED:{}", event.sandbox_id.as_str())
        } else {
            format!("events.emit:{}", event.kind.as_str())
        };
        self.calls.push(call);
        Ok(())
    }
}

pub struct RecordingCloudProvisioner {
    calls: CallLog,
    healthy: bool,
    ready_error: Option<String>,
    failing_bucket: Option<String>,
    failing_table: Option<String>,
    rds_instance: Option<RdsInstance>,
    rds_ready_error: Option<String>,
    rds_ensure_error: Option<String>,
    rds_delete_error: Option<String>,
    rds_describe_result: Option<Option<RdsInstance>>,
    rds_sql_error: Option<String>,
    captured_rds_requests: Arc<Mutex<Vec<RdsProvisionRequest>>>,
    cache_instance: Option<CacheInstance>,
    cache_ready_error: Option<String>,
    cache_ensure_error: Option<String>,
    cache_delete_error: Option<String>,
    cache_describe_result: Option<Option<CacheInstance>>,
    captured_cache_requests: Arc<Mutex<Vec<CacheProvisionRequest>>>,
    resource_ensure_error: Option<(String, String)>,
    resource_delete_error: Option<(String, String)>,
    resource_delete_not_found: bool,
    captured_secret_requests: Arc<Mutex<Vec<SecretRequest>>>,
    captured_queue_requests: Arc<Mutex<Vec<QueueRequest>>>,
    captured_topic_requests: Arc<Mutex<Vec<TopicRequest>>>,
    captured_subscription_requests: Arc<Mutex<Vec<SubscriptionRequest>>>,
    captured_event_bus_requests: Arc<Mutex<Vec<EventBusRequest>>>,
    captured_event_rule_requests: Arc<Mutex<Vec<EventRuleRequest>>>,
    captured_event_target_requests: Arc<Mutex<Vec<EventTargetRequest>>>,
    ecs_ensure_error: Option<(String, String)>,
    ecs_launch_error: Option<(String, String)>,
    ecs_wait_error: Option<String>,
    ecs_delete_error: Option<(String, String)>,
    ecs_delete_not_found: bool,
    ecs_tasks: Option<Vec<EcsTaskInstance>>,
    captured_ecs_task_definition_requests: Arc<Mutex<Vec<EcsTaskDefinitionRequest>>>,
    captured_ecs_launch_requests: Arc<Mutex<Vec<EcsLaunchRequest>>>,
    captured_ecs_cluster_names: Arc<Mutex<Vec<String>>>,
    captured_ecs_deletes: Arc<Mutex<Vec<String>>>,
    opensearch_domain: Option<OpensearchDomain>,
    opensearch_ensure_error: Option<String>,
    opensearch_ready_error: Option<String>,
    opensearch_health_error: Option<String>,
    opensearch_delete_error: Option<String>,
    opensearch_describe_result: Option<Option<OpensearchDomain>>,
    opensearch_describe_error: Option<String>,
    captured_opensearch_requests: Arc<Mutex<Vec<OpensearchProvisionRequest>>>,
    lambda_function: Option<LambdaFunctionInstance>,
    lambda_ensure_error: Option<String>,
    lambda_active_error: Option<String>,
    lambda_invoke_error: Option<String>,
    lambda_invoke_result: Option<LambdaInvokeResult>,
    lambda_delete_error: Option<String>,
    captured_lambda_requests: Arc<Mutex<Vec<LambdaFunctionRequest>>>,
    captured_lambda_invocations: Arc<Mutex<Vec<(String, String)>>>,
    api_gateway_api: Option<ApiGatewayApiInstance>,
    api_gateway_api_error: Option<String>,
    api_gateway_integration_error: Option<String>,
    api_gateway_route_error: Option<String>,
    api_gateway_stage_error: Option<String>,
    api_gateway_wait_error: Option<String>,
    api_gateway_delete_error: Option<String>,
    captured_api_gateway_api_requests: Arc<Mutex<Vec<ApiGatewayProvisionRequest>>>,
    captured_api_gateway_integration_requests: Arc<Mutex<Vec<ApiGatewayIntegrationRequest>>>,
    captured_api_gateway_route_requests: Arc<Mutex<Vec<ApiGatewayRouteRequest>>>,
    captured_api_gateway_stage_requests: Arc<Mutex<Vec<(String, String)>>>,
}

impl RecordingCloudProvisioner {
    pub fn new(calls: CallLog) -> Self {
        Self {
            calls,
            healthy: true,
            ready_error: None,
            failing_bucket: None,
            failing_table: None,
            rds_instance: None,
            rds_ready_error: None,
            rds_ensure_error: None,
            rds_delete_error: None,
            rds_describe_result: None,
            rds_sql_error: None,
            captured_rds_requests: Arc::new(Mutex::new(Vec::new())),
            cache_instance: None,
            cache_ready_error: None,
            cache_ensure_error: None,
            cache_delete_error: None,
            cache_describe_result: None,
            captured_cache_requests: Arc::new(Mutex::new(Vec::new())),
            resource_ensure_error: None,
            resource_delete_error: None,
            resource_delete_not_found: false,
            captured_secret_requests: Arc::new(Mutex::new(Vec::new())),
            captured_queue_requests: Arc::new(Mutex::new(Vec::new())),
            captured_topic_requests: Arc::new(Mutex::new(Vec::new())),
            captured_subscription_requests: Arc::new(Mutex::new(Vec::new())),
            captured_event_bus_requests: Arc::new(Mutex::new(Vec::new())),
            captured_event_rule_requests: Arc::new(Mutex::new(Vec::new())),
            captured_event_target_requests: Arc::new(Mutex::new(Vec::new())),
            ecs_ensure_error: None,
            ecs_launch_error: None,
            ecs_wait_error: None,
            ecs_delete_error: None,
            ecs_delete_not_found: false,
            ecs_tasks: None,
            captured_ecs_task_definition_requests: Arc::new(Mutex::new(Vec::new())),
            captured_ecs_launch_requests: Arc::new(Mutex::new(Vec::new())),
            captured_ecs_cluster_names: Arc::new(Mutex::new(Vec::new())),
            captured_ecs_deletes: Arc::new(Mutex::new(Vec::new())),
            opensearch_domain: None,
            opensearch_ensure_error: None,
            opensearch_ready_error: None,
            opensearch_health_error: None,
            opensearch_delete_error: None,
            opensearch_describe_result: None,
            opensearch_describe_error: None,
            captured_opensearch_requests: Arc::new(Mutex::new(Vec::new())),
            lambda_function: None,
            lambda_ensure_error: None,
            lambda_active_error: None,
            lambda_invoke_error: None,
            lambda_invoke_result: None,
            lambda_delete_error: None,
            captured_lambda_requests: Arc::new(Mutex::new(Vec::new())),
            captured_lambda_invocations: Arc::new(Mutex::new(Vec::new())),
            api_gateway_api: None,
            api_gateway_api_error: None,
            api_gateway_integration_error: None,
            api_gateway_route_error: None,
            api_gateway_stage_error: None,
            api_gateway_wait_error: None,
            api_gateway_delete_error: None,
            captured_api_gateway_api_requests: Arc::new(Mutex::new(Vec::new())),
            captured_api_gateway_integration_requests: Arc::new(Mutex::new(Vec::new())),
            captured_api_gateway_route_requests: Arc::new(Mutex::new(Vec::new())),
            captured_api_gateway_stage_requests: Arc::new(Mutex::new(Vec::new())),
        }
    }

    pub fn with_healthy(mut self, healthy: bool) -> Self {
        self.healthy = healthy;
        self
    }

    pub fn with_ready_error(mut self, error: impl Into<String>) -> Self {
        self.ready_error = Some(error.into());
        self
    }

    pub fn with_failing_bucket(mut self, bucket: impl Into<String>) -> Self {
        self.failing_bucket = Some(bucket.into());
        self
    }

    pub fn with_failing_table(mut self, table: impl Into<String>) -> Self {
        self.failing_table = Some(table.into());
        self
    }

    pub fn with_rds_instance(mut self, instance: RdsInstance) -> Self {
        self.rds_instance = Some(instance);
        self
    }

    pub fn with_rds_ready_error(mut self, error: impl Into<String>) -> Self {
        self.rds_ready_error = Some(error.into());
        self
    }

    pub fn with_rds_ensure_error(mut self, error: impl Into<String>) -> Self {
        self.rds_ensure_error = Some(error.into());
        self
    }

    pub fn with_rds_delete_error(mut self, error: impl Into<String>) -> Self {
        self.rds_delete_error = Some(error.into());
        self
    }

    pub fn with_rds_describe_result(mut self, result: Option<RdsInstance>) -> Self {
        self.rds_describe_result = Some(result);
        self
    }

    pub fn with_rds_sql_error(mut self, error: impl Into<String>) -> Self {
        self.rds_sql_error = Some(error.into());
        self
    }

    pub fn captured_rds_requests(&self) -> Vec<RdsProvisionRequest> {
        self.captured_rds_requests
            .lock()
            .expect("captured rds requests mutex poisoned")
            .clone()
    }

    pub fn with_cache_instance(mut self, instance: CacheInstance) -> Self {
        self.cache_instance = Some(instance);
        self
    }

    pub fn with_cache_ready_error(mut self, error: impl Into<String>) -> Self {
        self.cache_ready_error = Some(error.into());
        self
    }

    pub fn with_cache_ensure_error(mut self, error: impl Into<String>) -> Self {
        self.cache_ensure_error = Some(error.into());
        self
    }

    pub fn with_cache_delete_error(mut self, error: impl Into<String>) -> Self {
        self.cache_delete_error = Some(error.into());
        self
    }

    pub fn with_cache_describe_result(mut self, result: Option<CacheInstance>) -> Self {
        self.cache_describe_result = Some(result);
        self
    }

    pub fn captured_cache_requests(&self) -> Vec<CacheProvisionRequest> {
        self.captured_cache_requests
            .lock()
            .expect("captured cache requests mutex poisoned")
            .clone()
    }

    pub fn with_resource_ensure_error(
        mut self,
        key: impl Into<String>,
        error: impl Into<String>,
    ) -> Self {
        self.resource_ensure_error = Some((key.into(), error.into()));
        self
    }

    pub fn with_resource_delete_error(
        mut self,
        key: impl Into<String>,
        error: impl Into<String>,
    ) -> Self {
        self.resource_delete_error = Some((key.into(), error.into()));
        self
    }

    pub fn with_resource_delete_not_found(mut self) -> Self {
        self.resource_delete_not_found = true;
        self
    }

    pub fn captured_secret_requests(&self) -> Vec<SecretRequest> {
        self.captured_secret_requests
            .lock()
            .expect("captured secret requests mutex poisoned")
            .clone()
    }

    pub fn captured_queue_requests(&self) -> Vec<QueueRequest> {
        self.captured_queue_requests
            .lock()
            .expect("captured queue requests mutex poisoned")
            .clone()
    }

    pub fn captured_topic_requests(&self) -> Vec<TopicRequest> {
        self.captured_topic_requests
            .lock()
            .expect("captured topic requests mutex poisoned")
            .clone()
    }

    pub fn captured_subscription_requests(&self) -> Vec<SubscriptionRequest> {
        self.captured_subscription_requests
            .lock()
            .expect("captured subscription requests mutex poisoned")
            .clone()
    }

    pub fn captured_event_bus_requests(&self) -> Vec<EventBusRequest> {
        self.captured_event_bus_requests
            .lock()
            .expect("captured event bus requests mutex poisoned")
            .clone()
    }

    pub fn captured_event_rule_requests(&self) -> Vec<EventRuleRequest> {
        self.captured_event_rule_requests
            .lock()
            .expect("captured event rule requests mutex poisoned")
            .clone()
    }

    pub fn captured_event_target_requests(&self) -> Vec<EventTargetRequest> {
        self.captured_event_target_requests
            .lock()
            .expect("captured event target requests mutex poisoned")
            .clone()
    }

    fn check_resource_ensure(&self, key: &str) -> Result<(), EtherError> {
        if let Some((expected, error)) = &self.resource_ensure_error {
            if expected == key {
                return Err(EtherError::Runtime(error.clone()));
            }
        }
        Ok(())
    }

    pub fn with_ecs_ensure_error(
        mut self,
        operation_key: impl Into<String>,
        error: impl Into<String>,
    ) -> Self {
        self.ecs_ensure_error = Some((operation_key.into(), error.into()));
        self
    }

    pub fn with_ecs_launch_error(
        mut self,
        family: impl Into<String>,
        error: impl Into<String>,
    ) -> Self {
        self.ecs_launch_error = Some((family.into(), error.into()));
        self
    }

    pub fn with_ecs_wait_error(mut self, error: impl Into<String>) -> Self {
        self.ecs_wait_error = Some(error.into());
        self
    }

    pub fn with_ecs_delete_error(
        mut self,
        key: impl Into<String>,
        error: impl Into<String>,
    ) -> Self {
        self.ecs_delete_error = Some((key.into(), error.into()));
        self
    }

    pub fn with_ecs_delete_not_found(mut self) -> Self {
        self.ecs_delete_not_found = true;
        self
    }

    pub fn with_ecs_tasks(mut self, tasks: Vec<EcsTaskInstance>) -> Self {
        self.ecs_tasks = Some(tasks);
        self
    }

    pub fn captured_ecs_task_definition_requests(&self) -> Vec<EcsTaskDefinitionRequest> {
        self.captured_ecs_task_definition_requests
            .lock()
            .expect("captured ecs task definition requests mutex poisoned")
            .clone()
    }

    pub fn captured_ecs_launch_requests(&self) -> Vec<EcsLaunchRequest> {
        self.captured_ecs_launch_requests
            .lock()
            .expect("captured ecs launch requests mutex poisoned")
            .clone()
    }

    pub fn captured_ecs_cluster_names(&self) -> Vec<String> {
        self.captured_ecs_cluster_names
            .lock()
            .expect("captured ecs cluster names mutex poisoned")
            .clone()
    }

    pub fn captured_ecs_deletes(&self) -> Vec<String> {
        self.captured_ecs_deletes
            .lock()
            .expect("captured ecs deletes mutex poisoned")
            .clone()
    }

    pub fn with_opensearch_domain(mut self, domain: OpensearchDomain) -> Self {
        self.opensearch_domain = Some(domain);
        self
    }

    pub fn with_opensearch_ensure_error(mut self, error: impl Into<String>) -> Self {
        self.opensearch_ensure_error = Some(error.into());
        self
    }

    pub fn with_opensearch_ready_error(mut self, error: impl Into<String>) -> Self {
        self.opensearch_ready_error = Some(error.into());
        self
    }

    pub fn with_opensearch_health_error(mut self, error: impl Into<String>) -> Self {
        self.opensearch_health_error = Some(error.into());
        self
    }

    pub fn with_opensearch_delete_error(mut self, error: impl Into<String>) -> Self {
        self.opensearch_delete_error = Some(error.into());
        self
    }

    pub fn with_opensearch_describe_result(mut self, result: Option<OpensearchDomain>) -> Self {
        self.opensearch_describe_result = Some(result);
        self
    }

    pub fn with_opensearch_describe_error(mut self, error: impl Into<String>) -> Self {
        self.opensearch_describe_error = Some(error.into());
        self
    }

    pub fn captured_opensearch_requests(&self) -> Vec<OpensearchProvisionRequest> {
        self.captured_opensearch_requests
            .lock()
            .expect("captured opensearch requests mutex poisoned")
            .clone()
    }

    pub fn with_lambda_function(mut self, function: LambdaFunctionInstance) -> Self {
        self.lambda_function = Some(function);
        self
    }

    pub fn with_lambda_ensure_error(mut self, error: impl Into<String>) -> Self {
        self.lambda_ensure_error = Some(error.into());
        self
    }

    pub fn with_lambda_active_error(mut self, error: impl Into<String>) -> Self {
        self.lambda_active_error = Some(error.into());
        self
    }

    pub fn with_lambda_invoke_error(mut self, error: impl Into<String>) -> Self {
        self.lambda_invoke_error = Some(error.into());
        self
    }

    pub fn with_lambda_invoke_result(mut self, result: LambdaInvokeResult) -> Self {
        self.lambda_invoke_result = Some(result);
        self
    }

    pub fn with_lambda_delete_error(mut self, error: impl Into<String>) -> Self {
        self.lambda_delete_error = Some(error.into());
        self
    }

    pub fn captured_lambda_requests(&self) -> Vec<LambdaFunctionRequest> {
        self.captured_lambda_requests
            .lock()
            .expect("captured lambda requests mutex poisoned")
            .clone()
    }

    pub fn captured_lambda_invocations(&self) -> Vec<(String, String)> {
        self.captured_lambda_invocations
            .lock()
            .expect("captured lambda invocations mutex poisoned")
            .clone()
    }

    pub fn with_api_gateway_api(mut self, api: ApiGatewayApiInstance) -> Self {
        self.api_gateway_api = Some(api);
        self
    }

    pub fn with_api_gateway_api_error(mut self, error: impl Into<String>) -> Self {
        self.api_gateway_api_error = Some(error.into());
        self
    }

    pub fn with_api_gateway_integration_error(mut self, error: impl Into<String>) -> Self {
        self.api_gateway_integration_error = Some(error.into());
        self
    }

    pub fn with_api_gateway_route_error(mut self, error: impl Into<String>) -> Self {
        self.api_gateway_route_error = Some(error.into());
        self
    }

    pub fn with_api_gateway_stage_error(mut self, error: impl Into<String>) -> Self {
        self.api_gateway_stage_error = Some(error.into());
        self
    }

    pub fn with_api_gateway_wait_error(mut self, error: impl Into<String>) -> Self {
        self.api_gateway_wait_error = Some(error.into());
        self
    }

    pub fn with_api_gateway_delete_error(mut self, error: impl Into<String>) -> Self {
        self.api_gateway_delete_error = Some(error.into());
        self
    }

    pub fn captured_api_gateway_api_requests(&self) -> Vec<ApiGatewayProvisionRequest> {
        self.captured_api_gateway_api_requests
            .lock()
            .expect("captured api gateway api requests mutex poisoned")
            .clone()
    }

    pub fn captured_api_gateway_integration_requests(&self) -> Vec<ApiGatewayIntegrationRequest> {
        self.captured_api_gateway_integration_requests
            .lock()
            .expect("captured api gateway integration requests mutex poisoned")
            .clone()
    }

    pub fn captured_api_gateway_route_requests(&self) -> Vec<ApiGatewayRouteRequest> {
        self.captured_api_gateway_route_requests
            .lock()
            .expect("captured api gateway route requests mutex poisoned")
            .clone()
    }

    pub fn captured_api_gateway_stage_requests(&self) -> Vec<(String, String)> {
        self.captured_api_gateway_stage_requests
            .lock()
            .expect("captured api gateway stage requests mutex poisoned")
            .clone()
    }

    fn opensearch_domain_for(&self, request: &OpensearchProvisionRequest) -> OpensearchDomain {
        if let Some(domain) = &self.opensearch_domain {
            return domain.clone();
        }
        OpensearchDomain {
            domain_name: request.domain_name.clone(),
            engine_version: request.engine_version.clone(),
            instance_type: request.instance_type.clone(),
            instance_count: request.instance_count,
            endpoint: Some(format!("{}:9200", request.domain_name)),
            dashboard_endpoint: if request.dashboards {
                Some(format!("{}-dashboards:5601", request.domain_name))
            } else {
                None
            },
            arn: Some(format!(
                "arn:aws:es:us-east-1:000000000000:domain/{}",
                request.domain_name
            )),
            processing: false,
            domain_processing_status: Some("Active".to_string()),
            status: "available".to_string(),
        }
    }

    fn lambda_instance_for_request(
        &self,
        request: &LambdaFunctionRequest,
    ) -> LambdaFunctionInstance {
        if let Some(function) = &self.lambda_function {
            if function.name.is_empty() || function.name == request.name {
                return function.clone();
            }
        }
        LambdaFunctionInstance {
            name: request.name.clone(),
            arn: format!(
                "arn:aws:lambda:us-east-1:000000000000:function:{}",
                request.name
            ),
            package_type: request.package_type.clone(),
            runtime: request.runtime.clone(),
            handler: request.handler.clone(),
            memory_mb: request.memory_mb,
            timeout_seconds: request.timeout_seconds,
            role_arn: Some(request.role_arn.clone()),
            state: "Active".to_string(),
            last_update_status: Some("Successful".to_string()),
            status: "available".to_string(),
        }
    }

    fn lambda_instance_for_name(&self, name: &str) -> LambdaFunctionInstance {
        if let Some(function) = &self.lambda_function {
            if function.name.is_empty() || function.name == name {
                return function.clone();
            }
        }
        let captured = self
            .captured_lambda_requests
            .lock()
            .expect("captured lambda requests mutex poisoned")
            .iter()
            .rev()
            .find(|request| request.name == name)
            .cloned();
        if let Some(request) = captured {
            return self.lambda_instance_for_request(&request);
        }
        LambdaFunctionInstance {
            name: name.to_string(),
            arn: format!("arn:aws:lambda:us-east-1:000000000000:function:{name}"),
            package_type: "Zip".to_string(),
            runtime: Some("python3.12".to_string()),
            handler: Some("index.handler".to_string()),
            memory_mb: 128,
            timeout_seconds: 3,
            role_arn: Some("arn:aws:iam::000000000000:role/ether-lambda".to_string()),
            state: "Active".to_string(),
            last_update_status: Some("Successful".to_string()),
            status: "available".to_string(),
        }
    }

    fn check_ecs_ensure(&self, key: &str) -> Result<(), EtherError> {
        if let Some((expected, error)) = &self.ecs_ensure_error {
            if expected == key {
                return Err(EtherError::Runtime(error.clone()));
            }
        }
        Ok(())
    }

    fn check_ecs_launch(&self, family: &str) -> Result<(), EtherError> {
        if let Some((expected, error)) = &self.ecs_launch_error {
            if expected == family {
                return Err(EtherError::Runtime(error.clone()));
            }
        }
        Ok(())
    }

    fn check_ecs_wait(&self) -> Result<(), EtherError> {
        if let Some(error) = &self.ecs_wait_error {
            return Err(EtherError::Runtime(error.clone()));
        }
        Ok(())
    }

    fn check_ecs_delete(&self, key: &str, call: &str) -> Result<bool, EtherError> {
        self.captured_ecs_deletes
            .lock()
            .expect("captured ecs deletes mutex poisoned")
            .push(call.to_string());
        if let Some((expected, error)) = &self.ecs_delete_error {
            if expected == key {
                return Err(EtherError::Runtime(error.clone()));
            }
        }
        Ok(!self.ecs_delete_not_found)
    }

    fn ecs_family_for_launch(request: &EcsLaunchRequest) -> String {
        if let Some(name) = &request.service_name {
            return name.clone();
        }
        request
            .task_definition
            .rsplit('/')
            .next()
            .unwrap_or(&request.task_definition)
            .split(':')
            .next()
            .unwrap_or(&request.task_definition)
            .to_string()
    }

    fn ecs_tasks_for_launch(&self, request: &EcsLaunchRequest) -> Vec<EcsTaskInstance> {
        if let Some(tasks) = &self.ecs_tasks {
            return tasks.clone();
        }
        let family = Self::ecs_family_for_launch(request);
        let definition = self
            .captured_ecs_task_definition_requests
            .lock()
            .expect("captured ecs task definition requests mutex poisoned")
            .iter()
            .rev()
            .find(|definition| definition.family == family)
            .cloned();
        let containers: Vec<EcsContainerDefinitionRequest> = definition
            .map(|definition| definition.containers)
            .unwrap_or_else(|| {
                vec![EcsContainerDefinitionRequest {
                    name: family.clone(),
                    image: "redis:7-alpine".to_string(),
                    command: Vec::new(),
                    environment: Vec::new(),
                    secrets: Vec::new(),
                    ports: Vec::new(),
                    essential: true,
                    health_check: None,
                }]
            });
        let base_index = self
            .captured_ecs_launch_requests
            .lock()
            .expect("captured ecs launch requests mutex poisoned")
            .iter()
            .filter(|item| Self::ecs_family_for_launch(item) == family)
            .count()
            .saturating_sub(1);
        let mut tasks = Vec::new();
        for offset in 0..usize::from(request.desired_count.max(1)) {
            let index = base_index + offset;
            let arn = format!(
                "arn:aws:ecs:us-east-1:000000000000:task/{}/{}-{}",
                request.cluster, family, index
            );
            let private_ip = if request.network_mode == EcsNetworkMode::Awsvpc {
                Some(format!("172.18.0.{}", index + 10))
            } else {
                None
            };
            let container_instances = containers
                .iter()
                .map(|container| EcsContainerInstance {
                    name: container.name.clone(),
                    arn: Some(format!(
                        "arn:aws:ecs:us-east-1:000000000000:container/{}/{}-{}/{}",
                        request.cluster, family, index, container.name
                    )),
                    runtime_id: Some(format!("runtime-{family}-{index}-{}", container.name)),
                    last_status: "RUNNING".to_string(),
                    health_status: Some("UNKNOWN".to_string()),
                    exit_code: None,
                    private_ip: if request.network_mode == EcsNetworkMode::Awsvpc {
                        private_ip.clone()
                    } else {
                        None
                    },
                    ports: container
                        .ports
                        .iter()
                        .map(|port| EcsPortBinding {
                            container_port: *port,
                            host_port: if request.network_mode == EcsNetworkMode::Bridge {
                                Some(*port)
                            } else {
                                None
                            },
                        })
                        .collect(),
                })
                .collect();
            tasks.push(EcsTaskInstance {
                arn,
                task_definition_arn: request.task_definition.clone(),
                last_status: "RUNNING".to_string(),
                desired_status: "RUNNING".to_string(),
                stop_code: None,
                stopped_reason: None,
                private_ip,
                containers: container_instances,
            });
        }
        tasks
    }

    fn check_resource_delete(&self, key: &str) -> Result<bool, EtherError> {
        if let Some((expected, error)) = &self.resource_delete_error {
            if expected == key {
                return Err(EtherError::Runtime(error.clone()));
            }
        }
        Ok(!self.resource_delete_not_found)
    }

    fn cache_instance_for(&self, request: &CacheProvisionRequest) -> CacheInstance {
        if let Some(instance) = &self.cache_instance {
            return instance.clone();
        }
        let port = request.engine.default_port();
        let (endpoints, configuration_endpoint) = if request.cluster_mode {
            (
                vec![
                    CacheEndpoint::new("172.18.0.11", port),
                    CacheEndpoint::new("172.18.0.12", port),
                    CacheEndpoint::new("172.18.0.13", port),
                ],
                Some(CacheEndpoint::new("172.18.0.10", port)),
            )
        } else {
            (
                vec![CacheEndpoint::new("cache-internal", request.port)],
                None,
            )
        };
        CacheInstance {
            instance_identifier: request.instance_identifier.clone(),
            engine: request.engine,
            engine_version: request.engine_version.clone(),
            node_type: request.node_type.clone(),
            status: "available".to_string(),
            auth_token_enabled: request.auth_token.is_some(),
            transit_encryption_enabled: request.transit_encryption_enabled,
            cluster_mode: request.cluster_mode,
            endpoints,
            configuration_endpoint,
            arn: Some(format!(
                "arn:aws:elasticache:us-east-1:000000000000:cluster:{}",
                request.instance_identifier
            )),
            num_node_groups: if request.cluster_mode {
                request.num_node_groups
            } else {
                1
            },
            replicas_per_node_group: if request.cluster_mode {
                request.replicas_per_node_group
            } else {
                0
            },
            num_cache_nodes: request.num_cache_nodes,
        }
    }

    fn rds_instance_for(&self, request: &RdsProvisionRequest) -> RdsInstance {
        if let Some(instance) = &self.rds_instance {
            return instance.clone();
        }
        RdsInstance {
            instance_identifier: request.instance_identifier.clone(),
            engine: request.engine,
            engine_version: request.engine_version.clone(),
            instance_class: request.instance_class.clone(),
            allocated_storage: request.allocated_storage,
            status: "available".to_string(),
            endpoint_address: Some("rds-internal".to_string()),
            endpoint_port: Some(request.database_port),
            database: Some(request.database.clone()),
            user: Some(request.user.clone()),
            arn: Some(format!(
                "arn:aws:rds:us-east-1:000000000000:db:{}",
                request.instance_identifier
            )),
        }
    }
}

impl CloudProvisioner for RecordingCloudProvisioner {
    fn probe_health(&self, endpoint_url: &str) -> Result<bool, EtherError> {
        self.calls
            .push(format!("cloud.probe_health:{endpoint_url}"));
        Ok(self.healthy)
    }

    fn wait_until_ready(&self, endpoint_url: &str, _timeout_ms: u64) -> Result<(), EtherError> {
        self.calls
            .push(format!("cloud.wait_until_ready:{endpoint_url}"));
        match &self.ready_error {
            Some(error) => Err(EtherError::Runtime(error.clone())),
            None => Ok(()),
        }
    }

    fn ensure_bucket(&self, endpoint_url: &str, bucket: &str) -> Result<(), EtherError> {
        self.calls.push(format!("cloud.ensure_bucket:{bucket}"));
        let _ = endpoint_url;
        if self.failing_bucket.as_deref() == Some(bucket) {
            return Err(EtherError::Runtime(format!(
                "bucket seeding failed: {bucket}"
            )));
        }
        Ok(())
    }

    fn ensure_table(&self, endpoint_url: &str, table: &str) -> Result<(), EtherError> {
        self.calls.push(format!("cloud.ensure_table:{table}"));
        let _ = endpoint_url;
        if self.failing_table.as_deref() == Some(table) {
            return Err(EtherError::Runtime(format!(
                "table seeding failed: {table}"
            )));
        }
        Ok(())
    }

    fn ensure_db_instance(
        &self,
        endpoint_url: &str,
        request: &RdsProvisionRequest,
    ) -> Result<RdsInstance, EtherError> {
        let _ = endpoint_url;
        self.calls.push(format!(
            "cloud.ensure_db_instance:{}",
            request.instance_identifier
        ));
        self.captured_rds_requests
            .lock()
            .expect("captured rds requests mutex poisoned")
            .push(request.clone());
        if let Some(error) = &self.rds_ensure_error {
            return Err(EtherError::Runtime(error.clone()));
        }
        Ok(self.rds_instance_for(request))
    }

    fn wait_until_db_available(
        &self,
        endpoint_url: &str,
        request: &RdsProvisionRequest,
    ) -> Result<RdsInstance, EtherError> {
        let _ = endpoint_url;
        self.calls.push(format!(
            "cloud.wait_until_db_available:{}",
            request.instance_identifier
        ));
        if let Some(error) = &self.rds_ready_error {
            return Err(EtherError::Runtime(error.clone()));
        }
        Ok(self.rds_instance_for(request))
    }

    fn describe_db_instance(
        &self,
        endpoint_url: &str,
        identifier: &str,
    ) -> Result<Option<RdsInstance>, EtherError> {
        let _ = endpoint_url;
        self.calls
            .push(format!("cloud.describe_db_instance:{identifier}"));
        if let Some(configured) = &self.rds_describe_result {
            return Ok(configured.clone());
        }
        Ok(self.rds_instance.clone())
    }

    fn delete_db_instance(&self, endpoint_url: &str, identifier: &str) -> Result<bool, EtherError> {
        let _ = endpoint_url;
        self.calls
            .push(format!("cloud.delete_db_instance:{identifier}"));
        if let Some(error) = &self.rds_delete_error {
            return Err(EtherError::Runtime(error.clone()));
        }
        Ok(true)
    }

    fn execute_db_sql(
        &self,
        endpoint_url: &str,
        request: &ExecuteSqlRequest,
    ) -> Result<(), EtherError> {
        let _ = endpoint_url;
        self.calls.push(format!(
            "cloud.execute_db_sql:{}:{}",
            request.instance_identifier, request.sql
        ));
        if let Some(error) = &self.rds_sql_error {
            return Err(EtherError::Runtime(error.clone()));
        }
        Ok(())
    }

    fn ensure_cache_instance(
        &self,
        endpoint_url: &str,
        request: &CacheProvisionRequest,
    ) -> Result<CacheInstance, EtherError> {
        let _ = endpoint_url;
        self.calls.push(format!(
            "cloud.ensure_cache_instance:{}",
            request.instance_identifier
        ));
        self.captured_cache_requests
            .lock()
            .expect("captured cache requests mutex poisoned")
            .push(request.clone());
        if let Some(error) = &self.cache_ensure_error {
            return Err(EtherError::Runtime(error.clone()));
        }
        Ok(self.cache_instance_for(request))
    }

    fn wait_until_cache_available(
        &self,
        endpoint_url: &str,
        request: &CacheProvisionRequest,
    ) -> Result<CacheInstance, EtherError> {
        let _ = endpoint_url;
        self.calls.push(format!(
            "cloud.wait_until_cache_available:{}",
            request.instance_identifier
        ));
        if let Some(error) = &self.cache_ready_error {
            return Err(EtherError::Runtime(error.clone()));
        }
        Ok(self.cache_instance_for(request))
    }

    fn describe_cache_instance(
        &self,
        endpoint_url: &str,
        identifier: &str,
    ) -> Result<Option<CacheInstance>, EtherError> {
        let _ = endpoint_url;
        self.calls
            .push(format!("cloud.describe_cache_instance:{identifier}"));
        if let Some(configured) = &self.cache_describe_result {
            return Ok(configured.clone());
        }
        Ok(self.cache_instance.clone())
    }

    fn delete_cache_instance(
        &self,
        endpoint_url: &str,
        identifier: &str,
    ) -> Result<bool, EtherError> {
        let _ = endpoint_url;
        self.calls
            .push(format!("cloud.delete_cache_instance:{identifier}"));
        if let Some(error) = &self.cache_delete_error {
            return Err(EtherError::Runtime(error.clone()));
        }
        Ok(true)
    }

    fn ensure_secret(
        &self,
        _endpoint_url: &str,
        request: &SecretRequest,
    ) -> Result<SecretInstance, EtherError> {
        self.calls
            .push(format!("cloud.ensure_secret:{}", request.name));
        self.captured_secret_requests
            .lock()
            .expect("captured secret requests mutex poisoned")
            .push(request.clone());
        self.check_resource_ensure(&format!("secret:{}", request.name))?;
        Ok(SecretInstance {
            name: request.name.clone(),
            arn: format!(
                "arn:aws:secretsmanager:us-east-1:000000000000:secret:{}",
                request.name
            ),
            description: request.description.clone(),
            local_dummy_credentials: request.local_dummy_credentials,
            status: "available".to_string(),
        })
    }

    fn delete_secret(&self, _endpoint_url: &str, name: &str) -> Result<bool, EtherError> {
        self.calls.push(format!("cloud.delete_secret:{name}"));
        self.check_resource_delete(&format!("secret:{name}"))
    }

    fn ensure_queue(
        &self,
        _endpoint_url: &str,
        request: &QueueRequest,
    ) -> Result<QueueInstance, EtherError> {
        self.calls
            .push(format!("cloud.ensure_queue:{}", request.name));
        self.captured_queue_requests
            .lock()
            .expect("captured queue requests mutex poisoned")
            .push(request.clone());
        self.check_resource_ensure(&format!("queue:{}", request.name))?;
        Ok(QueueInstance {
            name: request.name.clone(),
            queue_url: format!("http://localhost:4566/000000000000/{}", request.name),
            queue_arn: format!("arn:aws:sqs:us-east-1:000000000000:{}", request.name),
            fifo: request.fifo,
            status: "available".to_string(),
        })
    }

    fn delete_queue(&self, _endpoint_url: &str, queue_url: &str) -> Result<bool, EtherError> {
        self.calls.push(format!("cloud.delete_queue:{queue_url}"));
        self.check_resource_delete(&format!("queue:{queue_url}"))
    }

    fn ensure_topic(
        &self,
        _endpoint_url: &str,
        request: &TopicRequest,
    ) -> Result<TopicInstance, EtherError> {
        self.calls
            .push(format!("cloud.ensure_topic:{}", request.name));
        self.captured_topic_requests
            .lock()
            .expect("captured topic requests mutex poisoned")
            .push(request.clone());
        self.check_resource_ensure(&format!("topic:{}", request.name))?;
        Ok(TopicInstance {
            name: request.name.clone(),
            topic_arn: format!("arn:aws:sns:us-east-1:000000000000:{}", request.name),
            status: "available".to_string(),
        })
    }

    fn delete_topic(&self, _endpoint_url: &str, topic_arn: &str) -> Result<bool, EtherError> {
        self.calls.push(format!("cloud.delete_topic:{topic_arn}"));
        self.check_resource_delete(&format!("topic:{topic_arn}"))
    }

    fn ensure_subscription(
        &self,
        _endpoint_url: &str,
        request: &SubscriptionRequest,
    ) -> Result<SubscriptionInstance, EtherError> {
        self.calls.push(format!(
            "cloud.ensure_subscription:{}->{}",
            request.topic, request.queue
        ));
        self.captured_subscription_requests
            .lock()
            .expect("captured subscription requests mutex poisoned")
            .push(request.clone());
        self.check_resource_ensure(&format!(
            "subscription:{}->{}",
            request.topic, request.queue
        ))?;
        Ok(SubscriptionInstance {
            topic: request.topic.clone(),
            queue: request.queue.clone(),
            subscription_arn: format!(
                "arn:aws:sns:us-east-1:000000000000:{}:{}",
                request.topic, request.queue
            ),
            raw_message_delivery: request.raw_message_delivery,
            status: "available".to_string(),
        })
    }

    fn delete_subscription(
        &self,
        _endpoint_url: &str,
        subscription_arn: &str,
    ) -> Result<bool, EtherError> {
        self.calls
            .push(format!("cloud.delete_subscription:{subscription_arn}"));
        self.check_resource_delete(&format!("subscription:{subscription_arn}"))
    }

    fn ensure_event_bus(
        &self,
        _endpoint_url: &str,
        request: &EventBusRequest,
    ) -> Result<EventBusInstance, EtherError> {
        self.calls
            .push(format!("cloud.ensure_event_bus:{}", request.name));
        self.captured_event_bus_requests
            .lock()
            .expect("captured event bus requests mutex poisoned")
            .push(request.clone());
        self.check_resource_ensure(&format!("event_bus:{}", request.name))?;
        Ok(EventBusInstance {
            name: request.name.clone(),
            status: "available".to_string(),
        })
    }

    fn delete_event_bus(&self, _endpoint_url: &str, name: &str) -> Result<bool, EtherError> {
        self.calls.push(format!("cloud.delete_event_bus:{name}"));
        self.check_resource_delete(&format!("event_bus:{name}"))
    }

    fn ensure_event_rule(
        &self,
        _endpoint_url: &str,
        request: &EventRuleRequest,
    ) -> Result<EventRuleInstance, EtherError> {
        self.calls.push(format!(
            "cloud.ensure_event_rule:{}/{}",
            request.bus, request.name
        ));
        self.captured_event_rule_requests
            .lock()
            .expect("captured event rule requests mutex poisoned")
            .push(request.clone());
        self.check_resource_ensure(&format!("event_rule:{}/{}", request.bus, request.name))?;
        Ok(EventRuleInstance {
            bus: request.bus.clone(),
            name: request.name.clone(),
            state: request.state.as_str().to_string(),
            status: "available".to_string(),
        })
    }

    fn delete_event_rule(
        &self,
        _endpoint_url: &str,
        bus: &str,
        name: &str,
    ) -> Result<bool, EtherError> {
        self.calls
            .push(format!("cloud.delete_event_rule:{bus}/{name}"));
        self.check_resource_delete(&format!("event_rule:{bus}/{name}"))
    }

    fn ensure_event_target(
        &self,
        _endpoint_url: &str,
        request: &EventTargetRequest,
    ) -> Result<EventTargetInstance, EtherError> {
        self.calls.push(format!(
            "cloud.ensure_event_target:{}/{}/{}",
            request.bus, request.rule, request.id
        ));
        self.captured_event_target_requests
            .lock()
            .expect("captured event target requests mutex poisoned")
            .push(request.clone());
        self.check_resource_ensure(&format!(
            "event_target:{}/{}/{}",
            request.bus, request.rule, request.id
        ))?;
        Ok(EventTargetInstance {
            bus: request.bus.clone(),
            rule: request.rule.clone(),
            id: request.id.clone(),
            target_arn: request.target_arn.clone(),
            status: "available".to_string(),
        })
    }

    fn delete_event_target(
        &self,
        _endpoint_url: &str,
        bus: &str,
        rule: &str,
        id: &str,
    ) -> Result<bool, EtherError> {
        self.calls
            .push(format!("cloud.delete_event_target:{bus}/{rule}/{id}"));
        self.check_resource_delete(&format!("event_target:{bus}/{rule}/{id}"))
    }

    fn ensure_ecs_cluster(
        &self,
        _endpoint_url: &str,
        cluster_name: &str,
    ) -> Result<EcsClusterInstance, EtherError> {
        self.calls
            .push(format!("cloud.ensure_ecs_cluster:{cluster_name}"));
        self.captured_ecs_cluster_names
            .lock()
            .expect("captured ecs cluster names mutex poisoned")
            .push(cluster_name.to_string());
        self.check_ecs_ensure(&format!("cluster:{cluster_name}"))?;
        Ok(EcsClusterInstance {
            name: cluster_name.to_string(),
            arn: format!("arn:aws:ecs:us-east-1:000000000000:cluster/{cluster_name}"),
            status: "ACTIVE".to_string(),
        })
    }

    fn delete_ecs_cluster(
        &self,
        _endpoint_url: &str,
        cluster_name: &str,
    ) -> Result<bool, EtherError> {
        let call = format!("cloud.delete_ecs_cluster:{cluster_name}");
        self.calls.push(call.clone());
        self.check_ecs_delete(&format!("cluster:{cluster_name}"), &call)
    }

    fn ensure_ecs_task_definition(
        &self,
        _endpoint_url: &str,
        request: &EcsTaskDefinitionRequest,
    ) -> Result<EcsTaskDefinitionInstance, EtherError> {
        self.calls.push(format!(
            "cloud.ensure_ecs_task_definition:{}",
            request.family
        ));
        self.captured_ecs_task_definition_requests
            .lock()
            .expect("captured ecs task definition requests mutex poisoned")
            .push(request.clone());
        self.check_ecs_ensure(&format!("task_definition:{}", request.family))?;
        let revision = self
            .captured_ecs_task_definition_requests
            .lock()
            .expect("captured ecs task definition requests mutex poisoned")
            .iter()
            .filter(|item| item.family == request.family)
            .count() as u32;
        Ok(EcsTaskDefinitionInstance {
            family: request.family.clone(),
            revision: revision.max(1),
            arn: format!(
                "arn:aws:ecs:us-east-1:000000000000:task-definition/{}:{}",
                request.family,
                revision.max(1)
            ),
            status: "ACTIVE".to_string(),
        })
    }

    fn deregister_ecs_task_definition(
        &self,
        _endpoint_url: &str,
        task_definition_arn: &str,
    ) -> Result<bool, EtherError> {
        let call = format!("cloud.deregister_ecs_task_definition:{task_definition_arn}");
        self.calls.push(call.clone());
        self.check_ecs_delete(&format!("task_definition:{task_definition_arn}"), &call)
    }

    fn run_ecs_tasks(
        &self,
        _endpoint_url: &str,
        request: &EcsLaunchRequest,
    ) -> Result<Vec<EcsTaskInstance>, EtherError> {
        let family = Self::ecs_family_for_launch(request);
        self.calls.push(format!(
            "cloud.run_ecs_tasks:{family}:{}",
            request.desired_count
        ));
        self.captured_ecs_launch_requests
            .lock()
            .expect("captured ecs launch requests mutex poisoned")
            .push(request.clone());
        self.check_ecs_launch(&family)?;
        Ok(self.ecs_tasks_for_launch(request))
    }

    fn wait_until_ecs_tasks_running(
        &self,
        _endpoint_url: &str,
        cluster: &str,
        task_arns: &[String],
        _timeout_ms: u64,
    ) -> Result<Vec<EcsTaskInstance>, EtherError> {
        self.calls.push(format!(
            "cloud.wait_until_ecs_tasks_running:{cluster}:{}",
            task_arns.len()
        ));
        self.check_ecs_wait()?;
        let requests = self
            .captured_ecs_launch_requests
            .lock()
            .expect("captured ecs launch requests mutex poisoned")
            .clone();
        if let Some(launch) = requests.iter().rev().find(|launch| {
            let tasks = self.ecs_tasks_for_launch(launch);
            tasks.iter().any(|task| task_arns.contains(&task.arn))
        }) {
            let mut tasks = self.ecs_tasks_for_launch(launch);
            tasks.retain(|task| task_arns.contains(&task.arn));
            return Ok(tasks);
        }
        Ok(self.ecs_tasks.clone().unwrap_or_default())
    }

    fn ensure_ecs_service(
        &self,
        _endpoint_url: &str,
        request: &EcsLaunchRequest,
    ) -> Result<EcsServiceInstance, EtherError> {
        let family = Self::ecs_family_for_launch(request);
        let name = request
            .service_name
            .clone()
            .unwrap_or_else(|| family.clone());
        self.calls.push(format!(
            "cloud.ensure_ecs_service:{family}:{}",
            request.desired_count
        ));
        self.captured_ecs_launch_requests
            .lock()
            .expect("captured ecs launch requests mutex poisoned")
            .push(request.clone());
        self.check_ecs_ensure(&format!("service:{family}"))?;
        self.check_ecs_launch(&family)?;
        Ok(EcsServiceInstance {
            name: name.clone(),
            arn: format!(
                "arn:aws:ecs:us-east-1:000000000000:service/{}/{}",
                request.cluster, name
            ),
            task_definition_arn: request.task_definition.clone(),
            status: "ACTIVE".to_string(),
            desired_count: request.desired_count,
            running_count: request.desired_count,
            pending_count: 0,
        })
    }

    fn wait_until_ecs_service_ready(
        &self,
        _endpoint_url: &str,
        cluster: &str,
        service_name: &str,
        _task_definition_arn: &str,
        desired_count: u16,
        _timeout_ms: u64,
    ) -> Result<(EcsServiceInstance, Vec<EcsTaskInstance>), EtherError> {
        self.calls.push(format!(
            "cloud.wait_until_ecs_service_ready:{cluster}:{service_name}:{desired_count}"
        ));
        self.check_ecs_wait()?;
        let requests = self
            .captured_ecs_launch_requests
            .lock()
            .expect("captured ecs launch requests mutex poisoned")
            .clone();
        let launch = requests
            .iter()
            .rev()
            .find(|launch| {
                launch
                    .service_name
                    .as_deref()
                    .map(|name| name == service_name)
                    .unwrap_or(false)
            })
            .cloned();
        let (task_definition_arn, tasks) = match launch {
            Some(launch) => (
                launch.task_definition.clone(),
                self.ecs_tasks_for_launch(&launch)
                    .into_iter()
                    .take(usize::from(desired_count))
                    .collect(),
            ),
            None => (
                String::new(),
                self.ecs_tasks
                    .clone()
                    .unwrap_or_default()
                    .into_iter()
                    .take(usize::from(desired_count))
                    .collect(),
            ),
        };
        let service = EcsServiceInstance {
            name: service_name.to_string(),
            arn: format!("arn:aws:ecs:us-east-1:000000000000:service/{cluster}/{service_name}"),
            task_definition_arn,
            status: "ACTIVE".to_string(),
            desired_count,
            running_count: desired_count,
            pending_count: 0,
        };
        Ok((service, tasks))
    }

    fn stop_ecs_task(
        &self,
        _endpoint_url: &str,
        cluster: &str,
        task_arn: &str,
    ) -> Result<bool, EtherError> {
        let call = format!("cloud.stop_ecs_task:{cluster}:{task_arn}");
        self.calls.push(call.clone());
        self.check_ecs_delete(&format!("task:{cluster}:{task_arn}"), &call)
    }

    fn delete_ecs_service(
        &self,
        _endpoint_url: &str,
        cluster: &str,
        service_name: &str,
    ) -> Result<bool, EtherError> {
        let call = format!("cloud.delete_ecs_service:{cluster}:{service_name}");
        self.calls.push(call.clone());
        self.check_ecs_delete(&format!("service:{cluster}:{service_name}"), &call)
    }

    fn ensure_opensearch_domain(
        &self,
        _endpoint_url: &str,
        request: &OpensearchProvisionRequest,
    ) -> Result<OpensearchDomain, EtherError> {
        self.calls.push(format!(
            "cloud.ensure_opensearch_domain:{}",
            request.domain_name
        ));
        self.captured_opensearch_requests
            .lock()
            .expect("captured opensearch requests mutex poisoned")
            .push(request.clone());
        if let Some(error) = &self.opensearch_ensure_error {
            return Err(EtherError::Runtime(error.clone()));
        }
        Ok(self.opensearch_domain_for(request))
    }

    fn wait_until_opensearch_available(
        &self,
        _endpoint_url: &str,
        request: &OpensearchProvisionRequest,
    ) -> Result<OpensearchDomain, EtherError> {
        self.calls.push(format!(
            "cloud.wait_until_opensearch_available:{}",
            request.domain_name
        ));
        if let Some(error) = &self.opensearch_ready_error {
            return Err(EtherError::Runtime(error.clone()));
        }
        Ok(self.opensearch_domain_for(request))
    }

    fn describe_opensearch_domain(
        &self,
        _endpoint_url: &str,
        domain_name: &str,
    ) -> Result<Option<OpensearchDomain>, EtherError> {
        self.calls
            .push(format!("cloud.describe_opensearch_domain:{domain_name}"));
        if let Some(error) = &self.opensearch_describe_error {
            return Err(EtherError::Runtime(error.clone()));
        }
        if let Some(result) = &self.opensearch_describe_result {
            return Ok(result.clone());
        }
        Ok(self
            .opensearch_domain
            .as_ref()
            .filter(|domain| domain.domain_name == domain_name)
            .cloned())
    }

    fn wait_until_opensearch_health(
        &self,
        health_endpoint_url: &str,
        _timeout_ms: u64,
    ) -> Result<(), EtherError> {
        self.calls.push(format!(
            "cloud.wait_until_opensearch_health:{health_endpoint_url}"
        ));
        if let Some(error) = &self.opensearch_health_error {
            return Err(EtherError::Runtime(error.clone()));
        }
        Ok(())
    }

    fn delete_opensearch_domain(
        &self,
        _endpoint_url: &str,
        domain_name: &str,
    ) -> Result<bool, EtherError> {
        self.calls
            .push(format!("cloud.delete_opensearch_domain:{domain_name}"));
        if let Some(error) = &self.opensearch_delete_error {
            return Err(EtherError::Runtime(error.clone()));
        }
        Ok(true)
    }

    fn ensure_api_gateway_api(
        &self,
        _endpoint_url: &str,
        request: &ApiGatewayProvisionRequest,
    ) -> Result<ApiGatewayApiInstance, EtherError> {
        self.calls
            .push(format!("cloud.ensure_api_gateway_api:{}", request.api_id));
        self.captured_api_gateway_api_requests
            .lock()
            .expect("captured api gateway api requests mutex poisoned")
            .push(request.clone());
        if let Some(error) = &self.api_gateway_api_error {
            return Err(EtherError::Runtime(error.clone()));
        }
        if let Some(api) = &self.api_gateway_api {
            return Ok(api.clone());
        }
        Ok(ApiGatewayApiInstance {
            api_id: request.api_id.clone(),
            name: request.name.clone(),
            api_endpoint: Some(format!(
                "http://localhost:4566/_aws/execute-api/{}",
                request.api_id
            )),
            protocol_type: "HTTP".to_string(),
            status: "available".to_string(),
        })
    }

    fn ensure_api_gateway_integration(
        &self,
        _endpoint_url: &str,
        request: &ApiGatewayIntegrationRequest,
    ) -> Result<ApiGatewayIntegrationInstance, EtherError> {
        self.calls.push(format!(
            "cloud.ensure_api_gateway_integration:{}",
            request.integration_uri
        ));
        let count = {
            let mut guard = self
                .captured_api_gateway_integration_requests
                .lock()
                .expect("captured api gateway integration requests mutex poisoned");
            guard.push(request.clone());
            guard.len()
        };
        if let Some(error) = &self.api_gateway_integration_error {
            return Err(EtherError::Runtime(error.clone()));
        }
        Ok(ApiGatewayIntegrationInstance {
            integration_id: format!("integ-{count}"),
            integration_type: request.integration_type.clone(),
            integration_uri: request.integration_uri.clone(),
            integration_method: request.integration_method.clone(),
            payload_format_version: request.payload_format_version.clone(),
        })
    }

    fn ensure_api_gateway_route(
        &self,
        _endpoint_url: &str,
        request: &ApiGatewayRouteRequest,
    ) -> Result<ApiGatewayRouteInstance, EtherError> {
        self.calls.push(format!(
            "cloud.ensure_api_gateway_route:{}",
            request.route_key
        ));
        let count = {
            let mut guard = self
                .captured_api_gateway_route_requests
                .lock()
                .expect("captured api gateway route requests mutex poisoned");
            guard.push(request.clone());
            guard.len()
        };
        if let Some(error) = &self.api_gateway_route_error {
            return Err(EtherError::Runtime(error.clone()));
        }
        Ok(ApiGatewayRouteInstance {
            route_id: format!("route-{count}"),
            route_key: request.route_key.clone(),
            target: request.target.clone(),
        })
    }

    fn ensure_api_gateway_stage(
        &self,
        _endpoint_url: &str,
        api_id: &str,
        stage_name: &str,
    ) -> Result<ApiGatewayStageInstance, EtherError> {
        self.calls
            .push(format!("cloud.ensure_api_gateway_stage:{stage_name}"));
        self.captured_api_gateway_stage_requests
            .lock()
            .expect("captured api gateway stage requests mutex poisoned")
            .push((api_id.to_string(), stage_name.to_string()));
        if let Some(error) = &self.api_gateway_stage_error {
            return Err(EtherError::Runtime(error.clone()));
        }
        Ok(ApiGatewayStageInstance {
            stage_name: stage_name.to_string(),
            deployment_id: Some(format!("deploy-{api_id}")),
            status: "available".to_string(),
        })
    }

    fn wait_until_api_gateway_ready(
        &self,
        _endpoint_url: &str,
        api_id: &str,
        stage_name: &str,
        _timeout_ms: u64,
    ) -> Result<ApiGatewayStageInstance, EtherError> {
        self.calls.push(format!(
            "cloud.wait_until_api_gateway_ready:{api_id}:{stage_name}"
        ));
        if let Some(error) = &self.api_gateway_wait_error {
            return Err(EtherError::Runtime(error.clone()));
        }
        Ok(ApiGatewayStageInstance {
            stage_name: stage_name.to_string(),
            deployment_id: Some(format!("deploy-{api_id}")),
            status: "available".to_string(),
        })
    }

    fn delete_api_gateway_api(
        &self,
        _endpoint_url: &str,
        api_id: &str,
    ) -> Result<bool, EtherError> {
        self.calls
            .push(format!("cloud.delete_api_gateway_api:{api_id}"));
        if let Some(error) = &self.api_gateway_delete_error {
            return Err(EtherError::Runtime(error.clone()));
        }
        Ok(true)
    }

    fn ensure_lambda_function(
        &self,
        _endpoint_url: &str,
        request: &LambdaFunctionRequest,
    ) -> Result<LambdaFunctionInstance, EtherError> {
        self.calls
            .push(format!("cloud.ensure_lambda_function:{}", request.name));
        self.captured_lambda_requests
            .lock()
            .expect("captured lambda requests mutex poisoned")
            .push(request.clone());
        if let Some(error) = &self.lambda_ensure_error {
            return Err(EtherError::Runtime(error.clone()));
        }
        Ok(self.lambda_instance_for_request(request))
    }

    fn wait_until_lambda_active(
        &self,
        _endpoint_url: &str,
        function_name: &str,
        _timeout_ms: u64,
    ) -> Result<LambdaFunctionInstance, EtherError> {
        self.calls
            .push(format!("cloud.wait_until_lambda_active:{function_name}"));
        if let Some(error) = &self.lambda_active_error {
            return Err(EtherError::Runtime(error.clone()));
        }
        Ok(self.lambda_instance_for_name(function_name))
    }

    fn invoke_lambda_function(
        &self,
        _endpoint_url: &str,
        function_name: &str,
        payload: &str,
    ) -> Result<LambdaInvokeResult, EtherError> {
        self.calls
            .push(format!("cloud.invoke_lambda_function:{function_name}"));
        self.captured_lambda_invocations
            .lock()
            .expect("captured lambda invocations mutex poisoned")
            .push((function_name.to_string(), payload.to_string()));
        if let Some(error) = &self.lambda_invoke_error {
            return Err(EtherError::Runtime(error.clone()));
        }
        if let Some(result) = &self.lambda_invoke_result {
            return Ok(result.clone());
        }
        Ok(LambdaInvokeResult {
            status_code: 200,
            payload: "{}".to_string(),
            function_error: None,
        })
    }

    fn delete_lambda_function(
        &self,
        _endpoint_url: &str,
        function_name: &str,
    ) -> Result<bool, EtherError> {
        self.calls
            .push(format!("cloud.delete_lambda_function:{function_name}"));
        if let Some(error) = &self.lambda_delete_error {
            return Err(EtherError::Runtime(error.clone()));
        }
        Ok(true)
    }
}

#[derive(Debug, Clone)]
pub struct FixedClock {
    millis: Arc<Mutex<u64>>,
}

impl FixedClock {
    pub fn new(unix_millis: u64) -> Self {
        Self {
            millis: Arc::new(Mutex::new(unix_millis)),
        }
    }

    pub fn advance_millis(&self, delta: u64) {
        let mut guard = self.millis.lock().expect("clock mutex poisoned");
        *guard += delta;
    }

    pub fn advance_secs(&self, delta: u64) {
        self.advance_millis(delta * 1000);
    }
}

impl Clock for FixedClock {
    fn now_unix_millis(&self) -> u64 {
        *self.millis.lock().expect("clock mutex poisoned")
    }
}

#[derive(Debug, Default, Clone)]
pub struct InMemoryWorkspaceFiles {
    files: BTreeMap<PathBuf, String>,
}

impl InMemoryWorkspaceFiles {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert_text(&mut self, path: PathBuf, contents: &str) {
        self.files.insert(path, contents.to_string());
    }

    pub fn text(&self, path: &Path) -> Option<String> {
        self.files.get(path).cloned()
    }
}

impl WorkspaceFiles for InMemoryWorkspaceFiles {
    fn read_file(&self, path: &Path) -> Result<Option<String>, EtherError> {
        Ok(self.files.get(path).cloned())
    }

    fn write_file(&mut self, path: &Path, content: &str) -> Result<(), EtherError> {
        self.files.insert(path.to_path_buf(), content.to_string());
        Ok(())
    }
}
