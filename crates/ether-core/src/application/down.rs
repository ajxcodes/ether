use super::api_gateway::cleanup_api_gateway;
use super::ecs::cleanup_ecs;
use super::lambda::cleanup_lambda;
use super::lifecycle;
use super::nested_cleanup::{
    sweep_nested_resources, verify_nested_cleanup_after_ministack_stop, NestedCleanupReport,
    NestedCleanupTarget,
};
use super::opensearch::cleanup_opensearch;
use super::redaction::redact_error;
use super::resources::{cleanup_resources, resources_cleanup_complete};
use crate::domain::{
    ministack_container_name, ministack_endpoint_url, sandbox_network_name, ApiGatewayRecord,
    EtherError, LambdaFunctionRecord, LambdaRecord, LifecycleEventKind, OpensearchDomainRecord,
    SandboxId, SandboxRecord, SandboxState, MINISTACK_CONTAINER_PORT,
};
use crate::ports::{Clock, CloudProvisioner, ContainerRuntime, EventSink, SandboxStateRepository};

pub struct DownUseCase<'a> {
    runtime: Option<&'a dyn ContainerRuntime>,
    repository: &'a mut dyn SandboxStateRepository,
    events: &'a mut dyn EventSink,
    clock: &'a dyn Clock,
    cloud: Option<&'a dyn CloudProvisioner>,
    db_instance_identifier: Option<String>,
    cache_instance_identifiers: Vec<String>,
    opensearch_domain: Option<String>,
    api_gateway_api: Option<String>,
    lambda_functions: Vec<String>,
    secrets: Vec<String>,
}

impl<'a> DownUseCase<'a> {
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
            db_instance_identifier: None,
            cache_instance_identifiers: Vec::new(),
            opensearch_domain: None,
            api_gateway_api: None,
            lambda_functions: Vec::new(),
            secrets: Vec::new(),
        }
    }

    pub fn with_cloud(mut self, cloud: &'a dyn CloudProvisioner) -> Self {
        self.cloud = Some(cloud);
        self
    }

    pub fn with_db_instance(mut self, identifier: Option<String>) -> Self {
        self.db_instance_identifier = identifier;
        self
    }

    pub fn with_cache_instances(mut self, identifiers: Vec<String>) -> Self {
        self.cache_instance_identifiers = identifiers;
        self
    }

    pub fn with_opensearch_domain(mut self, domain_name: Option<String>) -> Self {
        self.opensearch_domain = domain_name;
        self
    }

    pub fn with_api_gateway_api(mut self, api_id: Option<String>) -> Self {
        self.api_gateway_api = api_id;
        self
    }

    pub fn with_lambda_functions(mut self, function_names: Vec<String>) -> Self {
        self.lambda_functions = function_names;
        self
    }

    pub fn with_secrets(mut self, secrets: Vec<String>) -> Self {
        self.secrets = secrets;
        self
    }

    pub async fn execute(&mut self, id: &SandboxId) -> Result<SandboxRecord, EtherError> {
        let start_ms = self.clock.now_unix_millis();
        let secrets = self.secrets.clone();
        let secret_refs: Vec<&str> = secrets.iter().map(String::as_str).collect();
        let mut existing = self.repository.load(id)?;
        let container_name = existing
            .as_ref()
            .and_then(|record| record.container_name.clone())
            .unwrap_or_else(|| ministack_container_name(id));
        let network_name = existing
            .as_ref()
            .and_then(|record| record.network_name.clone())
            .unwrap_or_else(|| sandbox_network_name(id));
        let endpoint = existing
            .as_ref()
            .and_then(|record| {
                record
                    .endpoint_url
                    .clone()
                    .or_else(|| record.port.map(ministack_endpoint_url))
            })
            .unwrap_or_else(|| ministack_endpoint_url(MINISTACK_CONTAINER_PORT));
        let db_identifier = existing
            .as_ref()
            .and_then(|record| record.database.as_ref())
            .map(|database| database.instance_identifier.clone())
            .or_else(|| self.db_instance_identifier.clone());
        let mut cache_identifiers: Vec<String> = Vec::new();
        if let Some(record) = existing.as_ref() {
            if let Some(redis) = &record.redis {
                cache_identifiers.push(redis.instance_identifier.clone());
            }
            if let Some(memcached) = &record.memcached {
                cache_identifiers.push(memcached.instance_identifier.clone());
            }
        }
        for identifier in &self.cache_instance_identifiers {
            if !cache_identifiers.contains(identifier) {
                cache_identifiers.push(identifier.clone());
            }
        }
        let explicit_opensearch = self.opensearch_domain.clone();
        let explicit_api_gateway = self.api_gateway_api.clone();
        let explicit_lambda = self.lambda_functions.clone();
        if let Some(record) = existing.as_mut() {
            if record.opensearch.is_none() {
                if let Some(domain_name) = explicit_opensearch.as_ref() {
                    record.opensearch = Some(fallback_opensearch_record(domain_name));
                }
            }
            if record.api_gateway.is_none() {
                if let Some(api_id) = explicit_api_gateway.as_ref() {
                    record.api_gateway = Some(fallback_api_gateway_record(api_id));
                }
            }
            if record.lambda.is_empty() && !explicit_lambda.is_empty() {
                record.lambda = fallback_lambda_record(&explicit_lambda);
            }
        } else if explicit_opensearch.is_some()
            || explicit_api_gateway.is_some()
            || !explicit_lambda.is_empty()
        {
            let mut record = SandboxRecord::new(id.clone(), SandboxState::Stopped);
            if let Some(domain_name) = explicit_opensearch.as_ref() {
                record.opensearch = Some(fallback_opensearch_record(domain_name));
            }
            if let Some(api_id) = explicit_api_gateway.as_ref() {
                record.api_gateway = Some(fallback_api_gateway_record(api_id));
            }
            if !explicit_lambda.is_empty() {
                record.lambda = fallback_lambda_record(&explicit_lambda);
            }
            existing = Some(record);
        }
        let has_new_services = existing.as_ref().is_some_and(|record| {
            record.opensearch.is_some() || record.api_gateway.is_some() || !record.lambda.is_empty()
        });
        let has_ecs = existing
            .as_ref()
            .is_some_and(|record| !record.ecs.is_empty());
        let has_services = existing.as_ref().is_some_and(|record| {
            record.database.is_some()
                || record.redis.is_some()
                || record.memcached.is_some()
                || record.opensearch.is_some()
                || record.api_gateway.is_some()
                || !record.lambda.is_empty()
                || !record.ecs.is_empty()
                || !record.resources.is_empty()
        });
        let run_nested_cleanup = has_services
            || existing
                .as_ref()
                .is_some_and(|record| record.nested_containers);

        let mut target_record = existing
            .clone()
            .unwrap_or_else(|| SandboxRecord::new(id.clone(), SandboxState::Stopped));
        if target_record.container_name.is_none() {
            target_record.container_name = Some(container_name.clone());
        }
        if target_record.network_name.is_none() {
            target_record.network_name = Some(network_name.clone());
        }
        let mut target = NestedCleanupTarget::from_record(&target_record);
        if let Some(identifier) = db_identifier.as_ref() {
            target = target.with_identifier(identifier.clone());
        }
        for identifier in &cache_identifiers {
            target = target.with_identifier(identifier.clone());
        }
        if let Some(domain_name) = explicit_opensearch.as_ref() {
            target = target.with_identifier(domain_name.clone());
        }
        if let Some(api_id) = explicit_api_gateway.as_ref() {
            target = target.with_identifier(api_id.clone());
        }
        for name in &explicit_lambda {
            target = target.with_identifier(name.clone());
        }

        let ministack_reachable = if run_nested_cleanup {
            match self.runtime {
                Some(runtime) => matches!(
                    runtime.inspect_container(&container_name).await,
                    Ok(Some(status)) if status.running
                ),
                None => false,
            }
        } else {
            false
        };

        let database_pending = existing
            .as_ref()
            .and_then(|record| record.database.as_ref())
            .map(|database| database.status != "deleted")
            .unwrap_or(db_identifier.is_some());
        let mut cache_pending: Vec<(String, bool)> = Vec::new();
        for identifier in &cache_identifiers {
            let known = existing.as_ref().and_then(|record| {
                [record.redis.as_ref(), record.memcached.as_ref()]
                    .into_iter()
                    .flatten()
                    .find(|cache| &cache.instance_identifier == identifier)
                    .map(|cache| cache.status != "deleted")
            });
            cache_pending.push((identifier.clone(), known.unwrap_or(true)));
        }

        let mut cloud_failures: Vec<EtherError> = Vec::new();
        let mut api_gateway_cleaned = false;
        let mut lambda_cleaned = false;
        let mut opensearch_cleaned = false;
        let mut ecs_cleaned = false;
        let mut resources_cleaned = false;
        let mut database_cleaned = false;
        let mut cleaned_cache_identifiers: Vec<String> = Vec::new();

        if has_new_services {
            if let (Some(cloud), Some(record)) = (self.cloud, existing.as_mut()) {
                if let Some(api_gateway) = record.api_gateway.as_mut() {
                    if api_gateway.status != "deleted" {
                        match cleanup_api_gateway(cloud, &endpoint, api_gateway, true) {
                            Ok(()) => api_gateway_cleaned = true,
                            Err(error) => cloud_failures.push(error),
                        }
                    }
                }
                if !record.lambda.is_empty() && record.lambda.cleanup_pending() {
                    match cleanup_lambda(cloud, &endpoint, &mut record.lambda, true) {
                        Ok(()) => lambda_cleaned = true,
                        Err(error) => cloud_failures.push(error),
                    }
                }
                if let Some(opensearch) = record.opensearch.as_mut() {
                    if opensearch.status != "deleted" {
                        match cleanup_opensearch(cloud, &endpoint, opensearch, true) {
                            Ok(()) => opensearch_cleaned = true,
                            Err(error) => cloud_failures.push(error),
                        }
                    }
                }
            }
        }

        if has_ecs {
            if let Some(record) = existing.as_mut() {
                if record.ecs.cleanup_pending() {
                    if let Some(cloud) = self.cloud {
                        match cleanup_ecs(cloud, &endpoint, &mut record.ecs, true) {
                            Ok(()) => ecs_cleaned = true,
                            Err(error) => cloud_failures.push(error),
                        }
                    }
                }
            }
        }

        if let (Some(cloud), Some(identifier)) = (self.cloud, db_identifier.as_deref()) {
            match cloud.delete_db_instance(&endpoint, identifier) {
                Ok(_) => {
                    if database_pending {
                        database_cleaned = true;
                    }
                }
                Err(error) => cloud_failures.push(error),
            }
        }

        if let Some(cloud) = self.cloud {
            for (identifier, pending) in &cache_pending {
                match cloud.delete_cache_instance(&endpoint, identifier) {
                    Ok(_) => {
                        if *pending {
                            cleaned_cache_identifiers.push(identifier.clone());
                        }
                    }
                    Err(error) => cloud_failures.push(error),
                }
            }
        }

        if let (Some(cloud), Some(record)) = (self.cloud, existing.as_mut()) {
            if !resources_cleanup_complete(&record.resources) {
                match cleanup_resources(cloud, &endpoint, &mut record.resources, true) {
                    Ok(()) => resources_cleaned = true,
                    Err(error) => cloud_failures.push(error),
                }
            }
        }

        let mut nested_report = NestedCleanupReport::default();
        let mut runtime_sweep_ok = true;
        if let Some(runtime) = self.runtime {
            if run_nested_cleanup {
                match sweep_nested_resources(runtime, &target).await {
                    Ok(report) => nested_report.merge(report),
                    Err(error) => {
                        runtime_sweep_ok = false;
                        cloud_failures.push(error);
                    }
                }
            }
            if let Err(error) = runtime.stop_and_remove_container(&container_name).await {
                runtime_sweep_ok = false;
                cloud_failures.push(error);
            }
            if let Err(error) = runtime.remove_network(&network_name).await {
                runtime_sweep_ok = false;
                cloud_failures.push(error);
            }
            if run_nested_cleanup {
                match verify_nested_cleanup_after_ministack_stop(runtime, &target).await {
                    Ok(report) => nested_report.merge(report),
                    Err(error) => {
                        runtime_sweep_ok = false;
                        cloud_failures.push(error);
                    }
                }
            }
        }

        let mut recovered_from_unreachable = false;
        if !cloud_failures.is_empty()
            && runtime_sweep_ok
            && self.runtime.is_some()
            && !ministack_reachable
        {
            cloud_failures.clear();
            recovered_from_unreachable = true;
        }
        if !cloud_failures.is_empty() {
            let error = redact_error(&cloud_failures.remove(0), &secret_refs);
            lifecycle::emit_error_redacted(
                self.events,
                self.clock,
                id,
                start_ms,
                &error,
                &secret_refs,
            )?;
            return Err(error);
        }
        if recovered_from_unreachable {
            api_gateway_cleaned = existing
                .as_ref()
                .is_some_and(|record| record.api_gateway.is_some());
            lambda_cleaned = existing
                .as_ref()
                .is_some_and(|record| !record.lambda.is_empty());
            opensearch_cleaned = existing
                .as_ref()
                .is_some_and(|record| record.opensearch.is_some());
            ecs_cleaned = has_ecs;
            resources_cleaned = existing
                .as_ref()
                .is_some_and(|record| !record.resources.is_empty());
            database_cleaned = database_pending;
            cleaned_cache_identifiers = cache_pending
                .iter()
                .filter(|(_, pending)| *pending)
                .map(|(identifier, _)| identifier.clone())
                .collect();
        }

        let now_secs = self.clock.now_unix_secs();
        let mut record =
            existing.unwrap_or_else(|| SandboxRecord::new(id.clone(), SandboxState::Stopped));
        record.mark_stopped(now_secs);
        if let Some(database) = record.database.as_mut() {
            database.mark_deleted();
        }
        if let Some(redis) = record.redis.as_mut() {
            redis.mark_deleted();
        }
        if let Some(memcached) = record.memcached.as_mut() {
            memcached.mark_deleted();
        }
        if let Some(opensearch) = record.opensearch.as_mut() {
            opensearch.mark_deleted();
        }
        if let Some(api_gateway) = record.api_gateway.as_mut() {
            api_gateway.mark_deleted();
        }
        record.lambda.mark_deleted();
        record.resources.mark_deleted();
        record.ecs.mark_deleted();
        if record.container_name.is_none() {
            record.container_name = Some(container_name);
        }
        if record.network_name.is_none() {
            record.network_name = Some(network_name);
        }
        self.repository.save(&record)?;

        let now_ms = self.clock.now_unix_millis();
        if api_gateway_cleaned {
            if let Some(api_gateway) = record.api_gateway.as_ref() {
                lifecycle::emit_redacted(
                    self.events,
                    &record.id,
                    LifecycleEventKind::ApiGatewayCleaned,
                    now_ms,
                    Some(now_ms.saturating_sub(start_ms)),
                    Some(api_gateway.event_detail_json()),
                    &secret_refs,
                )?;
            }
        }
        if lambda_cleaned {
            lifecycle::emit_redacted(
                self.events,
                &record.id,
                LifecycleEventKind::LambdaCleaned,
                now_ms,
                Some(now_ms.saturating_sub(start_ms)),
                Some(record.lambda.event_detail_json()),
                &secret_refs,
            )?;
        }
        if opensearch_cleaned {
            if let Some(opensearch) = record.opensearch.as_ref() {
                lifecycle::emit_redacted(
                    self.events,
                    &record.id,
                    LifecycleEventKind::OpensearchCleaned,
                    now_ms,
                    Some(now_ms.saturating_sub(start_ms)),
                    Some(opensearch.event_detail_json()),
                    &secret_refs,
                )?;
            }
        }
        if ecs_cleaned {
            lifecycle::emit_redacted(
                self.events,
                &record.id,
                LifecycleEventKind::EcsCleaned,
                now_ms,
                Some(now_ms.saturating_sub(start_ms)),
                Some(record.ecs.event_detail_json()),
                &secret_refs,
            )?;
        }
        if resources_cleaned {
            lifecycle::emit_redacted(
                self.events,
                &record.id,
                LifecycleEventKind::ResourcesCleaned,
                now_ms,
                Some(now_ms.saturating_sub(start_ms)),
                Some(record.resources.event_detail_json()),
                &secret_refs,
            )?;
        }
        for cache in [record.redis.as_ref(), record.memcached.as_ref()]
            .into_iter()
            .flatten()
        {
            if cleaned_cache_identifiers.contains(&cache.instance_identifier) {
                lifecycle::emit_redacted(
                    self.events,
                    &record.id,
                    LifecycleEventKind::CacheCleaned,
                    now_ms,
                    Some(now_ms.saturating_sub(start_ms)),
                    Some(cache.event_detail_json()),
                    &secret_refs,
                )?;
            }
        }
        if database_cleaned {
            if let Some(database) = record.database.as_ref() {
                lifecycle::emit_redacted(
                    self.events,
                    &record.id,
                    LifecycleEventKind::DatabaseCleaned,
                    now_ms,
                    Some(now_ms.saturating_sub(start_ms)),
                    Some(database.event_detail_json()),
                    &secret_refs,
                )?;
            }
        }
        if has_services || !nested_report.is_empty() {
            lifecycle::emit_redacted(
                self.events,
                &record.id,
                LifecycleEventKind::NestedCleanupVerified,
                now_ms,
                Some(now_ms.saturating_sub(start_ms)),
                Some(nested_report.event_detail_json()),
                &secret_refs,
            )?;
        }
        lifecycle::emit_redacted(
            self.events,
            &record.id,
            LifecycleEventKind::SandboxStopped,
            now_ms,
            Some(now_ms.saturating_sub(start_ms)),
            None,
            &secret_refs,
        )?;

        Ok(record)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::test_support::{
        block_on, CallLog, FixedClock, RecordingEventSink, RecordingRepository, RecordingRuntime,
    };

    #[test]
    fn down_stops_removes_container_network_saves_stopped_and_emits_event() {
        let calls = CallLog::new();
        let runtime = RecordingRuntime::new(calls.clone());
        let mut repository = RecordingRepository::new(calls.clone());
        let mut events = RecordingEventSink::new(calls.clone());
        let clock = FixedClock::new(1_700_000_000_123);
        let id = SandboxId::new("sbx-1").expect("valid sandbox id");

        let record = block_on(
            DownUseCase::new(Some(&runtime), &mut repository, &mut events, &clock).execute(&id),
        )
        .expect("down succeeds");

        assert_eq!(
            calls.snapshot(),
            vec![
                "runtime.stop_and_remove_container:ether-sandbox-sbx-1-ministack".to_string(),
                "runtime.remove_network:ether-net-sbx-1".to_string(),
                "repo.save".to_string(),
                "events.emit:SANDBOX_STOPPED".to_string(),
            ]
        );
        assert_eq!(record.state, SandboxState::Stopped);
        let recorded_events = events.events();
        assert_eq!(recorded_events.len(), 1);
        assert_eq!(recorded_events[0].kind, LifecycleEventKind::SandboxStopped);
        assert!(recorded_events[0].duration_ms.is_some());
    }

    #[test]
    fn down_clears_stale_container_id_and_marks_stopped() {
        let calls = CallLog::new();
        let id = SandboxId::new("sbx-1").expect("valid sandbox id");
        let stale = SandboxRecord::new(id.clone(), SandboxState::Running)
            .with_container("ctr-stale", ministack_container_name(&id))
            .with_timestamps(Some(1000), Some(1000));
        let mut repository = RecordingRepository::new(calls.clone()).with_records(vec![stale]);
        let runtime = RecordingRuntime::new(calls.clone());
        let mut events = RecordingEventSink::new(calls.clone());
        let clock = FixedClock::new(1_700_000_000_123);

        let record = block_on(
            DownUseCase::new(Some(&runtime), &mut repository, &mut events, &clock).execute(&id),
        )
        .expect("down succeeds");

        assert_eq!(record.state, SandboxState::Stopped);
        assert_eq!(record.container_id, None);
        let saved = repository.load(&id).expect("load").expect("record");
        assert_eq!(saved.state, SandboxState::Stopped);
        assert_eq!(saved.container_id, None);
    }

    use crate::application::test_support::RecordingCloudProvisioner;
    use crate::domain::{ContainerStatus, DatabaseEngine, RdsInstanceRecord};

    fn running_ministack(id: &SandboxId) -> ContainerStatus {
        ContainerStatus::new("ctr-1", ministack_container_name(id), true, "running", None)
    }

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

    #[test]
    fn down_deletes_rds_instance_and_marks_database_deleted() {
        let calls = CallLog::new();
        let id = SandboxId::new("sbx-1").expect("id");
        let record = SandboxRecord::new(id.clone(), SandboxState::Running)
            .with_container("ctr-1", ministack_container_name(&id))
            .with_network("net-1", sandbox_network_name(&id))
            .with_endpoint(
                ministack_endpoint_url(MINISTACK_CONTAINER_PORT),
                MINISTACK_CONTAINER_PORT,
            )
            .with_database(Some(database_record("ether-sbx-1-postgres", "available")));
        let mut repository = RecordingRepository::new(calls.clone()).with_records(vec![record]);
        let runtime =
            RecordingRuntime::new(calls.clone()).with_list_containers(vec![ContainerStatus::new(
                "nested-1",
                "ether-rds-ether-sbx-1-postgres",
                true,
                "running",
                None,
            )]);
        let cloud = RecordingCloudProvisioner::new(calls.clone());
        let mut events = RecordingEventSink::new(calls.clone());
        let clock = FixedClock::new(1_700_000_000_000);

        let stopped = block_on(
            DownUseCase::new(Some(&runtime), &mut repository, &mut events, &clock)
                .with_cloud(&cloud)
                .with_db_instance(Some("ether-sbx-1-postgres".to_string()))
                .execute(&id),
        )
        .expect("down succeeds");

        let logged = calls.snapshot();
        let position = |needle: &str| {
            logged
                .iter()
                .position(|call| call == needle)
                .unwrap_or_else(|| panic!("missing call {needle} in {logged:?}"))
        };
        let delete = position("cloud.delete_db_instance:ether-sbx-1-postgres");
        let stop_nested =
            position("runtime.stop_and_remove_container:ether-rds-ether-sbx-1-postgres");
        let stop_ministack =
            position("runtime.stop_and_remove_container:ether-sandbox-sbx-1-ministack");
        let remove_network = position("runtime.remove_network:ether-net-sbx-1");
        let save = position("repo.save");
        assert!(
            delete < stop_nested
                && stop_nested < stop_ministack
                && stop_ministack < remove_network
                && remove_network < save,
            "{logged:?}"
        );
        let kinds: Vec<LifecycleEventKind> =
            events.events().iter().map(|event| event.kind).collect();
        assert!(
            kinds.contains(&LifecycleEventKind::DatabaseCleaned),
            "{kinds:?}"
        );
        assert!(
            kinds.contains(&LifecycleEventKind::NestedCleanupVerified),
            "{kinds:?}"
        );
        assert_eq!(kinds.last(), Some(&LifecycleEventKind::SandboxStopped));
        let saved_database = stopped.database.expect("database record");
        assert_eq!(saved_database.status, "deleted");
        let saved = repository.load(&id).expect("load").expect("record");
        assert_eq!(saved.database.expect("database").status, "deleted");

        let plain_calls = CallLog::new();
        let plain_id = SandboxId::new("sbx-2").expect("id");
        let mut plain_repository = RecordingRepository::new(plain_calls.clone());
        let plain_runtime = RecordingRuntime::new(plain_calls.clone());
        let plain_cloud = RecordingCloudProvisioner::new(plain_calls.clone());
        let mut plain_events = RecordingEventSink::new(plain_calls.clone());
        let plain = block_on(
            DownUseCase::new(
                Some(&plain_runtime),
                &mut plain_repository,
                &mut plain_events,
                &clock,
            )
            .with_cloud(&plain_cloud)
            .execute(&plain_id),
        )
        .expect("plain down succeeds");
        assert_eq!(plain.state, SandboxState::Stopped);
        assert_eq!(
            plain_calls.snapshot(),
            vec![
                "runtime.stop_and_remove_container:ether-sandbox-sbx-2-ministack".to_string(),
                "runtime.remove_network:ether-net-sbx-2".to_string(),
                "repo.save".to_string(),
                "events.emit:SANDBOX_STOPPED".to_string(),
            ]
        );
    }

    #[test]
    fn down_emits_sandbox_error_when_rds_delete_fails() {
        let calls = CallLog::new();
        let id = SandboxId::new("sbx-1").expect("id");
        let original = SandboxRecord::new(id.clone(), SandboxState::Running)
            .with_container("ctr-1", ministack_container_name(&id))
            .with_network("net-1", sandbox_network_name(&id))
            .with_endpoint(
                ministack_endpoint_url(MINISTACK_CONTAINER_PORT),
                MINISTACK_CONTAINER_PORT,
            )
            .with_database(Some(database_record("ether-sbx-1-postgres", "available")));
        let mut repository =
            RecordingRepository::new(calls.clone()).with_records(vec![original.clone()]);
        let runtime =
            RecordingRuntime::new(calls.clone()).with_inspect(Some(running_ministack(&id)));
        let cloud = RecordingCloudProvisioner::new(calls.clone())
            .with_rds_delete_error("rds delete failed");
        let mut events = RecordingEventSink::new(calls.clone());
        let clock = FixedClock::new(1_700_000_000_000);

        let result = block_on(
            DownUseCase::new(Some(&runtime), &mut repository, &mut events, &clock)
                .with_cloud(&cloud)
                .with_db_instance(Some("ether-sbx-1-postgres".to_string()))
                .execute(&id),
        );
        assert!(result.is_err());

        let recorded_events = events.events();
        let last = recorded_events.last().expect("last event");
        assert_eq!(last.kind, LifecycleEventKind::SandboxError);
        assert!(last
            .detail
            .as_deref()
            .is_some_and(|detail| !detail.is_empty()));
        assert!(!recorded_events
            .iter()
            .any(|event| event.kind == LifecycleEventKind::SandboxStopped));
        let recorded_calls = calls.snapshot();
        assert!(
            recorded_calls.contains(&"cloud.delete_db_instance:ether-sbx-1-postgres".to_string())
        );
        assert!(recorded_calls.contains(
            &"runtime.stop_and_remove_container:ether-sandbox-sbx-1-ministack".to_string()
        ));
        assert!(recorded_calls
            .iter()
            .any(|call| call == "runtime.remove_network:ether-net-sbx-1"));
        assert!(!recorded_calls.iter().any(|call| call == "repo.save"));
        let persisted = repository.load(&id).expect("load").expect("record");
        assert_eq!(persisted, original);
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

    #[test]
    fn down_deletes_cache_instances_and_marks_records_deleted() {
        let calls = CallLog::new();
        let id = SandboxId::new("sbx-1").expect("id");
        let record = SandboxRecord::new(id.clone(), SandboxState::Running)
            .with_container("ctr-1", ministack_container_name(&id))
            .with_network("net-1", sandbox_network_name(&id))
            .with_endpoint(
                ministack_endpoint_url(MINISTACK_CONTAINER_PORT),
                MINISTACK_CONTAINER_PORT,
            )
            .with_redis(Some(cache_record(
                "redis",
                CacheEngine::Redis,
                "ether-sbx-1-redis",
                16379,
                "available",
            )))
            .with_memcached(Some(cache_record(
                "memcached",
                CacheEngine::Memcached,
                "ether-sbx-1-memcached",
                16380,
                "available",
            )));
        let mut repository = RecordingRepository::new(calls.clone()).with_records(vec![record]);
        let runtime = RecordingRuntime::new(calls.clone()).with_list_containers(vec![
            ContainerStatus::new(
                "nested-redis",
                "ministack-elasticache-ether-sbx-1-redis",
                true,
                "running",
                None,
            ),
            ContainerStatus::new(
                "nested-memcached",
                "ministack-elasticache-ether-sbx-1-memcached",
                true,
                "running",
                None,
            ),
        ]);
        let cloud = RecordingCloudProvisioner::new(calls.clone());
        let mut events = RecordingEventSink::new(calls.clone());
        let clock = FixedClock::new(1_700_000_000_000);

        let stopped = block_on(
            DownUseCase::new(Some(&runtime), &mut repository, &mut events, &clock)
                .with_cloud(&cloud)
                .with_cache_instances(vec![
                    "ether-sbx-1-redis".to_string(),
                    "ether-sbx-1-memcached".to_string(),
                ])
                .execute(&id),
        )
        .expect("down succeeds");
        let logged = calls.snapshot();
        let position = |needle: &str| {
            logged
                .iter()
                .position(|call| call == needle)
                .unwrap_or_else(|| panic!("missing call {needle} in {logged:?}"))
        };
        let delete_redis = position("cloud.delete_cache_instance:ether-sbx-1-redis");
        let delete_memcached = position("cloud.delete_cache_instance:ether-sbx-1-memcached");
        let stop_redis =
            position("runtime.stop_and_remove_container:ministack-elasticache-ether-sbx-1-redis");
        let stop_memcached = position(
            "runtime.stop_and_remove_container:ministack-elasticache-ether-sbx-1-memcached",
        );
        let stop_ministack =
            position("runtime.stop_and_remove_container:ether-sandbox-sbx-1-ministack");
        let remove_network = position("runtime.remove_network:ether-net-sbx-1");
        let save = position("repo.save");
        assert!(
            delete_redis < delete_memcached
                && delete_memcached < stop_memcached
                && stop_memcached < stop_redis
                && stop_redis < stop_ministack
                && stop_ministack < remove_network
                && remove_network < save,
            "{logged:?}"
        );
        let kinds: Vec<LifecycleEventKind> =
            events.events().iter().map(|event| event.kind).collect();
        assert_eq!(
            kinds
                .iter()
                .filter(|kind| **kind == LifecycleEventKind::CacheCleaned)
                .count(),
            2,
            "{kinds:?}"
        );
        assert!(kinds.contains(&LifecycleEventKind::NestedCleanupVerified));
        assert_eq!(kinds.last(), Some(&LifecycleEventKind::SandboxStopped));
        assert_eq!(stopped.redis.expect("redis").status, "deleted");
        assert_eq!(stopped.memcached.expect("memcached").status, "deleted");
        let saved = repository.load(&id).expect("load").expect("record");
        assert_eq!(saved.redis.expect("redis").status, "deleted");
        assert_eq!(saved.memcached.expect("memcached").status, "deleted");
    }

    #[test]
    fn down_emits_sandbox_error_when_cache_delete_fails() {
        let calls = CallLog::new();
        let id = SandboxId::new("sbx-1").expect("id");
        let original = SandboxRecord::new(id.clone(), SandboxState::Running)
            .with_container("ctr-1", ministack_container_name(&id))
            .with_network("net-1", sandbox_network_name(&id))
            .with_endpoint(
                ministack_endpoint_url(MINISTACK_CONTAINER_PORT),
                MINISTACK_CONTAINER_PORT,
            )
            .with_redis(Some(cache_record(
                "redis",
                CacheEngine::Redis,
                "ether-sbx-1-redis",
                16379,
                "available",
            )));
        let mut repository =
            RecordingRepository::new(calls.clone()).with_records(vec![original.clone()]);
        let runtime =
            RecordingRuntime::new(calls.clone()).with_inspect(Some(running_ministack(&id)));
        let cloud = RecordingCloudProvisioner::new(calls.clone())
            .with_cache_delete_error("cache delete failed");
        let mut events = RecordingEventSink::new(calls.clone());
        let clock = FixedClock::new(1_700_000_000_000);

        let result = block_on(
            DownUseCase::new(Some(&runtime), &mut repository, &mut events, &clock)
                .with_cloud(&cloud)
                .execute(&id),
        );
        assert!(result.is_err());
        let recorded_events = events.events();
        let last = recorded_events.last().expect("last event");
        assert_eq!(last.kind, LifecycleEventKind::SandboxError);
        assert!(last
            .detail
            .as_deref()
            .is_some_and(|detail| !detail.is_empty()));
        assert!(!recorded_events
            .iter()
            .any(|event| event.kind == LifecycleEventKind::SandboxStopped));
        let recorded_calls = calls.snapshot();
        assert!(
            recorded_calls.contains(&"cloud.delete_cache_instance:ether-sbx-1-redis".to_string())
        );
        assert!(recorded_calls.contains(
            &"runtime.stop_and_remove_container:ether-sandbox-sbx-1-ministack".to_string()
        ));
        assert!(recorded_calls
            .iter()
            .any(|call| call == "runtime.remove_network:ether-net-sbx-1"));
        assert!(!recorded_calls.iter().any(|call| call == "repo.save"));
        let persisted = repository.load(&id).expect("load").expect("record");
        assert_eq!(persisted, original);
    }

    fn all_resources_record() -> crate::domain::ResourcesRecord {
        use crate::domain::{
            EventBusRecord, EventRuleRecord, EventTargetRecord, QueueRecord, ResourcesRecord,
            SecretRecord, SubscriptionRecord, TopicRecord,
        };
        ResourcesRecord {
            secrets: vec![
                SecretRecord {
                    name: "app/custom".to_string(),
                    arn: "arn:aws:secretsmanager:us-east-1:0:secret:app/custom".to_string(),
                    description: None,
                    local_dummy_credentials: false,
                    status: "available".to_string(),
                },
                SecretRecord {
                    name: "app/env".to_string(),
                    arn: "arn:aws:secretsmanager:us-east-1:0:secret:app/env".to_string(),
                    description: None,
                    local_dummy_credentials: false,
                    status: "available".to_string(),
                },
            ],
            queues: vec![
                QueueRecord {
                    name: "z-dlq".to_string(),
                    queue_url: "http://localhost:4566/000000000000/z-dlq".to_string(),
                    queue_arn: "arn:aws:sqs:us-east-1:0:z-dlq".to_string(),
                    fifo: false,
                    status: "available".to_string(),
                },
                QueueRecord {
                    name: "a-queue".to_string(),
                    queue_url: "http://localhost:4566/000000000000/a-queue".to_string(),
                    queue_arn: "arn:aws:sqs:us-east-1:0:a-queue".to_string(),
                    fifo: false,
                    status: "available".to_string(),
                },
            ],
            topics: vec![TopicRecord {
                name: "topic".to_string(),
                topic_arn: "arn:aws:sns:us-east-1:0:topic".to_string(),
                status: "available".to_string(),
            }],
            subscriptions: vec![SubscriptionRecord {
                topic: "topic".to_string(),
                queue: "a-queue".to_string(),
                subscription_arn: "arn:aws:sns:us-east-1:0:topic:a-queue".to_string(),
                raw_message_delivery: true,
                status: "available".to_string(),
            }],
            event_buses: vec![EventBusRecord {
                name: "bus".to_string(),
                status: "available".to_string(),
            }],
            event_rules: vec![EventRuleRecord {
                bus: "bus".to_string(),
                name: "rule".to_string(),
                state: "ENABLED".to_string(),
                status: "available".to_string(),
            }],
            event_targets: vec![
                EventTargetRecord {
                    bus: "bus".to_string(),
                    rule: "rule".to_string(),
                    id: "a-target".to_string(),
                    target_arn: "arn:aws:sqs:us-east-1:0:a-queue".to_string(),
                    status: "available".to_string(),
                },
                EventTargetRecord {
                    bus: "bus".to_string(),
                    rule: "rule".to_string(),
                    id: "b-target".to_string(),
                    target_arn: "arn:aws:sqs:us-east-1:0:a-queue".to_string(),
                    status: "available".to_string(),
                },
            ],
        }
    }

    fn record_with_resources(
        id: &SandboxId,
        resources: crate::domain::ResourcesRecord,
    ) -> SandboxRecord {
        SandboxRecord::new(id.clone(), SandboxState::Running)
            .with_container("ctr-1", ministack_container_name(id))
            .with_network("net-1", sandbox_network_name(id))
            .with_endpoint(
                ministack_endpoint_url(MINISTACK_CONTAINER_PORT),
                MINISTACK_CONTAINER_PORT,
            )
            .with_resources(resources)
    }

    #[test]
    fn down_cleans_messaging_resources_in_reverse_dependency_order() {
        let calls = CallLog::new();
        let id = SandboxId::new("sbx-1").expect("id");
        let record = record_with_resources(&id, all_resources_record());
        let mut repository = RecordingRepository::new(calls.clone()).with_records(vec![record]);
        let runtime = RecordingRuntime::new(calls.clone());
        let cloud = RecordingCloudProvisioner::new(calls.clone());
        let mut events = RecordingEventSink::new(calls.clone());
        let clock = FixedClock::new(1_700_000_000_000);

        let stopped = block_on(
            DownUseCase::new(Some(&runtime), &mut repository, &mut events, &clock)
                .with_cloud(&cloud)
                .execute(&id),
        )
        .expect("down succeeds");
        let recorded_calls = calls.snapshot();
        let position = |needle: &str| {
            recorded_calls
                .iter()
                .position(|call| call == needle)
                .unwrap_or_else(|| panic!("missing call {needle} in {recorded_calls:?}"))
        };
        let cloud_tail = position("cloud.delete_secret:app/custom");
        let stop_ministack =
            position("runtime.stop_and_remove_container:ether-sandbox-sbx-1-ministack");
        let remove_network = position("runtime.remove_network:ether-net-sbx-1");
        let save = position("repo.save");
        assert!(
            cloud_tail < stop_ministack && stop_ministack < remove_network && remove_network < save,
            "{recorded_calls:?}"
        );
        // Deterministic reverse dependency order.
        assert!(
            position("cloud.delete_event_target:bus/rule/b-target")
                < position("cloud.delete_event_target:bus/rule/a-target")
        );
        assert!(
            position("cloud.delete_event_target:bus/rule/a-target")
                < position("cloud.delete_event_rule:bus/rule")
        );
        assert!(
            position("cloud.delete_event_rule:bus/rule") < position("cloud.delete_event_bus:bus")
        );
        assert!(
            position("cloud.delete_event_bus:bus")
                < position("cloud.delete_subscription:arn:aws:sns:us-east-1:0:topic:a-queue")
        );
        assert!(
            position("cloud.delete_subscription:arn:aws:sns:us-east-1:0:topic:a-queue")
                < position("cloud.delete_queue:http://localhost:4566/000000000000/a-queue")
        );
        assert!(
            position("cloud.delete_queue:http://localhost:4566/000000000000/a-queue")
                < position("cloud.delete_queue:http://localhost:4566/000000000000/z-dlq")
        );
        assert!(
            position("cloud.delete_queue:http://localhost:4566/000000000000/z-dlq")
                < position("cloud.delete_secret:app/env")
        );
        assert!(
            position("cloud.delete_secret:app/env") < position("cloud.delete_secret:app/custom")
        );
        assert_eq!(stopped.state, SandboxState::Stopped);
        assert!(stopped
            .resources
            .secrets
            .iter()
            .all(|r| r.status == "deleted"));
        assert!(stopped
            .resources
            .queues
            .iter()
            .all(|r| r.status == "deleted"));
        assert!(stopped
            .resources
            .event_targets
            .iter()
            .all(|r| r.status == "deleted"));
        let saved = repository.load(&id).expect("load").expect("record");
        assert!(saved
            .resources
            .event_buses
            .iter()
            .all(|r| r.status == "deleted"));
        let recorded_events = events.events();
        assert_eq!(recorded_events.len(), 3);
        assert_eq!(
            recorded_events[0].kind,
            LifecycleEventKind::ResourcesCleaned
        );
        assert_eq!(
            recorded_events[0].detail.as_deref(),
            Some(stopped.resources.event_detail_json().as_str())
        );
        assert_eq!(
            recorded_events[1].kind,
            LifecycleEventKind::NestedCleanupVerified
        );
        assert_eq!(recorded_events[2].kind, LifecycleEventKind::SandboxStopped);

        let plain_calls = CallLog::new();
        let plain_id = SandboxId::new("sbx-2").expect("id");
        let mut plain_repository = RecordingRepository::new(plain_calls.clone());
        let plain_runtime = RecordingRuntime::new(plain_calls.clone());
        let plain_cloud = RecordingCloudProvisioner::new(plain_calls.clone());
        let mut plain_events = RecordingEventSink::new(plain_calls.clone());
        block_on(
            DownUseCase::new(
                Some(&plain_runtime),
                &mut plain_repository,
                &mut plain_events,
                &clock,
            )
            .with_cloud(&plain_cloud)
            .execute(&plain_id),
        )
        .expect("plain down succeeds");
        assert_eq!(
            plain_calls.snapshot(),
            vec![
                "runtime.stop_and_remove_container:ether-sandbox-sbx-2-ministack".to_string(),
                "runtime.remove_network:ether-net-sbx-2".to_string(),
                "repo.save".to_string(),
                "events.emit:SANDBOX_STOPPED".to_string(),
            ]
        );
    }

    #[test]
    fn down_is_idempotent_for_externally_deleted_resources_and_fails_retryably_on_delete_error() {
        let calls = CallLog::new();
        let id = SandboxId::new("sbx-1").expect("id");
        let record = record_with_resources(&id, all_resources_record());
        let mut repository =
            RecordingRepository::new(calls.clone()).with_records(vec![record.clone()]);
        let runtime = RecordingRuntime::new(calls.clone());
        let cloud = RecordingCloudProvisioner::new(calls.clone()).with_resource_delete_not_found();
        let mut events = RecordingEventSink::new(calls.clone());
        let clock = FixedClock::new(1_700_000_000_000);

        let stopped = block_on(
            DownUseCase::new(Some(&runtime), &mut repository, &mut events, &clock)
                .with_cloud(&cloud)
                .execute(&id),
        )
        .expect("down succeeds for externally deleted resources");
        assert_eq!(stopped.state, SandboxState::Stopped);
        assert!(stopped
            .resources
            .secrets
            .iter()
            .all(|r| r.status == "deleted"));
        assert!(stopped
            .resources
            .queues
            .iter()
            .all(|r| r.status == "deleted"));
        let recorded_events = events.events();
        assert_eq!(
            recorded_events
                .iter()
                .filter(|event| event.kind == LifecycleEventKind::ResourcesCleaned)
                .count(),
            1
        );
        assert_eq!(
            recorded_events.last().expect("last").kind,
            LifecycleEventKind::SandboxStopped
        );
        assert!(calls
            .snapshot()
            .iter()
            .any(|call| call == "runtime.stop_and_remove_container:ether-sandbox-sbx-1-ministack"));

        let second_calls = CallLog::new();
        let mut second_repository =
            RecordingRepository::new(second_calls.clone()).with_records(vec![stopped]);
        let second_runtime = RecordingRuntime::new(second_calls.clone());
        let second_cloud = RecordingCloudProvisioner::new(second_calls.clone());
        let mut second_events = RecordingEventSink::new(second_calls.clone());
        block_on(
            DownUseCase::new(
                Some(&second_runtime),
                &mut second_repository,
                &mut second_events,
                &clock,
            )
            .with_cloud(&second_cloud)
            .execute(&id),
        )
        .expect("second down succeeds");
        assert!(!second_calls
            .snapshot()
            .iter()
            .any(|call| call.starts_with("cloud.delete_")));
        assert!(!second_events
            .events()
            .iter()
            .any(|event| event.kind == LifecycleEventKind::ResourcesCleaned));
        assert!(second_events
            .events()
            .iter()
            .any(|event| event.kind == LifecycleEventKind::SandboxStopped));

        let error_calls = CallLog::new();
        let mut error_repository =
            RecordingRepository::new(error_calls.clone()).with_records(vec![record.clone()]);
        let error_runtime =
            RecordingRuntime::new(error_calls.clone()).with_inspect(Some(running_ministack(&id)));
        let error_cloud = RecordingCloudProvisioner::new(error_calls.clone())
            .with_resource_delete_error("event_target:bus/rule/b-target", "delete failed");
        let mut error_events = RecordingEventSink::new(error_calls.clone());
        let result = block_on(
            DownUseCase::new(
                Some(&error_runtime),
                &mut error_repository,
                &mut error_events,
                &clock,
            )
            .with_cloud(&error_cloud)
            .execute(&id),
        );
        assert!(result.is_err());
        let error_events_list = error_events.events();
        let last = error_events_list.last().expect("error event");
        assert_eq!(last.kind, LifecycleEventKind::SandboxError);
        assert!(last
            .detail
            .as_deref()
            .is_some_and(|detail| !detail.is_empty()));
        assert!(!error_events_list
            .iter()
            .any(|event| event.kind == LifecycleEventKind::ResourcesCleaned
                || event.kind == LifecycleEventKind::SandboxStopped));
        let recorded_calls = error_calls.snapshot();
        assert!(recorded_calls.contains(&"cloud.delete_event_target:bus/rule/b-target".to_string()));
        assert!(recorded_calls.contains(
            &"runtime.stop_and_remove_container:ether-sandbox-sbx-1-ministack".to_string()
        ));
        assert!(recorded_calls
            .iter()
            .any(|call| call == "runtime.remove_network:ether-net-sbx-1"));
        assert!(!recorded_calls.iter().any(|call| call == "repo.save"));
        let persisted = error_repository.load(&id).expect("load").expect("record");
        assert_eq!(persisted, record);
        assert!(persisted
            .resources
            .event_targets
            .iter()
            .all(|target| target.status == "available"));
    }

    fn ecs_record(status: &str) -> crate::domain::EcsRecord {
        use crate::domain::{
            EcsClusterRecord, EcsContainerRecord, EcsPortRecord, EcsRecord, EcsServiceRecord,
            EcsTaskDefinitionRecord, EcsTaskRecord,
        };
        EcsRecord {
            cluster: Some(EcsClusterRecord {
                name: "cluster".to_string(),
                arn: "cluster-arn".to_string(),
                status: status.to_string(),
            }),
            task_definitions: vec![
                EcsTaskDefinitionRecord {
                    family: "alpha".to_string(),
                    revision: 1,
                    arn: "td-alpha".to_string(),
                    status: status.to_string(),
                },
                EcsTaskDefinitionRecord {
                    family: "web".to_string(),
                    revision: 1,
                    arn: "td-web".to_string(),
                    status: status.to_string(),
                },
            ],
            services: vec![
                EcsServiceRecord {
                    family: "alpha".to_string(),
                    name: "alpha".to_string(),
                    arn: "svc-alpha".to_string(),
                    task_definition: "td-alpha".to_string(),
                    desired_count: 1,
                    running_count: 1,
                    pending_count: 0,
                    status: status.to_string(),
                },
                EcsServiceRecord {
                    family: "web".to_string(),
                    name: "web".to_string(),
                    arn: "svc-web".to_string(),
                    task_definition: "td-web".to_string(),
                    desired_count: 1,
                    running_count: 1,
                    pending_count: 0,
                    status: status.to_string(),
                },
            ],
            tasks: vec![
                EcsTaskRecord {
                    family: "alpha".to_string(),
                    arn: "arn:aws:ecs:us-east-1:0:task/cluster/alpha-0".to_string(),
                    task_definition: "td-alpha".to_string(),
                    service_arn: Some("svc-alpha".to_string()),
                    last_status: "RUNNING".to_string(),
                    desired_status: "RUNNING".to_string(),
                    status: status.to_string(),
                    containers: vec![EcsContainerRecord {
                        name: "worker".to_string(),
                        image: "redis:7-alpine".to_string(),
                        arn: None,
                        runtime_id: None,
                        last_status: "RUNNING".to_string(),
                        health_status: Some("UNKNOWN".to_string()),
                        exit_code: None,
                        private_ip: None,
                        ports: vec![EcsPortRecord {
                            container_port: 18081,
                            host_port: Some(18081),
                            url: Some("http://127.0.0.1:18081".to_string()),
                        }],
                    }],
                },
                EcsTaskRecord {
                    family: "web".to_string(),
                    arn: "arn:aws:ecs:us-east-1:0:task/cluster/web-0".to_string(),
                    task_definition: "td-web".to_string(),
                    service_arn: Some("svc-web".to_string()),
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
                },
            ],
        }
    }

    fn ecs_runtime_fixtures() -> Vec<ContainerStatus> {
        let mut labels = std::collections::BTreeMap::new();
        labels.insert("ministack".to_string(), "ecs".to_string());
        labels.insert("ministack.instance".to_string(), "sbx-1:4566".to_string());
        let mut task_labels = std::collections::BTreeMap::new();
        task_labels.insert(
            "com.amazonaws.ecs.task-arn".to_string(),
            "arn:aws:ecs:us-east-1:0:task/cluster/web-0".to_string(),
        );
        let mut other_labels = std::collections::BTreeMap::new();
        other_labels.insert("ministack".to_string(), "ecs".to_string());
        other_labels.insert("ministack.instance".to_string(), "sbx-2:4566".to_string());
        vec![
            ContainerStatus::new("c1", "ministack-ecs-alpha-0-worker", true, "running", None),
            ContainerStatus::new("c2", "ministack-ecs-web-0-web", true, "running", None)
                .with_labels(task_labels),
            ContainerStatus::new("c3", "created-leftover", false, "created", None)
                .with_labels(labels),
            ContainerStatus::new("c4", "other-sandbox", false, "created", None)
                .with_labels(other_labels),
        ]
    }

    fn record_with_ecs(id: &SandboxId) -> SandboxRecord {
        SandboxRecord::new(id.clone(), SandboxState::Running)
            .with_container("ctr-1", ministack_container_name(id))
            .with_network("net-1", sandbox_network_name(id))
            .with_endpoint(
                ministack_endpoint_url(MINISTACK_CONTAINER_PORT),
                MINISTACK_CONTAINER_PORT,
            )
            .with_ecs(ecs_record("available"))
    }

    #[test]
    fn down_cleans_ecs_before_other_cloud_resources_and_emits_ecs_cleaned() {
        let calls = CallLog::new();
        let id = SandboxId::new("sbx-1").expect("id");
        let record = record_with_ecs(&id)
            .with_database(Some(database_record("ether-sbx-1-postgres", "available")))
            .with_redis(Some(cache_record(
                "redis",
                CacheEngine::Redis,
                "ether-sbx-1-redis",
                16379,
                "available",
            )))
            .with_resources(all_resources_record());
        let mut repository = RecordingRepository::new(calls.clone()).with_records(vec![record]);
        let runtime =
            RecordingRuntime::new(calls.clone()).with_list_containers(ecs_runtime_fixtures());
        let cloud = RecordingCloudProvisioner::new(calls.clone());
        let mut events = RecordingEventSink::new(calls.clone());
        let clock = FixedClock::new(1_700_000_000_000);
        let stopped = block_on(
            DownUseCase::new(Some(&runtime), &mut repository, &mut events, &clock)
                .with_cloud(&cloud)
                .execute(&id),
        )
        .expect("down succeeds");
        let logged = calls.snapshot();
        let position = |needle: &str| {
            logged
                .iter()
                .position(|call| call == needle)
                .unwrap_or_else(|| panic!("missing call {needle} in {logged:?}"))
        };
        assert_eq!(
            position("cloud.delete_ecs_service:cluster:web"),
            position("cloud.delete_ecs_service:cluster:alpha") - 1
        );
        assert!(
            position("cloud.delete_ecs_service:cluster:alpha")
                < position(
                    "cloud.stop_ecs_task:cluster:arn:aws:ecs:us-east-1:0:task/cluster/web-0"
                )
        );
        assert!(
            position("cloud.stop_ecs_task:cluster:arn:aws:ecs:us-east-1:0:task/cluster/web-0")
                < position(
                    "cloud.stop_ecs_task:cluster:arn:aws:ecs:us-east-1:0:task/cluster/alpha-0"
                )
        );
        assert!(
            position("cloud.stop_ecs_task:cluster:arn:aws:ecs:us-east-1:0:task/cluster/alpha-0")
                < position("cloud.deregister_ecs_task_definition:td-web")
        );
        assert!(
            position("cloud.deregister_ecs_task_definition:td-web")
                < position("cloud.deregister_ecs_task_definition:td-alpha")
        );
        assert!(
            position("cloud.deregister_ecs_task_definition:td-alpha")
                < position("cloud.delete_ecs_cluster:cluster")
        );
        assert!(
            position("cloud.delete_ecs_cluster:cluster")
                < position("cloud.delete_db_instance:ether-sbx-1-postgres")
        );
        assert!(
            position("cloud.delete_db_instance:ether-sbx-1-postgres")
                < position("cloud.delete_cache_instance:ether-sbx-1-redis")
        );
        assert!(
            position("cloud.delete_cache_instance:ether-sbx-1-redis")
                < position("cloud.delete_secret:app/env")
        );
        assert!(
            position("cloud.delete_secret:app/env")
                < position("runtime.stop_and_remove_container:ether-sandbox-sbx-1-ministack")
        );
        assert!(
            position("runtime.stop_and_remove_container:ether-sandbox-sbx-1-ministack")
                < position("runtime.remove_network:ether-net-sbx-1")
        );
        assert!(logged.contains(
            &"runtime.stop_and_remove_container:ministack-ecs-alpha-0-worker".to_string()
        ));
        assert!(logged
            .contains(&"runtime.stop_and_remove_container:ministack-ecs-web-0-web".to_string()));
        assert!(logged.contains(&"runtime.stop_and_remove_container:created-leftover".to_string()));
        assert!(!logged.contains(&"runtime.stop_and_remove_container:other-sandbox".to_string()));
        assert_eq!(stopped.state, SandboxState::Stopped);
        assert_eq!(
            stopped.ecs.cluster.as_ref().map(|c| c.status.as_str()),
            Some("deleted")
        );
        assert!(stopped
            .ecs
            .task_definitions
            .iter()
            .all(|item| item.status == "deleted"));
        assert!(stopped
            .ecs
            .services
            .iter()
            .all(|item| item.status == "deleted"));
        assert!(stopped
            .ecs
            .tasks
            .iter()
            .all(|item| item.status == "deleted"));
        let recorded_events = events.events();
        let kinds: Vec<LifecycleEventKind> =
            recorded_events.iter().map(|event| event.kind).collect();
        let ecs_cleaned = kinds
            .iter()
            .position(|kind| *kind == LifecycleEventKind::EcsCleaned)
            .expect("ecs cleaned");
        let resources_cleaned = kinds
            .iter()
            .position(|kind| *kind == LifecycleEventKind::ResourcesCleaned)
            .expect("resources cleaned");
        let stopped_position = kinds
            .iter()
            .position(|kind| *kind == LifecycleEventKind::SandboxStopped)
            .expect("stopped");
        assert!(
            ecs_cleaned < resources_cleaned && resources_cleaned < stopped_position,
            "{kinds:?}"
        );
        assert_eq!(
            recorded_events[ecs_cleaned].detail.as_deref(),
            Some(stopped.ecs.event_detail_json().as_str())
        );
        let saved = repository.load(&id).expect("load").expect("record");
        assert_eq!(
            saved.ecs.cluster.as_ref().map(|c| c.status.as_str()),
            Some("deleted")
        );
    }

    #[test]
    fn down_ecs_cleanup_is_idempotent_and_fails_retryably() {
        let calls = CallLog::new();
        let id = SandboxId::new("sbx-1").expect("id");
        let record = record_with_ecs(&id);
        let mut repository = RecordingRepository::new(calls.clone()).with_records(vec![record]);
        let runtime =
            RecordingRuntime::new(calls.clone()).with_list_containers(ecs_runtime_fixtures());
        let cloud = RecordingCloudProvisioner::new(calls.clone()).with_ecs_delete_not_found();
        let mut events = RecordingEventSink::new(calls.clone());
        let clock = FixedClock::new(1_700_000_000_000);
        let stopped = block_on(
            DownUseCase::new(Some(&runtime), &mut repository, &mut events, &clock)
                .with_cloud(&cloud)
                .execute(&id),
        )
        .expect("down succeeds with not found");
        assert_eq!(
            stopped.ecs.cluster.as_ref().map(|c| c.status.as_str()),
            Some("deleted")
        );
        assert!(stopped
            .ecs
            .tasks
            .iter()
            .all(|task| task.status == "deleted"));
        let event_kinds: Vec<LifecycleEventKind> =
            events.events().iter().map(|event| event.kind).collect();
        assert_eq!(
            event_kinds
                .iter()
                .filter(|kind| **kind == LifecycleEventKind::EcsCleaned)
                .count(),
            1
        );
        assert_eq!(
            event_kinds.last(),
            Some(&LifecycleEventKind::SandboxStopped)
        );
        assert!(calls.snapshot().contains(
            &"runtime.stop_and_remove_container:ministack-ecs-alpha-0-worker".to_string()
        ));

        let second_calls = CallLog::new();
        let mut second_repository =
            RecordingRepository::new(second_calls.clone()).with_records(vec![stopped]);
        let second_runtime =
            RecordingRuntime::new(second_calls.clone()).with_list_containers(vec![
                ContainerStatus::new(
                    "orphan",
                    "ministack-ecs-alpha-0-worker",
                    true,
                    "running",
                    None,
                ),
            ]);
        let second_cloud = RecordingCloudProvisioner::new(second_calls.clone());
        let mut second_events = RecordingEventSink::new(second_calls.clone());
        block_on(
            DownUseCase::new(
                Some(&second_runtime),
                &mut second_repository,
                &mut second_events,
                &clock,
            )
            .with_cloud(&second_cloud)
            .execute(&id),
        )
        .expect("second down succeeds");
        assert!(!second_calls
            .snapshot()
            .iter()
            .any(|call| call.starts_with("cloud.delete_ecs")
                || call.starts_with("cloud.stop_ecs")
                || call.starts_with("cloud.deregister_ecs")));
        assert!(second_calls.snapshot().contains(
            &"runtime.stop_and_remove_container:ministack-ecs-alpha-0-worker".to_string()
        ));
        assert!(!second_events
            .events()
            .iter()
            .any(|event| event.kind == LifecycleEventKind::EcsCleaned));

        let error_calls = CallLog::new();
        let original = record_with_ecs(&id);
        let mut error_repository =
            RecordingRepository::new(error_calls.clone()).with_records(vec![original.clone()]);
        let error_runtime = RecordingRuntime::new(error_calls.clone())
            .with_list_containers(ecs_runtime_fixtures())
            .with_inspect(Some(running_ministack(&id)));
        let error_cloud = RecordingCloudProvisioner::new(error_calls.clone())
            .with_ecs_delete_error("service:cluster:web", "delete failed");
        let mut error_events = RecordingEventSink::new(error_calls.clone());
        let result = block_on(
            DownUseCase::new(
                Some(&error_runtime),
                &mut error_repository,
                &mut error_events,
                &clock,
            )
            .with_cloud(&error_cloud)
            .execute(&id),
        );
        assert!(result.is_err());
        let error_event_list = error_events.events();
        let last = error_event_list.last().expect("error event");
        assert_eq!(last.kind, LifecycleEventKind::SandboxError);
        assert!(last
            .detail
            .as_deref()
            .is_some_and(|detail| !detail.is_empty()));
        assert!(!error_event_list
            .iter()
            .any(|event| event.kind == LifecycleEventKind::EcsCleaned
                || event.kind == LifecycleEventKind::SandboxStopped));
        let recorded = error_calls.snapshot();
        assert!(recorded.contains(&"cloud.delete_ecs_service:cluster:web".to_string()));
        assert!(recorded.contains(
            &"runtime.stop_and_remove_container:ether-sandbox-sbx-1-ministack".to_string()
        ));
        assert!(recorded
            .iter()
            .any(|call| call == "runtime.remove_network:ether-net-sbx-1"));
        assert_eq!(
            error_repository.load(&id).expect("load").expect("record"),
            original
        );

        let sweep_calls = CallLog::new();
        let sweep_original = record_with_ecs(&id);
        let mut sweep_repository = RecordingRepository::new(sweep_calls.clone())
            .with_records(vec![sweep_original.clone()]);
        let sweep_runtime = RecordingRuntime::new(sweep_calls.clone())
            .with_list_containers(ecs_runtime_fixtures())
            .with_list_error_on_call(0);
        let sweep_cloud = RecordingCloudProvisioner::new(sweep_calls.clone());
        let mut sweep_events = RecordingEventSink::new(sweep_calls.clone());
        let result = block_on(
            DownUseCase::new(
                Some(&sweep_runtime),
                &mut sweep_repository,
                &mut sweep_events,
                &clock,
            )
            .with_cloud(&sweep_cloud)
            .execute(&id),
        );
        assert!(result.is_err());
        let sweep_event_list = sweep_events.events();
        assert_eq!(
            sweep_event_list.last().expect("error").kind,
            LifecycleEventKind::SandboxError
        );
        assert!(!sweep_event_list
            .iter()
            .any(|event| event.kind == LifecycleEventKind::EcsCleaned
                || event.kind == LifecycleEventKind::SandboxStopped));
        assert!(sweep_calls
            .snapshot()
            .iter()
            .any(|call| call == "runtime.remove_network:ether-net-sbx-1"));
        assert_eq!(
            sweep_repository.load(&id).expect("load").expect("record"),
            sweep_original
        );
    }

    #[test]
    fn down_cleans_api_gateway_lambda_opensearch_in_reverse_order_and_marks_deleted() {
        use std::collections::BTreeMap;

        use crate::application::test_support::RecordingCloudProvisioner;
        use crate::domain::{
            ApiGatewayRecord, ContainerStatus, LambdaFunctionRecord, LambdaRecord,
            OpensearchDomainRecord,
        };
        let calls = CallLog::new();
        let id = SandboxId::new("sbx-1").expect("id");
        let labels = BTreeMap::from([
            ("ministack".to_string(), "lambda".to_string()),
            ("ministack.instance".to_string(), "sbx-1:4566".to_string()),
        ]);
        let runtime = RecordingRuntime::new(calls.clone()).with_list_containers(vec![
            ContainerStatus::new(
                "os-container",
                "ministack-opensearch-ether-sbx-1-search",
                true,
                "running",
                None,
            ),
            ContainerStatus::new(
                "lambda-container",
                "ministack-lambda-echo",
                true,
                "running",
                None,
            )
            .with_labels(labels),
        ]);
        let mut record = SandboxRecord::new(id.clone(), SandboxState::Running);
        record.opensearch = Some(OpensearchDomainRecord {
            domain_name: "ether-sbx-1-search".to_string(),
            engine_version: "OpenSearch_2.15".to_string(),
            instance_type: "t3.small.search".to_string(),
            instance_count: 1,
            endpoint_url: "http://127.0.0.1:14571".to_string(),
            dashboards_url: None,
            endpoint: Some("127.0.0.1:9200".to_string()),
            dashboard_endpoint: None,
            arn: Some("arn:aws:es:us-east-1:000000000000:domain/ether-sbx-1-search".to_string()),
            status: "available".to_string(),
            nested_container_name: None,
        });
        record.api_gateway = Some(ApiGatewayRecord {
            api_id: "0a1b2c3d".to_string(),
            name: "ether-sbx-1-api".to_string(),
            stage_name: "dev".to_string(),
            base_url: "http://localhost:4566/_aws/execute-api/0a1b2c3d/dev".to_string(),
            api_endpoint: Some("http://localhost:4566".to_string()),
            routes: Vec::new(),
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
        let mut repository = RecordingRepository::new(calls.clone()).with_records(vec![record]);
        let mut events = RecordingEventSink::new(calls.clone());
        let clock = FixedClock::new(1_700_000_000_123);
        let cloud = RecordingCloudProvisioner::new(calls.clone());

        let result = block_on(
            DownUseCase::new(Some(&runtime), &mut repository, &mut events, &clock)
                .with_cloud(&cloud)
                .execute(&id),
        )
        .expect("down succeeds");
        assert_eq!(
            result.opensearch.as_ref().map(|item| item.status.as_str()),
            Some("deleted")
        );
        assert_eq!(
            result.api_gateway.as_ref().map(|item| item.status.as_str()),
            Some("deleted")
        );
        assert_eq!(result.lambda.functions[0].status, "deleted");

        let logged = calls.snapshot();
        let position = |needle: &str| {
            logged
                .iter()
                .position(|call| call == needle)
                .unwrap_or_else(|| panic!("missing call {needle} in {logged:?}"))
        };
        let delete_api = position("cloud.delete_api_gateway_api:0a1b2c3d");
        let delete_lambda = position("cloud.delete_lambda_function:echo");
        let delete_opensearch = position("cloud.delete_opensearch_domain:ether-sbx-1-search");
        let stop_os =
            position("runtime.stop_and_remove_container:ministack-opensearch-ether-sbx-1-search");
        let stop_lambda = position("runtime.stop_and_remove_container:ministack-lambda-echo");
        let stop_ministack =
            position("runtime.stop_and_remove_container:ether-sandbox-sbx-1-ministack");
        let remove_network = position("runtime.remove_network:ether-net-sbx-1");
        assert!(delete_api < delete_lambda, "{logged:?}");
        assert!(delete_lambda < delete_opensearch, "{logged:?}");
        assert!(delete_opensearch < stop_lambda, "{logged:?}");
        assert!(stop_lambda < stop_os, "{logged:?}");
        assert!(stop_os < stop_ministack, "{logged:?}");
        assert!(stop_ministack < remove_network, "{logged:?}");

        let recorded_events = events.events();
        let kinds: Vec<LifecycleEventKind> =
            recorded_events.iter().map(|event| event.kind).collect();
        let index = |kind: LifecycleEventKind| {
            kinds
                .iter()
                .position(|candidate| *candidate == kind)
                .unwrap_or_else(|| panic!("missing event {kind:?} in {kinds:?}"))
        };
        let api_cleaned = index(LifecycleEventKind::ApiGatewayCleaned);
        let lambda_cleaned = index(LifecycleEventKind::LambdaCleaned);
        let opensearch_cleaned = index(LifecycleEventKind::OpensearchCleaned);
        let nested_verified = index(LifecycleEventKind::NestedCleanupVerified);
        let stopped = index(LifecycleEventKind::SandboxStopped);
        assert!(api_cleaned < lambda_cleaned, "{kinds:?}");
        assert!(lambda_cleaned < opensearch_cleaned, "{kinds:?}");
        assert!(opensearch_cleaned < nested_verified, "{kinds:?}");
        assert!(nested_verified < stopped, "{kinds:?}");

        let plain_calls = CallLog::new();
        let plain_id = SandboxId::new("plain").expect("id");
        let plain_record = SandboxRecord::new(plain_id.clone(), SandboxState::Running);
        let mut plain_repository =
            RecordingRepository::new(plain_calls.clone()).with_records(vec![plain_record]);
        let mut plain_events = RecordingEventSink::new(plain_calls.clone());
        let plain_runtime = RecordingRuntime::new(plain_calls.clone());
        let plain_cloud = RecordingCloudProvisioner::new(plain_calls.clone());
        block_on(
            DownUseCase::new(
                Some(&plain_runtime),
                &mut plain_repository,
                &mut plain_events,
                &clock,
            )
            .with_cloud(&plain_cloud)
            .execute(&plain_id),
        )
        .expect("plain down");
        let plain_logged = plain_calls.snapshot();
        for prefix in [
            "cloud.delete_api_gateway_api",
            "cloud.delete_lambda_function",
            "cloud.delete_opensearch_domain",
        ] {
            assert!(
                !plain_logged.iter().any(|call| call.starts_with(prefix)),
                "{plain_logged:?}"
            );
        }
        assert!(!plain_events.events().iter().any(|event| matches!(
            event.kind,
            LifecycleEventKind::ApiGatewayCleaned
                | LifecycleEventKind::LambdaCleaned
                | LifecycleEventKind::OpensearchCleaned
        )));
    }

    #[test]
    fn down_cleans_nested_volumes_and_verifies_reaper_after_external_container_kill() {
        use crate::domain::{NetworkStatus, VolumeStatus};
        let calls = CallLog::new();
        let id = SandboxId::new("sbx-1").expect("id");
        let record = SandboxRecord::new(id.clone(), SandboxState::Running)
            .with_container("ctr-1", ministack_container_name(&id))
            .with_network("net-1", sandbox_network_name(&id))
            .with_endpoint(
                ministack_endpoint_url(MINISTACK_CONTAINER_PORT),
                MINISTACK_CONTAINER_PORT,
            )
            .with_nested_runtime(true, Some("/var/run/docker.sock".to_string()))
            .with_database(Some(database_record("ether-sbx-1-postgres", "available")))
            .with_redis(Some(cache_record(
                "redis",
                CacheEngine::Redis,
                "ether-sbx-1-redis",
                16379,
                "available",
            )));
        let mut repository = RecordingRepository::new(calls.clone()).with_records(vec![record]);
        let killed_labels = std::collections::BTreeMap::from([
            ("ministack".to_string(), "rds".to_string()),
            ("ministack.instance".to_string(), "sbx-1:4566".to_string()),
        ]);
        let other_labels = std::collections::BTreeMap::from([
            ("ministack".to_string(), "rds".to_string()),
            ("ministack.instance".to_string(), "sbx-2:4566".to_string()),
        ]);
        let runtime = RecordingRuntime::new(calls.clone())
            .with_list_containers(vec![
                ContainerStatus::new(
                    "killed-rds",
                    "ministack-rds-281afe4a44d7-instance-ether-sbx-1-postgres",
                    false,
                    "exited",
                    Some(137),
                )
                .with_labels(killed_labels.clone()),
                ContainerStatus::new(
                    "killed-cache",
                    "ministack-elasticache-000000000000-us-east-1-ether-sbx-1-redis",
                    false,
                    "dead",
                    Some(137),
                )
                .with_labels(killed_labels),
                ContainerStatus::new(
                    "other-rds",
                    "ministack-rds-111111111111-instance-ether-sbx-2-postgres",
                    false,
                    "exited",
                    Some(137),
                )
                .with_labels(other_labels),
                ContainerStatus::new("user-container", "user-database", true, "running", None),
            ])
            .with_list_networks(vec![
                NetworkStatus::new("net-1", "ether-net-sbx-1"),
                NetworkStatus::new("net-2", "ether-net-sbx-2"),
                NetworkStatus::new("user", "user-network"),
            ])
            .with_list_volumes(vec![
                VolumeStatus::new("ministack-elasticache-ether-sbx-1-redis"),
                VolumeStatus::new("ministack-rds-ether-sbx-1-postgres"),
                VolumeStatus::new("ministack-elasticache-ether-sbx-2-redis"),
                VolumeStatus::new("user-volume"),
            ])
            .with_inspect(Some(running_ministack(&id)));
        let cloud = RecordingCloudProvisioner::new(calls.clone());
        let mut events = RecordingEventSink::new(calls.clone());
        let clock = FixedClock::new(1_700_000_000_000);

        let stopped = block_on(
            DownUseCase::new(Some(&runtime), &mut repository, &mut events, &clock)
                .with_cloud(&cloud)
                .with_db_instance(Some("ether-sbx-1-postgres".to_string()))
                .with_cache_instances(vec!["ether-sbx-1-redis".to_string()])
                .execute(&id),
        )
        .expect("down recovers killed nested resources");
        assert_eq!(stopped.state, SandboxState::Stopped);

        let logged = calls.snapshot();
        assert!(logged.contains(
            &"runtime.stop_and_remove_container:ministack-rds-281afe4a44d7-instance-ether-sbx-1-postgres"
                .to_string()
        ));
        assert!(logged.contains(
            &"runtime.stop_and_remove_container:ministack-elasticache-000000000000-us-east-1-ether-sbx-1-redis"
                .to_string()
        ));
        assert!(logged.contains(
            &"runtime.remove_volume:ministack-elasticache-ether-sbx-1-redis".to_string()
        ));
        assert!(logged
            .contains(&"runtime.remove_volume:ministack-rds-ether-sbx-1-postgres".to_string()));
        for untouched in [
            "runtime.stop_and_remove_container:other-rds",
            "runtime.stop_and_remove_container:user-container",
            "runtime.remove_volume:ministack-elasticache-ether-sbx-2-redis",
            "runtime.remove_volume:user-volume",
            "runtime.remove_network:ether-net-sbx-2",
            "runtime.remove_network:user-network",
        ] {
            assert!(!logged.contains(&untouched.to_string()), "{logged:?}");
        }
        let kinds: Vec<LifecycleEventKind> =
            events.events().iter().map(|event| event.kind).collect();
        let nested = kinds
            .iter()
            .position(|kind| *kind == LifecycleEventKind::NestedCleanupVerified)
            .expect("nested cleanup verified");
        let stopped_event = kinds
            .iter()
            .position(|kind| *kind == LifecycleEventKind::SandboxStopped)
            .expect("stopped");
        assert!(nested < stopped_event, "{kinds:?}");
    }

    #[test]
    fn down_recovers_when_ministack_crashed_and_cloud_deletes_fail() {
        use crate::domain::{NetworkStatus, VolumeStatus};
        let calls = CallLog::new();
        let id = SandboxId::new("sbx-1").expect("id");
        let record = SandboxRecord::new(id.clone(), SandboxState::Running)
            .with_container("ctr-1", ministack_container_name(&id))
            .with_network("net-1", sandbox_network_name(&id))
            .with_endpoint(
                ministack_endpoint_url(MINISTACK_CONTAINER_PORT),
                MINISTACK_CONTAINER_PORT,
            )
            .with_nested_runtime(true, Some("/var/run/docker.sock".to_string()))
            .with_database(Some(database_record("ether-sbx-1-postgres", "available")))
            .with_redis(Some(cache_record(
                "redis",
                CacheEngine::Redis,
                "ether-sbx-1-redis",
                16379,
                "available",
            )));
        let mut repository = RecordingRepository::new(calls.clone()).with_records(vec![record]);
        let labels = std::collections::BTreeMap::from([(
            "ministack.instance".to_string(),
            "sbx-1:4566".to_string(),
        )]);
        let runtime = RecordingRuntime::new(calls.clone())
            .with_list_containers(vec![
                ContainerStatus::new(
                    "nested-rds",
                    "ministack-rds-281afe4a44d7-instance-ether-sbx-1-postgres",
                    false,
                    "exited",
                    Some(137),
                )
                .with_labels(labels.clone()),
                ContainerStatus::new(
                    "nested-cache",
                    "ministack-elasticache-000000000000-us-east-1-ether-sbx-1-redis",
                    false,
                    "exited",
                    Some(137),
                )
                .with_labels(labels),
            ])
            .with_list_networks(vec![NetworkStatus::new("net-1", "ether-net-sbx-1")])
            .with_list_volumes(vec![
                VolumeStatus::new("ministack-rds-ether-sbx-1-postgres"),
                VolumeStatus::new("ministack-elasticache-ether-sbx-1-redis"),
            ])
            .with_inspect(Some(ContainerStatus::new(
                "ctr-1",
                ministack_container_name(&id),
                false,
                "exited",
                Some(137),
            )));
        let cloud = RecordingCloudProvisioner::new(calls.clone())
            .with_rds_delete_error("ministack unreachable")
            .with_cache_delete_error("ministack unreachable");
        let mut events = RecordingEventSink::new(calls.clone());
        let clock = FixedClock::new(1_700_000_000_000);

        let stopped = block_on(
            DownUseCase::new(Some(&runtime), &mut repository, &mut events, &clock)
                .with_cloud(&cloud)
                .with_db_instance(Some("ether-sbx-1-postgres".to_string()))
                .with_cache_instances(vec!["ether-sbx-1-redis".to_string()])
                .execute(&id),
        )
        .expect("crashed MiniStack down recovers through verified runtime sweep");
        assert_eq!(stopped.state, SandboxState::Stopped);
        let logged = calls.snapshot();
        assert!(logged
            .contains(&"runtime.remove_volume:ministack-rds-ether-sbx-1-postgres".to_string()));
        assert!(logged.contains(
            &"runtime.remove_volume:ministack-elasticache-ether-sbx-1-redis".to_string()
        ));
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
        assert!(kinds.contains(&LifecycleEventKind::NestedCleanupVerified));
        assert!(!kinds.contains(&LifecycleEventKind::SandboxError));
        assert_eq!(kinds.last(), Some(&LifecycleEventKind::SandboxStopped));
    }
    #[test]
    fn down_redacts_cleanup_errors_with_short_secrets() {
        let calls = CallLog::new();
        let id = SandboxId::new("sbx-1").expect("id");
        let original = SandboxRecord::new(id.clone(), SandboxState::Running)
            .with_container("ctr-1", ministack_container_name(&id))
            .with_network("net-1", sandbox_network_name(&id))
            .with_endpoint(
                ministack_endpoint_url(MINISTACK_CONTAINER_PORT),
                MINISTACK_CONTAINER_PORT,
            )
            .with_database(Some(database_record("ether-sbx-1-postgres", "available")));
        let mut repository =
            RecordingRepository::new(calls.clone()).with_records(vec![original.clone()]);
        let runtime =
            RecordingRuntime::new(calls.clone()).with_inspect(Some(running_ministack(&id)));
        let cloud = RecordingCloudProvisioner::new(calls.clone())
            .with_rds_delete_error("delete failed for abc token");
        let mut events = RecordingEventSink::new(calls.clone());
        let clock = FixedClock::new(1_700_000_000_000);

        let error = block_on(
            DownUseCase::new(Some(&runtime), &mut repository, &mut events, &clock)
                .with_cloud(&cloud)
                .with_secrets(vec!["abc".to_string()])
                .with_db_instance(Some("ether-sbx-1-postgres".to_string()))
                .execute(&id),
        )
        .expect_err("delete failure");
        let message = error.to_string();
        assert!(!message.contains("abc"), "{message}");
        assert!(message.contains("<redacted>"), "{message}");
        let recorded_events = events.events();
        let serialized = format!("{recorded_events:?}");
        assert!(!serialized.contains("abc"), "{serialized}");
        let last = recorded_events.last().expect("error event");
        assert_eq!(last.kind, LifecycleEventKind::SandboxError);
        assert!(last
            .detail
            .as_deref()
            .is_some_and(|detail| detail.contains("<redacted>") && !detail.contains("abc")));
        let persisted = repository.load(&id).expect("load").expect("record");
        assert!(!format!("{persisted:?}").contains("abc"));
    }
}
