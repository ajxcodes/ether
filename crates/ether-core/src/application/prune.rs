use std::collections::{BTreeMap, BTreeSet};

use super::api_gateway::cleanup_api_gateway;
use super::ecs::{cleanup_ecs, sweep_ecs_containers};
use super::lambda::{cleanup_lambda, sweep_lambda_containers};
use super::lifecycle;
use super::nested_cleanup::{
    sandbox_has_nested_services, sweep_nested_resources,
    verify_nested_cleanup_after_ministack_stop, NestedCleanupReport, NestedCleanupTarget,
};
use super::opensearch::{cleanup_opensearch, sweep_opensearch_containers};
use super::redaction::redact_error;
use super::resources::{cleanup_resources, pending_resources_exist};
use crate::domain::{
    is_sandbox_container_name, ministack_container_name, ministack_endpoint_url,
    sandbox_id_from_container_name, sandbox_label_filter, sandbox_network_name, ApiGatewayRecord,
    EcsRecord, EtherError, LambdaFunctionRecord, LambdaRecord, LifecycleEventKind, NetworkId,
    OpensearchDomainRecord, PruneReport, ResourcesRecord, SandboxId, SandboxRecord,
    LABEL_SANDBOX_KEY, MANAGED_LABEL, MINISTACK_CONTAINER_PORT, MINISTACK_INSTANCE_LABEL_KEY,
};
use crate::ports::{Clock, CloudProvisioner, ContainerRuntime, EventSink, SandboxStateRepository};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PruneScope {
    All,
    Sandbox(SandboxId),
}

#[derive(Debug, Clone)]
struct DatabaseCleanupTask {
    identifier: String,
    sandbox_id: Option<SandboxId>,
    pending: bool,
    endpoint: String,
}

#[derive(Debug, Clone)]
struct CacheCleanupTask {
    identifier: String,
    sandbox_id: Option<SandboxId>,
    pending: bool,
    endpoint: String,
}

#[derive(Debug, Clone)]
struct ResourceCleanupTask {
    sandbox_id: SandboxId,
    endpoint: String,
    resources: ResourcesRecord,
}

#[derive(Debug, Clone)]
struct EcsCleanupTask {
    sandbox_id: SandboxId,
    endpoint: String,
    ecs: EcsRecord,
    pending: bool,
}

#[derive(Debug, Clone)]
struct OpenSearchCleanupTask {
    identifier: String,
    sandbox_id: Option<SandboxId>,
    endpoint: String,
    record: OpensearchDomainRecord,
    pending: bool,
}

#[derive(Debug, Clone)]
struct ApiGatewayCleanupTask {
    identifier: String,
    sandbox_id: Option<SandboxId>,
    endpoint: String,
    record: ApiGatewayRecord,
    pending: bool,
}

#[derive(Debug, Clone)]
struct LambdaCleanupTask {
    sandbox_id: Option<SandboxId>,
    endpoint: String,
    lambda: LambdaRecord,
    pending: bool,
}

pub struct PruneUseCase<'a> {
    runtime: Option<&'a dyn ContainerRuntime>,
    repository: &'a mut dyn SandboxStateRepository,
    events: &'a mut dyn EventSink,
    clock: &'a dyn Clock,
    cloud: Option<&'a dyn CloudProvisioner>,
    db_instance_identifiers: Vec<String>,
    cache_instance_identifiers: Vec<String>,
    endpoint_url: Option<String>,
    opensearch_domains: Vec<String>,
    api_gateway_apis: Vec<String>,
    lambda_functions: Vec<String>,
    secrets: Vec<String>,
}

impl<'a> PruneUseCase<'a> {
    pub fn new(
        runtime: Option<&'a dyn ContainerRuntime>,
        repository: &'a mut dyn SandboxStateRepository,
        events: &'a mut dyn EventSink,
        clock: &'a dyn Clock,
    ) -> Self {
        Self {
            runtime,
            repository,
            events,
            clock,
            cloud: None,
            db_instance_identifiers: Vec::new(),
            cache_instance_identifiers: Vec::new(),
            endpoint_url: None,
            opensearch_domains: Vec::new(),
            api_gateway_apis: Vec::new(),
            lambda_functions: Vec::new(),
            secrets: Vec::new(),
        }
    }

    pub fn with_cloud(mut self, cloud: &'a dyn CloudProvisioner) -> Self {
        self.cloud = Some(cloud);
        self
    }

    pub fn with_db_instances(mut self, identifiers: Vec<String>) -> Self {
        self.db_instance_identifiers = identifiers;
        self
    }

    pub fn with_cache_instances(mut self, identifiers: Vec<String>) -> Self {
        self.cache_instance_identifiers = identifiers;
        self
    }

    pub fn with_endpoint_url(mut self, endpoint_url: impl Into<String>) -> Self {
        self.endpoint_url = Some(endpoint_url.into());
        self
    }

    pub fn with_opensearch_domains(mut self, identifiers: Vec<String>) -> Self {
        self.opensearch_domains = identifiers;
        self
    }

    pub fn with_api_gateway_apis(mut self, identifiers: Vec<String>) -> Self {
        self.api_gateway_apis = identifiers;
        self
    }

    pub fn with_lambda_functions(mut self, names: Vec<String>) -> Self {
        self.lambda_functions = names;
        self
    }

    pub fn with_secrets(mut self, secrets: Vec<String>) -> Self {
        self.secrets = secrets;
        self
    }

    pub async fn execute(&mut self, scope: PruneScope) -> Result<PruneReport, EtherError> {
        let start_ms = self.clock.now_unix_millis();
        let secrets = self.secrets.clone();
        let secret_refs: Vec<&str> = secrets.iter().map(String::as_str).collect();
        let records = self.repository.list()?;
        let record_map: BTreeMap<SandboxId, SandboxRecord> = records
            .iter()
            .cloned()
            .map(|record| (record.id.clone(), record))
            .collect();
        let in_scope = |id: &SandboxId| match &scope {
            PruneScope::All => true,
            PruneScope::Sandbox(target) => target == id,
        };

        let mut discovered_ids: BTreeSet<SandboxId> = BTreeSet::new();
        let mut reachable_ids: BTreeSet<SandboxId> = BTreeSet::new();
        let mut runtime_initial_ok = false;
        if let Some(runtime) = self.runtime {
            if let Ok(statuses) = runtime.list_containers().await {
                runtime_initial_ok = true;
                for status in &statuses {
                    let name = status.name.trim().trim_start_matches('/');
                    if is_sandbox_container_name(name) {
                        if let Some(id) = sandbox_id_from_container_name(name) {
                            discovered_ids.insert(id);
                        }
                    }
                    if let Some(owner) = status.labels.get(LABEL_SANDBOX_KEY) {
                        if let Ok(id) = SandboxId::new(owner.clone()) {
                            discovered_ids.insert(id);
                        }
                    }
                    if let Some(instance) = status.labels.get(MINISTACK_INSTANCE_LABEL_KEY) {
                        if let Some(raw) = instance.split(':').next() {
                            if let Ok(id) = SandboxId::new(raw) {
                                discovered_ids.insert(id);
                            }
                        }
                    }
                }
                for id in discovered_ids.iter().chain(record_map.keys()) {
                    let container_name = record_map
                        .get(id)
                        .and_then(|record| record.container_name.clone())
                        .unwrap_or_else(|| ministack_container_name(id));
                    if statuses.iter().any(|status| {
                        status.running
                            && status.name.trim().trim_start_matches('/') == container_name
                    }) {
                        reachable_ids.insert(id.clone());
                    }
                }
            }
            if let Ok(networks) = runtime.list_networks().await {
                for network in networks {
                    let name = network.name.trim();
                    if let Some(rest) = name.strip_prefix("ether-net-") {
                        if let Ok(id) = SandboxId::new(rest.to_string()) {
                            discovered_ids.insert(id);
                        }
                    }
                    if let Some(owner) = network.labels.get(LABEL_SANDBOX_KEY) {
                        if let Ok(id) = SandboxId::new(owner.clone()) {
                            discovered_ids.insert(id);
                        }
                    }
                    if let Some(instance) = network.labels.get(MINISTACK_INSTANCE_LABEL_KEY) {
                        if let Some(raw) = instance.split(':').next() {
                            if let Ok(id) = SandboxId::new(raw) {
                                discovered_ids.insert(id);
                            }
                        }
                    }
                }
            }
            if let Ok(volumes) = runtime.list_volumes().await {
                for volume in volumes {
                    if let Some(owner) = volume.labels.get(LABEL_SANDBOX_KEY) {
                        if let Ok(id) = SandboxId::new(owner.clone()) {
                            discovered_ids.insert(id);
                        }
                    }
                    if let Some(instance) = volume.labels.get(MINISTACK_INSTANCE_LABEL_KEY) {
                        if let Some(raw) = instance.split(':').next() {
                            if let Ok(id) = SandboxId::new(raw) {
                                discovered_ids.insert(id);
                            }
                        }
                    }
                }
            }
        }

        let mut tasks: Vec<DatabaseCleanupTask> = Vec::new();
        let mut seen_identifiers: BTreeSet<String> = BTreeSet::new();
        for record in &records {
            if let Some(database) = &record.database {
                let endpoint = record
                    .endpoint_url
                    .clone()
                    .or_else(|| record.port.map(ministack_endpoint_url))
                    .or_else(|| self.endpoint_url.clone())
                    .unwrap_or_else(|| ministack_endpoint_url(MINISTACK_CONTAINER_PORT));
                tasks.push(DatabaseCleanupTask {
                    identifier: database.instance_identifier.clone(),
                    sandbox_id: Some(record.id.clone()),
                    pending: database.status != "deleted",
                    endpoint,
                });
                seen_identifiers.insert(database.instance_identifier.clone());
            }
        }
        for identifier in &self.db_instance_identifiers {
            if seen_identifiers.contains(identifier) {
                continue;
            }
            let endpoint = self
                .endpoint_url
                .clone()
                .unwrap_or_else(|| ministack_endpoint_url(MINISTACK_CONTAINER_PORT));
            tasks.push(DatabaseCleanupTask {
                identifier: identifier.clone(),
                sandbox_id: sandbox_id_from_rds_identifier(identifier),
                pending: true,
                endpoint,
            });
            seen_identifiers.insert(identifier.clone());
        }
        tasks.sort_by(|left, right| left.identifier.cmp(&right.identifier));
        let active_tasks: Vec<DatabaseCleanupTask> = match &scope {
            PruneScope::All => tasks,
            PruneScope::Sandbox(id) => tasks
                .into_iter()
                .filter(|task| task.sandbox_id.as_ref() == Some(id) || task.sandbox_id.is_none())
                .collect(),
        };

        let mut cache_tasks: Vec<CacheCleanupTask> = Vec::new();
        let mut seen_cache_identifiers: BTreeSet<String> = BTreeSet::new();
        for record in &records {
            let endpoint = record
                .endpoint_url
                .clone()
                .or_else(|| record.port.map(ministack_endpoint_url))
                .or_else(|| self.endpoint_url.clone())
                .unwrap_or_else(|| ministack_endpoint_url(MINISTACK_CONTAINER_PORT));
            for cache in [record.redis.as_ref(), record.memcached.as_ref()]
                .into_iter()
                .flatten()
            {
                if seen_cache_identifiers.insert(cache.instance_identifier.clone()) {
                    cache_tasks.push(CacheCleanupTask {
                        identifier: cache.instance_identifier.clone(),
                        sandbox_id: Some(record.id.clone()),
                        pending: cache.status != "deleted",
                        endpoint: endpoint.clone(),
                    });
                }
            }
        }
        for identifier in &self.cache_instance_identifiers {
            if seen_cache_identifiers.contains(identifier) {
                continue;
            }
            let endpoint = self
                .endpoint_url
                .clone()
                .unwrap_or_else(|| ministack_endpoint_url(MINISTACK_CONTAINER_PORT));
            cache_tasks.push(CacheCleanupTask {
                identifier: identifier.clone(),
                sandbox_id: sandbox_id_from_cache_identifier(identifier),
                pending: true,
                endpoint,
            });
            seen_cache_identifiers.insert(identifier.clone());
        }
        cache_tasks.sort_by(|left, right| left.identifier.cmp(&right.identifier));
        let active_cache_tasks: Vec<CacheCleanupTask> = match &scope {
            PruneScope::All => cache_tasks,
            PruneScope::Sandbox(id) => cache_tasks
                .into_iter()
                .filter(|task| task.sandbox_id.as_ref() == Some(id) || task.sandbox_id.is_none())
                .collect(),
        };

        let mut resource_tasks: Vec<ResourceCleanupTask> = Vec::new();
        for record in &records {
            if record.resources.is_empty() {
                continue;
            }
            if let PruneScope::Sandbox(id) = &scope {
                if &record.id != id {
                    continue;
                }
            }
            let endpoint = record
                .endpoint_url
                .clone()
                .or_else(|| record.port.map(ministack_endpoint_url))
                .or_else(|| self.endpoint_url.clone())
                .unwrap_or_else(|| ministack_endpoint_url(MINISTACK_CONTAINER_PORT));
            resource_tasks.push(ResourceCleanupTask {
                sandbox_id: record.id.clone(),
                endpoint,
                resources: record.resources.clone(),
            });
        }
        resource_tasks.sort_by(|left, right| {
            left.sandbox_id
                .as_str()
                .cmp(right.sandbox_id.as_str())
                .then_with(|| left.endpoint.cmp(&right.endpoint))
        });

        let mut ecs_tasks: Vec<EcsCleanupTask> = Vec::new();
        for record in &records {
            if record.ecs.is_empty() {
                continue;
            }
            if let PruneScope::Sandbox(id) = &scope {
                if &record.id != id {
                    continue;
                }
            }
            let endpoint = record
                .endpoint_url
                .clone()
                .or_else(|| record.port.map(ministack_endpoint_url))
                .or_else(|| self.endpoint_url.clone())
                .unwrap_or_else(|| ministack_endpoint_url(MINISTACK_CONTAINER_PORT));
            ecs_tasks.push(EcsCleanupTask {
                sandbox_id: record.id.clone(),
                endpoint,
                pending: record.ecs.cleanup_pending(),
                ecs: record.ecs.clone(),
            });
        }
        ecs_tasks.sort_by(|left, right| {
            left.sandbox_id
                .as_str()
                .cmp(right.sandbox_id.as_str())
                .then_with(|| left.endpoint.cmp(&right.endpoint))
        });

        let mut opensearch_tasks: Vec<OpenSearchCleanupTask> = Vec::new();
        let mut seen_opensearch: BTreeSet<String> = BTreeSet::new();
        for record in &records {
            let Some(opensearch) = record.opensearch.as_ref() else {
                continue;
            };
            if let PruneScope::Sandbox(id) = &scope {
                if &record.id != id {
                    continue;
                }
            }
            let endpoint = record
                .endpoint_url
                .clone()
                .or_else(|| record.port.map(ministack_endpoint_url))
                .or_else(|| self.endpoint_url.clone())
                .unwrap_or_else(|| ministack_endpoint_url(MINISTACK_CONTAINER_PORT));
            if seen_opensearch.insert(opensearch.domain_name.clone()) {
                opensearch_tasks.push(OpenSearchCleanupTask {
                    identifier: opensearch.domain_name.clone(),
                    sandbox_id: Some(record.id.clone()),
                    endpoint,
                    record: opensearch.clone(),
                    pending: opensearch.status != "deleted",
                });
            }
        }
        for identifier in &self.opensearch_domains {
            if seen_opensearch.contains(identifier) {
                continue;
            }
            let endpoint = self
                .endpoint_url
                .clone()
                .unwrap_or_else(|| ministack_endpoint_url(MINISTACK_CONTAINER_PORT));
            let record = fallback_opensearch_record(identifier);
            let pending = true;
            opensearch_tasks.push(OpenSearchCleanupTask {
                identifier: identifier.clone(),
                sandbox_id: None,
                endpoint,
                record,
                pending,
            });
            seen_opensearch.insert(identifier.clone());
        }
        opensearch_tasks.sort_by(|left, right| left.identifier.cmp(&right.identifier));
        let mut active_opensearch_tasks: Vec<OpenSearchCleanupTask> = match &scope {
            PruneScope::All => opensearch_tasks,
            PruneScope::Sandbox(id) => opensearch_tasks
                .into_iter()
                .filter(|task| task.sandbox_id.as_ref() == Some(id) || task.sandbox_id.is_none())
                .collect(),
        };

        let mut api_gateway_tasks: Vec<ApiGatewayCleanupTask> = Vec::new();
        let mut seen_api_gateway: BTreeSet<String> = BTreeSet::new();
        for record in &records {
            let Some(api_gateway) = record.api_gateway.as_ref() else {
                continue;
            };
            if let PruneScope::Sandbox(id) = &scope {
                if &record.id != id {
                    continue;
                }
            }
            let endpoint = record
                .endpoint_url
                .clone()
                .or_else(|| record.port.map(ministack_endpoint_url))
                .or_else(|| self.endpoint_url.clone())
                .unwrap_or_else(|| ministack_endpoint_url(MINISTACK_CONTAINER_PORT));
            if seen_api_gateway.insert(api_gateway.api_id.clone()) {
                api_gateway_tasks.push(ApiGatewayCleanupTask {
                    identifier: api_gateway.api_id.clone(),
                    sandbox_id: Some(record.id.clone()),
                    endpoint,
                    record: api_gateway.clone(),
                    pending: api_gateway.status != "deleted",
                });
            }
        }
        for identifier in &self.api_gateway_apis {
            if seen_api_gateway.contains(identifier) {
                continue;
            }
            let endpoint = self
                .endpoint_url
                .clone()
                .unwrap_or_else(|| ministack_endpoint_url(MINISTACK_CONTAINER_PORT));
            let record = fallback_api_gateway_record(identifier);
            api_gateway_tasks.push(ApiGatewayCleanupTask {
                identifier: identifier.clone(),
                sandbox_id: None,
                endpoint,
                record,
                pending: true,
            });
            seen_api_gateway.insert(identifier.clone());
        }
        api_gateway_tasks.sort_by(|left, right| left.identifier.cmp(&right.identifier));
        let mut active_api_gateway_tasks: Vec<ApiGatewayCleanupTask> = match &scope {
            PruneScope::All => api_gateway_tasks,
            PruneScope::Sandbox(id) => api_gateway_tasks
                .into_iter()
                .filter(|task| task.sandbox_id.as_ref() == Some(id) || task.sandbox_id.is_none())
                .collect(),
        };

        let mut lambda_tasks: Vec<LambdaCleanupTask> = Vec::new();
        let mut seen_lambda_names: BTreeSet<String> = BTreeSet::new();
        for record in &records {
            if record.lambda.is_empty() {
                continue;
            }
            if let PruneScope::Sandbox(id) = &scope {
                if &record.id != id {
                    continue;
                }
            }
            let endpoint = record
                .endpoint_url
                .clone()
                .or_else(|| record.port.map(ministack_endpoint_url))
                .or_else(|| self.endpoint_url.clone())
                .unwrap_or_else(|| ministack_endpoint_url(MINISTACK_CONTAINER_PORT));
            for function in &record.lambda.functions {
                seen_lambda_names.insert(function.name.clone());
            }
            lambda_tasks.push(LambdaCleanupTask {
                sandbox_id: Some(record.id.clone()),
                endpoint,
                pending: record.lambda.cleanup_pending(),
                lambda: record.lambda.clone(),
            });
        }
        let explicit_lambda: Vec<String> = self
            .lambda_functions
            .iter()
            .filter(|name| !seen_lambda_names.contains(*name))
            .cloned()
            .collect();
        if !explicit_lambda.is_empty() {
            let endpoint = self
                .endpoint_url
                .clone()
                .unwrap_or_else(|| ministack_endpoint_url(MINISTACK_CONTAINER_PORT));
            lambda_tasks.push(LambdaCleanupTask {
                sandbox_id: None,
                endpoint,
                lambda: fallback_lambda_record(&explicit_lambda),
                pending: true,
            });
        }
        lambda_tasks.sort_by(|left, right| {
            let left_key = left
                .sandbox_id
                .as_ref()
                .map(|id| id.as_str())
                .unwrap_or_default();
            let right_key = right
                .sandbox_id
                .as_ref()
                .map(|id| id.as_str())
                .unwrap_or_default();
            left_key.cmp(right_key).then_with(|| {
                let left_name = left
                    .lambda
                    .functions
                    .first()
                    .map(|function| function.name.as_str())
                    .unwrap_or_default();
                let right_name = right
                    .lambda
                    .functions
                    .first()
                    .map(|function| function.name.as_str())
                    .unwrap_or_default();
                left_name.cmp(right_name)
            })
        });
        let mut active_lambda_tasks: Vec<LambdaCleanupTask> = match &scope {
            PruneScope::All => lambda_tasks,
            PruneScope::Sandbox(id) => lambda_tasks
                .into_iter()
                .filter(|task| task.sandbox_id.as_ref() == Some(id) || task.sandbox_id.is_none())
                .collect(),
        };

        let mut failed_sandboxes: BTreeSet<SandboxId> = BTreeSet::new();
        let mut failed_rds_identifiers: BTreeSet<String> = BTreeSet::new();
        let mut failed_cache_identifiers: BTreeSet<String> = BTreeSet::new();
        let mut failed_opensearch_domains: BTreeSet<String> = BTreeSet::new();
        let mut failed_api_gateway_apis: BTreeSet<String> = BTreeSet::new();
        let mut error_emitted: BTreeSet<SandboxId> = BTreeSet::new();
        let mut first_error: Option<EtherError> = None;
        let mut cleaned_resource_sandboxes: BTreeSet<SandboxId> = BTreeSet::new();
        let mut cleaned_ecs_sandboxes: BTreeSet<SandboxId> = BTreeSet::new();
        let mut cleaned_opensearch_sandboxes: BTreeSet<SandboxId> = BTreeSet::new();
        let mut cleaned_api_gateway_sandboxes: BTreeSet<SandboxId> = BTreeSet::new();
        let mut cleaned_lambda_sandboxes: BTreeSet<SandboxId> = BTreeSet::new();
        let mut cleaned_database_identifiers: BTreeSet<String> = BTreeSet::new();
        let mut cleaned_cache_identifiers: BTreeSet<String> = BTreeSet::new();

        let mut nested_targets: BTreeMap<SandboxId, NestedCleanupTarget> = BTreeMap::new();
        for record in &records {
            if in_scope(&record.id) {
                nested_targets.insert(record.id.clone(), NestedCleanupTarget::from_record(record));
            }
        }
        for id in &discovered_ids {
            if in_scope(id) {
                nested_targets
                    .entry(id.clone())
                    .or_insert_with(|| NestedCleanupTarget::from_sandbox_id(id));
            }
        }
        for task in &active_tasks {
            if let Some(id) = task.sandbox_id.as_ref() {
                if let Some(target) = nested_targets.get_mut(id) {
                    *target = target.clone().with_identifier(task.identifier.clone());
                }
            }
        }
        for task in &active_cache_tasks {
            if let Some(id) = task.sandbox_id.as_ref() {
                if let Some(target) = nested_targets.get_mut(id) {
                    *target = target.clone().with_identifier(task.identifier.clone());
                }
            }
        }
        for task in &active_opensearch_tasks {
            if let Some(id) = task.sandbox_id.as_ref() {
                if let Some(target) = nested_targets.get_mut(id) {
                    *target = target.clone().with_identifier(task.identifier.clone());
                }
            }
        }
        for task in &active_api_gateway_tasks {
            if let Some(id) = task.sandbox_id.as_ref() {
                if let Some(target) = nested_targets.get_mut(id) {
                    *target = target.clone().with_identifier(task.identifier.clone());
                }
            }
        }
        for task in &active_lambda_tasks {
            if let Some(id) = task.sandbox_id.as_ref() {
                if let Some(target) = nested_targets.get_mut(id) {
                    for function in &task.lambda.functions {
                        *target = target.clone().with_identifier(function.name.clone());
                    }
                }
            }
        }
        for task in &ecs_tasks {
            if let Some(target) = nested_targets.get_mut(&task.sandbox_id) {
                if let Some(cluster) = task.ecs.cluster.as_ref() {
                    *target = target.clone().with_identifier(cluster.name.clone());
                }
            }
        }
        for identifier in &self.db_instance_identifiers {
            if let Some(id) = sandbox_id_from_rds_identifier(identifier) {
                if let Some(target) = nested_targets.get_mut(&id) {
                    *target = target.clone().with_identifier(identifier.clone());
                }
            }
        }
        for identifier in &self.cache_instance_identifiers {
            if let Some(id) = sandbox_id_from_cache_identifier(identifier) {
                if let Some(target) = nested_targets.get_mut(&id) {
                    *target = target.clone().with_identifier(identifier.clone());
                }
            }
        }
        let mut unreachable_ids: BTreeSet<SandboxId> = BTreeSet::new();
        if self.runtime.is_some() && runtime_initial_ok {
            for id in nested_targets.keys() {
                if !reachable_ids.contains(id) {
                    unreachable_ids.insert(id.clone());
                }
            }
        }
        let mut deferred_cloud_failures: BTreeMap<SandboxId, EtherError> = BTreeMap::new();
        let mut nested_reports: BTreeMap<SandboxId, NestedCleanupReport> = BTreeMap::new();
        let mut runtime_sweep_ok: BTreeMap<SandboxId, bool> = BTreeMap::new();

        if let Some(cloud) = self.cloud {
            for task in &mut active_api_gateway_tasks {
                if !task.pending {
                    continue;
                }
                match cleanup_api_gateway(cloud, &task.endpoint, &mut task.record, true) {
                    Ok(()) => {
                        if let Some(id) = task.sandbox_id.as_ref() {
                            cleaned_api_gateway_sandboxes.insert(id.clone());
                        }
                    }
                    Err(error) => {
                        let defer = task
                            .sandbox_id
                            .as_ref()
                            .is_some_and(|id| unreachable_ids.contains(id));
                        if !defer {
                            failed_api_gateway_apis.insert(task.identifier.clone());
                        }
                        record_or_defer_prune_failure(
                            self.events,
                            self.clock,
                            start_ms,
                            task.sandbox_id.as_ref(),
                            error,
                            &unreachable_ids,
                            &mut deferred_cloud_failures,
                            &mut failed_sandboxes,
                            &mut error_emitted,
                            &mut first_error,
                            &secret_refs,
                        );
                    }
                }
            }
            for task in &mut active_lambda_tasks {
                if !task.pending {
                    continue;
                }
                match cleanup_lambda(cloud, &task.endpoint, &mut task.lambda, true) {
                    Ok(()) => {
                        if let Some(id) = task.sandbox_id.as_ref() {
                            cleaned_lambda_sandboxes.insert(id.clone());
                        }
                    }
                    Err(error) => {
                        record_or_defer_prune_failure(
                            self.events,
                            self.clock,
                            start_ms,
                            task.sandbox_id.as_ref(),
                            error,
                            &unreachable_ids,
                            &mut deferred_cloud_failures,
                            &mut failed_sandboxes,
                            &mut error_emitted,
                            &mut first_error,
                            &secret_refs,
                        );
                    }
                }
            }
            for task in &mut active_opensearch_tasks {
                if !task.pending {
                    continue;
                }
                match cleanup_opensearch(cloud, &task.endpoint, &mut task.record, true) {
                    Ok(()) => {
                        if let Some(id) = task.sandbox_id.as_ref() {
                            cleaned_opensearch_sandboxes.insert(id.clone());
                        }
                    }
                    Err(error) => {
                        let defer = task
                            .sandbox_id
                            .as_ref()
                            .is_some_and(|id| unreachable_ids.contains(id));
                        if !defer {
                            failed_opensearch_domains.insert(task.identifier.clone());
                        }
                        record_or_defer_prune_failure(
                            self.events,
                            self.clock,
                            start_ms,
                            task.sandbox_id.as_ref(),
                            error,
                            &unreachable_ids,
                            &mut deferred_cloud_failures,
                            &mut failed_sandboxes,
                            &mut error_emitted,
                            &mut first_error,
                            &secret_refs,
                        );
                    }
                }
            }
            for task in &mut ecs_tasks {
                if !task.pending {
                    continue;
                }
                match cleanup_ecs(cloud, &task.endpoint, &mut task.ecs, true) {
                    Ok(()) => {
                        cleaned_ecs_sandboxes.insert(task.sandbox_id.clone());
                    }
                    Err(error) => {
                        record_or_defer_prune_failure(
                            self.events,
                            self.clock,
                            start_ms,
                            Some(&task.sandbox_id),
                            error,
                            &unreachable_ids,
                            &mut deferred_cloud_failures,
                            &mut failed_sandboxes,
                            &mut error_emitted,
                            &mut first_error,
                            &secret_refs,
                        );
                    }
                }
            }
            for task in &active_tasks {
                if !task.pending {
                    continue;
                }
                match cloud.delete_db_instance(&task.endpoint, &task.identifier) {
                    Ok(_) => {
                        cleaned_database_identifiers.insert(task.identifier.clone());
                    }
                    Err(error) => {
                        let defer = task
                            .sandbox_id
                            .as_ref()
                            .is_some_and(|id| unreachable_ids.contains(id));
                        if !defer {
                            failed_rds_identifiers.insert(task.identifier.clone());
                        }
                        record_or_defer_prune_failure(
                            self.events,
                            self.clock,
                            start_ms,
                            task.sandbox_id.as_ref(),
                            error,
                            &unreachable_ids,
                            &mut deferred_cloud_failures,
                            &mut failed_sandboxes,
                            &mut error_emitted,
                            &mut first_error,
                            &secret_refs,
                        );
                    }
                }
            }
            for task in &active_cache_tasks {
                if !task.pending {
                    continue;
                }
                match cloud.delete_cache_instance(&task.endpoint, &task.identifier) {
                    Ok(_) => {
                        cleaned_cache_identifiers.insert(task.identifier.clone());
                    }
                    Err(error) => {
                        let defer = task
                            .sandbox_id
                            .as_ref()
                            .is_some_and(|id| unreachable_ids.contains(id));
                        if !defer {
                            failed_cache_identifiers.insert(task.identifier.clone());
                        }
                        record_or_defer_prune_failure(
                            self.events,
                            self.clock,
                            start_ms,
                            task.sandbox_id.as_ref(),
                            error,
                            &unreachable_ids,
                            &mut deferred_cloud_failures,
                            &mut failed_sandboxes,
                            &mut error_emitted,
                            &mut first_error,
                            &secret_refs,
                        );
                    }
                }
            }
            for task in &mut resource_tasks {
                if !pending_resources_exist(&task.resources) {
                    continue;
                }
                match cleanup_resources(cloud, &task.endpoint, &mut task.resources, true) {
                    Ok(()) => {
                        cleaned_resource_sandboxes.insert(task.sandbox_id.clone());
                    }
                    Err(error) => {
                        record_or_defer_prune_failure(
                            self.events,
                            self.clock,
                            start_ms,
                            Some(&task.sandbox_id),
                            error,
                            &unreachable_ids,
                            &mut deferred_cloud_failures,
                            &mut failed_sandboxes,
                            &mut error_emitted,
                            &mut first_error,
                            &secret_refs,
                        );
                    }
                }
            }
        }

        if let Some(runtime) = self.runtime {
            for (id, target) in &nested_targets {
                match sweep_nested_resources(runtime, target).await {
                    Ok(report) => {
                        nested_reports.entry(id.clone()).or_default().merge(report);
                        runtime_sweep_ok.insert(id.clone(), true);
                    }
                    Err(error) => {
                        runtime_sweep_ok.insert(id.clone(), false);
                        record_prune_failure(
                            self.events,
                            self.clock,
                            start_ms,
                            Some(id),
                            error,
                            &mut failed_sandboxes,
                            &mut error_emitted,
                            &mut first_error,
                            &secret_refs,
                        );
                    }
                }
            }
            for task in &ecs_tasks {
                if let Err(error) = sweep_ecs_containers(runtime, &task.sandbox_id, &task.ecs).await
                {
                    record_prune_failure(
                        self.events,
                        self.clock,
                        start_ms,
                        Some(&task.sandbox_id),
                        error,
                        &mut failed_sandboxes,
                        &mut error_emitted,
                        &mut first_error,
                        &secret_refs,
                    );
                }
            }
            for task in &active_opensearch_tasks {
                let Some(sandbox_id) = task.sandbox_id.as_ref() else {
                    continue;
                };
                let domains = vec![task.identifier.clone()];
                if let Err(error) = sweep_opensearch_containers(runtime, sandbox_id, &domains).await
                {
                    record_prune_failure(
                        self.events,
                        self.clock,
                        start_ms,
                        Some(sandbox_id),
                        error,
                        &mut failed_sandboxes,
                        &mut error_emitted,
                        &mut first_error,
                        &secret_refs,
                    );
                }
            }
            for task in &active_lambda_tasks {
                let Some(sandbox_id) = task.sandbox_id.as_ref() else {
                    continue;
                };
                if let Err(error) = sweep_lambda_containers(runtime, sandbox_id).await {
                    record_prune_failure(
                        self.events,
                        self.clock,
                        start_ms,
                        Some(sandbox_id),
                        error,
                        &mut failed_sandboxes,
                        &mut error_emitted,
                        &mut first_error,
                        &secret_refs,
                    );
                }
            }
        }

        let mut ids: BTreeSet<SandboxId> = BTreeSet::new();
        let mut networks: BTreeSet<String> = BTreeSet::new();

        match &scope {
            PruneScope::All => {
                if let Some(runtime) = self.runtime {
                    let report = runtime
                        .prune_by_label(MANAGED_LABEL)
                        .await
                        .map_err(|error| redact_error(&error, &secret_refs))?;
                    for id in report.removed {
                        ids.insert(id);
                    }

                    for status in runtime.list_containers().await? {
                        let trimmed = status.name.trim().trim_start_matches('/').to_string();
                        if is_sandbox_container_name(&trimmed) {
                            if let Some(id) = sandbox_id_from_container_name(&trimmed) {
                                match runtime.stop_and_remove_container(&trimmed).await {
                                    Ok(()) => {
                                        ids.insert(id);
                                    }
                                    Err(error) => {
                                        record_prune_failure(
                                            self.events,
                                            self.clock,
                                            start_ms,
                                            Some(&id),
                                            error,
                                            &mut failed_sandboxes,
                                            &mut error_emitted,
                                            &mut first_error,
                                            &secret_refs,
                                        );
                                    }
                                }
                            }
                        }
                    }

                    let pruned_networks = runtime
                        .prune_networks_by_label(MANAGED_LABEL)
                        .await
                        .map_err(|error| redact_error(&error, &secret_refs))?;
                    for network in pruned_networks {
                        networks.insert(network.as_str().to_string());
                    }

                    for record in &records {
                        ids.insert(record.id.clone());
                    }
                    for id in nested_targets.keys() {
                        ids.insert(id.clone());
                    }
                    let discovered: Vec<SandboxId> = ids.iter().cloned().collect();
                    for id in discovered {
                        let network_name = sandbox_network_name(&id);
                        if runtime.remove_network(&network_name).await.is_ok() {
                            networks.insert(network_name);
                        }
                    }
                }

                for record in &records {
                    ids.insert(record.id.clone());
                }
                for id in nested_targets.keys() {
                    ids.insert(id.clone());
                }
            }
            PruneScope::Sandbox(id) => {
                if let Some(runtime) = self.runtime {
                    let filter = sandbox_label_filter(id);
                    if let Err(error) = runtime.prune_by_label(&filter).await {
                        record_prune_failure(
                            self.events,
                            self.clock,
                            start_ms,
                            Some(id),
                            error,
                            &mut failed_sandboxes,
                            &mut error_emitted,
                            &mut first_error,
                            &secret_refs,
                        );
                    }

                    let container_name = ministack_container_name(id);
                    if let Err(error) = runtime.stop_and_remove_container(&container_name).await {
                        record_prune_failure(
                            self.events,
                            self.clock,
                            start_ms,
                            Some(id),
                            error,
                            &mut failed_sandboxes,
                            &mut error_emitted,
                            &mut first_error,
                            &secret_refs,
                        );
                    }

                    let network_name = sandbox_network_name(id);
                    match runtime.remove_network(&network_name).await {
                        Ok(()) => {
                            networks.insert(network_name);
                        }
                        Err(error) => {
                            record_prune_failure(
                                self.events,
                                self.clock,
                                start_ms,
                                Some(id),
                                error,
                                &mut failed_sandboxes,
                                &mut error_emitted,
                                &mut first_error,
                                &secret_refs,
                            );
                        }
                    }
                }
                ids.insert(id.clone());
            }
        }

        if let Some(runtime) = self.runtime {
            if !active_tasks.is_empty() {
                match runtime.list_containers().await {
                    Ok(statuses) => {
                        for task in &active_tasks {
                            let mut task_error: Option<EtherError> = None;
                            for status in &statuses {
                                if status.name.contains(&task.identifier) {
                                    if let Err(error) =
                                        runtime.stop_and_remove_container(&status.name).await
                                    {
                                        if task_error.is_none() {
                                            task_error = Some(error);
                                        }
                                    }
                                }
                            }
                            if let Some(error) = task_error {
                                failed_rds_identifiers.insert(task.identifier.clone());
                                record_prune_failure(
                                    self.events,
                                    self.clock,
                                    start_ms,
                                    task.sandbox_id.as_ref(),
                                    error,
                                    &mut failed_sandboxes,
                                    &mut error_emitted,
                                    &mut first_error,
                                    &secret_refs,
                                );
                            }
                        }
                    }
                    Err(error) => {
                        for task in &active_tasks {
                            failed_rds_identifiers.insert(task.identifier.clone());
                            if let Some(id) = task.sandbox_id.as_ref() {
                                failed_sandboxes.insert(id.clone());
                            }
                        }
                        let first_id = active_tasks
                            .iter()
                            .find_map(|task| task.sandbox_id.as_ref());
                        record_prune_failure(
                            self.events,
                            self.clock,
                            start_ms,
                            first_id,
                            error,
                            &mut failed_sandboxes,
                            &mut error_emitted,
                            &mut first_error,
                            &secret_refs,
                        );
                    }
                }
            }
        }

        if let Some(runtime) = self.runtime {
            if !active_cache_tasks.is_empty() {
                match runtime.list_containers().await {
                    Ok(statuses) => {
                        for task in &active_cache_tasks {
                            let mut task_error: Option<EtherError> = None;
                            for status in &statuses {
                                if status.name.contains(&task.identifier) {
                                    if let Err(error) =
                                        runtime.stop_and_remove_container(&status.name).await
                                    {
                                        if task_error.is_none() {
                                            task_error = Some(error);
                                        }
                                    }
                                }
                            }
                            if let Some(error) = task_error {
                                failed_cache_identifiers.insert(task.identifier.clone());
                                record_prune_failure(
                                    self.events,
                                    self.clock,
                                    start_ms,
                                    task.sandbox_id.as_ref(),
                                    error,
                                    &mut failed_sandboxes,
                                    &mut error_emitted,
                                    &mut first_error,
                                    &secret_refs,
                                );
                            }
                        }
                    }
                    Err(error) => {
                        for task in &active_cache_tasks {
                            failed_cache_identifiers.insert(task.identifier.clone());
                            if let Some(id) = task.sandbox_id.as_ref() {
                                failed_sandboxes.insert(id.clone());
                            }
                        }
                        let first_id = active_cache_tasks
                            .iter()
                            .find_map(|task| task.sandbox_id.as_ref());
                        record_prune_failure(
                            self.events,
                            self.clock,
                            start_ms,
                            first_id,
                            error,
                            &mut failed_sandboxes,
                            &mut error_emitted,
                            &mut first_error,
                            &secret_refs,
                        );
                    }
                }
            }
        }

        if let Some(runtime) = self.runtime {
            for task in &active_opensearch_tasks {
                let Some(sandbox_id) = task.sandbox_id.as_ref() else {
                    continue;
                };
                let domains = vec![task.identifier.clone()];
                if let Err(error) = sweep_opensearch_containers(runtime, sandbox_id, &domains).await
                {
                    record_prune_failure(
                        self.events,
                        self.clock,
                        start_ms,
                        Some(sandbox_id),
                        error,
                        &mut failed_sandboxes,
                        &mut error_emitted,
                        &mut first_error,
                        &secret_refs,
                    );
                }
            }
            for task in &active_lambda_tasks {
                let Some(sandbox_id) = task.sandbox_id.as_ref() else {
                    continue;
                };
                if let Err(error) = sweep_lambda_containers(runtime, sandbox_id).await {
                    record_prune_failure(
                        self.events,
                        self.clock,
                        start_ms,
                        Some(sandbox_id),
                        error,
                        &mut failed_sandboxes,
                        &mut error_emitted,
                        &mut first_error,
                        &secret_refs,
                    );
                }
            }
        }

        if let Some(runtime) = self.runtime {
            for (id, target) in &nested_targets {
                match verify_nested_cleanup_after_ministack_stop(runtime, target).await {
                    Ok(report) => {
                        nested_reports.entry(id.clone()).or_default().merge(report);
                        if runtime_sweep_ok.get(id).copied().unwrap_or(true)
                            && !failed_sandboxes.contains(id)
                        {
                            runtime_sweep_ok.insert(id.clone(), true);
                        } else {
                            runtime_sweep_ok.insert(id.clone(), false);
                        }
                    }
                    Err(error) => {
                        runtime_sweep_ok.insert(id.clone(), false);
                        deferred_cloud_failures.remove(id);
                        record_prune_failure(
                            self.events,
                            self.clock,
                            start_ms,
                            Some(id),
                            error,
                            &mut failed_sandboxes,
                            &mut error_emitted,
                            &mut first_error,
                            &secret_refs,
                        );
                    }
                }
            }
        }
        let deferred_ids: Vec<SandboxId> = deferred_cloud_failures.keys().cloned().collect();
        for id in deferred_ids {
            let sweep_ok = runtime_sweep_ok.get(&id).copied().unwrap_or(false);
            let can_recover = self.runtime.is_some()
                && unreachable_ids.contains(&id)
                && sweep_ok
                && !failed_sandboxes.contains(&id);
            deferred_cloud_failures.remove(&id);
            if !can_recover {
                continue;
            }
            for task in &mut resource_tasks {
                if task.sandbox_id == id {
                    task.resources.mark_deleted();
                    cleaned_resource_sandboxes.insert(id.clone());
                }
            }
            for task in &mut ecs_tasks {
                if task.sandbox_id == id {
                    task.ecs.mark_deleted();
                    cleaned_ecs_sandboxes.insert(id.clone());
                }
            }
            for task in &mut active_opensearch_tasks {
                if task.sandbox_id.as_ref() == Some(&id) {
                    task.record.mark_deleted();
                    cleaned_opensearch_sandboxes.insert(id.clone());
                    failed_opensearch_domains.remove(&task.identifier);
                }
            }
            for task in &mut active_api_gateway_tasks {
                if task.sandbox_id.as_ref() == Some(&id) {
                    task.record.mark_deleted();
                    cleaned_api_gateway_sandboxes.insert(id.clone());
                    failed_api_gateway_apis.remove(&task.identifier);
                }
            }
            for task in &mut active_lambda_tasks {
                if task.sandbox_id.as_ref() == Some(&id) {
                    task.lambda.mark_deleted();
                    cleaned_lambda_sandboxes.insert(id.clone());
                }
            }
            for task in &active_tasks {
                if task.sandbox_id.as_ref() == Some(&id) {
                    cleaned_database_identifiers.insert(task.identifier.clone());
                }
            }
            for task in &active_cache_tasks {
                if task.sandbox_id.as_ref() == Some(&id) {
                    cleaned_cache_identifiers.insert(task.identifier.clone());
                }
            }
        }

        let removed: Vec<SandboxId> = ids
            .into_iter()
            .filter(|id| !failed_sandboxes.contains(id))
            .collect();
        for id in &removed {
            self.repository.remove(id)?;
            let now_ms = self.clock.now_unix_millis();
            if cleaned_api_gateway_sandboxes.contains(id) {
                if let Some(task) = active_api_gateway_tasks
                    .iter()
                    .find(|task| task.sandbox_id.as_ref() == Some(id))
                {
                    lifecycle::emit_redacted(
                        self.events,
                        id,
                        LifecycleEventKind::ApiGatewayCleaned,
                        now_ms,
                        Some(now_ms.saturating_sub(start_ms)),
                        Some(task.record.event_detail_json()),
                        &secret_refs,
                    )?;
                }
            }
            if cleaned_lambda_sandboxes.contains(id) {
                if let Some(task) = active_lambda_tasks
                    .iter()
                    .find(|task| task.sandbox_id.as_ref() == Some(id))
                {
                    lifecycle::emit_redacted(
                        self.events,
                        id,
                        LifecycleEventKind::LambdaCleaned,
                        now_ms,
                        Some(now_ms.saturating_sub(start_ms)),
                        Some(task.lambda.event_detail_json()),
                        &secret_refs,
                    )?;
                }
            }
            if cleaned_opensearch_sandboxes.contains(id) {
                if let Some(task) = active_opensearch_tasks
                    .iter()
                    .find(|task| task.sandbox_id.as_ref() == Some(id))
                {
                    lifecycle::emit_redacted(
                        self.events,
                        id,
                        LifecycleEventKind::OpensearchCleaned,
                        now_ms,
                        Some(now_ms.saturating_sub(start_ms)),
                        Some(task.record.event_detail_json()),
                        &secret_refs,
                    )?;
                }
            }
            if cleaned_ecs_sandboxes.contains(id) {
                if let Some(task) = ecs_tasks.iter().find(|task| &task.sandbox_id == id) {
                    lifecycle::emit_redacted(
                        self.events,
                        id,
                        LifecycleEventKind::EcsCleaned,
                        now_ms,
                        Some(now_ms.saturating_sub(start_ms)),
                        Some(task.ecs.event_detail_json()),
                        &secret_refs,
                    )?;
                }
            }
            if cleaned_resource_sandboxes.contains(id) {
                if let Some(task) = resource_tasks.iter().find(|task| &task.sandbox_id == id) {
                    lifecycle::emit_redacted(
                        self.events,
                        id,
                        LifecycleEventKind::ResourcesCleaned,
                        now_ms,
                        Some(now_ms.saturating_sub(start_ms)),
                        Some(task.resources.event_detail_json()),
                        &secret_refs,
                    )?;
                }
            }
            if let Some(record) = record_map.get(id) {
                for cache in [record.redis.as_ref(), record.memcached.as_ref()]
                    .into_iter()
                    .flatten()
                {
                    if cleaned_cache_identifiers.contains(&cache.instance_identifier) {
                        lifecycle::emit_redacted(
                            self.events,
                            id,
                            LifecycleEventKind::CacheCleaned,
                            now_ms,
                            Some(now_ms.saturating_sub(start_ms)),
                            Some(cache.event_detail_json()),
                            &secret_refs,
                        )?;
                    }
                }
                if let Some(database) = record.database.as_ref() {
                    if cleaned_database_identifiers.contains(&database.instance_identifier) {
                        lifecycle::emit_redacted(
                            self.events,
                            id,
                            LifecycleEventKind::DatabaseCleaned,
                            now_ms,
                            Some(now_ms.saturating_sub(start_ms)),
                            Some(database.event_detail_json()),
                            &secret_refs,
                        )?;
                    }
                }
                let nested_ran = sandbox_has_nested_services(record)
                    || nested_reports
                        .get(id)
                        .is_some_and(|report| !report.is_empty());
                if nested_ran {
                    let report = nested_reports.get(id).cloned().unwrap_or_default();
                    lifecycle::emit_redacted(
                        self.events,
                        id,
                        LifecycleEventKind::NestedCleanupVerified,
                        now_ms,
                        Some(now_ms.saturating_sub(start_ms)),
                        Some(report.event_detail_json()),
                        &secret_refs,
                    )?;
                }
            }
            lifecycle::emit_redacted(
                self.events,
                id,
                LifecycleEventKind::SandboxPruned,
                now_ms,
                Some(now_ms.saturating_sub(start_ms)),
                None,
                &secret_refs,
            )?;
        }

        let mut removed_networks = Vec::with_capacity(networks.len());
        for name in networks {
            removed_networks.push(NetworkId::new(name)?);
        }
        let removed_rds_instances: Vec<String> = active_tasks
            .iter()
            .map(|task| task.identifier.clone())
            .filter(|identifier| !failed_rds_identifiers.contains(identifier))
            .collect();
        let removed_cache_instances: Vec<String> = active_cache_tasks
            .iter()
            .map(|task| task.identifier.clone())
            .filter(|identifier| !failed_cache_identifiers.contains(identifier))
            .collect();
        let mut removed_secrets: BTreeSet<String> = BTreeSet::new();
        let mut removed_queues: BTreeSet<String> = BTreeSet::new();
        let mut removed_topics: BTreeSet<String> = BTreeSet::new();
        let mut removed_subscriptions: BTreeSet<String> = BTreeSet::new();
        let mut removed_event_buses: BTreeSet<String> = BTreeSet::new();
        let mut removed_event_rules: BTreeSet<String> = BTreeSet::new();
        let mut removed_event_targets: BTreeSet<String> = BTreeSet::new();
        for task in &resource_tasks {
            for secret in &task.resources.secrets {
                if secret.status == "deleted" {
                    removed_secrets.insert(secret.name.clone());
                }
            }
            for queue in &task.resources.queues {
                if queue.status == "deleted" {
                    removed_queues.insert(queue.name.clone());
                }
            }
            for topic in &task.resources.topics {
                if topic.status == "deleted" {
                    removed_topics.insert(topic.name.clone());
                }
            }
            for subscription in &task.resources.subscriptions {
                if subscription.status == "deleted" {
                    removed_subscriptions
                        .insert(format!("{}->{}", subscription.topic, subscription.queue));
                }
            }
            for bus in &task.resources.event_buses {
                if bus.status == "deleted" {
                    removed_event_buses.insert(bus.name.clone());
                }
            }
            for rule in &task.resources.event_rules {
                if rule.status == "deleted" {
                    removed_event_rules.insert(format!("{}/{}", rule.bus, rule.name));
                }
            }
            for target in &task.resources.event_targets {
                if target.status == "deleted" {
                    removed_event_targets
                        .insert(format!("{}/{}/{}", target.bus, target.rule, target.id));
                }
            }
        }
        let mut removed_ecs_clusters: BTreeSet<String> = BTreeSet::new();
        let mut removed_ecs_services: BTreeSet<String> = BTreeSet::new();
        let mut removed_ecs_tasks: BTreeSet<String> = BTreeSet::new();
        let mut removed_ecs_task_definitions: BTreeSet<String> = BTreeSet::new();
        for task in &ecs_tasks {
            let cluster_name = task
                .ecs
                .cluster
                .as_ref()
                .map(|cluster| cluster.name.clone())
                .unwrap_or_default();
            if let Some(cluster) = &task.ecs.cluster {
                if cluster.status == "deleted" {
                    removed_ecs_clusters.insert(cluster.name.clone());
                }
            }
            for service in &task.ecs.services {
                if service.status == "deleted" {
                    removed_ecs_services.insert(format!("{cluster_name}/{}", service.name));
                }
            }
            for item in &task.ecs.tasks {
                if item.status == "deleted" {
                    removed_ecs_tasks.insert(item.arn.clone());
                }
            }
            for definition in &task.ecs.task_definitions {
                if definition.status == "deleted" {
                    removed_ecs_task_definitions.insert(definition.arn.clone());
                }
            }
        }
        let removed_opensearch_domains: Vec<String> = active_opensearch_tasks
            .iter()
            .map(|task| task.identifier.clone())
            .filter(|identifier| !failed_opensearch_domains.contains(identifier))
            .collect();
        let removed_api_gateway_apis: Vec<String> = active_api_gateway_tasks
            .iter()
            .map(|task| task.identifier.clone())
            .filter(|identifier| !failed_api_gateway_apis.contains(identifier))
            .collect();
        let mut removed_lambda_functions: BTreeSet<String> = BTreeSet::new();
        for task in &active_lambda_tasks {
            for function in &task.lambda.functions {
                if function.status == "deleted" {
                    removed_lambda_functions.insert(function.name.clone());
                }
            }
        }
        if let Some(error) = first_error {
            return Err(redact_error(&error, &secret_refs));
        }
        Ok(PruneReport::from_parts(removed, removed_networks)
            .with_removed_rds_instances(removed_rds_instances)
            .with_removed_cache_instances(removed_cache_instances)
            .with_removed_resources(
                removed_secrets.into_iter().collect(),
                removed_queues.into_iter().collect(),
                removed_topics.into_iter().collect(),
                removed_subscriptions.into_iter().collect(),
                removed_event_buses.into_iter().collect(),
                removed_event_rules.into_iter().collect(),
                removed_event_targets.into_iter().collect(),
            )
            .with_removed_ecs(
                removed_ecs_clusters.into_iter().collect(),
                removed_ecs_services.into_iter().collect(),
                removed_ecs_tasks.into_iter().collect(),
                removed_ecs_task_definitions.into_iter().collect(),
            )
            .with_removed_opensearch_domains(removed_opensearch_domains)
            .with_removed_api_gateway_apis(removed_api_gateway_apis)
            .with_removed_lambda_functions(removed_lambda_functions.into_iter().collect()))
    }
}

#[allow(clippy::too_many_arguments)]
fn record_or_defer_prune_failure(
    events: &mut dyn EventSink,
    clock: &dyn Clock,
    start_ms: u64,
    sandbox_id: Option<&SandboxId>,
    error: EtherError,
    unreachable_ids: &BTreeSet<SandboxId>,
    deferred_cloud_failures: &mut BTreeMap<SandboxId, EtherError>,
    failed_sandboxes: &mut BTreeSet<SandboxId>,
    error_emitted: &mut BTreeSet<SandboxId>,
    first_error: &mut Option<EtherError>,
    secrets: &[&str],
) {
    if let Some(id) = sandbox_id {
        if unreachable_ids.contains(id) {
            deferred_cloud_failures
                .entry(id.clone())
                .or_insert_with(|| redact_error(&error, secrets));
            return;
        }
    }
    record_prune_failure(
        events,
        clock,
        start_ms,
        sandbox_id,
        error,
        failed_sandboxes,
        error_emitted,
        first_error,
        secrets,
    );
}

#[allow(clippy::too_many_arguments)]
fn record_prune_failure(
    events: &mut dyn EventSink,
    clock: &dyn Clock,
    start_ms: u64,
    sandbox_id: Option<&SandboxId>,
    error: EtherError,
    failed_sandboxes: &mut BTreeSet<SandboxId>,
    error_emitted: &mut BTreeSet<SandboxId>,
    first_error: &mut Option<EtherError>,
    secrets: &[&str],
) {
    let error = redact_error(&error, secrets);
    if let Some(id) = sandbox_id {
        failed_sandboxes.insert(id.clone());
        if error_emitted.insert(id.clone()) {
            let _ = lifecycle::emit_error_redacted(events, clock, id, start_ms, &error, secrets);
        }
    }
    if first_error.is_none() {
        *first_error = Some(error);
    }
}

fn fallback_opensearch_record(domain_name: &str) -> OpensearchDomainRecord {
    OpensearchDomainRecord {
        domain_name: domain_name.to_string(),
        engine_version: String::new(),
        instance_type: String::new(),
        instance_count: 0,
        endpoint_url: String::new(),
        dashboards_url: None,
        endpoint: None,
        dashboard_endpoint: None,
        arn: None,
        status: "available".to_string(),
        nested_container_name: None,
    }
}

fn fallback_api_gateway_record(api_id: &str) -> ApiGatewayRecord {
    ApiGatewayRecord {
        api_id: api_id.to_string(),
        name: api_id.to_string(),
        stage_name: String::new(),
        base_url: String::new(),
        api_endpoint: None,
        routes: Vec::new(),
        status: "available".to_string(),
    }
}

fn fallback_lambda_record(names: &[String]) -> LambdaRecord {
    let mut functions: Vec<LambdaFunctionRecord> = names
        .iter()
        .map(|name| LambdaFunctionRecord {
            name: name.clone(),
            arn: String::new(),
            package_type: String::new(),
            runtime: None,
            handler: None,
            memory_mb: 0,
            timeout_seconds: 0,
            role_arn: String::new(),
            status: "available".to_string(),
        })
        .collect();
    functions.sort_by(|left, right| left.name.cmp(&right.name));
    LambdaRecord { functions }
}

fn sandbox_id_from_rds_identifier(identifier: &str) -> Option<SandboxId> {
    let middle = identifier
        .strip_prefix("ether-")?
        .strip_suffix("-postgres")?;
    if middle.is_empty() {
        return None;
    }
    SandboxId::new(middle).ok()
}

fn sandbox_id_from_cache_identifier(identifier: &str) -> Option<SandboxId> {
    let rest = identifier.strip_prefix("ether-")?;
    let middle = rest
        .strip_suffix("-redis")
        .or_else(|| rest.strip_suffix("-memcached"))?;
    if middle.is_empty() {
        return None;
    }
    SandboxId::new(middle).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::test_support::{
        block_on, CallLog, FixedClock, RecordingEventSink, RecordingRepository, RecordingRuntime,
    };
    use crate::domain::{
        ContainerStatus, SandboxRecord, SandboxState, LEGACY_CONTAINER_PREFIX, MANAGED_LABEL,
    };

    #[test]
    fn prune_all_removes_labeled_containers_networks_orphans_and_emits_pruned_events() {
        let calls = CallLog::new();
        let sbx_1 = SandboxId::new("sbx-1").expect("valid sandbox id");
        let sbx_2 = SandboxId::new("sbx-2").expect("valid sandbox id");
        let legacy_container = format!("{LEGACY_CONTAINER_PREFIX}sbx-2");
        let runtime = RecordingRuntime::new(calls.clone())
            .with_prune_report(PruneReport::new(vec![sbx_1.clone()]))
            .with_list_containers(vec![ContainerStatus::new(
                "ctr-2",
                &legacy_container,
                true,
                "running",
                None,
            )])
            .with_prune_networks(vec![
                NetworkId::new("ether-net-sbx-1").expect("network id"),
                NetworkId::new("ether-net-sbx-2").expect("network id"),
            ]);
        let mut repository = RecordingRepository::new(calls.clone()).with_records(vec![
            SandboxRecord::new(sbx_1.clone(), SandboxState::Stopped),
            SandboxRecord::new(sbx_2.clone(), SandboxState::Stopped),
        ]);
        let mut events = RecordingEventSink::new(calls.clone());
        let clock = FixedClock::new(1_700_000_000_123);

        let report = block_on(
            PruneUseCase::new(Some(&runtime), &mut repository, &mut events, &clock)
                .execute(PruneScope::All),
        )
        .expect("prune succeeds");

        assert_eq!(
            report
                .removed
                .iter()
                .map(SandboxId::as_str)
                .collect::<Vec<_>>(),
            vec!["sbx-1", "sbx-2"]
        );
        assert_eq!(
            report
                .removed_networks
                .iter()
                .map(NetworkId::as_str)
                .collect::<Vec<_>>(),
            vec!["ether-net-sbx-1", "ether-net-sbx-2"]
        );
        assert!(repository.list().expect("list").is_empty());

        let recorded_events = events.events();
        assert_eq!(recorded_events.len(), 3);
        assert!(recorded_events.iter().all(|event| matches!(
            event.kind,
            LifecycleEventKind::SandboxPruned | LifecycleEventKind::NestedCleanupVerified
        )));
        let pruned_ids: Vec<&str> = recorded_events
            .iter()
            .filter(|event| event.kind == LifecycleEventKind::SandboxPruned)
            .map(|event| event.sandbox_id.as_str())
            .collect();
        assert_eq!(pruned_ids, vec!["sbx-1", "sbx-2"]);
        assert_eq!(
            recorded_events
                .iter()
                .filter(|event| event.kind == LifecycleEventKind::NestedCleanupVerified)
                .map(|event| event.sandbox_id.as_str())
                .collect::<Vec<_>>(),
            vec!["sbx-2"]
        );

        let recorded_calls = calls.snapshot();
        assert!(recorded_calls.contains(&format!("runtime.prune_by_label:{MANAGED_LABEL}")));
        assert!(
            recorded_calls.contains(&format!("runtime.prune_networks_by_label:{MANAGED_LABEL}"))
        );
        assert!(recorded_calls.contains(&format!(
            "runtime.stop_and_remove_container:{legacy_container}"
        )));
    }

    #[test]
    fn prune_sandbox_scope_removes_only_target_resources() {
        let calls = CallLog::new();
        let sbx_1 = SandboxId::new("sbx-1").expect("valid sandbox id");
        let sbx_2 = SandboxId::new("sbx-2").expect("valid sandbox id");
        let runtime = RecordingRuntime::new(calls.clone());
        let mut repository = RecordingRepository::new(calls.clone()).with_records(vec![
            SandboxRecord::new(sbx_1.clone(), SandboxState::Running),
            SandboxRecord::new(sbx_2.clone(), SandboxState::Stopped),
        ]);
        let mut events = RecordingEventSink::new(calls.clone());
        let clock = FixedClock::new(1_700_000_000_123);

        let report = block_on(
            PruneUseCase::new(Some(&runtime), &mut repository, &mut events, &clock)
                .execute(PruneScope::Sandbox(sbx_2.clone())),
        )
        .expect("prune succeeds");

        assert_eq!(
            report
                .removed
                .iter()
                .map(SandboxId::as_str)
                .collect::<Vec<_>>(),
            vec!["sbx-2"]
        );
        assert_eq!(
            report
                .removed_networks
                .iter()
                .map(NetworkId::as_str)
                .collect::<Vec<_>>(),
            vec!["ether-net-sbx-2"]
        );

        let remaining = repository.list().expect("list");
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].id, sbx_1);

        let recorded_events = events.events();
        assert_eq!(recorded_events.len(), 1);
        assert_eq!(recorded_events[0].sandbox_id, sbx_2);
        assert_eq!(recorded_events[0].kind, LifecycleEventKind::SandboxPruned);

        let recorded_calls = calls.snapshot();
        assert!(recorded_calls.contains(&format!(
            "runtime.prune_by_label:{}",
            sandbox_label_filter(&sbx_2)
        )));
        assert!(recorded_calls.contains(&format!(
            "runtime.stop_and_remove_container:{}",
            ministack_container_name(&sbx_2)
        )));
        assert!(recorded_calls.contains(&format!(
            "runtime.remove_network:{}",
            sandbox_network_name(&sbx_2)
        )));
        assert!(!recorded_calls.iter().any(|call| call.contains("sbx-1")));
    }

    use crate::application::test_support::RecordingCloudProvisioner;
    use crate::domain::{
        DatabaseEngine, ExecuteSqlRequest, RdsInstance, RdsInstanceRecord, RdsProvisionRequest,
    };

    fn database_record(identifier: &str, status: &str) -> RdsInstanceRecord {
        RdsInstanceRecord {
            service: "postgres".to_string(),
            engine: DatabaseEngine::Postgres,
            engine_version: "16".to_string(),
            instance_class: "db.t3.micro".to_string(),
            allocated_storage: 20,
            instance_identifier: identifier.to_string(),
            host: "127.0.0.1".to_string(),
            port: 15432,
            database: "ether".to_string(),
            user: "ether".to_string(),
            status: status.to_string(),
            nested_container_name: None,
            extensions: Vec::new(),
            init_sql_applied: false,
        }
    }

    fn record_with_database(id: &str, status: &str) -> SandboxRecord {
        let sandbox_id = SandboxId::new(id).expect("valid sandbox id");
        SandboxRecord::new(sandbox_id, SandboxState::Running).with_database(Some(database_record(
            &format!("ether-{id}-postgres"),
            status,
        )))
    }

    #[test]
    fn prune_all_deletes_rds_instances_and_nested_containers() {
        let calls = CallLog::new();
        let sbx_1 = SandboxId::new("sbx-1").expect("valid sandbox id");
        let runtime =
            RecordingRuntime::new(calls.clone()).with_list_containers(vec![ContainerStatus::new(
                "nested-1",
                "ether-rds-ether-sbx-1-postgres",
                true,
                "running",
                None,
            )]);
        let cloud = RecordingCloudProvisioner::new(calls.clone());
        let mut repository = RecordingRepository::new(calls.clone())
            .with_records(vec![record_with_database("sbx-1", "available")]);
        let mut events = RecordingEventSink::new(calls.clone());
        let clock = FixedClock::new(1_700_000_000_123);

        let report = block_on(
            PruneUseCase::new(Some(&runtime), &mut repository, &mut events, &clock)
                .with_cloud(&cloud)
                .with_endpoint_url("http://localhost:4566")
                .execute(PruneScope::All),
        )
        .expect("prune succeeds");
        assert_eq!(
            report
                .removed
                .iter()
                .map(SandboxId::as_str)
                .collect::<Vec<_>>(),
            vec!["sbx-1"]
        );
        assert_eq!(
            report.removed_rds_instances,
            vec!["ether-sbx-1-postgres".to_string()]
        );
        assert!(repository.list().expect("list").is_empty());
        let recorded_events = events.events();
        let kinds: Vec<LifecycleEventKind> =
            recorded_events.iter().map(|event| event.kind).collect();
        assert_eq!(
            kinds,
            vec![
                LifecycleEventKind::DatabaseCleaned,
                LifecycleEventKind::NestedCleanupVerified,
                LifecycleEventKind::SandboxPruned,
            ]
        );

        let recorded_calls = calls.snapshot();
        let delete_position = recorded_calls
            .iter()
            .position(|call| call == "cloud.delete_db_instance:ether-sbx-1-postgres")
            .expect("delete call");
        let prune_position = recorded_calls
            .iter()
            .position(|call| call == "runtime.prune_by_label:ether.managed=true")
            .expect("prune_by_label call");
        assert!(delete_position < prune_position, "{recorded_calls:?}");
        assert!(
            recorded_calls
                .iter()
                .any(|call| call
                    == "runtime.stop_and_remove_container:ether-rds-ether-sbx-1-postgres")
        );
        let _ = sbx_1;

        let deleted_calls = CallLog::new();
        let deleted_runtime =
            RecordingRuntime::new(deleted_calls.clone()).with_list_containers(vec![
                ContainerStatus::new(
                    "nested-2",
                    "ether-rds-ether-sbx-2-postgres",
                    true,
                    "running",
                    None,
                ),
            ]);
        let deleted_cloud = RecordingCloudProvisioner::new(deleted_calls.clone());
        let mut deleted_repository = RecordingRepository::new(deleted_calls.clone())
            .with_records(vec![record_with_database("sbx-2", "deleted")]);
        let mut deleted_events = RecordingEventSink::new(deleted_calls.clone());
        let report = block_on(
            PruneUseCase::new(
                Some(&deleted_runtime),
                &mut deleted_repository,
                &mut deleted_events,
                &clock,
            )
            .with_cloud(&deleted_cloud)
            .execute(PruneScope::All),
        )
        .expect("prune deleted succeeds");
        assert!(!deleted_calls
            .snapshot()
            .iter()
            .any(|call| call.starts_with("cloud.delete_db_instance")));
        assert!(
            deleted_calls
                .snapshot()
                .iter()
                .any(|call| call
                    == "runtime.stop_and_remove_container:ether-rds-ether-sbx-2-postgres")
        );
        assert_eq!(
            report.removed_rds_instances,
            vec!["ether-sbx-2-postgres".to_string()]
        );
        assert_eq!(
            report
                .removed
                .iter()
                .map(SandboxId::as_str)
                .collect::<Vec<_>>(),
            vec!["sbx-2"]
        );
    }

    struct SelectiveDeleteCloud {
        failing_identifier: String,
        calls: CallLog,
    }

    impl CloudProvisioner for SelectiveDeleteCloud {
        fn probe_health(&self, _endpoint_url: &str) -> Result<bool, EtherError> {
            Ok(false)
        }

        fn wait_until_ready(
            &self,
            _endpoint_url: &str,
            _timeout_ms: u64,
        ) -> Result<(), EtherError> {
            Ok(())
        }

        fn ensure_bucket(&self, _endpoint_url: &str, _bucket: &str) -> Result<(), EtherError> {
            Ok(())
        }

        fn ensure_table(&self, _endpoint_url: &str, _table: &str) -> Result<(), EtherError> {
            Ok(())
        }

        fn ensure_db_instance(
            &self,
            _endpoint_url: &str,
            _request: &RdsProvisionRequest,
        ) -> Result<RdsInstance, EtherError> {
            Err(EtherError::Runtime("unused".to_string()))
        }

        fn describe_db_instance(
            &self,
            _endpoint_url: &str,
            _identifier: &str,
        ) -> Result<Option<RdsInstance>, EtherError> {
            Ok(None)
        }

        fn delete_db_instance(
            &self,
            _endpoint_url: &str,
            identifier: &str,
        ) -> Result<bool, EtherError> {
            self.calls
                .push(format!("cloud.delete_db_instance:{identifier}"));
            if identifier == self.failing_identifier {
                Err(EtherError::Runtime(format!(
                    "delete failed for {identifier}"
                )))
            } else {
                Ok(true)
            }
        }

        fn execute_db_sql(
            &self,
            _endpoint_url: &str,
            _request: &ExecuteSqlRequest,
        ) -> Result<(), EtherError> {
            Ok(())
        }
    }

    #[test]
    fn prune_emits_sandbox_error_and_keeps_checkpoint_when_rds_delete_fails() {
        let calls = CallLog::new();
        let runtime = RecordingRuntime::new(calls.clone()).with_list_containers(vec![
            ContainerStatus::new(
                "ctr-1",
                "ether-sandbox-sbx-1-ministack",
                true,
                "running",
                None,
            ),
            ContainerStatus::new(
                "ctr-2",
                "ether-sandbox-sbx-2-ministack",
                true,
                "running",
                None,
            ),
        ]);
        let cloud = SelectiveDeleteCloud {
            failing_identifier: "ether-sbx-1-postgres".to_string(),
            calls: calls.clone(),
        };
        let mut repository = RecordingRepository::new(calls.clone()).with_records(vec![
            record_with_database("sbx-1", "available"),
            record_with_database("sbx-2", "available"),
        ]);
        let mut events = RecordingEventSink::new(calls.clone());
        let clock = FixedClock::new(1_700_000_000_123);

        let result = block_on(
            PruneUseCase::new(Some(&runtime), &mut repository, &mut events, &clock)
                .with_cloud(&cloud)
                .with_endpoint_url("http://localhost:4566")
                .execute(PruneScope::All),
        );
        assert!(result.is_err());

        let recorded_events = events.events();
        assert!(recorded_events.iter().any(|event| {
            event.sandbox_id.as_str() == "sbx-1"
                && event.kind == LifecycleEventKind::SandboxError
                && event
                    .detail
                    .as_deref()
                    .is_some_and(|detail| !detail.is_empty())
        }));
        assert!(!recorded_events.iter().any(|event| {
            event.sandbox_id.as_str() == "sbx-1" && event.kind == LifecycleEventKind::SandboxPruned
        }));
        assert!(recorded_events.iter().any(|event| {
            event.sandbox_id.as_str() == "sbx-2" && event.kind == LifecycleEventKind::SandboxPruned
        }));
        let remaining = repository.list().expect("list");
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].id.as_str(), "sbx-1");
        let recorded_calls = calls.snapshot();
        assert!(recorded_calls
            .iter()
            .any(|call| call == "runtime.stop_and_remove_container:ether-sandbox-sbx-1-ministack"));
        assert!(recorded_calls
            .iter()
            .any(|call| call == "runtime.remove_network:ether-net-sbx-1"));
        assert!(recorded_calls
            .iter()
            .any(|call| call == "cloud.delete_db_instance:ether-sbx-2-postgres"));
    }

    use crate::domain::{CacheEndpoint, CacheEngine, CacheInstanceRecord};

    fn cache_record(
        service: &str,
        engine: CacheEngine,
        identifier: &str,
        port: u16,
        status: &str,
    ) -> CacheInstanceRecord {
        CacheInstanceRecord {
            service: service.to_string(),
            engine,
            engine_version: engine.default_engine_version().to_string(),
            node_type: "cache.t3.micro".to_string(),
            instance_identifier: identifier.to_string(),
            host: "127.0.0.1".to_string(),
            port,
            endpoints: vec![CacheEndpoint::new("127.0.0.1", port)],
            cluster_mode: false,
            cluster_endpoints: Vec::new(),
            num_node_groups: 1,
            replicas_per_node_group: 0,
            num_cache_nodes: 1,
            auth_token_enabled: false,
            transit_encryption_enabled: false,
            status: status.to_string(),
            nested_container_name: None,
        }
    }

    fn record_with_caches(
        id: &str,
        redis_status: &str,
        memcached_status: Option<&str>,
    ) -> SandboxRecord {
        let sandbox_id = SandboxId::new(id).expect("valid sandbox id");
        let mut record =
            SandboxRecord::new(sandbox_id, SandboxState::Running).with_redis(Some(cache_record(
                "redis",
                CacheEngine::Redis,
                &format!("ether-{id}-redis"),
                16379,
                redis_status,
            )));
        if let Some(status) = memcached_status {
            record = record.with_memcached(Some(cache_record(
                "memcached",
                CacheEngine::Memcached,
                &format!("ether-{id}-memcached"),
                16380,
                status,
            )));
        }
        record
    }

    #[test]
    fn prune_all_deletes_cache_instances_and_nested_containers() {
        let calls = CallLog::new();
        let runtime = RecordingRuntime::new(calls.clone()).with_list_containers(vec![
            ContainerStatus::new(
                "nested-1",
                "ministack-elasticache-ether-sbx-1-redis",
                true,
                "running",
                None,
            ),
            ContainerStatus::new(
                "nested-2",
                "ministack-elasticache-ether-sbx-1-memcached",
                true,
                "running",
                None,
            ),
            ContainerStatus::new(
                "nested-3",
                "ministack-elasticache-ether-sbx-2-redis",
                true,
                "running",
                None,
            ),
        ]);
        let cloud = RecordingCloudProvisioner::new(calls.clone());
        let mut repository = RecordingRepository::new(calls.clone()).with_records(vec![
            record_with_caches("sbx-1", "available", Some("available")),
            record_with_caches("sbx-2", "deleted", None),
        ]);
        let mut events = RecordingEventSink::new(calls.clone());
        let clock = FixedClock::new(1_700_000_000_123);

        let report = block_on(
            PruneUseCase::new(Some(&runtime), &mut repository, &mut events, &clock)
                .with_cloud(&cloud)
                .with_endpoint_url("http://localhost:4566")
                .execute(PruneScope::All),
        )
        .expect("prune succeeds");
        assert_eq!(
            report.removed_cache_instances,
            vec![
                "ether-sbx-1-memcached".to_string(),
                "ether-sbx-1-redis".to_string(),
                "ether-sbx-2-redis".to_string(),
            ]
        );
        assert!(repository.list().expect("list").is_empty());
        let recorded_events = events.events();
        assert!(recorded_events.iter().all(|event| matches!(
            event.kind,
            LifecycleEventKind::SandboxPruned
                | LifecycleEventKind::NestedCleanupVerified
                | LifecycleEventKind::CacheCleaned
        )));
        assert_eq!(recorded_events.len(), 6);
        assert_eq!(
            recorded_events
                .iter()
                .filter(|event| event.kind == LifecycleEventKind::CacheCleaned)
                .count(),
            2
        );
        assert_eq!(
            recorded_events
                .iter()
                .filter(|event| event.kind == LifecycleEventKind::SandboxPruned)
                .count(),
            2
        );

        let recorded_calls = calls.snapshot();
        let delete_position = recorded_calls
            .iter()
            .position(|call| call == "cloud.delete_cache_instance:ether-sbx-1-redis")
            .expect("redis delete");
        let prune_position = recorded_calls
            .iter()
            .position(|call| call == "runtime.prune_by_label:ether.managed=true")
            .expect("prune call");
        assert!(delete_position < prune_position, "{recorded_calls:?}");
        assert!(recorded_calls
            .contains(&"cloud.delete_cache_instance:ether-sbx-1-memcached".to_string()));
        assert!(recorded_calls.contains(
            &"runtime.stop_and_remove_container:ministack-elasticache-ether-sbx-1-redis"
                .to_string()
        ));
        assert!(recorded_calls.contains(
            &"runtime.stop_and_remove_container:ministack-elasticache-ether-sbx-1-memcached"
                .to_string()
        ));
        assert!(
            !recorded_calls.contains(&"cloud.delete_cache_instance:ether-sbx-2-redis".to_string())
        );
        assert!(recorded_calls.contains(
            &"runtime.stop_and_remove_container:ministack-elasticache-ether-sbx-2-redis"
                .to_string()
        ));
    }

    struct SelectiveCacheDeleteCloud {
        failing_identifier: String,
        calls: CallLog,
    }

    impl CloudProvisioner for SelectiveCacheDeleteCloud {
        fn probe_health(&self, _endpoint_url: &str) -> Result<bool, EtherError> {
            Ok(false)
        }

        fn wait_until_ready(
            &self,
            _endpoint_url: &str,
            _timeout_ms: u64,
        ) -> Result<(), EtherError> {
            Ok(())
        }

        fn ensure_bucket(&self, _endpoint_url: &str, _bucket: &str) -> Result<(), EtherError> {
            Ok(())
        }

        fn ensure_table(&self, _endpoint_url: &str, _table: &str) -> Result<(), EtherError> {
            Ok(())
        }

        fn ensure_db_instance(
            &self,
            _endpoint_url: &str,
            _request: &RdsProvisionRequest,
        ) -> Result<RdsInstance, EtherError> {
            Err(EtherError::Runtime("unused".to_string()))
        }

        fn describe_db_instance(
            &self,
            _endpoint_url: &str,
            _identifier: &str,
        ) -> Result<Option<RdsInstance>, EtherError> {
            Ok(None)
        }

        fn delete_db_instance(
            &self,
            _endpoint_url: &str,
            _identifier: &str,
        ) -> Result<bool, EtherError> {
            Ok(true)
        }

        fn execute_db_sql(
            &self,
            _endpoint_url: &str,
            _request: &ExecuteSqlRequest,
        ) -> Result<(), EtherError> {
            Ok(())
        }

        fn delete_cache_instance(
            &self,
            _endpoint_url: &str,
            identifier: &str,
        ) -> Result<bool, EtherError> {
            self.calls
                .push(format!("cloud.delete_cache_instance:{identifier}"));
            if identifier == self.failing_identifier {
                Err(EtherError::Runtime(format!(
                    "cache delete failed for {identifier}"
                )))
            } else {
                Ok(true)
            }
        }
    }

    #[test]
    fn prune_emits_sandbox_error_and_keeps_checkpoint_when_cache_delete_fails() {
        let calls = CallLog::new();
        let runtime = RecordingRuntime::new(calls.clone()).with_list_containers(vec![
            ContainerStatus::new(
                "ctr-1",
                "ether-sandbox-sbx-1-ministack",
                true,
                "running",
                None,
            ),
            ContainerStatus::new(
                "ctr-2",
                "ether-sandbox-sbx-2-ministack",
                true,
                "running",
                None,
            ),
            ContainerStatus::new(
                "nested-1",
                "ministack-elasticache-ether-sbx-1-redis",
                true,
                "running",
                None,
            ),
            ContainerStatus::new(
                "nested-2",
                "ministack-elasticache-ether-sbx-2-redis",
                true,
                "running",
                None,
            ),
        ]);
        let cloud = SelectiveCacheDeleteCloud {
            failing_identifier: "ether-sbx-1-redis".to_string(),
            calls: calls.clone(),
        };
        let mut repository = RecordingRepository::new(calls.clone()).with_records(vec![
            record_with_caches("sbx-1", "available", None),
            record_with_caches("sbx-2", "available", None),
        ]);
        let mut events = RecordingEventSink::new(calls.clone());
        let clock = FixedClock::new(1_700_000_000_123);

        let result = block_on(
            PruneUseCase::new(Some(&runtime), &mut repository, &mut events, &clock)
                .with_cloud(&cloud)
                .with_endpoint_url("http://localhost:4566")
                .execute(PruneScope::All),
        );
        assert!(result.is_err());
        let recorded_events = events.events();
        assert!(recorded_events.iter().any(|event| {
            event.sandbox_id.as_str() == "sbx-1"
                && event.kind == LifecycleEventKind::SandboxError
                && event
                    .detail
                    .as_deref()
                    .is_some_and(|detail| !detail.is_empty())
        }));
        assert!(!recorded_events.iter().any(|event| {
            event.sandbox_id.as_str() == "sbx-1" && event.kind == LifecycleEventKind::SandboxPruned
        }));
        assert!(recorded_events.iter().any(|event| {
            event.sandbox_id.as_str() == "sbx-2" && event.kind == LifecycleEventKind::SandboxPruned
        }));
        let remaining = repository.list().expect("list");
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].id.as_str(), "sbx-1");
        let recorded_calls = calls.snapshot();
        assert!(
            recorded_calls.contains(&"cloud.delete_cache_instance:ether-sbx-1-redis".to_string())
        );
        assert!(
            recorded_calls.contains(&"cloud.delete_cache_instance:ether-sbx-2-redis".to_string())
        );
        assert!(recorded_calls.contains(
            &"runtime.stop_and_remove_container:ether-sandbox-sbx-1-ministack".to_string()
        ));
        assert!(recorded_calls.contains(&"runtime.remove_network:ether-net-sbx-1".to_string()));
        assert!(recorded_calls.contains(
            &"runtime.stop_and_remove_container:ministack-elasticache-ether-sbx-1-redis"
                .to_string()
        ));
    }

    fn messaging_resources(tag: &str, deleted: bool) -> crate::domain::ResourcesRecord {
        use crate::domain::{
            EventBusRecord, EventRuleRecord, EventTargetRecord, QueueRecord, ResourcesRecord,
            SecretRecord, SubscriptionRecord, TopicRecord,
        };
        let status = if deleted { "deleted" } else { "available" }.to_string();
        let bus = format!("{tag}-bus");
        let rule = format!("{tag}-rule");
        ResourcesRecord {
            secrets: vec![
                SecretRecord {
                    name: format!("{tag}/z-secret"),
                    arn: format!("arn:aws:secretsmanager:us-east-1:0:secret:{tag}/z-secret"),
                    description: None,
                    local_dummy_credentials: false,
                    status: status.clone(),
                },
                SecretRecord {
                    name: format!("{tag}/a-secret"),
                    arn: format!("arn:aws:secretsmanager:us-east-1:0:secret:{tag}/a-secret"),
                    description: None,
                    local_dummy_credentials: false,
                    status: status.clone(),
                },
            ],
            queues: vec![
                QueueRecord {
                    name: format!("{tag}-z-queue"),
                    queue_url: format!("http://localhost:4566/000000000000/{tag}-z-queue"),
                    queue_arn: format!("arn:aws:sqs:us-east-1:0:{tag}-z-queue"),
                    fifo: false,
                    status: status.clone(),
                },
                QueueRecord {
                    name: format!("{tag}-a-queue"),
                    queue_url: format!("http://localhost:4566/000000000000/{tag}-a-queue"),
                    queue_arn: format!("arn:aws:sqs:us-east-1:0:{tag}-a-queue"),
                    fifo: false,
                    status: status.clone(),
                },
            ],
            topics: vec![TopicRecord {
                name: format!("{tag}-topic"),
                topic_arn: format!("arn:aws:sns:us-east-1:0:{tag}-topic"),
                status: status.clone(),
            }],
            subscriptions: vec![SubscriptionRecord {
                topic: format!("{tag}-topic"),
                queue: format!("{tag}-a-queue"),
                subscription_arn: format!("arn:aws:sns:us-east-1:0:{tag}-topic:{tag}-a-queue"),
                raw_message_delivery: true,
                status: status.clone(),
            }],
            event_buses: vec![EventBusRecord {
                name: bus.clone(),
                status: status.clone(),
            }],
            event_rules: vec![EventRuleRecord {
                bus: bus.clone(),
                name: rule.clone(),
                state: "ENABLED".to_string(),
                status: status.clone(),
            }],
            event_targets: vec![
                EventTargetRecord {
                    bus: bus.clone(),
                    rule: rule.clone(),
                    id: format!("{tag}-a-target"),
                    target_arn: format!("arn:aws:sqs:us-east-1:0:{tag}-a-queue"),
                    status: status.clone(),
                },
                EventTargetRecord {
                    bus: bus.clone(),
                    rule: rule.clone(),
                    id: format!("{tag}-b-target"),
                    target_arn: format!("arn:aws:sqs:us-east-1:0:{tag}-a-queue"),
                    status,
                },
            ],
        }
    }

    fn record_with_messaging(id: &str, resources: crate::domain::ResourcesRecord) -> SandboxRecord {
        let sandbox_id = SandboxId::new(id).expect("id");
        SandboxRecord::new(sandbox_id.clone(), SandboxState::Running)
            .with_container("ctr-1", ministack_container_name(&sandbox_id))
            .with_network("net-1", sandbox_network_name(&sandbox_id))
            .with_endpoint(ministack_endpoint_url(MINI_STACK_PORT), MINI_STACK_PORT)
            .with_resources(resources)
    }

    const MINI_STACK_PORT: u16 = 4566;

    #[test]
    fn prune_cleans_messaging_resources_reports_removed_lists_and_removes_checkpoint() {
        let calls = CallLog::new();
        let runtime = RecordingRuntime::new(calls.clone()).with_list_containers(vec![
            ContainerStatus::new(
                "ctr-1",
                "ether-sandbox-sbx-1-ministack",
                true,
                "running",
                None,
            ),
            ContainerStatus::new(
                "ctr-2",
                "ether-sandbox-sbx-2-ministack",
                true,
                "running",
                None,
            ),
        ]);
        let cloud = RecordingCloudProvisioner::new(calls.clone());
        let mut repository = RecordingRepository::new(calls.clone()).with_records(vec![
            record_with_messaging("sbx-1", messaging_resources("one", false)),
            record_with_messaging("sbx-2", messaging_resources("two", true)),
        ]);
        let mut events = RecordingEventSink::new(calls.clone());
        let clock = FixedClock::new(1_700_000_000_123);

        let report = block_on(
            PruneUseCase::new(Some(&runtime), &mut repository, &mut events, &clock)
                .with_cloud(&cloud)
                .with_endpoint_url("http://localhost:4566")
                .execute(PruneScope::All),
        )
        .expect("prune succeeds");
        assert!(repository.list().expect("list").is_empty());
        assert_eq!(
            report.removed_secrets,
            vec![
                "one/a-secret".to_string(),
                "one/z-secret".to_string(),
                "two/a-secret".to_string(),
                "two/z-secret".to_string(),
            ]
        );
        assert_eq!(
            report.removed_queues,
            vec![
                "one-a-queue".to_string(),
                "one-z-queue".to_string(),
                "two-a-queue".to_string(),
                "two-z-queue".to_string(),
            ]
        );
        assert_eq!(
            report.removed_topics,
            vec!["one-topic".to_string(), "two-topic".to_string()]
        );
        assert_eq!(
            report.removed_subscriptions,
            vec![
                "one-topic->one-a-queue".to_string(),
                "two-topic->two-a-queue".to_string(),
            ]
        );
        assert_eq!(
            report.removed_event_buses,
            vec!["one-bus".to_string(), "two-bus".to_string()]
        );
        assert_eq!(
            report.removed_event_rules,
            vec![
                "one-bus/one-rule".to_string(),
                "two-bus/two-rule".to_string()
            ]
        );
        assert_eq!(
            report.removed_event_targets,
            vec![
                "one-bus/one-rule/one-a-target".to_string(),
                "one-bus/one-rule/one-b-target".to_string(),
                "two-bus/two-rule/two-a-target".to_string(),
                "two-bus/two-rule/two-b-target".to_string(),
            ]
        );

        let recorded_calls = calls.snapshot();
        let positions: Vec<usize> = [
            "cloud.delete_event_target:one-bus/one-rule/one-b-target",
            "cloud.delete_event_target:one-bus/one-rule/one-a-target",
            "cloud.delete_event_rule:one-bus/one-rule",
            "cloud.delete_event_bus:one-bus",
            "cloud.delete_subscription:arn:aws:sns:us-east-1:0:one-topic:one-a-queue",
            "cloud.delete_topic:arn:aws:sns:us-east-1:0:one-topic",
            "cloud.delete_queue:http://localhost:4566/000000000000/one-a-queue",
            "cloud.delete_queue:http://localhost:4566/000000000000/one-z-queue",
            "cloud.delete_secret:one/a-secret",
            "cloud.delete_secret:one/z-secret",
        ]
        .iter()
        .map(|expected| {
            recorded_calls
                .iter()
                .position(|call| call == expected)
                .unwrap_or_else(|| panic!("missing {expected}: {recorded_calls:?}"))
        })
        .collect();
        assert!(positions.windows(2).all(|pair| pair[0] < pair[1]));
        let prune_position = recorded_calls
            .iter()
            .position(|call| call == "runtime.prune_by_label:ether.managed=true")
            .expect("prune call");
        assert!(positions[0] < prune_position, "{recorded_calls:?}");
        assert!(!recorded_calls
            .iter()
            .any(|call| call.starts_with("cloud.delete_event_target:two")
                || call.starts_with("cloud.delete_secret:two")));

        let recorded_events = events.events();
        let cleaned_one = recorded_events
            .iter()
            .position(|event| {
                event.sandbox_id.as_str() == "sbx-1"
                    && event.kind == LifecycleEventKind::ResourcesCleaned
            })
            .expect("cleaned one");
        let pruned_one = recorded_events
            .iter()
            .position(|event| {
                event.sandbox_id.as_str() == "sbx-1"
                    && event.kind == LifecycleEventKind::SandboxPruned
            })
            .expect("pruned one");
        assert!(cleaned_one < pruned_one);
        assert!(!recorded_events.iter().any(|event| {
            event.sandbox_id.as_str() == "sbx-2"
                && event.kind == LifecycleEventKind::ResourcesCleaned
        }));
        assert!(recorded_events.iter().any(|event| {
            event.sandbox_id.as_str() == "sbx-2" && event.kind == LifecycleEventKind::SandboxPruned
        }));

        let no_calls = CallLog::new();
        let no_runtime = RecordingRuntime::new(no_calls.clone());
        let no_cloud = RecordingCloudProvisioner::new(no_calls.clone());
        let mut no_repository =
            RecordingRepository::new(no_calls.clone()).with_records(vec![SandboxRecord::new(
                SandboxId::new("plain").expect("id"),
                SandboxState::Stopped,
            )]);
        let mut no_events = RecordingEventSink::new(no_calls.clone());
        let no_report = block_on(
            PruneUseCase::new(
                Some(&no_runtime),
                &mut no_repository,
                &mut no_events,
                &clock,
            )
            .with_cloud(&no_cloud)
            .execute(PruneScope::All),
        )
        .expect("no-resource prune");
        assert!(no_report.removed_secrets.is_empty());
        assert!(no_report.removed_queues.is_empty());
        assert!(no_report.removed_topics.is_empty());
        assert!(no_report.removed_subscriptions.is_empty());
        assert!(no_report.removed_event_buses.is_empty());
        assert!(no_report.removed_event_rules.is_empty());
        assert!(no_report.removed_event_targets.is_empty());
        assert!(!no_calls
            .snapshot()
            .iter()
            .any(|call| call.starts_with("cloud.delete_")));
    }

    #[test]
    fn prune_resource_delete_failure_keeps_checkpoint_and_emits_error() {
        let calls = CallLog::new();
        let runtime = RecordingRuntime::new(calls.clone()).with_list_containers(vec![
            ContainerStatus::new(
                "ctr-1",
                "ether-sandbox-sbx-1-ministack",
                true,
                "running",
                None,
            ),
            ContainerStatus::new(
                "ctr-2",
                "ether-sandbox-sbx-2-ministack",
                true,
                "running",
                None,
            ),
        ]);
        let cloud = RecordingCloudProvisioner::new(calls.clone()).with_resource_delete_error(
            "event_target:one-bus/one-rule/one-b-target",
            "delete failed for one target",
        );
        let mut repository = RecordingRepository::new(calls.clone()).with_records(vec![
            record_with_messaging("sbx-1", messaging_resources("one", false)),
            record_with_messaging("sbx-2", messaging_resources("two", false)),
        ]);
        let mut events = RecordingEventSink::new(calls.clone());
        let clock = FixedClock::new(1_700_000_000_123);

        let result = block_on(
            PruneUseCase::new(Some(&runtime), &mut repository, &mut events, &clock)
                .with_cloud(&cloud)
                .with_endpoint_url("http://localhost:4566")
                .execute(PruneScope::All),
        );
        assert!(result.is_err());
        let recorded_events = events.events();
        assert_eq!(
            recorded_events
                .iter()
                .filter(|event| {
                    event.sandbox_id.as_str() == "sbx-1"
                        && event.kind == LifecycleEventKind::SandboxError
                })
                .count(),
            1
        );
        assert!(!recorded_events.iter().any(|event| {
            event.sandbox_id.as_str() == "sbx-1" && event.kind == LifecycleEventKind::SandboxPruned
        }));
        assert!(recorded_events.iter().any(|event| {
            event.sandbox_id.as_str() == "sbx-2" && event.kind == LifecycleEventKind::SandboxPruned
        }));
        assert!(recorded_events.iter().any(|event| {
            event.sandbox_id.as_str() == "sbx-2"
                && event.kind == LifecycleEventKind::ResourcesCleaned
        }));
        let remaining = repository.list().expect("list");
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].id.as_str(), "sbx-1");
        assert!(remaining[0]
            .resources
            .event_targets
            .iter()
            .all(|target| target.status == "available"));
        let recorded_calls = calls.snapshot();
        assert!(recorded_calls
            .iter()
            .any(|call| call == "runtime.stop_and_remove_container:ether-sandbox-sbx-1-ministack"));
        assert!(recorded_calls
            .iter()
            .any(|call| call == "runtime.remove_network:ether-net-sbx-1"));
        assert!(recorded_calls
            .iter()
            .any(|call| call == "runtime.stop_and_remove_container:ether-sandbox-sbx-2-ministack"));
        assert!(recorded_calls
            .iter()
            .any(|call| call == "cloud.delete_secret:two/a-secret"));
        assert!(recorded_calls
            .iter()
            .any(|call| call == "cloud.delete_event_target:one-bus/one-rule/one-b-target"));
    }

    fn prune_ecs_record(sandbox: &str, cluster: &str, status: &str) -> EcsRecord {
        use crate::domain::{
            EcsClusterRecord, EcsContainerRecord, EcsPortRecord, EcsServiceRecord,
            EcsTaskDefinitionRecord, EcsTaskRecord,
        };
        EcsRecord {
            cluster: Some(EcsClusterRecord {
                name: cluster.to_string(),
                arn: format!("cluster-arn-{cluster}"),
                status: status.to_string(),
            }),
            task_definitions: vec![EcsTaskDefinitionRecord {
                family: "web".to_string(),
                revision: 1,
                arn: format!("td-{sandbox}"),
                status: status.to_string(),
            }],
            services: vec![EcsServiceRecord {
                family: "web".to_string(),
                name: "web".to_string(),
                arn: format!("svc-{sandbox}"),
                task_definition: format!("td-{sandbox}"),
                desired_count: 1,
                running_count: 1,
                pending_count: 0,
                status: status.to_string(),
            }],
            tasks: vec![EcsTaskRecord {
                family: "web".to_string(),
                arn: format!("arn:aws:ecs:us-east-1:0:task/{cluster}/web-0"),
                task_definition: format!("td-{sandbox}"),
                service_arn: Some(format!("svc-{sandbox}")),
                last_status: "RUNNING".to_string(),
                desired_status: "RUNNING".to_string(),
                status: status.to_string(),
                containers: vec![EcsContainerRecord {
                    name: "web".to_string(),
                    image: "redis:7-alpine".to_string(),
                    arn: None,
                    runtime_id: None,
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
        }
    }

    fn prune_record(id: &str, cluster: &str, status: &str) -> SandboxRecord {
        let sandbox_id = SandboxId::new(id).expect("id");
        SandboxRecord::new(sandbox_id.clone(), SandboxState::Running)
            .with_container("ctr-1", ministack_container_name(&sandbox_id))
            .with_network("net-1", sandbox_network_name(&sandbox_id))
            .with_endpoint(
                ministack_endpoint_url(MINISTACK_CONTAINER_PORT),
                MINISTACK_CONTAINER_PORT,
            )
            .with_ecs(prune_ecs_record(id, cluster, status))
    }

    #[test]
    fn prune_cleans_ecs_records_reports_removed_lists_and_removes_checkpoints() {
        let calls = CallLog::new();
        let runtime = RecordingRuntime::new(calls.clone()).with_list_containers(vec![
            ContainerStatus::new("ecs-1", "ministack-ecs-web-0-web", true, "running", None),
            ContainerStatus::new(
                "ecs-2",
                "ministack-ecs-web-0-web-two",
                true,
                "running",
                None,
            )
            .with_labels(std::collections::BTreeMap::from([
                ("ministack".to_string(), "ecs".to_string()),
                (
                    "com.amazonaws.ecs.task-arn".to_string(),
                    "arn:aws:ecs:us-east-1:0:task/cluster-two/web-0".to_string(),
                ),
            ])),
        ]);
        let cloud = RecordingCloudProvisioner::new(calls.clone());
        let mut sbx_one = prune_record("sbx-1", "cluster-one", "available");
        sbx_one.resources = crate::domain::ResourcesRecord {
            secrets: vec![crate::domain::SecretRecord {
                name: "app/env".to_string(),
                arn: "secret-arn".to_string(),
                description: None,
                local_dummy_credentials: false,
                status: "available".to_string(),
            }],
            ..Default::default()
        };
        let sbx_two = prune_record("sbx-2", "cluster-two", "deleted");
        let mut repository =
            RecordingRepository::new(calls.clone()).with_records(vec![sbx_one, sbx_two]);
        let mut events = RecordingEventSink::new(calls.clone());
        let clock = FixedClock::new(1_700_000_000_000);
        let report = block_on(
            PruneUseCase::new(Some(&runtime), &mut repository, &mut events, &clock)
                .with_cloud(&cloud)
                .with_endpoint_url("http://localhost:4566")
                .execute(PruneScope::All),
        )
        .expect("prune succeeds");
        assert_eq!(
            report
                .removed
                .iter()
                .map(SandboxId::as_str)
                .collect::<Vec<_>>(),
            vec!["sbx-1", "sbx-2"]
        );
        assert_eq!(
            report.removed_ecs_clusters,
            vec!["cluster-one".to_string(), "cluster-two".to_string()]
        );
        assert_eq!(
            report.removed_ecs_services,
            vec!["cluster-one/web".to_string(), "cluster-two/web".to_string()]
        );
        assert_eq!(
            report.removed_ecs_tasks,
            vec![
                "arn:aws:ecs:us-east-1:0:task/cluster-one/web-0".to_string(),
                "arn:aws:ecs:us-east-1:0:task/cluster-two/web-0".to_string()
            ]
        );
        assert_eq!(
            report.removed_ecs_task_definitions,
            vec!["td-sbx-1".to_string(), "td-sbx-2".to_string()]
        );
        assert!(repository.list().expect("list").is_empty());
        let events_list = events.events();
        let kinds: Vec<(String, LifecycleEventKind)> = events_list
            .iter()
            .map(|event| (event.sandbox_id.as_str().to_string(), event.kind))
            .collect();
        assert!(kinds.contains(&("sbx-1".to_string(), LifecycleEventKind::EcsCleaned)));
        assert!(kinds.contains(&("sbx-1".to_string(), LifecycleEventKind::ResourcesCleaned)));
        assert!(!kinds.contains(&("sbx-2".to_string(), LifecycleEventKind::EcsCleaned)));
        let pos = |sandbox: &str, kind: LifecycleEventKind| {
            kinds
                .iter()
                .position(|item| item.0 == sandbox && item.1 == kind)
                .expect("event")
        };
        assert!(
            pos("sbx-1", LifecycleEventKind::EcsCleaned)
                < pos("sbx-1", LifecycleEventKind::ResourcesCleaned)
        );
        assert!(
            pos("sbx-1", LifecycleEventKind::ResourcesCleaned)
                < pos("sbx-1", LifecycleEventKind::SandboxPruned)
        );
        assert!(pos("sbx-2", LifecycleEventKind::SandboxPruned) > 0);
        let logged = calls.snapshot();
        let first_ecs_delete = logged
            .iter()
            .position(|call| call == "cloud.delete_ecs_service:cluster-one:web")
            .expect("ecs delete");
        let secret_delete = logged
            .iter()
            .position(|call| call == "cloud.delete_secret:app/env")
            .expect("secret delete");
        let prune_call = logged
            .iter()
            .position(|call| call == "runtime.prune_by_label:ether.managed=true")
            .expect("prune");
        assert!(
            first_ecs_delete < secret_delete && secret_delete < prune_call,
            "{logged:?}"
        );
        assert!(!logged
            .iter()
            .any(|call| call == "cloud.delete_ecs_service:cluster-two:web"));
        assert!(logged
            .contains(&"runtime.stop_and_remove_container:ministack-ecs-web-0-web".to_string()));
        assert!(logged.contains(
            &"runtime.stop_and_remove_container:ministack-ecs-web-0-web-two".to_string()
        ));

        let no_ecs_calls = CallLog::new();
        let no_ecs_runtime = RecordingRuntime::new(no_ecs_calls.clone());
        let no_ecs_cloud = RecordingCloudProvisioner::new(no_ecs_calls.clone());
        let mut no_ecs_repository =
            RecordingRepository::new(no_ecs_calls.clone()).with_records(vec![SandboxRecord::new(
                SandboxId::new("plain").expect("id"),
                SandboxState::Stopped,
            )]);
        let mut no_ecs_events = RecordingEventSink::new(no_ecs_calls.clone());
        let report = block_on(
            PruneUseCase::new(
                Some(&no_ecs_runtime),
                &mut no_ecs_repository,
                &mut no_ecs_events,
                &clock,
            )
            .with_cloud(&no_ecs_cloud)
            .execute(PruneScope::All),
        )
        .expect("plain prune");
        assert!(report.removed_ecs_clusters.is_empty());
        assert!(report.removed_ecs_services.is_empty());
        assert!(report.removed_ecs_tasks.is_empty());
        assert!(report.removed_ecs_task_definitions.is_empty());
        assert!(!no_ecs_calls
            .snapshot()
            .iter()
            .any(|call| call.contains("ecs")));
    }

    #[test]
    fn prune_ecs_failure_keeps_checkpoint_emits_error_and_still_cleans_others() {
        let calls = CallLog::new();
        let runtime = RecordingRuntime::new(calls.clone()).with_list_containers(vec![
            ContainerStatus::new(
                "mini-a",
                "ether-sandbox-sbx-a-ministack",
                true,
                "running",
                None,
            ),
            ContainerStatus::new(
                "mini-b",
                "ether-sandbox-sbx-b-ministack",
                true,
                "running",
                None,
            ),
            ContainerStatus::new("ecs-a", "ministack-ecs-web-0-web", true, "running", None),
            ContainerStatus::new("ecs-b", "ministack-ecs-web-0-web", true, "running", None),
        ]);
        let cloud = RecordingCloudProvisioner::new(calls.clone())
            .with_ecs_delete_error("cluster:cluster-a", "cluster delete failed");
        let record_a = prune_record("sbx-a", "cluster-a", "available");
        let record_b = prune_record("sbx-b", "cluster-b", "available");
        let mut repository =
            RecordingRepository::new(calls.clone()).with_records(vec![record_a.clone(), record_b]);
        let mut events = RecordingEventSink::new(calls.clone());
        let clock = FixedClock::new(1_700_000_000_000);
        let result = block_on(
            PruneUseCase::new(Some(&runtime), &mut repository, &mut events, &clock)
                .with_cloud(&cloud)
                .with_endpoint_url("http://localhost:4566")
                .execute(PruneScope::All),
        );
        let error = result.expect_err("prune fails for sbx-a");
        assert!(
            error.to_string().contains("cluster delete failed"),
            "{error}"
        );
        let events_list = events.events();
        assert_eq!(
            events_list
                .iter()
                .filter(|event| event.sandbox_id.as_str() == "sbx-a"
                    && event.kind == LifecycleEventKind::SandboxError)
                .count(),
            1
        );
        assert!(!events_list
            .iter()
            .any(|event| event.sandbox_id.as_str() == "sbx-a"
                && event.kind == LifecycleEventKind::SandboxPruned));
        assert!(events_list
            .iter()
            .any(|event| event.sandbox_id.as_str() == "sbx-b"
                && event.kind == LifecycleEventKind::EcsCleaned));
        assert!(events_list
            .iter()
            .any(|event| event.sandbox_id.as_str() == "sbx-b"
                && event.kind == LifecycleEventKind::SandboxPruned));
        let remaining = repository.list().expect("list");
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].id.as_str(), "sbx-a");
        assert_eq!(
            remaining[0].ecs.cluster.as_ref().map(|c| c.status.as_str()),
            Some("available")
        );
        let logged = calls.snapshot();
        assert!(logged.contains(&"cloud.delete_ecs_cluster:cluster-a".to_string()));
        assert!(logged.contains(&"cloud.delete_ecs_cluster:cluster-b".to_string()));
        assert!(logged
            .contains(&"runtime.stop_and_remove_container:ministack-ecs-web-0-web".to_string()));

        let sweep_calls = CallLog::new();
        let sweep_runtime = RecordingRuntime::new(sweep_calls.clone())
            .with_list_containers(vec![
                ContainerStatus::new(
                    "mini-a",
                    "ether-sandbox-sbx-a-ministack",
                    true,
                    "running",
                    None,
                ),
                ContainerStatus::new(
                    "mini-b",
                    "ether-sandbox-sbx-b-ministack",
                    true,
                    "running",
                    None,
                ),
                ContainerStatus::new("ecs-a", "ministack-ecs-web-0-web", true, "running", None),
            ])
            .with_list_error_on_call(1);
        let sweep_cloud = RecordingCloudProvisioner::new(sweep_calls.clone());
        let mut sweep_repository =
            RecordingRepository::new(sweep_calls.clone()).with_records(vec![
                prune_record("sbx-a", "cluster-a", "available"),
                prune_record("sbx-b", "cluster-b", "available"),
            ]);
        let mut sweep_events = RecordingEventSink::new(sweep_calls.clone());
        let result = block_on(
            PruneUseCase::new(
                Some(&sweep_runtime),
                &mut sweep_repository,
                &mut sweep_events,
                &clock,
            )
            .with_cloud(&sweep_cloud)
            .with_endpoint_url("http://localhost:4566")
            .execute(PruneScope::All),
        );
        assert!(result.is_err());
        assert!(sweep_events
            .events()
            .iter()
            .any(|event| event.sandbox_id.as_str() == "sbx-a"
                && event.kind == LifecycleEventKind::SandboxError));
        assert!(sweep_events
            .events()
            .iter()
            .any(|event| event.sandbox_id.as_str() == "sbx-b"
                && event.kind == LifecycleEventKind::SandboxPruned));
        assert_eq!(sweep_repository.list().expect("list").len(), 1);
        assert_eq!(
            sweep_repository.list().expect("list")[0].id.as_str(),
            "sbx-a"
        );
    }

    fn service_mesh_prune_record(
        id: &str,
        domain_name: &str,
        api_id: &str,
        function_names: &[&str],
    ) -> SandboxRecord {
        let mut record = SandboxRecord::new(
            SandboxId::new(id).expect("sandbox id"),
            SandboxState::Running,
        );
        record.endpoint_url = Some("http://localhost:4566".to_string());
        record.port = Some(4566);
        record.opensearch = Some(OpensearchDomainRecord {
            domain_name: domain_name.to_string(),
            engine_version: "OpenSearch_2.15".to_string(),
            instance_type: "t3.small.search".to_string(),
            instance_count: 1,
            endpoint_url: "http://127.0.0.1:14571".to_string(),
            dashboards_url: None,
            endpoint: Some("127.0.0.1:9200".to_string()),
            dashboard_endpoint: None,
            arn: None,
            status: "available".to_string(),
            nested_container_name: None,
        });
        record.api_gateway = Some(ApiGatewayRecord {
            api_id: api_id.to_string(),
            name: format!("ether-{id}-api"),
            stage_name: "dev".to_string(),
            base_url: format!("http://localhost:4566/_aws/execute-api/{api_id}/dev"),
            api_endpoint: Some("http://localhost:4566".to_string()),
            routes: Vec::new(),
            status: "available".to_string(),
        });
        record.lambda = LambdaRecord {
            functions: function_names
                .iter()
                .map(|name| LambdaFunctionRecord {
                    name: (*name).to_string(),
                    arn: format!("arn:aws:lambda:us-east-1:000000000000:function:{name}"),
                    package_type: "Zip".to_string(),
                    runtime: Some("python3.12".to_string()),
                    handler: Some("index.handler".to_string()),
                    memory_mb: 128,
                    timeout_seconds: 3,
                    role_arn: "arn:aws:iam::000000000000:role/ether-lambda".to_string(),
                    status: "available".to_string(),
                })
                .collect(),
        };
        record.lambda.sort_canonical();
        record
    }

    #[test]
    fn prune_cleans_new_services_reports_removed_lists_and_keeps_failed_checkpoints() {
        use crate::application::test_support::RecordingCloudProvisioner;

        let calls = CallLog::new();
        let cloud = RecordingCloudProvisioner::new(calls.clone());
        let records = vec![
            service_mesh_prune_record("sbx-a", "ether-sbx-a-search", "aaaaaaaa", &["zeta", "echo"]),
            service_mesh_prune_record("sbx-b", "ether-sbx-b-search", "bbbbbbbb", &["alpha"]),
        ];
        let mut repository = RecordingRepository::new(calls.clone()).with_records(records);
        let mut events = RecordingEventSink::new(calls.clone());
        let clock = FixedClock::new(1_700_000_000_123);
        let report = block_on(
            PruneUseCase::new(None, &mut repository, &mut events, &clock)
                .with_cloud(&cloud)
                .with_endpoint_url("http://localhost:4566")
                .execute(PruneScope::All),
        )
        .expect("prune succeeds");
        assert_eq!(
            report.removed_api_gateway_apis,
            vec!["aaaaaaaa".to_string(), "bbbbbbbb".to_string()]
        );
        assert_eq!(
            report.removed_lambda_functions,
            vec!["alpha".to_string(), "echo".to_string(), "zeta".to_string()]
        );
        assert_eq!(
            report.removed_opensearch_domains,
            vec![
                "ether-sbx-a-search".to_string(),
                "ether-sbx-b-search".to_string()
            ]
        );
        assert!(repository.list().expect("list").is_empty());

        let logged = calls.snapshot();
        let positions = |prefix: &str| -> Vec<usize> {
            logged
                .iter()
                .enumerate()
                .filter_map(|(index, call)| call.starts_with(prefix).then_some(index))
                .collect()
        };
        let api_positions = positions("cloud.delete_api_gateway_api:");
        let lambda_positions = positions("cloud.delete_lambda_function:");
        let opensearch_positions = positions("cloud.delete_opensearch_domain:");
        assert_eq!(api_positions.len(), 2, "{logged:?}");
        assert_eq!(lambda_positions.len(), 3, "{logged:?}");
        assert_eq!(opensearch_positions.len(), 2, "{logged:?}");
        assert!(api_positions.iter().max().unwrap() < lambda_positions.iter().min().unwrap());
        assert!(
            lambda_positions.iter().max().unwrap() < opensearch_positions.iter().min().unwrap()
        );

        let recorded_events = events.events();
        let a_events: Vec<LifecycleEventKind> = recorded_events
            .iter()
            .filter(|event| event.sandbox_id.as_str() == "sbx-a")
            .map(|event| event.kind)
            .collect();
        let index = |kind: LifecycleEventKind| {
            a_events
                .iter()
                .position(|candidate| *candidate == kind)
                .unwrap_or_else(|| panic!("missing event {kind:?} in {a_events:?}"))
        };
        let api = index(LifecycleEventKind::ApiGatewayCleaned);
        let lambda = index(LifecycleEventKind::LambdaCleaned);
        let opensearch = index(LifecycleEventKind::OpensearchCleaned);
        let pruned = index(LifecycleEventKind::SandboxPruned);
        assert!(
            api < lambda && lambda < opensearch && opensearch < pruned,
            "{a_events:?}"
        );

        let failure_calls = CallLog::new();
        let failure_cloud = RecordingCloudProvisioner::new(failure_calls.clone())
            .with_api_gateway_delete_error("api delete failed");
        let failure_records = vec![service_mesh_prune_record(
            "sbx-fail",
            "ether-sbx-fail-search",
            "cccccccc",
            &["echo"],
        )];
        let mut failure_repository =
            RecordingRepository::new(failure_calls.clone()).with_records(failure_records);
        let mut failure_events = RecordingEventSink::new(failure_calls.clone());
        let result = block_on(
            PruneUseCase::new(None, &mut failure_repository, &mut failure_events, &clock)
                .with_cloud(&failure_cloud)
                .with_endpoint_url("http://localhost:4566")
                .execute(PruneScope::All),
        );
        assert!(result.is_err());
        assert!(failure_events.events().iter().any(|event| {
            event.sandbox_id.as_str() == "sbx-fail"
                && event.kind == LifecycleEventKind::SandboxError
        }));
        let remaining = failure_repository.list().expect("list");
        assert_eq!(remaining.len(), 1, "{remaining:?}");
        assert_eq!(remaining[0].id.as_str(), "sbx-fail");

        let empty_calls = CallLog::new();
        let empty_cloud = RecordingCloudProvisioner::new(empty_calls.clone());
        let mut empty_repository = RecordingRepository::new(empty_calls.clone());
        let mut empty_events = RecordingEventSink::new(empty_calls.clone());
        let report = block_on(
            PruneUseCase::new(None, &mut empty_repository, &mut empty_events, &clock)
                .with_cloud(&empty_cloud)
                .with_endpoint_url("http://localhost:4566")
                .execute(PruneScope::All),
        )
        .expect("empty prune");
        assert!(report.removed_opensearch_domains.is_empty());
        assert!(report.removed_api_gateway_apis.is_empty());
        assert!(report.removed_lambda_functions.is_empty());
        let empty_logged = empty_calls.snapshot();
        for prefix in [
            "cloud.delete_api_gateway_api",
            "cloud.delete_lambda_function",
            "cloud.delete_opensearch_domain",
        ] {
            assert!(
                !empty_logged.iter().any(|call| call.starts_with(prefix)),
                "{empty_logged:?}"
            );
        }
        assert!(empty_events.events().is_empty());
    }

    #[test]
    fn prune_all_removes_nested_volumes_after_ministack_crash_and_keeps_retryable_checkpoint_on_failure(
    ) {
        use crate::domain::{NetworkStatus, VolumeStatus};
        let calls = CallLog::new();
        let id = SandboxId::new("sbx-1").expect("id");
        let mut record = record_with_database("sbx-1", "available")
            .with_container("ctr-1", ministack_container_name(&id))
            .with_network("net-1", sandbox_network_name(&id))
            .with_endpoint(
                ministack_endpoint_url(MINISTACK_CONTAINER_PORT),
                MINISTACK_CONTAINER_PORT,
            )
            .with_nested_runtime(true, Some("/var/run/docker.sock".to_string()))
            .with_redis(Some(cache_record(
                "redis",
                CacheEngine::Redis,
                "ether-sbx-1-redis",
                16379,
                "available",
            )));
        record.resources = crate::domain::ResourcesRecord::default();
        let runtime = RecordingRuntime::new(calls.clone())
            .with_list_containers(vec![
                ContainerStatus::new(
                    "crashed-rds",
                    "ministack-rds-281afe4a44d7-instance-ether-sbx-1-postgres",
                    false,
                    "exited",
                    Some(137),
                )
                .with_labels(std::collections::BTreeMap::from([
                    ("ministack".to_string(), "rds".to_string()),
                    ("ministack.instance".to_string(), "sbx-1:4566".to_string()),
                ])),
                ContainerStatus::new(
                    "crashed-cache",
                    "ministack-elasticache-000000000000-us-east-1-ether-sbx-1-redis",
                    false,
                    "exited",
                    Some(137),
                )
                .with_labels(std::collections::BTreeMap::from([
                    ("ministack".to_string(), "elasticache".to_string()),
                    ("ministack.instance".to_string(), "sbx-1:4566".to_string()),
                ])),
                ContainerStatus::new("user-sbx-2", "sbx-2-user-service", true, "running", None),
            ])
            .with_list_networks(vec![
                NetworkStatus::new("net-1", "ether-net-sbx-1"),
                NetworkStatus::new("user-net", "user-network-sbx-2"),
            ])
            .with_list_volumes(vec![
                VolumeStatus::new("ministack-elasticache-ether-sbx-1-redis"),
                VolumeStatus::new("ministack-rds-ether-sbx-1-postgres"),
                VolumeStatus::new("user-volume-sbx-2"),
            ]);
        let cloud = RecordingCloudProvisioner::new(calls.clone())
            .with_rds_delete_error("ministack crashed")
            .with_cache_delete_error("ministack crashed");
        let mut repository = RecordingRepository::new(calls.clone()).with_records(vec![record]);
        let mut events = RecordingEventSink::new(calls.clone());
        let clock = FixedClock::new(1_700_000_000_123);

        let report = block_on(
            PruneUseCase::new(Some(&runtime), &mut repository, &mut events, &clock)
                .with_cloud(&cloud)
                .with_endpoint_url("http://localhost:4566")
                .execute(PruneScope::All),
        )
        .expect("crashed ministack prune recovers through runtime sweep");
        assert_eq!(
            report
                .removed
                .iter()
                .map(SandboxId::as_str)
                .collect::<Vec<_>>(),
            vec!["sbx-1"]
        );
        assert_eq!(report.removed_rds_instances, vec!["ether-sbx-1-postgres"]);
        assert_eq!(report.removed_cache_instances, vec!["ether-sbx-1-redis"]);
        assert!(repository.list().expect("list").is_empty());

        let logged = calls.snapshot();
        assert!(logged.contains(
            &"runtime.remove_volume:ministack-elasticache-ether-sbx-1-redis".to_string()
        ));
        assert!(logged
            .contains(&"runtime.remove_volume:ministack-rds-ether-sbx-1-postgres".to_string()));
        assert!(logged.contains(
            &"runtime.stop_and_remove_container:ministack-rds-281afe4a44d7-instance-ether-sbx-1-postgres"
                .to_string()
        ));
        for untouched in [
            "runtime.stop_and_remove_container:user-sbx-2",
            "runtime.remove_network:user-network-sbx-2",
            "runtime.remove_volume:user-volume-sbx-2",
        ] {
            assert!(!logged.contains(&untouched.to_string()), "{logged:?}");
        }
        let kinds: Vec<LifecycleEventKind> =
            events.events().iter().map(|event| event.kind).collect();
        assert!(
            kinds.contains(&LifecycleEventKind::DatabaseCleaned),
            "{kinds:?}"
        );
        assert!(
            kinds.contains(&LifecycleEventKind::CacheCleaned),
            "{kinds:?}"
        );
        assert!(
            kinds.contains(&LifecycleEventKind::NestedCleanupVerified),
            "{kinds:?}"
        );
        assert_eq!(kinds.last(), Some(&LifecycleEventKind::SandboxPruned));
        assert!(!kinds.contains(&LifecycleEventKind::SandboxError));

        let failure_calls = CallLog::new();
        let failure_runtime = RecordingRuntime::new(failure_calls.clone())
            .with_list_volumes(vec![VolumeStatus::new(
                "ministack-elasticache-ether-sbx-1-redis",
            )])
            .with_remove_volume_error("volume busy");
        let failure_cloud = RecordingCloudProvisioner::new(failure_calls.clone());
        let mut failure_repository = RecordingRepository::new(failure_calls.clone())
            .with_records(vec![record_with_database("sbx-1", "available")]);
        let mut failure_events = RecordingEventSink::new(failure_calls.clone());
        let result = block_on(
            PruneUseCase::new(
                Some(&failure_runtime),
                &mut failure_repository,
                &mut failure_events,
                &clock,
            )
            .with_cloud(&failure_cloud)
            .with_endpoint_url("http://localhost:4566")
            .execute(PruneScope::All),
        );
        assert!(result.is_err());
        let failure_kinds: Vec<LifecycleEventKind> = failure_events
            .events()
            .iter()
            .map(|event| event.kind)
            .collect();
        assert!(failure_kinds.contains(&LifecycleEventKind::SandboxError));
        assert!(!failure_kinds.contains(&LifecycleEventKind::SandboxPruned));
        assert_eq!(failure_repository.list().expect("list").len(), 1);
        assert_eq!(
            failure_repository.list().expect("list")[0].id.as_str(),
            "sbx-1"
        );
    }
    #[test]
    fn prune_redacts_cleanup_errors_with_short_secrets() {
        let calls = CallLog::new();
        let runtime =
            RecordingRuntime::new(calls.clone()).with_list_containers(vec![ContainerStatus::new(
                "ctr-1",
                "ether-sandbox-sbx-1-ministack",
                true,
                "running",
                None,
            )]);
        let cloud = RecordingCloudProvisioner::new(calls.clone())
            .with_rds_delete_error("rds delete failed abc");
        let mut repository = RecordingRepository::new(calls.clone())
            .with_records(vec![record_with_database("sbx-1", "available")]);
        let mut events = RecordingEventSink::new(calls.clone());
        let clock = FixedClock::new(1_700_000_000_123);

        let error = block_on(
            PruneUseCase::new(Some(&runtime), &mut repository, &mut events, &clock)
                .with_cloud(&cloud)
                .with_secrets(vec!["abc".to_string()])
                .execute(PruneScope::All),
        )
        .expect_err("delete failure");
        let message = error.to_string();
        assert!(!message.contains("abc"), "{message}");
        assert!(message.contains("<redacted>"), "{message}");
        let recorded_events = events.events();
        let serialized = format!("{recorded_events:?}");
        assert!(!serialized.contains("abc"), "{serialized}");
        let error_event = recorded_events
            .iter()
            .find(|event| event.kind == LifecycleEventKind::SandboxError)
            .expect("error event");
        assert!(error_event
            .detail
            .as_deref()
            .is_some_and(|detail| detail.contains("<redacted>") && !detail.contains("abc")));
        let persisted = repository.list().expect("list");
        assert_eq!(persisted.len(), 1);
        assert!(!format!("{:?}", persisted[0]).contains("abc"));
    }
}
