use std::collections::BTreeSet;

use super::lifecycle;
use crate::domain::{
    is_sandbox_container_name, ministack_container_name, ministack_endpoint_url,
    sandbox_id_from_container_name, sandbox_label_filter, sandbox_network_name, EtherError,
    LifecycleEventKind, NetworkId, PruneReport, SandboxId, MANAGED_LABEL, MINISTACK_CONTAINER_PORT,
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

pub struct PruneUseCase<'a> {
    runtime: Option<&'a dyn ContainerRuntime>,
    repository: &'a mut dyn SandboxStateRepository,
    events: &'a mut dyn EventSink,
    clock: &'a dyn Clock,
    cloud: Option<&'a dyn CloudProvisioner>,
    db_instance_identifiers: Vec<String>,
    cache_instance_identifiers: Vec<String>,
    endpoint_url: Option<String>,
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

    pub async fn execute(&mut self, scope: PruneScope) -> Result<PruneReport, EtherError> {
        let start_ms = self.clock.now_unix_millis();
        let records = self.repository.list()?;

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

        let mut failed_sandboxes: BTreeSet<SandboxId> = BTreeSet::new();
        let mut failed_rds_identifiers: BTreeSet<String> = BTreeSet::new();
        let mut failed_cache_identifiers: BTreeSet<String> = BTreeSet::new();
        let mut error_emitted: BTreeSet<SandboxId> = BTreeSet::new();
        let mut first_error: Option<EtherError> = None;

        if let Some(cloud) = self.cloud {
            for task in &active_tasks {
                if !task.pending {
                    continue;
                }
                if let Err(error) = cloud.delete_db_instance(&task.endpoint, &task.identifier) {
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
                    );
                }
            }
            for task in &active_cache_tasks {
                if !task.pending {
                    continue;
                }
                if let Err(error) = cloud.delete_cache_instance(&task.endpoint, &task.identifier) {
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
                    );
                }
            }
        }

        let mut ids: BTreeSet<SandboxId> = BTreeSet::new();
        let mut networks: BTreeSet<String> = BTreeSet::new();

        match &scope {
            PruneScope::All => {
                if let Some(runtime) = self.runtime {
                    let report = runtime.prune_by_label(MANAGED_LABEL).await?;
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
                                        );
                                    }
                                }
                            }
                        }
                    }

                    for network in runtime.prune_networks_by_label(MANAGED_LABEL).await? {
                        networks.insert(network.as_str().to_string());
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
                        );
                    }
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
            lifecycle::emit(
                self.events,
                id,
                LifecycleEventKind::SandboxPruned,
                now_ms,
                Some(now_ms.saturating_sub(start_ms)),
                None,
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
        if let Some(error) = first_error {
            return Err(error);
        }
        Ok(PruneReport::from_parts(removed, removed_networks)
            .with_removed_rds_instances(removed_rds_instances)
            .with_removed_cache_instances(removed_cache_instances))
    }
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
) {
    if let Some(id) = sandbox_id {
        failed_sandboxes.insert(id.clone());
        if error_emitted.insert(id.clone()) {
            let _ = lifecycle::emit_error(events, clock, id, start_ms, &error);
        }
    }
    if first_error.is_none() {
        *first_error = Some(error);
    }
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
        assert_eq!(recorded_events.len(), 2);
        assert!(recorded_events
            .iter()
            .all(|event| event.kind == LifecycleEventKind::SandboxPruned));
        assert_eq!(
            recorded_events
                .iter()
                .map(|event| event.sandbox_id.as_str())
                .collect::<Vec<_>>(),
            vec!["sbx-1", "sbx-2"]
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
        assert_eq!(recorded_events.len(), 1);
        assert_eq!(recorded_events[0].kind, LifecycleEventKind::SandboxPruned);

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
        assert!(recorded_events
            .iter()
            .all(|event| event.kind == LifecycleEventKind::SandboxPruned));
        assert_eq!(recorded_events.len(), 2);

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
}
