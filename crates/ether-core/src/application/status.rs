use crate::domain::{
    ministack_container_name, ministack_endpoint_url, DatabaseStatusReport, EtherError,
    PortBinding, SandboxId, SandboxRecord, SandboxState, SandboxStatusReport,
    MINISTACK_CONTAINER_PORT,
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
}
