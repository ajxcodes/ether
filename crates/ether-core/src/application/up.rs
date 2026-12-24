use std::collections::BTreeMap;

use super::lifecycle;
use crate::domain::{
    managed_labels, ministack_container_name, ministack_endpoint_url, rds_instance_identifier,
    sandbox_network_name, ContainerSpec, EtherError, EtherManifest, ExecuteSqlRequest,
    LifecycleEventKind, NestedContainerSupport, PortBinding, RdsInstance, RdsInstanceRecord,
    RdsProvisionRequest, SandboxId, SandboxRecord, SandboxState, VolumeMount,
    MINISTACK_CONTAINER_PORT, ROLE_MINISTACK, ROLE_NETWORK,
};
use crate::ports::{Clock, CloudProvisioner, ContainerRuntime, EventSink, SandboxStateRepository};

pub struct UpUseCase<'a> {
    runtime: &'a dyn ContainerRuntime,
    repository: &'a mut dyn SandboxStateRepository,
    events: &'a mut dyn EventSink,
    clock: &'a dyn Clock,
    cloud: &'a dyn CloudProvisioner,
}

impl<'a> UpUseCase<'a> {
    pub fn new(
        runtime: &'a dyn ContainerRuntime,
        repository: &'a mut dyn SandboxStateRepository,
        events: &'a mut dyn EventSink,
        clock: &'a dyn Clock,
        cloud: &'a dyn CloudProvisioner,
    ) -> Self {
        Self {
            runtime,
            repository,
            events,
            clock,
            cloud,
        }
    }

    pub async fn execute(&mut self, manifest: &EtherManifest) -> Result<SandboxRecord, EtherError> {
        if !manifest.ministack().enabled() {
            return Err(EtherError::InvalidManifest(
                "[cloud.ministack].enabled must be true for ether up".to_string(),
            ));
        }

        let id = SandboxId::new(manifest.sandbox().name())?;
        let start_ms = self.clock.now_unix_millis();
        let database_extensions = manifest
            .services()
            .postgres()
            .map(|postgres| postgres.extensions().to_vec())
            .unwrap_or_default();
        let database_request = match manifest.services().postgres() {
            Some(postgres) if postgres.enabled() => {
                let nested = manifest.ministack().nested();
                if !nested.nested_containers() {
                    return Err(EtherError::InvalidManifest(
                        "[cloud.ministack].nested_containers must be true when [services.postgres] is enabled"
                            .to_string(),
                    ));
                }
                let seed_statements = postgres.seed_statements();
                if !seed_statements.is_empty() && !manifest.ministack().full_image() {
                    return Err(EtherError::InvalidManifest(
                        "[cloud.ministack].full_image must be true when [services.postgres] init_sql or extensions are configured"
                            .to_string(),
                    ));
                }
                let instance_identifier =
                    rds_instance_identifier(&id, postgres.instance_identifier())?;
                Some(RdsProvisionRequest {
                    instance_identifier,
                    engine: postgres.engine(),
                    engine_version: postgres.engine_version().to_string(),
                    instance_class: postgres.instance_class().to_string(),
                    allocated_storage: postgres.allocated_storage(),
                    database: postgres.resolved_database().to_string(),
                    user: postgres.resolved_user().to_string(),
                    password: postgres.resolved_password().to_string(),
                    database_port: postgres.database_port(),
                    rds_base_port: nested.rds_base_port(),
                    public_endpoint: nested.ministack_rds_public_endpoint(),
                    full_image: manifest.ministack().full_image(),
                    timeout_ms: manifest.sandbox().startup_timeout_ms(),
                    seed_statements,
                })
            }
            _ => None,
        };
        let container_name = ministack_container_name(&id);
        let network_name = sandbox_network_name(&id);
        let port = manifest.ministack().port();
        let endpoint = ministack_endpoint_url(port);
        let image = manifest.ministack().image();

        self.emit_event(
            &id,
            LifecycleEventKind::SandboxInitialized,
            start_ms,
            Some(0),
            None,
        )?;

        let mut enabled_services = manifest.ministack().services().to_vec();
        if database_request.is_some() {
            for required in ["rds", "rds-data", "secretsmanager"] {
                if !enabled_services.iter().any(|service| service == required) {
                    enabled_services.push(required.to_string());
                }
            }
        }
        let mut env = BTreeMap::new();
        if !enabled_services.is_empty() {
            env.insert("SERVICES".to_string(), enabled_services.join(","));
        }
        let mut mounts = Vec::new();
        let mut warnings = Vec::new();
        let mut nested_active = false;
        let mut active_socket_host = None;

        if manifest.ministack().nested_containers() {
            match self.runtime.nested_container_support() {
                Err(error) => return Err(self.fail_event(&id, start_ms, error)),
                Ok(NestedContainerSupport::Supported(mount)) => {
                    nested_active = true;
                    active_socket_host = Some(mount.host_path.clone());
                    let mut volume =
                        VolumeMount::new(mount.host_path, mount.container_path.clone(), false);
                    if mount.relabel_private {
                        volume = volume.with_option("z");
                    }
                    mounts.push(volume);

                    let nested = manifest.ministack().nested();
                    env.insert(
                        "DOCKER_HOST".to_string(),
                        format!("unix://{}", mount.container_path),
                    );
                    env.insert("DOCKER_NETWORK".to_string(), network_name.clone());
                    env.insert("MINISTACK_HOSTNAME".to_string(), id.as_str().to_string());
                    env.insert(
                        "RDS_BASE_PORT".to_string(),
                        nested.rds_base_port().to_string(),
                    );
                    env.insert(
                        "ELASTICACHE_BASE_PORT".to_string(),
                        nested.elasticache_base_port().to_string(),
                    );
                    env.insert(
                        "OPENSEARCH_BASE_PORT".to_string(),
                        nested.opensearch_base_port().to_string(),
                    );
                    env.insert(
                        "OPENSEARCH_DATAPLANE".to_string(),
                        flag_str(nested.opensearch_dataplane()),
                    );
                    env.insert(
                        "OPENSEARCH_DASHBOARDS".to_string(),
                        flag_str(nested.opensearch_dashboards()),
                    );
                    env.insert(
                        "LAMBDA_EXECUTOR".to_string(),
                        nested.lambda_executor().as_str().to_string(),
                    );
                    env.insert(
                        "LAMBDA_STRICT".to_string(),
                        flag_str(nested.lambda_strict()),
                    );
                    env.insert(
                        "ELASTICACHE_CLUSTER_MODE_REAL".to_string(),
                        flag_str(nested.elasticache_cluster_mode_real()),
                    );
                    env.insert(
                        "MINISTACK_RDS_PUBLIC_ENDPOINT".to_string(),
                        flag_str(nested.ministack_rds_public_endpoint()),
                    );
                }
                Ok(NestedContainerSupport::Unsupported { warning }) => {
                    warnings.push(warning);
                }
            }
        }

        if let Err(error) = self.runtime.ensure_image(image).await {
            return Err(self.fail_event(&id, start_ms, error));
        }
        self.emit_event(
            &id,
            LifecycleEventKind::ImageVerified,
            self.clock.now_unix_millis(),
            Some(elapsed_ms(self.clock, start_ms)),
            None,
        )?;

        let network_labels = managed_labels(&id, ROLE_NETWORK);
        let network_id = match self
            .runtime
            .ensure_network(&network_name, &network_labels)
            .await
        {
            Ok(network_id) => network_id,
            Err(error) => return Err(self.fail_event(&id, start_ms, error)),
        };

        let spec = match ContainerSpec::new(
            container_name.clone(),
            image.to_string(),
            managed_labels(&id, ROLE_MINISTACK),
            env,
            mounts,
            Some(network_name.clone()),
        ) {
            Ok(spec) => spec.with_port_binding(PortBinding::new(MINISTACK_CONTAINER_PORT, port)),
            Err(error) => return Err(self.fail_event(&id, start_ms, error)),
        };

        let instance = match self.runtime.start_container(&spec).await {
            Ok(instance) => instance,
            Err(error) => {
                let _ = self
                    .runtime
                    .stop_and_remove_container(&container_name)
                    .await;
                let _ = self.runtime.remove_network(&network_name).await;
                return Err(self.fail_event(&id, start_ms, error));
            }
        };

        self.emit_event(
            &id,
            LifecycleEventKind::ContainerStarted,
            self.clock.now_unix_millis(),
            Some(elapsed_ms(self.clock, start_ms)),
            None,
        )?;

        let started_secs = self.clock.now_unix_secs();
        let mut record = SandboxRecord::new(id.clone(), SandboxState::Running)
            .with_container(instance.id, container_name.clone())
            .with_network(network_id.as_str().to_string(), network_name.clone())
            .with_endpoint(endpoint.clone(), port)
            .with_image(image.to_string())
            .with_nested_runtime(nested_active, active_socket_host)
            .with_warnings(warnings)
            .with_timestamps(Some(started_secs), Some(started_secs));
        self.repository.save(&record)?;

        let mut phase_error: Option<EtherError> = None;

        if let Err(error) = self
            .cloud
            .wait_until_ready(&endpoint, manifest.sandbox().startup_timeout_ms())
        {
            phase_error = Some(error);
        }
        if phase_error.is_none() {
            if let Err(error) = self.emit_event(
                &id,
                LifecycleEventKind::HealthcheckPassed,
                self.clock.now_unix_millis(),
                Some(elapsed_ms(self.clock, start_ms)),
                None,
            ) {
                phase_error = Some(error);
            }
        }
        if phase_error.is_none() {
            for bucket in manifest.ministack().init_buckets() {
                if let Err(error) = self.cloud.ensure_bucket(&endpoint, bucket) {
                    phase_error = Some(error);
                    break;
                }
            }
        }
        if phase_error.is_none() {
            for table in manifest.ministack().init_tables() {
                if let Err(error) = self.cloud.ensure_table(&endpoint, table) {
                    phase_error = Some(error);
                    break;
                }
            }
        }
        if phase_error.is_none() {
            if let Some(request) = &database_request {
                if !database_extensions.is_empty() {
                    if let Err(error) = self
                        .runtime
                        .prepare_database_image(
                            request.engine.as_str(),
                            &request.engine_version,
                            &database_extensions,
                        )
                        .await
                    {
                        phase_error = Some(error);
                    }
                }
                let mut ready_instance: Option<RdsInstance> = None;
                if phase_error.is_none() {
                    if let Err(error) = self.cloud.ensure_db_instance(&endpoint, request) {
                        phase_error = Some(error);
                    }
                }
                if phase_error.is_none() {
                    match self.cloud.wait_until_db_available(&endpoint, request) {
                        Ok(instance) => ready_instance = Some(instance),
                        Err(error) => phase_error = Some(error),
                    }
                }
                let mut host_port: Option<(String, u16)> = None;
                if phase_error.is_none() {
                    if let Some(instance) = ready_instance.as_ref() {
                        match instance.resolve_host_port(request) {
                            Ok(resolved) => host_port = Some(resolved),
                            Err(error) => phase_error = Some(error),
                        }
                    }
                }
                if phase_error.is_none() {
                    if let (Some(instance), Some((host, port))) =
                        (ready_instance.as_ref(), host_port)
                    {
                        let database = RdsInstanceRecord::from_instance(
                            "postgres",
                            request,
                            instance,
                            host,
                            port,
                            None,
                            database_extensions.clone(),
                        );
                        record = record.with_database(Some(database));
                        if let Err(error) = self.repository.save(&record) {
                            phase_error = Some(error);
                        }
                    }
                }
                if phase_error.is_none() && !request.seed_statements.is_empty() {
                    for statement in &request.seed_statements {
                        let sql_request = ExecuteSqlRequest {
                            instance_identifier: request.instance_identifier.clone(),
                            resource_arn: ready_instance
                                .as_ref()
                                .and_then(|instance| instance.arn.clone()),
                            engine: request.engine,
                            database: request.database.clone(),
                            sql: statement.clone(),
                            full_image: request.full_image,
                        };
                        if let Err(error) = self.cloud.execute_db_sql_with_credentials(
                            &endpoint,
                            &sql_request,
                            &request.user,
                            &request.password,
                        ) {
                            phase_error = Some(error);
                            break;
                        }
                    }
                    if phase_error.is_none() {
                        if let Some(database) = record.database.as_mut() {
                            database.init_sql_applied = true;
                        }
                    }
                }
            }
        }
        if phase_error.is_none() {
            if let Err(error) = self.emit_event(
                &id,
                LifecycleEventKind::SeedCompleted,
                self.clock.now_unix_millis(),
                Some(elapsed_ms(self.clock, start_ms)),
                None,
            ) {
                phase_error = Some(error);
            }
        }

        if let Some(error) = phase_error {
            return Err(self
                .fail_and_cleanup(
                    &id,
                    &container_name,
                    &network_name,
                    record,
                    start_ms,
                    error,
                    database_request.as_ref(),
                    &endpoint,
                )
                .await);
        }

        let now_secs = self.clock.now_unix_secs();
        let final_record = record
            .with_seeding(
                manifest.ministack().init_buckets().to_vec(),
                manifest.ministack().init_tables().to_vec(),
            )
            .with_timestamps(Some(started_secs), Some(now_secs));
        self.repository.save(&final_record)?;
        Ok(final_record)
    }

    fn emit_event(
        &mut self,
        id: &SandboxId,
        kind: LifecycleEventKind,
        timestamp_ms: u64,
        duration_ms: Option<u64>,
        detail: Option<String>,
    ) -> Result<(), EtherError> {
        lifecycle::emit(self.events, id, kind, timestamp_ms, duration_ms, detail)
    }

    fn fail_event(&mut self, id: &SandboxId, start_ms: u64, error: EtherError) -> EtherError {
        self.fail_event_redacted(id, start_ms, error, None)
    }

    fn fail_event_redacted(
        &mut self,
        id: &SandboxId,
        start_ms: u64,
        error: EtherError,
        secret: Option<&str>,
    ) -> EtherError {
        let sanitized = redact_error(&error, secret);
        let _ = lifecycle::emit_error(self.events, self.clock, id, start_ms, &sanitized);
        sanitized
    }

    #[allow(clippy::too_many_arguments)]
    async fn fail_and_cleanup(
        &mut self,
        id: &SandboxId,
        container_name: &str,
        network_name: &str,
        mut record: SandboxRecord,
        start_ms: u64,
        error: EtherError,
        database_request: Option<&RdsProvisionRequest>,
        endpoint: &str,
    ) -> EtherError {
        let secret = database_request.map(|request| request.password.as_str());
        let failure = self.fail_event_redacted(id, start_ms, error, secret);
        if let Some(request) = database_request {
            let _ = self
                .cloud
                .delete_db_instance(endpoint, &request.instance_identifier);
        }
        let _ = self.runtime.stop_and_remove_container(container_name).await;
        let _ = self.runtime.remove_network(network_name).await;
        record.state = SandboxState::Failed;
        if let Some(database) = record.database.as_mut() {
            database.status = "failed".to_string();
        }
        record.updated_at_unix_secs = Some(self.clock.now_unix_secs());
        let _ = self.repository.save(&record);
        failure
    }
}

fn redact_text(text: &str, secret: Option<&str>) -> String {
    match secret {
        Some(secret) if !secret.is_empty() => text.replace(secret, "<redacted>"),
        _ => text.to_string(),
    }
}

fn redact_error(error: &EtherError, secret: Option<&str>) -> EtherError {
    match error {
        EtherError::InvalidSandboxId(message) => {
            EtherError::InvalidSandboxId(redact_text(message, secret))
        }
        EtherError::InvalidManifest(message) => {
            EtherError::InvalidManifest(redact_text(message, secret))
        }
        EtherError::ManifestRead(message) => EtherError::ManifestRead(redact_text(message, secret)),
        EtherError::ManifestParse(message) => {
            EtherError::ManifestParse(redact_text(message, secret))
        }
        EtherError::Runtime(message) => EtherError::Runtime(redact_text(message, secret)),
        EtherError::State(message) => EtherError::State(redact_text(message, secret)),
        EtherError::Event(message) => EtherError::Event(redact_text(message, secret)),
        EtherError::Socket(message) => EtherError::Socket(redact_text(message, secret)),
        EtherError::PortConflict(message) => EtherError::PortConflict(redact_text(message, secret)),
        EtherError::SocketPermissionDenied(message) => {
            EtherError::SocketPermissionDenied(redact_text(message, secret))
        }
        EtherError::NotImplemented(message) => {
            EtherError::NotImplemented(redact_text(message, secret))
        }
        EtherError::Workspace(message) => EtherError::Workspace(redact_text(message, secret)),
    }
}

fn elapsed_ms(clock: &dyn Clock, start_ms: u64) -> u64 {
    clock.now_unix_millis().saturating_sub(start_ms)
}

fn flag_str(value: bool) -> String {
    if value {
        "1".to_string()
    } else {
        "0".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::test_support::{
        block_on, CallLog, FixedClock, RecordingCloudProvisioner, RecordingEventSink,
        RecordingRepository, RecordingRuntime,
    };
    use crate::domain::{
        CloudConfig, MiniStackConfig, NestedContainerConfig, RuntimeSocketMount, SandboxConfig,
        ServicesConfig, VolumeMount, LABEL_MANAGED_KEY, LABEL_ROLE_KEY, LABEL_SANDBOX_KEY,
        MANAGED_LABEL_VALUE,
    };

    fn test_manifest(init_buckets: Vec<String>, init_tables: Vec<String>) -> EtherManifest {
        EtherManifest::new(
            SandboxConfig::new("sbx-1", false, 5000).expect("sandbox config"),
            CloudConfig::new(
                MiniStackConfig::new(
                    true,
                    "ministackorg/ministack:latest",
                    i64::from(MINISTACK_CONTAINER_PORT),
                    vec!["s3".to_string(), "dynamodb".to_string()],
                    init_buckets,
                    init_tables,
                )
                .expect("ministack config"),
            ),
            ServicesConfig::new(None, None),
            None,
        )
    }

    #[test]
    fn up_orchestrates_image_network_container_health_seed_and_events() {
        let calls = CallLog::new();
        let runtime = RecordingRuntime::new(calls.clone());
        let mut repository = RecordingRepository::new(calls.clone());
        let mut events = RecordingEventSink::new(calls.clone());
        let clock = FixedClock::new(1_700_000_000_123);
        let cloud = RecordingCloudProvisioner::new(calls.clone());
        let manifest = test_manifest(
            vec!["sbx-bucket".to_string()],
            vec!["sbx-table".to_string()],
        );
        let id = SandboxId::new("sbx-1").expect("sandbox id");
        let container_name = ministack_container_name(&id);
        let network_name = sandbox_network_name(&id);
        let endpoint = ministack_endpoint_url(MINISTACK_CONTAINER_PORT);

        let record = block_on(
            UpUseCase::new(&runtime, &mut repository, &mut events, &clock, &cloud)
                .execute(&manifest),
        )
        .expect("up succeeds");

        assert_eq!(
            calls.snapshot(),
            vec![
                "events.emit:SANDBOX_INITIALIZED".to_string(),
                "runtime.ensure_image:ministackorg/ministack:latest".to_string(),
                "events.emit:IMAGE_VERIFIED".to_string(),
                format!("runtime.ensure_network:{network_name}"),
                format!("runtime.start_container:{container_name}"),
                "events.emit:CONTAINER_STARTED".to_string(),
                "repo.save".to_string(),
                format!("cloud.wait_until_ready:{endpoint}"),
                "events.emit:HEALTHCHECK_PASSED".to_string(),
                "cloud.ensure_bucket:sbx-bucket".to_string(),
                "cloud.ensure_table:sbx-table".to_string(),
                "events.emit:SEED_COMPLETED".to_string(),
                "repo.save".to_string(),
            ]
        );

        let spec = runtime.captured_spec().expect("captured container spec");
        assert_eq!(spec.network.as_deref(), Some(network_name.as_str()));
        assert_eq!(
            spec.ports,
            vec![PortBinding::new(
                MINISTACK_CONTAINER_PORT,
                MINISTACK_CONTAINER_PORT
            )]
        );
        assert_eq!(
            spec.labels.get(LABEL_MANAGED_KEY).map(String::as_str),
            Some(MANAGED_LABEL_VALUE)
        );
        assert_eq!(
            spec.labels.get(LABEL_SANDBOX_KEY).map(String::as_str),
            Some(id.as_str())
        );
        assert_eq!(
            spec.labels.get(LABEL_ROLE_KEY).map(String::as_str),
            Some(ROLE_MINISTACK)
        );
        let network_labels = runtime
            .captured_network_labels()
            .expect("captured network labels");
        assert_eq!(
            network_labels.get(LABEL_ROLE_KEY).map(String::as_str),
            Some(ROLE_NETWORK)
        );

        assert_eq!(record.state, SandboxState::Running);
        assert_eq!(record.endpoint_url.as_deref(), Some(endpoint.as_str()));
        assert_eq!(record.seeded_buckets, vec!["sbx-bucket".to_string()]);
        assert_eq!(record.seeded_tables, vec!["sbx-table".to_string()]);
    }

    fn manifest_with_ministack(ministack: MiniStackConfig) -> EtherManifest {
        EtherManifest::new(
            SandboxConfig::new("sbx-1", false, 5000).expect("sandbox config"),
            CloudConfig::new(ministack),
            ServicesConfig::new(None, None),
            None,
        )
    }

    fn ministack_config(
        full_image: bool,
        services: &[&str],
        nested: NestedContainerConfig,
    ) -> MiniStackConfig {
        MiniStackConfig::new(
            true,
            "ministackorg/ministack:latest",
            i64::from(MINISTACK_CONTAINER_PORT),
            services
                .iter()
                .map(|service| (*service).to_string())
                .collect(),
            Vec::new(),
            Vec::new(),
        )
        .expect("ministack config")
        .with_full_image(full_image)
        .with_nested(nested)
    }

    #[test]
    fn up_mounts_docker_socket_and_sets_nested_env() {
        let calls = CallLog::new();
        let runtime = RecordingRuntime::new(calls.clone()).with_nested_mount(
            RuntimeSocketMount::new("/var/run/docker.sock", "/var/run/docker.sock", false)
                .expect("socket mount"),
        );
        let mut repository = RecordingRepository::new(calls.clone());
        let mut events = RecordingEventSink::new(calls.clone());
        let clock = FixedClock::new(1_700_000_000_123);
        let cloud = RecordingCloudProvisioner::new(calls.clone());
        let manifest = test_manifest(Vec::new(), Vec::new());

        let record = block_on(
            UpUseCase::new(&runtime, &mut repository, &mut events, &clock, &cloud)
                .execute(&manifest),
        )
        .expect("up succeeds");

        let spec = runtime.captured_spec().expect("captured spec");
        assert_eq!(
            spec.mounts,
            vec![VolumeMount::new(
                "/var/run/docker.sock",
                "/var/run/docker.sock",
                false
            )]
        );
        let expected_env: BTreeMap<String, String> = [
            ("DOCKER_HOST", "unix:///var/run/docker.sock"),
            ("DOCKER_NETWORK", "ether-net-sbx-1"),
            ("MINISTACK_HOSTNAME", "sbx-1"),
            ("SERVICES", "s3,dynamodb"),
            ("RDS_BASE_PORT", "15432"),
            ("ELASTICACHE_BASE_PORT", "16379"),
            ("OPENSEARCH_BASE_PORT", "14571"),
            ("OPENSEARCH_DATAPLANE", "0"),
            ("OPENSEARCH_DASHBOARDS", "0"),
            ("LAMBDA_EXECUTOR", "local"),
            ("LAMBDA_STRICT", "0"),
            ("ELASTICACHE_CLUSTER_MODE_REAL", "0"),
            ("MINISTACK_RDS_PUBLIC_ENDPOINT", "0"),
        ]
        .into_iter()
        .map(|(key, value)| (key.to_string(), value.to_string()))
        .collect();
        assert_eq!(spec.env, expected_env);
        assert!(record.nested_containers);
        assert_eq!(
            record.runtime_socket.as_deref(),
            Some("/var/run/docker.sock")
        );
        assert!(record.warnings.is_empty());
    }

    #[test]
    fn up_mounts_rootless_podman_socket_with_relabel_and_sets_nested_env() {
        let calls = CallLog::new();
        let runtime = RecordingRuntime::new(calls.clone()).with_nested_mount(
            RuntimeSocketMount::new(
                "/run/user/1000/podman/podman.sock",
                "/var/run/docker.sock",
                true,
            )
            .expect("socket mount"),
        );
        let mut repository = RecordingRepository::new(calls.clone());
        let mut events = RecordingEventSink::new(calls.clone());
        let clock = FixedClock::new(1_700_000_000_123);
        let cloud = RecordingCloudProvisioner::new(calls.clone());
        let manifest = test_manifest(Vec::new(), Vec::new());

        let record = block_on(
            UpUseCase::new(&runtime, &mut repository, &mut events, &clock, &cloud)
                .execute(&manifest),
        )
        .expect("up succeeds");

        let spec = runtime.captured_spec().expect("captured spec");
        assert_eq!(spec.mounts.len(), 1);
        let mount = &spec.mounts[0];
        assert_eq!(mount.source, "/run/user/1000/podman/podman.sock");
        assert_eq!(mount.target, "/var/run/docker.sock");
        assert!(!mount.readonly);
        assert_eq!(mount.options, vec!["z".to_string()]);
        assert_eq!(
            spec.env.get("DOCKER_HOST").map(String::as_str),
            Some("unix:///var/run/docker.sock")
        );
        assert_eq!(
            spec.env.get("DOCKER_NETWORK").map(String::as_str),
            Some("ether-net-sbx-1")
        );
        assert_eq!(
            spec.env.get("MINISTACK_HOSTNAME").map(String::as_str),
            Some("sbx-1")
        );
        assert_eq!(
            record.runtime_socket.as_deref(),
            Some("/run/user/1000/podman/podman.sock")
        );
    }

    #[test]
    fn up_forwards_manifest_nested_knobs_and_full_image() {
        let calls = CallLog::new();
        let runtime = RecordingRuntime::new(calls.clone());
        let mut repository = RecordingRepository::new(calls.clone());
        let mut events = RecordingEventSink::new(calls.clone());
        let clock = FixedClock::new(1_700_000_000_123);
        let cloud = RecordingCloudProvisioner::new(calls.clone());
        let nested = NestedContainerConfig::new(
            true, 25432, 26379, 24571, true, true, "docker", true, true, true,
        )
        .expect("nested config");
        let manifest = manifest_with_ministack(ministack_config(true, &["s3", "rds"], nested));

        let record = block_on(
            UpUseCase::new(&runtime, &mut repository, &mut events, &clock, &cloud)
                .execute(&manifest),
        )
        .expect("up succeeds");

        assert!(calls
            .snapshot()
            .iter()
            .any(|call| call == "runtime.ensure_image:ministackorg/ministack:full"));
        let spec = runtime.captured_spec().expect("captured spec");
        assert_eq!(spec.image, "ministackorg/ministack:full");
        for (key, value) in [
            ("SERVICES", "s3,rds"),
            ("RDS_BASE_PORT", "25432"),
            ("ELASTICACHE_BASE_PORT", "26379"),
            ("OPENSEARCH_BASE_PORT", "24571"),
            ("OPENSEARCH_DATAPLANE", "1"),
            ("OPENSEARCH_DASHBOARDS", "1"),
            ("LAMBDA_EXECUTOR", "docker"),
            ("LAMBDA_STRICT", "1"),
            ("ELASTICACHE_CLUSTER_MODE_REAL", "1"),
            ("MINISTACK_RDS_PUBLIC_ENDPOINT", "1"),
        ] {
            assert_eq!(
                spec.env.get(key).map(String::as_str),
                Some(value),
                "env {key}"
            );
        }
        assert_eq!(record.image.as_deref(), Some("ministackorg/ministack:full"));
    }

    #[test]
    fn up_non_nested_fallback_omits_socket_mount_and_nested_env() {
        let calls = CallLog::new();
        let runtime = RecordingRuntime::new(calls.clone());
        let mut repository = RecordingRepository::new(calls.clone());
        let mut events = RecordingEventSink::new(calls.clone());
        let clock = FixedClock::new(1_700_000_000_123);
        let cloud = RecordingCloudProvisioner::new(calls.clone());
        let nested = NestedContainerConfig::new(
            false, 15432, 16379, 14571, false, false, "local", false, false, false,
        )
        .expect("nested config");
        let manifest =
            manifest_with_ministack(ministack_config(false, &["s3", "dynamodb"], nested));

        let record = block_on(
            UpUseCase::new(&runtime, &mut repository, &mut events, &clock, &cloud)
                .execute(&manifest),
        )
        .expect("up succeeds");

        let spec = runtime.captured_spec().expect("captured spec");
        assert!(spec.mounts.is_empty());
        assert_eq!(
            spec.env,
            [("SERVICES".to_string(), "s3,dynamodb".to_string())]
                .into_iter()
                .collect()
        );
        assert!(!record.nested_containers);
        assert_eq!(record.runtime_socket, None);
        assert!(record.warnings.is_empty());
    }

    #[test]
    fn up_unsupported_nested_runtime_falls_back_with_warning() {
        let calls = CallLog::new();
        let warning =
            "nested containers are not supported with WindowsNamedPipeDocker; starting MiniStack without a mounted runtime socket";
        let runtime = RecordingRuntime::new(calls.clone()).with_unsupported_nested(warning);
        let mut repository = RecordingRepository::new(calls.clone());
        let mut events = RecordingEventSink::new(calls.clone());
        let clock = FixedClock::new(1_700_000_000_123);
        let cloud = RecordingCloudProvisioner::new(calls.clone());
        let manifest = test_manifest(Vec::new(), Vec::new());

        let record = block_on(
            UpUseCase::new(&runtime, &mut repository, &mut events, &clock, &cloud)
                .execute(&manifest),
        )
        .expect("up succeeds with fallback warning");

        let spec = runtime.captured_spec().expect("captured spec");
        assert!(spec.mounts.is_empty());
        assert_eq!(
            spec.env,
            [("SERVICES".to_string(), "s3,dynamodb".to_string())]
                .into_iter()
                .collect()
        );
        assert!(!record.nested_containers);
        assert_eq!(record.runtime_socket, None);
        assert_eq!(record.warnings, vec![warning.to_string()]);
    }

    #[test]
    fn up_surfaces_nested_socket_error() {
        let calls = CallLog::new();
        let runtime = RecordingRuntime::new(calls.clone())
            .with_nested_error(EtherError::SocketPermissionDenied("denied".to_string()));
        let mut repository = RecordingRepository::new(calls.clone());
        let mut events = RecordingEventSink::new(calls.clone());
        let clock = FixedClock::new(1_700_000_000_123);
        let cloud = RecordingCloudProvisioner::new(calls.clone());
        let manifest = test_manifest(Vec::new(), Vec::new());

        let result = block_on(
            UpUseCase::new(&runtime, &mut repository, &mut events, &clock, &cloud)
                .execute(&manifest),
        );
        assert!(
            matches!(result, Err(EtherError::SocketPermissionDenied(_))),
            "{result:?}"
        );
        let recorded_events = events.events();
        let last = recorded_events.last().expect("last event");
        assert_eq!(last.kind, LifecycleEventKind::SandboxError);
        assert!(last
            .detail
            .as_deref()
            .is_some_and(|detail| !detail.is_empty()));
        assert!(!calls
            .snapshot()
            .iter()
            .any(|call| call.starts_with("runtime.start_container")));

        let runtime_calls = CallLog::new();
        let runtime_error = RecordingRuntime::new(runtime_calls.clone())
            .with_nested_error(EtherError::Runtime("missing socket".to_string()));
        let mut repository = RecordingRepository::new(runtime_calls.clone());
        let mut events = RecordingEventSink::new(runtime_calls.clone());
        let cloud = RecordingCloudProvisioner::new(runtime_calls.clone());
        let result = block_on(
            UpUseCase::new(&runtime_error, &mut repository, &mut events, &clock, &cloud)
                .execute(&manifest),
        );
        assert!(matches!(result, Err(EtherError::Runtime(_))), "{result:?}");
        let recorded_events = events.events();
        let last = recorded_events.last().expect("last event");
        assert_eq!(last.kind, LifecycleEventKind::SandboxError);
    }

    #[test]
    fn up_emits_error_event_and_cleans_up_resources_when_seed_fails() {
        let calls = CallLog::new();
        let runtime = RecordingRuntime::new(calls.clone());
        let mut repository = RecordingRepository::new(calls.clone());
        let mut events = RecordingEventSink::new(calls.clone());
        let clock = FixedClock::new(1_700_000_000_123);
        let cloud = RecordingCloudProvisioner::new(calls.clone()).with_failing_bucket("sbx-bucket");
        let manifest = test_manifest(vec!["sbx-bucket".to_string()], Vec::new());
        let id = SandboxId::new("sbx-1").expect("sandbox id");
        let container_name = ministack_container_name(&id);
        let network_name = sandbox_network_name(&id);

        let result = block_on(
            UpUseCase::new(&runtime, &mut repository, &mut events, &clock, &cloud)
                .execute(&manifest),
        );
        assert!(result.is_err());

        let recorded_events = events.events();
        let last = recorded_events.last().expect("last event");
        assert_eq!(last.kind, LifecycleEventKind::SandboxError);
        assert!(
            last.detail
                .as_deref()
                .is_some_and(|detail| !detail.is_empty()),
            "error event must carry detail"
        );
        let recorded_calls = calls.snapshot();
        assert!(
            recorded_calls
                .iter()
                .any(|call| call == "events.emit:SANDBOX_ERROR"),
            "{recorded_calls:?}"
        );
        assert!(
            recorded_calls
                .iter()
                .any(|call| call == &format!("runtime.stop_and_remove_container:{container_name}")),
            "{recorded_calls:?}"
        );
        assert!(
            recorded_calls
                .iter()
                .any(|call| call == &format!("runtime.remove_network:{network_name}")),
            "{recorded_calls:?}"
        );
    }

    use crate::domain::{DatabaseEngine, PostgresConfig};

    fn manifest_with_postgres(
        ministack: MiniStackConfig,
        postgres: PostgresConfig,
    ) -> EtherManifest {
        EtherManifest::new(
            SandboxConfig::new("sbx-1", false, 5000).expect("sandbox config"),
            CloudConfig::new(ministack),
            ServicesConfig::new(Some(postgres), None),
            None,
        )
    }

    fn postgres_configment(
        password: Option<String>,
        init_sql: Option<String>,
        extensions: Vec<String>,
    ) -> PostgresConfig {
        PostgresConfig::from_parts(
            true, None, None, None, None, "postgres", None, None, None, password, None, init_sql,
            extensions,
        )
        .expect("postgres config")
    }

    #[test]
    fn up_provisions_postgres_waits_persists_and_builds_database_env() {
        let calls = CallLog::new();
        let runtime = RecordingRuntime::new(calls.clone());
        let mut repository = RecordingRepository::new(calls.clone());
        let mut events = RecordingEventSink::new(calls.clone());
        let clock = FixedClock::new(1_700_000_000_123);
        let cloud = RecordingCloudProvisioner::new(calls.clone());
        let ministack = MiniStackConfig::new(
            true,
            "ministackorg/ministack:latest",
            i64::from(MINISTACK_CONTAINER_PORT),
            vec!["s3".to_string(), "dynamodb".to_string()],
            vec!["sbx-bucket".to_string()],
            vec!["sbx-table".to_string()],
        )
        .expect("ministack config")
        .with_nested(NestedContainerConfig::default());
        let manifest = manifest_with_postgres(
            ministack,
            PostgresConfig::new(true, None, None, None, None).expect("postgres"),
        );

        let record = block_on(
            UpUseCase::new(&runtime, &mut repository, &mut events, &clock, &cloud)
                .execute(&manifest),
        )
        .expect("up succeeds");

        assert_eq!(
            calls.snapshot(),
            vec![
                "events.emit:SANDBOX_INITIALIZED".to_string(),
                "runtime.ensure_image:ministackorg/ministack:latest".to_string(),
                "events.emit:IMAGE_VERIFIED".to_string(),
                "runtime.ensure_network:ether-net-sbx-1".to_string(),
                "runtime.start_container:ether-sandbox-sbx-1-ministack".to_string(),
                "events.emit:CONTAINER_STARTED".to_string(),
                "repo.save".to_string(),
                "cloud.wait_until_ready:http://localhost:4566".to_string(),
                "events.emit:HEALTHCHECK_PASSED".to_string(),
                "cloud.ensure_bucket:sbx-bucket".to_string(),
                "cloud.ensure_table:sbx-table".to_string(),
                "cloud.ensure_db_instance:ether-sbx-1-postgres".to_string(),
                "cloud.wait_until_db_available:ether-sbx-1-postgres".to_string(),
                "repo.save".to_string(),
                "events.emit:SEED_COMPLETED".to_string(),
                "repo.save".to_string(),
            ]
        );

        let requests = cloud.captured_rds_requests();
        assert_eq!(requests.len(), 1);
        let request = &requests[0];
        assert_eq!(request.instance_identifier, "ether-sbx-1-postgres");
        assert_eq!(request.engine, DatabaseEngine::Postgres);
        assert_eq!(request.database_port, 5432);
        assert_eq!(request.rds_base_port, 15432);
        assert!(!request.public_endpoint);
        assert_eq!(request.password, "ether-local");
        assert!(request.seed_statements.is_empty());

        let database = record.database.expect("database record");
        assert_eq!(database.engine, DatabaseEngine::Postgres);
        assert_eq!(database.instance_identifier, "ether-sbx-1-postgres");
        assert_eq!(database.host, "127.0.0.1");
        assert_eq!(database.port, 15432);
        assert_eq!(database.database, "ether");
        assert_eq!(database.user, "ether");
        assert_eq!(database.status, "available");
        assert!(!database.init_sql_applied);
    }

    #[test]
    fn up_runs_init_sql_seed_statements_after_rds_available() {
        let calls = CallLog::new();
        let runtime = RecordingRuntime::new(calls.clone());
        let mut repository = RecordingRepository::new(calls.clone());
        let mut events = RecordingEventSink::new(calls.clone());
        let clock = FixedClock::new(1_700_000_000_123);
        let cloud = RecordingCloudProvisioner::new(calls.clone());
        let ministack =
            ministack_config(true, &["s3", "dynamodb"], NestedContainerConfig::default());
        let manifest = manifest_with_postgres(
            ministack,
            postgres_configment(
                None,
                Some("CREATE TABLE t(id int); INSERT INTO t VALUES (1);".to_string()),
                vec!["vector".to_string()],
            ),
        );

        let record = block_on(
            UpUseCase::new(&runtime, &mut repository, &mut events, &clock, &cloud)
                .execute(&manifest),
        )
        .expect("up succeeds");

        let recorded = calls.snapshot();
        let start = recorded
            .iter()
            .position(|call| call == "cloud.ensure_db_instance:ether-sbx-1-postgres")
            .expect("ensure call");
        let tail = &recorded[start..];
        assert_eq!(
            tail,
            &[
                "cloud.ensure_db_instance:ether-sbx-1-postgres".to_string(),
                "cloud.wait_until_db_available:ether-sbx-1-postgres".to_string(),
                "repo.save".to_string(),
                "cloud.execute_db_sql:ether-sbx-1-postgres:CREATE EXTENSION IF NOT EXISTS vector"
                    .to_string(),
                "cloud.execute_db_sql:ether-sbx-1-postgres:CREATE TABLE t(id int)".to_string(),
                "cloud.execute_db_sql:ether-sbx-1-postgres:INSERT INTO t VALUES (1)".to_string(),
                "events.emit:SEED_COMPLETED".to_string(),
                "repo.save".to_string(),
            ]
        );

        let requests = cloud.captured_rds_requests();
        assert_eq!(
            requests[0].seed_statements,
            vec![
                "CREATE EXTENSION IF NOT EXISTS vector".to_string(),
                "CREATE TABLE t(id int)".to_string(),
                "INSERT INTO t VALUES (1)".to_string(),
            ]
        );
        let database = record.database.expect("database record");
        assert!(database.init_sql_applied);
        assert_eq!(database.extensions, vec!["vector".to_string()]);
    }

    #[test]
    fn up_rejects_database_seed_without_full_image_and_non_nested() {
        let calls = CallLog::new();
        let runtime = RecordingRuntime::new(calls.clone());
        let mut repository = RecordingRepository::new(calls.clone());
        let mut events = RecordingEventSink::new(calls.clone());
        let clock = FixedClock::new(1_700_000_000_123);
        let cloud = RecordingCloudProvisioner::new(calls.clone());
        let manifest = manifest_with_postgres(
            ministack_config(false, &["s3"], NestedContainerConfig::default()),
            postgres_configment(None, None, vec!["vector".to_string()]),
        );
        let result = block_on(
            UpUseCase::new(&runtime, &mut repository, &mut events, &clock, &cloud)
                .execute(&manifest),
        );
        assert!(matches!(result, Err(EtherError::InvalidManifest(_))));
        let message = result.expect_err("invalid").to_string();
        assert!(
            message.contains("[cloud.ministack].full_image"),
            "{message}"
        );
        assert!(calls
            .snapshot()
            .iter()
            .all(|call| !call.contains("start_container") && !call.contains("ensure_db_instance")));

        let init_calls = CallLog::new();
        let init_runtime = RecordingRuntime::new(init_calls.clone());
        let mut init_repository = RecordingRepository::new(init_calls.clone());
        let mut init_events = RecordingEventSink::new(init_calls.clone());
        let init_cloud = RecordingCloudProvisioner::new(init_calls.clone());
        let init_manifest = manifest_with_postgres(
            ministack_config(false, &["s3"], NestedContainerConfig::default()),
            postgres_configment(None, Some("SELECT 1".to_string()), Vec::new()),
        );
        let result = block_on(
            UpUseCase::new(
                &init_runtime,
                &mut init_repository,
                &mut init_events,
                &clock,
                &init_cloud,
            )
            .execute(&init_manifest),
        );
        assert!(matches!(result, Err(EtherError::InvalidManifest(_))));
        assert!(result
            .expect_err("invalid")
            .to_string()
            .contains("[cloud.ministack].full_image"));
        assert!(init_calls
            .snapshot()
            .iter()
            .all(|call| !call.contains("start_container") && !call.contains("ensure_db_instance")));

        let nested_calls = CallLog::new();
        let nested_runtime = RecordingRuntime::new(nested_calls.clone());
        let mut nested_repository = RecordingRepository::new(nested_calls.clone());
        let mut nested_events = RecordingEventSink::new(nested_calls.clone());
        let nested_cloud = RecordingCloudProvisioner::new(nested_calls.clone());
        let nested = NestedContainerConfig::new(
            false, 15432, 16379, 14571, false, false, "local", false, false, false,
        )
        .expect("non nested config");
        let manifest = manifest_with_postgres(
            ministack_config(false, &["s3"], nested),
            PostgresConfig::new(true, None, None, None, None).expect("postgres"),
        );
        let result = block_on(
            UpUseCase::new(
                &nested_runtime,
                &mut nested_repository,
                &mut nested_events,
                &clock,
                &nested_cloud,
            )
            .execute(&manifest),
        );
        assert!(matches!(result, Err(EtherError::InvalidManifest(_))));
        let message = result.expect_err("invalid").to_string();
        assert!(message.contains("nested_containers"), "{message}");
        assert!(nested_calls
            .snapshot()
            .iter()
            .all(|call| !call.contains("start_container") && !call.contains("ensure_db_instance")));
    }

    #[test]
    fn up_cleans_up_rds_instance_when_database_provisioning_or_seed_fails() {
        let calls = CallLog::new();
        let runtime = RecordingRuntime::new(calls.clone());
        let mut repository = RecordingRepository::new(calls.clone());
        let mut events = RecordingEventSink::new(calls.clone());
        let clock = FixedClock::new(1_700_000_000_123);
        let cloud = RecordingCloudProvisioner::new(calls.clone())
            .with_rds_ready_error("wait failed for super-secret");
        let manifest = manifest_with_postgres(
            ministack_config(false, &["s3"], NestedContainerConfig::default()),
            postgres_configment(Some("super-secret".to_string()), None, Vec::new()),
        );
        let id = SandboxId::new("sbx-1").expect("id");
        let result = block_on(
            UpUseCase::new(&runtime, &mut repository, &mut events, &clock, &cloud)
                .execute(&manifest),
        );
        assert!(result.is_err());
        let error = result.expect_err("wait failure");
        assert!(!error.to_string().contains("super-secret"));
        let recorded_events = events.events();
        let last = recorded_events.last().expect("last event");
        assert_eq!(last.kind, LifecycleEventKind::SandboxError);
        let detail = last.detail.as_deref().expect("detail");
        assert!(!detail.is_empty());
        assert!(!detail.contains("super-secret"), "{detail}");
        assert!(!detail.contains("DATABASE_URL"), "{detail}");
        let recorded_calls = calls.snapshot();
        for expected in [
            "cloud.delete_db_instance:ether-sbx-1-postgres",
            "runtime.stop_and_remove_container:ether-sandbox-sbx-1-ministack",
            "runtime.remove_network:ether-net-sbx-1",
            "repo.save",
        ] {
            assert!(
                recorded_calls.iter().any(|call| call == expected),
                "missing {expected}: {recorded_calls:?}"
            );
        }
        assert!(!recorded_calls
            .iter()
            .any(|call| call == "events.emit:SEED_COMPLETED"));
        let saved = repository.load(&id).expect("load").expect("saved");
        assert_eq!(saved.state, SandboxState::Failed);

        let sql_calls = CallLog::new();
        let sql_runtime = RecordingRuntime::new(sql_calls.clone());
        let mut sql_repository = RecordingRepository::new(sql_calls.clone());
        let mut sql_events = RecordingEventSink::new(sql_calls.clone());
        let sql_cloud = RecordingCloudProvisioner::new(sql_calls.clone())
            .with_rds_sql_error("seed failed for super-secret");
        let sql_manifest = manifest_with_postgres(
            ministack_config(true, &["s3"], NestedContainerConfig::default()),
            postgres_configment(
                Some("super-secret".to_string()),
                Some("CREATE TABLE t(id int); INSERT INTO t VALUES (1);".to_string()),
                Vec::new(),
            ),
        );
        let result = block_on(
            UpUseCase::new(
                &sql_runtime,
                &mut sql_repository,
                &mut sql_events,
                &clock,
                &sql_cloud,
            )
            .execute(&sql_manifest),
        );
        assert!(result.is_err());
        let error = result.expect_err("sql failure");
        assert!(!error.to_string().contains("super-secret"));
        let recorded_events = sql_events.events();
        let last = recorded_events.last().expect("last event");
        assert_eq!(last.kind, LifecycleEventKind::SandboxError);
        let detail = last.detail.as_deref().expect("detail");
        assert!(!detail.contains("super-secret"), "{detail}");
        assert!(!detail.contains("DATABASE_URL"), "{detail}");
        let recorded_calls = sql_calls.snapshot();
        for expected in [
            "cloud.delete_db_instance:ether-sbx-1-postgres",
            "runtime.stop_and_remove_container:ether-sandbox-sbx-1-ministack",
            "runtime.remove_network:ether-net-sbx-1",
            "repo.save",
        ] {
            assert!(
                recorded_calls.iter().any(|call| call == expected),
                "missing {expected}: {recorded_calls:?}"
            );
        }
        assert!(
            recorded_calls
                .iter()
                .any(|call| call
                    == "cloud.execute_db_sql:ether-sbx-1-postgres:CREATE TABLE t(id int)")
        );
        assert!(!recorded_calls
            .iter()
            .any(|call| call.contains("INSERT INTO t VALUES (1)")));
        assert!(!recorded_calls
            .iter()
            .any(|call| call == "events.emit:SEED_COMPLETED"));
        let saved = sql_repository.load(&id).expect("load").expect("saved");
        assert_eq!(saved.state, SandboxState::Failed);
        let database = saved.database.expect("database record retained");
        assert_eq!(database.status, "failed");
    }
}
