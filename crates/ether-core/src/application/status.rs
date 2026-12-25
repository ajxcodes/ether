use crate::domain::{
    ministack_container_name, ministack_endpoint_url, CacheInstanceRecord, CacheStatusReport,
    DatabaseStatusReport, EtherError, OpensearchDomainRecord, OpensearchStatusReport, PortBinding,
    SandboxId, SandboxRecord, SandboxState, SandboxStatusReport, MINISTACK_CONTAINER_PORT,
};
use crate::ports::{Clock, CloudProvisioner, ContainerRuntime, SandboxStateRepository};

pub struct StatusUseCase<'a> {
    runtime: Option<&'a dyn ContainerRuntime>,
    repository: &'a mut dyn SandboxStateRepository,
    cloud: &'a dyn CloudProvisioner,
    clock: &'a dyn Clock,
}

impl<'a> StatusUseCase<'a> {
    pub fn new(
        runtime: Option<&'a dyn ContainerRuntime>,
        repository: &'a mut dyn SandboxStateRepository,
        cloud: &'a dyn CloudProvisioner,
        clock: &'a dyn Clock,
    ) -> Self {
        Self {
            runtime,
            repository,
            cloud,
            clock,
        }
    }

    pub async fn execute(
        &mut self,
        filter: Option<&SandboxId>,
    ) -> Result<Vec<SandboxStatusReport>, EtherError> {
        let targets: Vec<SandboxId> = match filter {
            Some(id) => vec![id.clone()],
            None => self
                .repository
                .list()?
                .into_iter()
                .map(|record| record.id)
                .collect(),
        };

        let mut reports = Vec::with_capacity(targets.len());
        for id in targets {
            let persisted = self.repository.load(&id)?;
            let record = persisted
                .clone()
                .unwrap_or_else(|| SandboxRecord::new(id.clone(), SandboxState::Stopped));
            let container_name = record
                .container_name
                .clone()
                .unwrap_or_else(|| ministack_container_name(&id));
            let endpoint = record
                .endpoint_url
                .clone()
                .or_else(|| record.port.map(ministack_endpoint_url));

            let mut state = SandboxState::Stopped;
            let mut health = "stopped".to_string();
            let mut container_running = false;
            let mut container_state = "unknown".to_string();
            let mut container_id = None;
            let mut ports = record
                .port
                .map(|port| vec![PortBinding::new(MINISTACK_CONTAINER_PORT, port)])
                .unwrap_or_default();

            if let Some(runtime) = self.runtime {
                match runtime.inspect_container(&container_name).await {
                    Ok(Some(status)) => {
                        container_id = Some(status.id.clone());
                        container_running = status.running;
                        container_state = status.state.clone();
                        if !status.ports.is_empty() {
                            ports = status.ports.clone();
                        }
                        if status.running {
                            let healthy = endpoint
                                .as_deref()
                                .and_then(|url| self.cloud.probe_health(url).ok())
                                .unwrap_or(false);
                            if healthy {
                                state = SandboxState::Running;
                                health = "ok".to_string();
                            } else {
                                state = SandboxState::Degraded;
                                health = "degraded".to_string();
                            }
                        } else {
                            container_state = if status.state.is_empty() {
                                "stopped".to_string()
                            } else {
                                status.state.clone()
                            };
                        }
                    }
                    Ok(None) => {
                        container_id = None;
                        container_state = "missing".to_string();
                        state = SandboxState::Stopped;
                        health = "stopped".to_string();
                    }
                    Err(_) => {
                        container_state = "unknown".to_string();
                        if record.state == SandboxState::Running {
                            state = SandboxState::Degraded;
                            health = "degraded".to_string();
                        }
                    }
                }
            }

            let uptime_seconds = if state == SandboxState::Running {
                record
                    .started_at_unix_secs
                    .map(|started| self.clock.now_unix_secs().saturating_sub(started))
            } else {
                None
            };

            let database = match record.database.as_ref() {
                None => None,
                Some(database) => {
                    let (status, available) = if database.status == "deleted" {
                        ("deleted".to_string(), false)
                    } else {
                        let describe_endpoint = endpoint.clone().unwrap_or_else(|| {
                            ministack_endpoint_url(record.port.unwrap_or(MINISTACK_CONTAINER_PORT))
                        });
                        match self
                            .cloud
                            .describe_db_instance(&describe_endpoint, &database.instance_identifier)
                        {
                            Ok(Some(instance)) => {
                                let status = instance.status;
                                let available = status == "available";
                                (status, available)
                            }
                            Ok(None) => ("missing".to_string(), false),
                            Err(_) => ("unknown".to_string(), false),
                        }
                    };
                    Some(DatabaseStatusReport {
                        engine: database.engine.as_str().to_string(),
                        engine_version: database.engine_version.clone(),
                        instance_class: database.instance_class.clone(),
                        allocated_storage: database.allocated_storage,
                        instance_identifier: database.instance_identifier.clone(),
                        host: database.host.clone(),
                        port: database.port,
                        database: database.database.clone(),
                        user: database.user.clone(),
                        status,
                        available,
                    })
                }
            };

            let redis = reconcile_cache(record.redis.as_ref(), self.cloud, endpoint.as_deref());
            let memcached =
                reconcile_cache(record.memcached.as_ref(), self.cloud, endpoint.as_deref());
            let opensearch =
                reconcile_opensearch(record.opensearch.as_ref(), self.cloud, endpoint.as_deref());
            let report = SandboxStatusReport {
                sandbox_id: id,
                state,
                container_id,
                container_name,
                container_running,
                container_state,
                health,
                uptime_seconds,
                ports,
                endpoint_url: endpoint,
                database,
                redis,
                memcached,
                resources: record.resources.clone(),
                ecs: record.ecs.clone(),
                opensearch,
                api_gateway: record.api_gateway.clone(),
                lambda: record.lambda.clone(),
            };

            if let Some(mut existing) = persisted {
                if report.state == SandboxState::Stopped {
                    let differs = existing.state != SandboxState::Stopped
                        || existing.container_id != report.container_id
                        || existing.started_at_unix_secs.is_some();
                    if differs {
                        existing.mark_stopped(self.clock.now_unix_secs());
                        if let Some(container_id) = report.container_id.clone() {
                            existing.container_id = Some(container_id);
                        }
                        self.repository.save(&existing)?;
                    }
                } else if existing.state != report.state
                    || existing.container_id != report.container_id
                {
                    existing.state = report.state;
                    existing.container_id = report.container_id.clone();
                    existing.updated_at_unix_secs = Some(self.clock.now_unix_secs());
                    self.repository.save(&existing)?;
                }
            }

            reports.push(report);
        }

        Ok(reports)
    }
}

fn reconcile_cache(
    record: Option<&CacheInstanceRecord>,
    cloud: &dyn CloudProvisioner,
    endpoint: Option<&str>,
) -> Option<CacheStatusReport> {
    let record = record?;
    let (status, available) = if record.status == "deleted" {
        ("deleted".to_string(), false)
    } else {
        let describe_endpoint = endpoint
            .map(str::to_string)
            .unwrap_or_else(|| ministack_endpoint_url(MINISTACK_CONTAINER_PORT));
        match cloud.describe_cache_instance(&describe_endpoint, &record.instance_identifier) {
            Ok(Some(instance)) => {
                let status = instance.status;
                let available = status == "available";
                (status, available)
            }
            Ok(None) => ("missing".to_string(), false),
            Err(_) => ("unknown".to_string(), false),
        }
    };
    Some(CacheStatusReport {
        engine: record.engine.as_str().to_string(),
        engine_version: record.engine_version.clone(),
        node_type: record.node_type.clone(),
        instance_identifier: record.instance_identifier.clone(),
        host: record.host.clone(),
        port: record.port,
        endpoints: record
            .endpoints
            .iter()
            .map(|endpoint| endpoint.authority())
            .collect(),
        cluster_mode: record.cluster_mode,
        cluster_endpoints: record
            .cluster_endpoints
            .iter()
            .map(|endpoint| endpoint.authority())
            .collect(),
        num_node_groups: record.num_node_groups,
        replicas_per_node_group: record.replicas_per_node_group,
        num_cache_nodes: record.num_cache_nodes,
        auth_token_enabled: record.auth_token_enabled,
        transit_encryption_enabled: record.transit_encryption_enabled,
        status,
        available,
    })
}

fn reconcile_opensearch(
    record: Option<&OpensearchDomainRecord>,
    cloud: &dyn CloudProvisioner,
    endpoint: Option<&str>,
) -> Option<OpensearchStatusReport> {
    let record = record?;
    let (status, available) = if record.status == "deleted" {
        ("deleted".to_string(), false)
    } else {
        let describe_endpoint = endpoint
            .map(str::to_string)
            .unwrap_or_else(|| ministack_endpoint_url(MINISTACK_CONTAINER_PORT));
        match cloud.describe_opensearch_domain(&describe_endpoint, &record.domain_name) {
            Ok(Some(instance)) => {
                let status = if instance.status.is_empty() {
                    "available".to_string()
                } else {
                    instance.status
                };
                let available = status == "available";
                (status, available)
            }
            Ok(None) => ("missing".to_string(), false),
            Err(_) => ("unknown".to_string(), false),
        }
    };
    Some(OpensearchStatusReport {
        domain_name: record.domain_name.clone(),
        engine_version: record.engine_version.clone(),
        instance_type: record.instance_type.clone(),
        instance_count: record.instance_count,
        endpoint_url: record.endpoint_url.clone(),
        dashboards_url: record.dashboards_url.clone(),
        endpoint: record.endpoint.clone(),
        dashboard_endpoint: record.dashboard_endpoint.clone(),
        arn: record.arn.clone(),
        status,
        available,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::test_support::{
        block_on, CallLog, FixedClock, RecordingCloudProvisioner, RecordingRepository,
        RecordingRuntime,
    };
    use crate::domain::ContainerStatus;

    fn running_record(id: &str, started_secs: u64) -> SandboxRecord {
        let sandbox_id = SandboxId::new(id).expect("valid sandbox id");
        SandboxRecord::new(sandbox_id, SandboxState::Running)
            .with_endpoint(
                ministack_endpoint_url(MINISTACK_CONTAINER_PORT),
                MINISTACK_CONTAINER_PORT,
            )
            .with_timestamps(Some(started_secs), Some(started_secs))
    }

    fn running_status(name: &str) -> ContainerStatus {
        ContainerStatus::new("ctr-123", name, true, "running", Some(0)).with_details(
            Some("2026-12-24T00:00:00Z".to_string()),
            vec![PortBinding::new(
                MINISTACK_CONTAINER_PORT,
                MINISTACK_CONTAINER_PORT,
            )],
        )
    }

    #[test]
    fn status_reports_running_with_health_uptime_and_ports() {
        let calls = CallLog::new();
        let id = SandboxId::new("sbx-1").expect("valid sandbox id");
        let container_name = ministack_container_name(&id);
        let mut repository = RecordingRepository::new(calls.clone())
            .with_records(vec![running_record("sbx-1", 1000)]);
        let runtime = RecordingRuntime::new(calls.clone())
            .with_inspect(Some(running_status(&container_name)));
        let cloud = RecordingCloudProvisioner::new(calls.clone());
        let clock = FixedClock::new(1_120_000);

        let reports = block_on(
            StatusUseCase::new(Some(&runtime), &mut repository, &cloud, &clock).execute(Some(&id)),
        )
        .expect("status succeeds");

        assert_eq!(reports.len(), 1);
        let report = &reports[0];
        assert_eq!(report.state, SandboxState::Running);
        assert_eq!(report.health, "ok");
        assert_eq!(report.uptime_seconds, Some(120));
        assert_eq!(
            report.ports,
            vec![PortBinding::new(
                MINISTACK_CONTAINER_PORT,
                MINISTACK_CONTAINER_PORT
            )]
        );
    }

    #[test]
    fn status_reports_degraded_when_container_running_but_health_fails() {
        let calls = CallLog::new();
        let id = SandboxId::new("sbx-1").expect("valid sandbox id");
        let container_name = ministack_container_name(&id);
        let mut repository = RecordingRepository::new(calls.clone())
            .with_records(vec![running_record("sbx-1", 1000)]);
        let runtime = RecordingRuntime::new(calls.clone())
            .with_inspect(Some(running_status(&container_name)));
        let cloud = RecordingCloudProvisioner::new(calls.clone()).with_healthy(false);
        let clock = FixedClock::new(1_120_000);

        let reports = block_on(
            StatusUseCase::new(Some(&runtime), &mut repository, &cloud, &clock).execute(Some(&id)),
        )
        .expect("status succeeds");
        assert_eq!(reports[0].state, SandboxState::Degraded);
        assert_eq!(reports[0].health, "degraded");
        let saved = repository.load(&id).expect("load").expect("record");
        assert_eq!(saved.state, SandboxState::Degraded);
    }

    #[test]
    fn status_reports_stopped_and_reconciles_missing_container() {
        let calls = CallLog::new();
        let id = SandboxId::new("sbx-1").expect("valid sandbox id");
        let mut repository = RecordingRepository::new(calls.clone())
            .with_records(vec![running_record("sbx-1", 1000)]);
        let runtime = RecordingRuntime::new(calls.clone()).with_inspect(None);
        let cloud = RecordingCloudProvisioner::new(calls.clone());
        let clock = FixedClock::new(1_120_000);

        let reports = block_on(
            StatusUseCase::new(Some(&runtime), &mut repository, &cloud, &clock).execute(Some(&id)),
        )
        .expect("status succeeds");
        assert_eq!(reports[0].state, SandboxState::Stopped);
        assert_eq!(reports[0].health, "stopped");
        assert!(!reports[0].container_running);
        let saved = repository.load(&id).expect("load").expect("record");
        assert_eq!(saved.state, SandboxState::Stopped);

        let absent_calls = CallLog::new();
        let mut absent_repository = RecordingRepository::new(absent_calls.clone());
        let missing_id = SandboxId::new("sbx-missing").expect("valid sandbox id");
        let absent = block_on(
            StatusUseCase::new(None, &mut absent_repository, &cloud, &clock)
                .execute(Some(&missing_id)),
        )
        .expect("status succeeds");
        assert_eq!(absent[0].state, SandboxState::Stopped);
        assert!(absent_repository.list().expect("list").is_empty());
        assert!(absent_calls
            .snapshot()
            .iter()
            .all(|call| call != "repo.save"));
    }

    #[test]
    fn status_reconciles_externally_killed_container_and_clears_stale_container_id() {
        let calls = CallLog::new();
        let id = SandboxId::new("sbx-1").expect("valid sandbox id");
        let container_name = ministack_container_name(&id);
        let stale_record =
            running_record("sbx-1", 1000).with_container("ctr-stale", container_name.clone());
        let mut repository =
            RecordingRepository::new(calls.clone()).with_records(vec![stale_record]);
        let runtime = RecordingRuntime::new(calls.clone()).with_inspect(None);
        let cloud = RecordingCloudProvisioner::new(calls.clone());
        let clock = FixedClock::new(1_120_000);

        let reports = block_on(
            StatusUseCase::new(Some(&runtime), &mut repository, &cloud, &clock).execute(Some(&id)),
        )
        .expect("status succeeds");

        let report = &reports[0];
        assert_eq!(report.state, SandboxState::Stopped);
        assert_eq!(report.container_id, None);
        assert_eq!(report.container_state, "missing");

        let saved = repository.load(&id).expect("load").expect("record");
        assert_eq!(saved.state, SandboxState::Stopped);
        assert_eq!(saved.container_id, None);
        assert_eq!(saved.started_at_unix_secs, None);
    }

    use crate::domain::{
        DatabaseEngine, ExecuteSqlRequest, RdsInstance, RdsInstanceRecord, RdsProvisionRequest,
    };

    fn database_record() -> RdsInstanceRecord {
        RdsInstanceRecord {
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
            nested_container_name: None,
            extensions: Vec::new(),
            init_sql_applied: false,
        }
    }

    fn described_instance(status: &str) -> RdsInstance {
        RdsInstance {
            instance_identifier: "ether-sbx-1-postgres".to_string(),
            engine: DatabaseEngine::Postgres,
            engine_version: "16".to_string(),
            instance_class: "db.t3.micro".to_string(),
            allocated_storage: 20,
            status: status.to_string(),
            endpoint_address: Some("rds-internal".to_string()),
            endpoint_port: Some(5432),
            database: Some("ether".to_string()),
            user: Some("ether".to_string()),
            arn: None,
        }
    }

    struct DescribeErrorCloud;

    impl CloudProvisioner for DescribeErrorCloud {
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
            Err(EtherError::Runtime("describe failed".to_string()))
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
    }

    #[test]
    fn status_reports_database_state_when_postgres_configured() {
        let calls = CallLog::new();
        let id = SandboxId::new("sbx-1").expect("valid sandbox id");
        let record = SandboxRecord::new(id.clone(), SandboxState::Running)
            .with_endpoint(
                ministack_endpoint_url(MINISTACK_CONTAINER_PORT),
                MINISTACK_CONTAINER_PORT,
            )
            .with_database(Some(database_record()));
        let mut repository = RecordingRepository::new(calls.clone()).with_records(vec![record]);
        let cloud = RecordingCloudProvisioner::new(calls.clone())
            .with_rds_describe_result(Some(described_instance("available")));
        let clock = FixedClock::new(1_120_000);

        let reports =
            block_on(StatusUseCase::new(None, &mut repository, &cloud, &clock).execute(Some(&id)))
                .expect("status succeeds");
        let database = reports[0].database.as_ref().expect("database report");
        assert_eq!(database.engine, "postgres");
        assert_eq!(database.instance_identifier, "ether-sbx-1-postgres");
        assert_eq!(database.host, "127.0.0.1");
        assert_eq!(database.port, 15432);
        assert_eq!(database.database, "ether");
        assert_eq!(database.user, "ether");
        assert_eq!(database.status, "available");
        assert!(database.available);
        assert!(calls
            .snapshot()
            .contains(&"cloud.describe_db_instance:ether-sbx-1-postgres".to_string()));

        let missing_calls = CallLog::new();
        let mut missing_repository = RecordingRepository::new(missing_calls.clone())
            .with_records(vec![SandboxRecord::new(id.clone(), SandboxState::Running)
                .with_database(Some(database_record()))]);
        let missing_cloud =
            RecordingCloudProvisioner::new(missing_calls.clone()).with_rds_describe_result(None);
        let reports = block_on(
            StatusUseCase::new(None, &mut missing_repository, &missing_cloud, &clock)
                .execute(Some(&id)),
        )
        .expect("status succeeds when missing");
        let database = reports[0].database.as_ref().expect("database report");
        assert_eq!(database.status, "missing");
        assert!(!database.available);

        let error_calls = CallLog::new();
        let mut error_repository = RecordingRepository::new(error_calls.clone())
            .with_records(vec![SandboxRecord::new(id.clone(), SandboxState::Running)
                .with_database(Some(database_record()))]);
        let error_cloud = DescribeErrorCloud;
        let reports = block_on(
            StatusUseCase::new(None, &mut error_repository, &error_cloud, &clock)
                .execute(Some(&id)),
        )
        .expect("status succeeds when describe errors");
        let database = reports[0].database.as_ref().expect("database report");
        assert_eq!(database.status, "unknown");
        assert!(!database.available);

        let plain_calls = CallLog::new();
        let plain_record = running_record("sbx-1", 1000);
        let mut plain_repository =
            RecordingRepository::new(plain_calls.clone()).with_records(vec![plain_record]);
        let plain_cloud = RecordingCloudProvisioner::new(plain_calls.clone());
        let reports = block_on(
            StatusUseCase::new(None, &mut plain_repository, &plain_cloud, &clock)
                .execute(Some(&id)),
        )
        .expect("status succeeds without database");
        assert!(reports[0].database.is_none());
        assert!(!plain_calls
            .snapshot()
            .iter()
            .any(|call| call.starts_with("cloud.describe_db_instance")));
    }

    use crate::domain::{CacheEndpoint, CacheEngine, CacheInstance, CacheInstanceRecord};

    fn cache_record(
        service: &str,
        engine: CacheEngine,
        identifier: &str,
        host: &str,
        port: u16,
        cluster_mode: bool,
    ) -> CacheInstanceRecord {
        let cluster_endpoints = if cluster_mode {
            vec![
                CacheEndpoint::new("172.18.0.11", 6379),
                CacheEndpoint::new("172.18.0.12", 6379),
                CacheEndpoint::new("172.18.0.13", 6379),
            ]
        } else {
            Vec::new()
        };
        CacheInstanceRecord {
            service: service.to_string(),
            engine,
            engine_version: engine.default_engine_version().to_string(),
            node_type: "cache.t3.micro".to_string(),
            instance_identifier: identifier.to_string(),
            host: host.to_string(),
            port,
            endpoints: if cluster_mode {
                cluster_endpoints.clone()
            } else {
                vec![CacheEndpoint::new(host, port)]
            },
            cluster_mode,
            cluster_endpoints,
            num_node_groups: if cluster_mode { 3 } else { 1 },
            replicas_per_node_group: if cluster_mode { 1 } else { 0 },
            num_cache_nodes: if engine.is_memcached() { 2 } else { 1 },
            auth_token_enabled: cluster_mode,
            transit_encryption_enabled: cluster_mode,
            status: "available".to_string(),
            nested_container_name: None,
        }
    }

    fn described_cache(status: &str) -> CacheInstance {
        CacheInstance {
            instance_identifier: "ether-sbx-1-redis".to_string(),
            engine: CacheEngine::Redis,
            engine_version: "7.0.12".to_string(),
            node_type: "cache.t3.micro".to_string(),
            status: status.to_string(),
            auth_token_enabled: true,
            transit_encryption_enabled: true,
            cluster_mode: true,
            endpoints: vec![CacheEndpoint::new("172.18.0.11", 6379)],
            configuration_endpoint: Some(CacheEndpoint::new("172.18.0.10", 6379)),
            arn: None,
            num_node_groups: 3,
            replicas_per_node_group: 1,
            num_cache_nodes: 1,
        }
    }

    #[test]
    fn status_reports_cache_state_when_redis_and_memcached_configured() {
        let calls = CallLog::new();
        let id = SandboxId::new("sbx-1").expect("valid sandbox id");
        let record = SandboxRecord::new(id.clone(), SandboxState::Running)
            .with_endpoint(
                ministack_endpoint_url(MINISTACK_CONTAINER_PORT),
                MINISTACK_CONTAINER_PORT,
            )
            .with_redis(Some(cache_record(
                "redis",
                CacheEngine::Valkey,
                "ether-sbx-1-redis",
                "172.18.0.10",
                6379,
                true,
            )))
            .with_memcached(Some(cache_record(
                "memcached",
                CacheEngine::Memcached,
                "ether-sbx-1-memcached",
                "127.0.0.1",
                16380,
                false,
            )));
        let mut repository = RecordingRepository::new(calls.clone()).with_records(vec![record]);
        let cloud = RecordingCloudProvisioner::new(calls.clone())
            .with_cache_describe_result(Some(described_cache("available")));
        let clock = FixedClock::new(1_120_000);

        let reports =
            block_on(StatusUseCase::new(None, &mut repository, &cloud, &clock).execute(Some(&id)))
                .expect("status succeeds");
        let report = &reports[0];
        let redis = report.redis.as_ref().expect("redis report");
        assert_eq!(redis.engine, "valkey");
        assert_eq!(redis.instance_identifier, "ether-sbx-1-redis");
        assert_eq!(redis.host, "172.18.0.10");
        assert_eq!(redis.port, 6379);
        assert!(redis.cluster_mode);
        assert_eq!(redis.cluster_endpoints.len(), 3);
        assert_eq!(redis.num_node_groups, 3);
        assert_eq!(redis.replicas_per_node_group, 1);
        assert!(redis.auth_token_enabled);
        assert!(redis.transit_encryption_enabled);
        assert_eq!(redis.status, "available");
        assert!(redis.available);
        let memcached = report.memcached.as_ref().expect("memcached report");
        assert_eq!(memcached.engine, "memcached");
        assert_eq!(memcached.instance_identifier, "ether-sbx-1-memcached");
        assert_eq!(memcached.host, "127.0.0.1");
        assert_eq!(memcached.port, 16380);
        assert_eq!(memcached.endpoints, vec!["127.0.0.1:16380".to_string()]);
        assert_eq!(memcached.num_cache_nodes, 2);
        assert_eq!(memcached.status, "available");
        assert!(memcached.available);
        let recorded_calls = calls.snapshot();
        assert!(
            recorded_calls.contains(&"cloud.describe_cache_instance:ether-sbx-1-redis".to_string())
        );
        assert!(recorded_calls
            .contains(&"cloud.describe_cache_instance:ether-sbx-1-memcached".to_string()));

        let missing_calls = CallLog::new();
        let record =
            SandboxRecord::new(id.clone(), SandboxState::Running).with_redis(Some(cache_record(
                "redis",
                CacheEngine::Redis,
                "ether-sbx-1-redis",
                "127.0.0.1",
                16379,
                false,
            )));
        let mut missing_repository =
            RecordingRepository::new(missing_calls.clone()).with_records(vec![record]);
        let missing_cloud =
            RecordingCloudProvisioner::new(missing_calls.clone()).with_cache_describe_result(None);
        let reports = block_on(
            StatusUseCase::new(None, &mut missing_repository, &missing_cloud, &clock)
                .execute(Some(&id)),
        )
        .expect("status succeeds when cache missing");
        let redis = reports[0].redis.as_ref().expect("redis report");
        assert_eq!(redis.status, "missing");
        assert!(!redis.available);

        let error_calls = CallLog::new();
        let record =
            SandboxRecord::new(id.clone(), SandboxState::Running).with_redis(Some(cache_record(
                "redis",
                CacheEngine::Redis,
                "ether-sbx-1-redis",
                "127.0.0.1",
                16379,
                false,
            )));
        let mut error_repository =
            RecordingRepository::new(error_calls.clone()).with_records(vec![record]);
        let reports = block_on(
            StatusUseCase::new(None, &mut error_repository, &DescribeErrorCloud, &clock)
                .execute(Some(&id)),
        )
        .expect("status succeeds when cache describe errors");
        let redis = reports[0].redis.as_ref().expect("redis report");
        assert_eq!(redis.status, "unknown");
        assert!(!redis.available);

        let plain_calls = CallLog::new();
        let plain_record = running_record("sbx-1", 1000);
        let mut plain_repository =
            RecordingRepository::new(plain_calls.clone()).with_records(vec![plain_record]);
        let plain_cloud = RecordingCloudProvisioner::new(plain_calls.clone());
        let reports = block_on(
            StatusUseCase::new(None, &mut plain_repository, &plain_cloud, &clock)
                .execute(Some(&id)),
        )
        .expect("status succeeds without cache");
        assert!(reports[0].redis.is_none());
        assert!(reports[0].memcached.is_none());
        assert!(!plain_calls
            .snapshot()
            .iter()
            .any(|call| call.starts_with("cloud.describe_cache_instance")));
    }

    #[test]
    fn status_reports_resource_metadata_without_secret_values_or_extra_cloud_calls() {
        use crate::domain::{QueueRecord, ResourcesRecord, SecretRecord, TopicRecord};
        let calls = CallLog::new();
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
                name: "queue".to_string(),
                queue_url: "http://localhost:4566/0/queue".to_string(),
                queue_arn: "arn:aws:sqs:us-east-1:0:queue".to_string(),
                fifo: false,
                status: "available".to_string(),
            }],
            topics: vec![TopicRecord {
                name: "topic".to_string(),
                topic_arn: "arn:aws:sns:us-east-1:0:topic".to_string(),
                status: "available".to_string(),
            }],
            ..ResourcesRecord::default()
        };
        let record = running_record("sbx-1", 1000).with_resources(resources.clone());
        let mut repository = RecordingRepository::new(calls.clone()).with_records(vec![record]);
        let cloud = RecordingCloudProvisioner::new(calls.clone());
        let clock = FixedClock::new(1_120_000);

        let reports =
            block_on(StatusUseCase::new(None, &mut repository, &cloud, &clock).execute(Some(&id)))
                .expect("status succeeds");
        assert_eq!(reports[0].resources, resources);
        assert!(reports[0].resources.secrets[0].status == "available");
        assert!(!calls
            .snapshot()
            .iter()
            .any(|call| call.starts_with("cloud.describe")));
        let debug = format!("{:?}", reports[0]);
        assert!(!debug.contains("secret-value"), "{debug}");

        let empty_record = running_record("sbx-2", 1000);
        let empty_id = SandboxId::new("sbx-2").expect("id");
        let empty_calls = CallLog::new();
        let mut empty_repository =
            RecordingRepository::new(empty_calls.clone()).with_records(vec![empty_record]);
        let empty_cloud = RecordingCloudProvisioner::new(empty_calls.clone());
        let reports = block_on(
            StatusUseCase::new(None, &mut empty_repository, &empty_cloud, &clock)
                .execute(Some(&empty_id)),
        )
        .expect("status empty resources");
        assert!(reports[0].resources.is_empty());
        assert!(!empty_calls
            .snapshot()
            .iter()
            .any(|call| call.starts_with("cloud.describe")));
    }

    #[test]
    fn status_reports_ecs_metadata_without_extra_cloud_calls() {
        use crate::domain::{
            EcsClusterRecord, EcsContainerRecord, EcsPortRecord, EcsRecord, EcsServiceRecord,
            EcsTaskDefinitionRecord, EcsTaskRecord,
        };
        let ecs = EcsRecord {
            cluster: Some(EcsClusterRecord {
                name: "cluster".to_string(),
                arn: "cluster-arn".to_string(),
                status: "available".to_string(),
            }),
            task_definitions: vec![EcsTaskDefinitionRecord {
                family: "web".to_string(),
                revision: 1,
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
        let calls = CallLog::new();
        let id = SandboxId::new("sbx-1").expect("id");
        let container_name = ministack_container_name(&id);
        let record = running_record("sbx-1", 1000).with_ecs(ecs.clone());
        let mut repository = RecordingRepository::new(calls.clone()).with_records(vec![record]);
        let runtime = RecordingRuntime::new(calls.clone())
            .with_inspect(Some(running_status(&container_name)));
        let cloud = RecordingCloudProvisioner::new(calls.clone());
        let clock = FixedClock::new(1_120_000);
        let reports = block_on(
            StatusUseCase::new(Some(&runtime), &mut repository, &cloud, &clock).execute(Some(&id)),
        )
        .expect("status succeeds");
        assert_eq!(reports.len(), 1);
        assert_eq!(reports[0].ecs, ecs);
        assert_eq!(reports[0].state, SandboxState::Running);
        let logged = calls.snapshot();
        assert!(!logged.iter().any(|call| call.contains("ecs")));
        let debug = format!("{:?}", reports[0]);
        assert!(!debug.contains("secret-value"), "{debug}");

        let empty_calls = CallLog::new();
        let empty_id = SandboxId::new("sbx-2").expect("id");
        let empty_container = ministack_container_name(&empty_id);
        let mut empty_repository = RecordingRepository::new(empty_calls.clone())
            .with_records(vec![running_record("sbx-2", 1000)]);
        let empty_runtime = RecordingRuntime::new(empty_calls.clone())
            .with_inspect(Some(running_status(&empty_container)));
        let empty_cloud = RecordingCloudProvisioner::new(empty_calls.clone());
        let reports = block_on(
            StatusUseCase::new(
                Some(&empty_runtime),
                &mut empty_repository,
                &empty_cloud,
                &clock,
            )
            .execute(Some(&empty_id)),
        )
        .expect("status empty ecs");
        assert!(reports[0].ecs.is_empty());
        assert!(!empty_calls
            .snapshot()
            .iter()
            .any(|call| call.contains("ecs")));
    }

    fn mesh_status_record(id: &str, opensearch_status: &str) -> SandboxRecord {
        use crate::domain::{
            ApiGatewayRecord, LambdaFunctionRecord, LambdaRecord, OpensearchDomainRecord,
        };
        let mut record = running_record(id, 1000);
        record.opensearch = Some(OpensearchDomainRecord {
            domain_name: format!("ether-{id}-search"),
            engine_version: "OpenSearch_2.15".to_string(),
            instance_type: "t3.small.search".to_string(),
            instance_count: 1,
            endpoint_url: "http://127.0.0.1:14571".to_string(),
            dashboards_url: Some("http://127.0.0.1:15601".to_string()),
            endpoint: Some("127.0.0.1:9200".to_string()),
            dashboard_endpoint: Some("127.0.0.1:5601".to_string()),
            arn: Some(format!(
                "arn:aws:es:us-east-1:000000000000:domain/ether-{id}-search"
            )),
            status: opensearch_status.to_string(),
            nested_container_name: None,
        });
        record.api_gateway = Some(ApiGatewayRecord {
            api_id: "0a1b2c3d".to_string(),
            name: format!("ether-{id}-api"),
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
        record
    }

    #[test]
    fn status_reports_opensearch_api_gateway_and_lambda_metadata_tolerantly() {
        use crate::domain::OpensearchDomain;
        let calls = CallLog::new();
        let id = SandboxId::new("sbx-1").expect("id");
        let container_name = ministack_container_name(&id);
        let record = mesh_status_record("sbx-1", "available");
        let mut repository =
            RecordingRepository::new(calls.clone()).with_records(vec![record.clone()]);
        let runtime = RecordingRuntime::new(calls.clone())
            .with_inspect(Some(running_status(&container_name)));
        let domain = OpensearchDomain {
            domain_name: "ether-sbx-1-search".to_string(),
            engine_version: "OpenSearch_2.15".to_string(),
            instance_type: "t3.small.search".to_string(),
            instance_count: 1,
            endpoint: Some("127.0.0.1:9200".to_string()),
            dashboard_endpoint: Some("127.0.0.1:5601".to_string()),
            arn: Some("arn:aws:es:us-east-1:000000000000:domain/ether-sbx-1-search".to_string()),
            processing: false,
            domain_processing_status: Some("Active".to_string()),
            status: "available".to_string(),
        };
        let cloud = RecordingCloudProvisioner::new(calls.clone()).with_opensearch_domain(domain);
        let clock = FixedClock::new(1_120_000);
        let reports = block_on(
            StatusUseCase::new(Some(&runtime), &mut repository, &cloud, &clock).execute(Some(&id)),
        )
        .expect("status succeeds");
        assert_eq!(reports.len(), 1);
        let report = &reports[0];
        let opensearch = report.opensearch.as_ref().expect("opensearch report");
        assert_eq!(opensearch.status, "available");
        assert!(opensearch.available);
        assert_eq!(
            report.api_gateway.as_ref().map(|item| item.api_id.as_str()),
            Some("0a1b2c3d")
        );
        assert_eq!(report.lambda.functions[0].name, "echo");
        assert_eq!(report.lambda.functions[0].status, "available");
        let logged = calls.snapshot();
        assert!(logged.contains(&"cloud.describe_opensearch_domain:ether-sbx-1-search".to_string()));
        assert!(!logged.iter().any(|call| call.contains("api_gateway")));
        assert!(!logged.iter().any(|call| call.contains("lambda")));

        let deleted_calls = CallLog::new();
        let deleted_id = SandboxId::new("sbx-del").expect("id");
        let deleted_container = ministack_container_name(&deleted_id);
        let mut deleted_repository = RecordingRepository::new(deleted_calls.clone())
            .with_records(vec![mesh_status_record("sbx-del", "deleted")]);
        let deleted_runtime = RecordingRuntime::new(deleted_calls.clone())
            .with_inspect(Some(running_status(&deleted_container)));
        let deleted_cloud = RecordingCloudProvisioner::new(deleted_calls.clone());
        let reports = block_on(
            StatusUseCase::new(
                Some(&deleted_runtime),
                &mut deleted_repository,
                &deleted_cloud,
                &clock,
            )
            .execute(Some(&deleted_id)),
        )
        .expect("status deleted");
        let opensearch = reports[0].opensearch.as_ref().expect("opensearch");
        assert_eq!(opensearch.status, "deleted");
        assert!(!opensearch.available);
        assert!(!deleted_calls
            .snapshot()
            .iter()
            .any(|call| call.contains("cloud.describe_opensearch_domain")));

        for (error, expected_status) in [(None, "missing"), (Some("boom"), "unknown")] {
            let case_calls = CallLog::new();
            let case_id = SandboxId::new("sbx-case").expect("id");
            let case_container = ministack_container_name(&case_id);
            let mut case_repository = RecordingRepository::new(case_calls.clone())
                .with_records(vec![mesh_status_record("sbx-case", "available")]);
            let case_runtime = RecordingRuntime::new(case_calls.clone())
                .with_inspect(Some(running_status(&case_container)));
            let mut case_cloud = RecordingCloudProvisioner::new(case_calls.clone())
                .with_opensearch_describe_result(None);
            if let Some(error) = error {
                case_cloud = case_cloud.with_opensearch_describe_error(error);
            }
            let reports = block_on(
                StatusUseCase::new(
                    Some(&case_runtime),
                    &mut case_repository,
                    &case_cloud,
                    &clock,
                )
                .execute(Some(&case_id)),
            )
            .expect("status tolerant");
            let opensearch = reports[0].opensearch.as_ref().expect("opensearch");
            assert_eq!(opensearch.status, expected_status);
            assert!(!opensearch.available);
        }

        let absent_calls = CallLog::new();
        let absent_id = SandboxId::new("sbx-absent").expect("id");
        let absent_container = ministack_container_name(&absent_id);
        let mut absent_repository = RecordingRepository::new(absent_calls.clone())
            .with_records(vec![running_record("sbx-absent", 1000)]);
        let absent_runtime = RecordingRuntime::new(absent_calls.clone())
            .with_inspect(Some(running_status(&absent_container)));
        let absent_cloud = RecordingCloudProvisioner::new(absent_calls.clone());
        let reports = block_on(
            StatusUseCase::new(
                Some(&absent_runtime),
                &mut absent_repository,
                &absent_cloud,
                &clock,
            )
            .execute(Some(&absent_id)),
        )
        .expect("status absent");
        assert!(reports[0].opensearch.is_none());
        assert!(reports[0].api_gateway.is_none());
        assert!(reports[0].lambda.is_empty());
        assert!(!absent_calls
            .snapshot()
            .iter()
            .any(|call| call.contains("opensearch")));
    }
}
