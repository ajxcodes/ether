use super::ecs::{cleanup_ecs, sweep_ecs_containers};
use super::lifecycle;
use super::resources::{cleanup_resources, resources_cleanup_complete};
use crate::domain::{
    ministack_container_name, ministack_endpoint_url, sandbox_network_name, EtherError,
    LifecycleEventKind, SandboxId, SandboxRecord, SandboxState, MINISTACK_CONTAINER_PORT,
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

    pub async fn execute(&mut self, id: &SandboxId) -> Result<SandboxRecord, EtherError> {
        let start_ms = self.clock.now_unix_millis();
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

        let has_ecs = existing
            .as_ref()
            .is_some_and(|record| !record.ecs.is_empty());
        let mut ecs_cleaned = false;
        if has_ecs {
            if let Some(record) = existing.as_mut() {
                if record.ecs.cleanup_pending() {
                    if let Some(cloud) = self.cloud {
                        if let Err(error) = cleanup_ecs(cloud, &endpoint, &mut record.ecs, false) {
                            lifecycle::emit_error(self.events, self.clock, id, start_ms, &error)?;
                            return Err(error);
                        }
                        ecs_cleaned = true;
                    }
                }
                if let Some(runtime) = self.runtime {
                    if let Err(error) = sweep_ecs_containers(runtime, id, &record.ecs).await {
                        lifecycle::emit_error(self.events, self.clock, id, start_ms, &error)?;
                        return Err(error);
                    }
                }
            }
        }

        if let (Some(cloud), Some(identifier)) = (self.cloud, db_identifier.as_deref()) {
            if let Err(error) = cloud.delete_db_instance(&endpoint, identifier) {
                lifecycle::emit_error(self.events, self.clock, id, start_ms, &error)?;
                return Err(error);
            }
            if let Some(runtime) = self.runtime {
                let statuses = match runtime.list_containers().await {
                    Ok(statuses) => statuses,
                    Err(error) => {
                        lifecycle::emit_error(self.events, self.clock, id, start_ms, &error)?;
                        return Err(error);
                    }
                };
                let mut nested_error: Option<EtherError> = None;
                for status in statuses {
                    if status.name.contains(identifier) {
                        if let Err(error) = runtime.stop_and_remove_container(&status.name).await {
                            if nested_error.is_none() {
                                nested_error = Some(error);
                            }
                        }
                    }
                }
                if let Some(error) = nested_error {
                    lifecycle::emit_error(self.events, self.clock, id, start_ms, &error)?;
                    return Err(error);
                }
            }
        }

        if let Some(cloud) = self.cloud {
            for identifier in &cache_identifiers {
                if let Err(error) = cloud.delete_cache_instance(&endpoint, identifier) {
                    lifecycle::emit_error(self.events, self.clock, id, start_ms, &error)?;
                    return Err(error);
                }
                if let Some(runtime) = self.runtime {
                    let statuses = match runtime.list_containers().await {
                        Ok(statuses) => statuses,
                        Err(error) => {
                            lifecycle::emit_error(self.events, self.clock, id, start_ms, &error)?;
                            return Err(error);
                        }
                    };
                    let mut nested_error: Option<EtherError> = None;
                    for status in statuses {
                        if status.name.contains(identifier) {
                            if let Err(error) =
                                runtime.stop_and_remove_container(&status.name).await
                            {
                                if nested_error.is_none() {
                                    nested_error = Some(error);
                                }
                            }
                        }
                    }
                    if let Some(error) = nested_error {
                        lifecycle::emit_error(self.events, self.clock, id, start_ms, &error)?;
                        return Err(error);
                    }
                }
            }
        }

        let mut resources_cleaned = false;
        if let (Some(cloud), Some(record)) = (self.cloud, existing.as_mut()) {
            if !resources_cleanup_complete(&record.resources) {
                if let Err(error) =
                    cleanup_resources(cloud, &endpoint, &mut record.resources, false)
                {
                    lifecycle::emit_error(self.events, self.clock, id, start_ms, &error)?;
                    return Err(error);
                }
                resources_cleaned = true;
            }
        }

        if let Some(runtime) = self.runtime {
            if let Err(error) = runtime.stop_and_remove_container(&container_name).await {
                lifecycle::emit_error(self.events, self.clock, id, start_ms, &error)?;
                return Err(error);
            }
            if has_ecs {
                if let Some(record) = existing.as_ref() {
                    if let Err(error) = sweep_ecs_containers(runtime, id, &record.ecs).await {
                        lifecycle::emit_error(self.events, self.clock, id, start_ms, &error)?;
                        return Err(error);
                    }
                }
            }
            if let Err(error) = runtime.remove_network(&network_name).await {
                lifecycle::emit_error(self.events, self.clock, id, start_ms, &error)?;
                return Err(error);
            }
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
        if ecs_cleaned {
            lifecycle::emit(
                self.events,
                &record.id,
                LifecycleEventKind::EcsCleaned,
                now_ms,
                Some(now_ms.saturating_sub(start_ms)),
                Some(record.ecs.event_detail_json()),
            )?;
        }
        if resources_cleaned {
            lifecycle::emit(
                self.events,
                &record.id,
                LifecycleEventKind::ResourcesCleaned,
                now_ms,
                Some(now_ms.saturating_sub(start_ms)),
                Some(record.resources.event_detail_json()),
            )?;
        }
        lifecycle::emit(
            self.events,
            &record.id,
            LifecycleEventKind::SandboxStopped,
            now_ms,
            Some(now_ms.saturating_sub(start_ms)),
            None,
        )?;

        Ok(record)
    }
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

        assert_eq!(
            calls.snapshot(),
            vec![
                "cloud.delete_db_instance:ether-sbx-1-postgres".to_string(),
                "runtime.list_containers".to_string(),
                "runtime.stop_and_remove_container:ether-rds-ether-sbx-1-postgres".to_string(),
                "runtime.stop_and_remove_container:ether-sandbox-sbx-1-ministack".to_string(),
                "runtime.remove_network:ether-net-sbx-1".to_string(),
                "repo.save".to_string(),
                "events.emit:SANDBOX_STOPPED".to_string(),
            ]
        );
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
        let runtime = RecordingRuntime::new(calls.clone());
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
        assert!(!recorded_calls
            .iter()
            .any(|call| call.starts_with("runtime.stop_and_remove_container")));
        assert!(!recorded_calls
            .iter()
            .any(|call| call.starts_with("runtime.remove_network")));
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
        assert_eq!(
            calls.snapshot(),
            vec![
                "cloud.delete_cache_instance:ether-sbx-1-redis".to_string(),
                "runtime.list_containers".to_string(),
                "runtime.stop_and_remove_container:ministack-elasticache-ether-sbx-1-redis"
                    .to_string(),
                "cloud.delete_cache_instance:ether-sbx-1-memcached".to_string(),
                "runtime.list_containers".to_string(),
                "runtime.stop_and_remove_container:ministack-elasticache-ether-sbx-1-memcached"
                    .to_string(),
                "runtime.stop_and_remove_container:ether-sandbox-sbx-1-ministack".to_string(),
                "runtime.remove_network:ether-net-sbx-1".to_string(),
                "repo.save".to_string(),
                "events.emit:SANDBOX_STOPPED".to_string(),
            ]
        );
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
        let runtime = RecordingRuntime::new(calls.clone());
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
        assert!(!recorded_calls
            .iter()
            .any(|call| call.starts_with("runtime.stop_and_remove_container")));
        assert!(!recorded_calls
            .iter()
            .any(|call| call.starts_with("runtime.remove_network")));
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
        let expected_prefix = vec![
            "cloud.delete_event_target:bus/rule/b-target".to_string(),
            "cloud.delete_event_target:bus/rule/a-target".to_string(),
            "cloud.delete_event_rule:bus/rule".to_string(),
            "cloud.delete_event_bus:bus".to_string(),
            "cloud.delete_subscription:arn:aws:sns:us-east-1:0:topic:a-queue".to_string(),
            "cloud.delete_topic:arn:aws:sns:us-east-1:0:topic".to_string(),
            "cloud.delete_queue:http://localhost:4566/000000000000/a-queue".to_string(),
            "cloud.delete_queue:http://localhost:4566/000000000000/z-dlq".to_string(),
            "cloud.delete_secret:app/env".to_string(),
            "cloud.delete_secret:app/custom".to_string(),
            "runtime.stop_and_remove_container:ether-sandbox-sbx-1-ministack".to_string(),
            "runtime.remove_network:ether-net-sbx-1".to_string(),
            "repo.save".to_string(),
            "events.emit:RESOURCES_CLEANED".to_string(),
            "events.emit:SANDBOX_STOPPED".to_string(),
        ];
        assert_eq!(recorded_calls, expected_prefix);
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
        assert_eq!(recorded_events.len(), 2);
        assert_eq!(
            recorded_events[0].kind,
            LifecycleEventKind::ResourcesCleaned
        );
        assert_eq!(
            recorded_events[0].detail.as_deref(),
            Some(stopped.resources.event_detail_json().as_str())
        );
        assert_eq!(recorded_events[1].kind, LifecycleEventKind::SandboxStopped);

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
        let error_runtime = RecordingRuntime::new(error_calls.clone());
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
        assert!(!recorded_calls
            .iter()
            .any(|call| call.starts_with("runtime.stop_and_remove_container")));
        assert!(!recorded_calls
            .iter()
            .any(|call| call.starts_with("runtime.remove_network")));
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
        let error_runtime =
            RecordingRuntime::new(error_calls.clone()).with_list_containers(ecs_runtime_fixtures());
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
        assert!(!recorded
            .iter()
            .any(|call| call.starts_with("runtime.stop_and_remove_container")));
        assert!(!recorded
            .iter()
            .any(|call| call.starts_with("runtime.remove_network")));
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
        assert!(!sweep_calls
            .snapshot()
            .iter()
            .any(|call| call.starts_with("runtime.stop_and_remove_container")));
        assert_eq!(
            sweep_repository.load(&id).expect("load").expect("record"),
            sweep_original
        );
    }
}
