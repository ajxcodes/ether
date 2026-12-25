use std::collections::BTreeMap;

use super::api_gateway::{cleanup_api_gateway, provision_api_gateway};
use super::ecs::{cleanup_ecs, provision_ecs, sweep_ecs_containers};
use super::lambda::{cleanup_lambda, provision_lambda, sweep_lambda_containers};
use super::lifecycle;
use super::nested_cleanup::{
    sweep_nested_resources, verify_nested_cleanup_after_ministack_stop, NestedCleanupTarget,
};
use super::opensearch::{cleanup_opensearch, provision_opensearch, sweep_opensearch_containers};
use super::redaction::{manifest_secret_values, redact_error};
use super::resources::{cleanup_resources, provision_resources};
use crate::domain::{
    managed_labels, memcached_instance_identifier, ministack_container_name,
    ministack_endpoint_url, rds_instance_identifier, redis_instance_identifier,
    sandbox_network_name, CacheEndpoint, CacheEngine, CacheInstanceRecord, CacheProvisionRequest,
    ContainerSpec, EtherError, EtherManifest, EventTargetSource, ExecuteSqlRequest,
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
        let secret_values = manifest_secret_values(manifest);
        let secret_refs: Vec<&str> = secret_values.iter().map(String::as_str).collect();
        let nested = manifest.ministack().nested();
        let database_extensions = manifest
            .services()
            .postgres()
            .map(|postgres| postgres.extensions().to_vec())
            .unwrap_or_default();
        let database_request = match manifest.services().postgres() {
            Some(postgres) if postgres.enabled() => {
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
        let redis_request = match manifest.services().redis() {
            Some(redis) if redis.enabled() => {
                if !nested.nested_containers() {
                    if redis.cluster_mode() {
                        return Err(EtherError::InvalidManifest(
                            "[services.redis].cluster_mode requires [cloud.ministack].nested_containers = true"
                                .to_string(),
                        ));
                    }
                    return Err(EtherError::InvalidManifest(
                        "[services.redis] requires [cloud.ministack].nested_containers = true"
                            .to_string(),
                    ));
                }
                let instance_identifier =
                    redis_instance_identifier(&id, redis.instance_identifier())?;
                let fallback_host_port = cache_fallback_port(nested.elasticache_base_port(), 0)?;
                Some(CacheProvisionRequest {
                    service: redis.engine().service_name().to_string(),
                    instance_identifier,
                    engine: redis.engine(),
                    engine_version: redis.engine_version().to_string(),
                    node_type: redis.node_type().to_string(),
                    port: redis.engine_port(),
                    auth_token: redis.resolved_auth_token().map(str::to_string),
                    local_dummy_credentials: redis.local_dummy_credentials(),
                    transit_encryption_enabled: redis.transit_encryption_enabled(),
                    cluster_mode: redis.cluster_mode(),
                    num_node_groups: redis.num_node_groups(),
                    replicas_per_node_group: redis.replicas_per_node_group(),
                    num_cache_nodes: 1,
                    elasticache_base_port: nested.elasticache_base_port(),
                    fallback_host_port,
                    timeout_ms: manifest.sandbox().startup_timeout_ms(),
                })
            }
            _ => None,
        };
        let memcached_request = match manifest.services().memcached() {
            Some(memcached) if memcached.enabled() => {
                if !nested.nested_containers() {
                    return Err(EtherError::InvalidManifest(
                        "[services.memcached] requires [cloud.ministack].nested_containers = true"
                            .to_string(),
                    ));
                }
                let instance_identifier =
                    memcached_instance_identifier(&id, memcached.instance_identifier())?;
                let slot = if redis_request.is_some() { 1 } else { 0 };
                let fallback_host_port = cache_fallback_port(nested.elasticache_base_port(), slot)?;
                Some(CacheProvisionRequest {
                    service: "memcached".to_string(),
                    instance_identifier,
                    engine: CacheEngine::Memcached,
                    engine_version: memcached.engine_version().to_string(),
                    node_type: memcached.node_type().to_string(),
                    port: memcached.engine_port(),
                    auth_token: None,
                    local_dummy_credentials: true,
                    transit_encryption_enabled: false,
                    cluster_mode: false,
                    num_node_groups: 1,
                    replicas_per_node_group: 0,
                    num_cache_nodes: memcached.num_cache_nodes(),
                    elasticache_base_port: nested.elasticache_base_port(),
                    fallback_host_port,
                    timeout_ms: manifest.sandbox().startup_timeout_ms(),
                })
            }
            _ => None,
        };
        let ecs_config = manifest
            .services()
            .ecs()
            .filter(|ecs| ecs.enabled())
            .cloned();
        if ecs_config.is_some() && !nested.nested_containers() {
            return Err(EtherError::InvalidManifest(
                "[cloud.ministack].nested_containers must be true when [services.ecs] is enabled"
                    .to_string(),
            ));
        }
        let opensearch_config = manifest
            .services()
            .opensearch()
            .filter(|opensearch| opensearch.enabled())
            .cloned();
        if opensearch_config.is_some() && !nested.nested_containers() {
            return Err(EtherError::InvalidManifest(
                "[cloud.ministack].nested_containers must be true when [services.opensearch] is enabled"
                    .to_string(),
            ));
        }
        let lambda_config = manifest
            .services()
            .lambda()
            .filter(|lambda| lambda.enabled())
            .cloned();
        if lambda_config.is_some() && !nested.nested_containers() {
            return Err(EtherError::InvalidManifest(
                "[cloud.ministack].nested_containers must be true when [services.lambda] is enabled"
                    .to_string(),
            ));
        }
        let api_gateway_config = manifest
            .services()
            .api_gateway()
            .filter(|api_gateway| api_gateway.enabled())
            .cloned();
        if let Some(api_gateway) = api_gateway_config.as_ref() {
            if api_gateway
                .routes()
                .iter()
                .any(|route| route.lambda().is_some())
                && !nested.nested_containers()
            {
                return Err(EtherError::InvalidManifest(
                    "[cloud.ministack].nested_containers must be true when [services.api_gateway] has Lambda proxy routes"
                        .to_string(),
                ));
            }
            api_gateway.validate_lambda_references(manifest.services().lambda())?;
        }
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
            &secret_refs,
        )?;

        let mut enabled_services = manifest.ministack().services().to_vec();
        if database_request.is_some() {
            for required in ["rds", "rds-data", "secretsmanager"] {
                if !enabled_services.iter().any(|service| service == required) {
                    enabled_services.push(required.to_string());
                }
            }
        }
        if (redis_request.is_some() || memcached_request.is_some())
            && !enabled_services
                .iter()
                .any(|service| service == "elasticache")
        {
            enabled_services.push("elasticache".to_string());
        }
        let resources = manifest.resources();
        let mut require_service = |required: &str| {
            if !enabled_services.iter().any(|service| service == required) {
                enabled_services.push(required.to_string());
            }
        };
        if !resources.secrets().is_empty() {
            require_service("secretsmanager");
        }
        if !resources.queues().is_empty()
            || !resources.subscriptions().is_empty()
            || resources
                .event_targets()
                .iter()
                .any(|target| matches!(target.source(), EventTargetSource::Queue(_)))
        {
            require_service("sqs");
        }
        if !resources.topics().is_empty() || !resources.subscriptions().is_empty() {
            require_service("sns");
        }
        if !resources.event_buses().is_empty()
            || !resources.event_rules().is_empty()
            || !resources.event_targets().is_empty()
        {
            require_service("eventbridge");
        }
        if ecs_config.is_some() {
            require_service("ecs");
        }
        if opensearch_config.is_some() {
            require_service("opensearch");
        }
        if lambda_config.is_some() {
            require_service("lambda");
        }
        if api_gateway_config.is_some() {
            require_service("apigateway");
        }
        drop(require_service);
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
                Err(error) => {
                    return Err(self.fail_event_redacted(&id, start_ms, error, &secret_refs))
                }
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
                        "OPENSEARCH_DASHBOARDS_BASE_PORT".to_string(),
                        nested.opensearch_dashboards_base_port().to_string(),
                    );
                    env.insert(
                        "OPENSEARCH_DATAPLANE".to_string(),
                        flag_str(manifest.effective_opensearch_dataplane()),
                    );
                    env.insert(
                        "OPENSEARCH_DASHBOARDS".to_string(),
                        flag_str(manifest.effective_opensearch_dashboards()),
                    );
                    env.insert(
                        "LAMBDA_EXECUTOR".to_string(),
                        manifest.effective_lambda_executor().as_str().to_string(),
                    );
                    env.insert(
                        "LAMBDA_STRICT".to_string(),
                        flag_str(manifest.effective_lambda_strict()),
                    );
                    env.insert(
                        "ELASTICACHE_CLUSTER_MODE_REAL".to_string(),
                        flag_str(manifest.effective_elasticache_cluster_mode_real()),
                    );
                    env.insert(
                        "MINISTACK_RDS_PUBLIC_ENDPOINT".to_string(),
                        flag_str(nested.ministack_rds_public_endpoint()),
                    );
                }
                Ok(NestedContainerSupport::Unsupported { warning }) => {
                    if opensearch_config.is_some() || lambda_config.is_some() {
                        let mut services = Vec::new();
                        if opensearch_config.is_some() {
                            services.push("[services.opensearch]");
                        }
                        if lambda_config.is_some() {
                            services.push("[services.lambda]");
                        }
                        let error = EtherError::Runtime(format!(
                            "{} require nested container support with DOCKER_NETWORK for OpenSearch dataplane and Lambda Docker execution; runtime reported: {warning}",
                            services.join(", ")
                        ));
                        return Err(self.fail_event_redacted(&id, start_ms, error, &secret_refs));
                    }
                    if redis_request.is_some() || memcached_request.is_some() {
                        let mut services = Vec::new();
                        if let Some(redis) = &redis_request {
                            services.push(format!("[services.redis] ({})", redis.engine.as_str()));
                        }
                        if memcached_request.is_some() {
                            services.push("[services.memcached]".to_string());
                        }
                        let cluster = redis_request
                            .as_ref()
                            .is_some_and(|request| request.cluster_mode);
                        let requirement = if cluster {
                            "cluster_mode"
                        } else {
                            "cache services"
                        };
                        let error = EtherError::Runtime(format!(
                            "ElastiCache {} require nested container support with DOCKER_NETWORK for {}; runtime reported: {warning}",
                            services.join(", "),
                            requirement
                        ));
                        return Err(self.fail_event_redacted(&id, start_ms, error, &secret_refs));
                    }
                    warnings.push(warning);
                }
            }
        }

        if let Err(error) = self.runtime.ensure_image(image).await {
            return Err(self.fail_event_redacted(&id, start_ms, error, &secret_refs));
        }
        self.emit_event(
            &id,
            LifecycleEventKind::ImageVerified,
            self.clock.now_unix_millis(),
            Some(elapsed_ms(self.clock, start_ms)),
            None,
            &secret_refs,
        )?;

        let network_labels = managed_labels(&id, ROLE_NETWORK);
        let network_id = match self
            .runtime
            .ensure_network(&network_name, &network_labels)
            .await
        {
            Ok(network_id) => network_id,
            Err(error) => return Err(self.fail_event_redacted(&id, start_ms, error, &secret_refs)),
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
            Err(error) => return Err(self.fail_event_redacted(&id, start_ms, error, &secret_refs)),
        };

        let instance = match self.runtime.start_container(&spec).await {
            Ok(instance) => instance,
            Err(error) => {
                let target = NestedCleanupTarget::from_sandbox_id(&id)
                    .with_identifier(container_name.clone())
                    .with_identifier(network_name.clone());
                let _ = sweep_nested_resources(self.runtime, &target).await;
                let _ = self
                    .runtime
                    .stop_and_remove_container(&container_name)
                    .await;
                let _ = self.runtime.remove_network(&network_name).await;
                let _ = verify_nested_cleanup_after_ministack_stop(self.runtime, &target).await;
                return Err(self.fail_event_redacted(&id, start_ms, error, &secret_refs));
            }
        };

        self.emit_event(
            &id,
            LifecycleEventKind::ContainerStarted,
            self.clock.now_unix_millis(),
            Some(elapsed_ms(self.clock, start_ms)),
            None,
            &secret_refs,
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
                &secret_refs,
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
        if phase_error.is_none() && database_request.is_some() {
            let detail = record
                .database
                .as_ref()
                .map(|database| database.event_detail_json());
            if let Err(error) = self.emit_event(
                &id,
                LifecycleEventKind::DatabaseProvisioned,
                self.clock.now_unix_millis(),
                Some(elapsed_ms(self.clock, start_ms)),
                detail,
                &secret_refs,
            ) {
                phase_error = Some(error);
            }
        }
        if phase_error.is_none() {
            if let Some(request) = redis_request.as_ref() {
                if let Err(error) = self
                    .provision_cache_instance(&endpoint, request, &mut record, true)
                    .await
                {
                    phase_error = Some(error);
                }
            }
        }
        if phase_error.is_none() {
            if let Some(request) = memcached_request.as_ref() {
                if let Err(error) = self
                    .provision_cache_instance(&endpoint, request, &mut record, false)
                    .await
                {
                    phase_error = Some(error);
                }
            }
        }
        if phase_error.is_none() && (redis_request.is_some() || memcached_request.is_some()) {
            let mut cache_details = Vec::new();
            if let Some(redis) = record.redis.as_ref() {
                cache_details.push(redis.event_detail_json());
            }
            if let Some(memcached) = record.memcached.as_ref() {
                cache_details.push(memcached.event_detail_json());
            }
            for detail in cache_details {
                if let Err(error) = self.emit_event(
                    &id,
                    LifecycleEventKind::CacheProvisioned,
                    self.clock.now_unix_millis(),
                    Some(elapsed_ms(self.clock, start_ms)),
                    Some(detail),
                    &secret_refs,
                ) {
                    phase_error = Some(error);
                    break;
                }
            }
        }
        if phase_error.is_none() && !manifest.resources().is_empty() {
            if let Err(error) = provision_resources(
                self.cloud,
                &endpoint,
                manifest.resources(),
                &mut record.resources,
            ) {
                phase_error = Some(error);
            } else if let Err(error) = self.repository.save(&record) {
                phase_error = Some(error);
            }
        }
        if phase_error.is_none() && !manifest.resources().is_empty() {
            if let Err(error) = self.emit_event(
                &id,
                LifecycleEventKind::ResourcesProvisioned,
                self.clock.now_unix_millis(),
                Some(elapsed_ms(self.clock, start_ms)),
                Some(record.resources.event_detail_json()),
                &secret_refs,
            ) {
                phase_error = Some(error);
            }
        }
        if phase_error.is_none() {
            if let Some(config) = ecs_config.as_ref() {
                if let Err(error) = provision_ecs(
                    self.cloud,
                    &endpoint,
                    &id,
                    config,
                    &record.resources,
                    &mut record.ecs,
                ) {
                    phase_error = Some(error);
                } else if let Err(error) = self.repository.save(&record) {
                    phase_error = Some(error);
                }
            }
        }
        if phase_error.is_none() && ecs_config.is_some() && !record.ecs.is_empty() {
            if let Err(error) = self.emit_event(
                &id,
                LifecycleEventKind::EcsProvisioned,
                self.clock.now_unix_millis(),
                Some(elapsed_ms(self.clock, start_ms)),
                Some(record.ecs.event_detail_json()),
                &secret_refs,
            ) {
                phase_error = Some(error);
            }
        }
        if phase_error.is_none() {
            if let Some(config) = opensearch_config.as_ref() {
                match provision_opensearch(
                    self.cloud,
                    self.runtime,
                    &endpoint,
                    &id,
                    config,
                    manifest.sandbox().startup_timeout_ms(),
                    nested.opensearch_base_port(),
                    nested.opensearch_dashboards_base_port(),
                    &mut record.opensearch,
                )
                .await
                {
                    Ok(()) => {
                        if let Err(error) = self.repository.save(&record) {
                            phase_error = Some(error);
                        }
                    }
                    Err(error) => phase_error = Some(error),
                }
            }
        }
        if phase_error.is_none() && opensearch_config.is_some() && record.opensearch.is_some() {
            let detail = record
                .opensearch
                .as_ref()
                .map(|record| record.event_detail_json());
            if let Err(error) = self.emit_event(
                &id,
                LifecycleEventKind::OpensearchProvisioned,
                self.clock.now_unix_millis(),
                Some(elapsed_ms(self.clock, start_ms)),
                detail,
                &secret_refs,
            ) {
                phase_error = Some(error);
            }
        }
        if phase_error.is_none() {
            if let Some(config) = lambda_config.as_ref() {
                match provision_lambda(
                    self.cloud,
                    &endpoint,
                    config,
                    manifest.sandbox().startup_timeout_ms(),
                    &mut record.lambda,
                ) {
                    Ok(()) => {
                        if let Err(error) = self.repository.save(&record) {
                            phase_error = Some(error);
                        }
                    }
                    Err(error) => phase_error = Some(error),
                }
            }
        }
        if phase_error.is_none() && lambda_config.is_some() {
            let detail = record.lambda.event_detail_json();
            if let Err(error) = self.emit_event(
                &id,
                LifecycleEventKind::LambdaProvisioned,
                self.clock.now_unix_millis(),
                Some(elapsed_ms(self.clock, start_ms)),
                Some(detail),
                &secret_refs,
            ) {
                phase_error = Some(error);
            }
        }
        if phase_error.is_none() {
            if let Some(config) = api_gateway_config.as_ref() {
                match provision_api_gateway(
                    self.cloud,
                    &endpoint,
                    &id,
                    config,
                    &record.lambda,
                    manifest.sandbox().startup_timeout_ms(),
                    &mut record.api_gateway,
                ) {
                    Ok(()) => {
                        if let Err(error) = self.repository.save(&record) {
                            phase_error = Some(error);
                        }
                    }
                    Err(error) => phase_error = Some(error),
                }
            }
        }
        if phase_error.is_none() && api_gateway_config.is_some() && record.api_gateway.is_some() {
            let detail = record
                .api_gateway
                .as_ref()
                .map(|record| record.event_detail_json());
            if let Err(error) = self.emit_event(
                &id,
                LifecycleEventKind::ApiGatewayProvisioned,
                self.clock.now_unix_millis(),
                Some(elapsed_ms(self.clock, start_ms)),
                detail,
                &secret_refs,
            ) {
                phase_error = Some(error);
            }
        }
        if phase_error.is_none() {
            if let Err(error) = self.emit_event(
                &id,
                LifecycleEventKind::SeedCompleted,
                self.clock.now_unix_millis(),
                Some(elapsed_ms(self.clock, start_ms)),
                None,
                &secret_refs,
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
                    redis_request.as_ref(),
                    memcached_request.as_ref(),
                    &endpoint,
                    &secret_refs,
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

    async fn provision_cache_instance(
        &mut self,
        endpoint: &str,
        request: &CacheProvisionRequest,
        record: &mut SandboxRecord,
        redis: bool,
    ) -> Result<(), EtherError> {
        let _ = self.cloud.ensure_cache_instance(endpoint, request)?;
        let instance = self.cloud.wait_until_cache_available(endpoint, request)?;
        let mut published_ports = Vec::new();
        let mut nested_container_name = None;
        if let Ok(statuses) = self.runtime.list_containers().await {
            for status in statuses {
                if status.name.contains(&request.instance_identifier) {
                    if nested_container_name.is_none() {
                        nested_container_name =
                            Some(status.name.trim_start_matches('/').to_string());
                    }
                    if let Ok(Some(inspected)) = self.runtime.inspect_container(&status.name).await
                    {
                        published_ports.extend(inspected.ports);
                    }
                }
            }
        }
        let resolved = instance.resolve_endpoints(request, &published_ports)?;
        let cache_record = CacheInstanceRecord::from_instance(
            request,
            &instance,
            &resolved,
            nested_container_name,
        );
        if redis {
            record.redis = Some(cache_record);
        } else {
            record.memcached = Some(cache_record);
        }
        self.repository.save(record)?;
        Ok(())
    }

    fn emit_event(
        &mut self,
        id: &SandboxId,
        kind: LifecycleEventKind,
        timestamp_ms: u64,
        duration_ms: Option<u64>,
        detail: Option<String>,
        secrets: &[&str],
    ) -> Result<(), EtherError> {
        lifecycle::emit_redacted(
            self.events,
            id,
            kind,
            timestamp_ms,
            duration_ms,
            detail,
            secrets,
        )
    }

    fn fail_event_redacted(
        &mut self,
        id: &SandboxId,
        start_ms: u64,
        error: EtherError,
        secrets: &[&str],
    ) -> EtherError {
        let sanitized = redact_error(&error, secrets);
        let _ = lifecycle::emit_error_redacted(
            self.events,
            self.clock,
            id,
            start_ms,
            &sanitized,
            secrets,
        );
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
        redis_request: Option<&CacheProvisionRequest>,
        memcached_request: Option<&CacheProvisionRequest>,
        endpoint: &str,
        secret_refs: &[&str],
    ) -> EtherError {
        let failure = self.fail_event_redacted(id, start_ms, error, secret_refs);
        let mut target = NestedCleanupTarget::from_record(&record);
        if let Some(request) = database_request {
            target = target.with_identifier(request.instance_identifier.clone());
        }
        for request in [redis_request, memcached_request].into_iter().flatten() {
            target = target.with_identifier(request.instance_identifier.clone());
        }
        let mut opensearch_domains: Vec<String> = Vec::new();
        if record.opensearch.is_some() || record.api_gateway.is_some() || !record.lambda.is_empty()
        {
            if let Some(api_gateway) = record.api_gateway.as_mut() {
                let _ = cleanup_api_gateway(self.cloud, endpoint, api_gateway, true);
            }
            if !record.lambda.is_empty() {
                let _ = cleanup_lambda(self.cloud, endpoint, &mut record.lambda, true);
            }
            if let Some(opensearch) = record.opensearch.as_mut() {
                opensearch_domains.push(opensearch.domain_name.clone());
                let _ = cleanup_opensearch(self.cloud, endpoint, opensearch, true);
            }
            let _ = sweep_opensearch_containers(self.runtime, id, &opensearch_domains).await;
            let _ = sweep_lambda_containers(self.runtime, id).await;
            if let Some(api_gateway) = record.api_gateway.as_mut() {
                api_gateway.mark_failed();
            }
            record.lambda.mark_failed();
            if let Some(opensearch) = record.opensearch.as_mut() {
                opensearch.mark_failed();
            }
        }
        if !record.ecs.is_empty() {
            let _ = cleanup_ecs(self.cloud, endpoint, &mut record.ecs, true);
            let _ = sweep_ecs_containers(self.runtime, id, &record.ecs).await;
            record.ecs.mark_failed();
        }
        if let Some(request) = database_request {
            let _ = self
                .cloud
                .delete_db_instance(endpoint, &request.instance_identifier);
        }
        for request in [redis_request, memcached_request].into_iter().flatten() {
            let _ = self
                .cloud
                .delete_cache_instance(endpoint, &request.instance_identifier);
        }
        if redis_request.is_some() || memcached_request.is_some() {
            if let Ok(statuses) = self.runtime.list_containers().await {
                for request in [redis_request, memcached_request].into_iter().flatten() {
                    for status in &statuses {
                        if status.name.contains(&request.instance_identifier) {
                            let _ = self.runtime.stop_and_remove_container(&status.name).await;
                        }
                    }
                }
            }
            if let Some(request) = redis_request {
                if record.redis.is_none() {
                    record.redis = Some(failed_cache_record(request));
                }
                if let Some(redis) = record.redis.as_mut() {
                    redis.mark_failed();
                }
            }
            if let Some(request) = memcached_request {
                if record.memcached.is_none() {
                    record.memcached = Some(failed_cache_record(request));
                }
                if let Some(memcached) = record.memcached.as_mut() {
                    memcached.mark_failed();
                }
            }
        }
        if !record.resources.is_empty() {
            let _ = cleanup_resources(self.cloud, endpoint, &mut record.resources, true);
            record.resources.mark_failed();
        }
        let _ = sweep_nested_resources(self.runtime, &target).await;
        let _ = self.runtime.stop_and_remove_container(container_name).await;
        let _ = self.runtime.remove_network(network_name).await;
        let _ = verify_nested_cleanup_after_ministack_stop(self.runtime, &target).await;
        if record.opensearch.is_some() || record.api_gateway.is_some() || !record.lambda.is_empty()
        {
            let _ = sweep_opensearch_containers(self.runtime, id, &opensearch_domains).await;
            let _ = sweep_lambda_containers(self.runtime, id).await;
        }
        if !record.ecs.is_empty() {
            let _ = sweep_ecs_containers(self.runtime, id, &record.ecs).await;
            let _ = cleanup_ecs(self.cloud, endpoint, &mut record.ecs, true);
            record.ecs.mark_failed();
        }
        record.state = SandboxState::Failed;
        if let Some(database) = record.database.as_mut() {
            database.status = "failed".to_string();
        }
        record.updated_at_unix_secs = Some(self.clock.now_unix_secs());
        let _ = self.repository.save(&record);
        failure
    }
}

fn cache_fallback_port(base_port: u16, slot: u16) -> Result<u16, EtherError> {
    let port = u32::from(base_port) + u32::from(slot);
    if port > u32::from(u16::MAX) {
        return Err(EtherError::InvalidManifest(format!(
            "[cloud.ministack].elasticache_base_port + {slot} exceeds 65535 (got {base_port})"
        )));
    }
    Ok(port as u16)
}

fn failed_cache_record(request: &CacheProvisionRequest) -> CacheInstanceRecord {
    let endpoint = CacheEndpoint::new("127.0.0.1", request.fallback_host_port);
    CacheInstanceRecord {
        service: request.service.clone(),
        engine: request.engine,
        engine_version: request.engine_version.clone(),
        node_type: request.node_type.clone(),
        instance_identifier: request.instance_identifier.clone(),
        host: endpoint.host.clone(),
        port: endpoint.port,
        endpoints: vec![endpoint],
        cluster_mode: request.cluster_mode,
        cluster_endpoints: Vec::new(),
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
        auth_token_enabled: request.auth_token.is_some(),
        transit_encryption_enabled: request.transit_encryption_enabled,
        status: "failed".to_string(),
        nested_container_name: None,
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
            ("OPENSEARCH_DASHBOARDS_BASE_PORT", "15601"),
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
                "events.emit:DATABASE_PROVISIONED".to_string(),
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
                "events.emit:DATABASE_PROVISIONED".to_string(),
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

    use crate::domain::{ContainerStatus, MemcachedConfig, RedisConfig};

    fn services_redis(redis: RedisConfig) -> ServicesConfig {
        ServicesConfig::new(None, Some(redis))
    }

    fn services_both() -> ServicesConfig {
        ServicesConfig::new(
            None,
            Some(RedisConfig::new(true, None, None).expect("redis")),
        )
        .with_memcached(Some(MemcachedConfig::new(true, None).expect("memcached")))
    }

    fn manifest_with_cache_services(
        init_buckets: Vec<String>,
        init_tables: Vec<String>,
        services: ServicesConfig,
    ) -> EtherManifest {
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
                .expect("ministack config")
                .with_nested(NestedContainerConfig::default()),
            ),
            services,
            None,
        )
    }

    #[test]
    fn up_provisions_redis_and_memcached_in_order_and_persists_cache_records() {
        let calls = CallLog::new();
        let runtime = RecordingRuntime::new(calls.clone());
        let mut repository = RecordingRepository::new(calls.clone());
        let mut events = RecordingEventSink::new(calls.clone());
        let clock = FixedClock::new(1_700_000_000_123);
        let cloud = RecordingCloudProvisioner::new(calls.clone());
        let manifest = manifest_with_cache_services(
            vec!["sbx-bucket".to_string()],
            vec!["sbx-table".to_string()],
            services_both(),
        );

        let record = block_on(
            UpUseCase::new(&runtime, &mut repository, &mut events, &clock, &cloud)
                .execute(&manifest),
        )
        .expect("up succeeds");

        let recorded = calls.snapshot();
        let table_position = recorded
            .iter()
            .position(|call| call == "cloud.ensure_table:sbx-table")
            .expect("table call");
        assert_eq!(
            &recorded[table_position + 1..],
            &[
                "cloud.ensure_cache_instance:ether-sbx-1-redis".to_string(),
                "cloud.wait_until_cache_available:ether-sbx-1-redis".to_string(),
                "runtime.list_containers".to_string(),
                "repo.save".to_string(),
                "cloud.ensure_cache_instance:ether-sbx-1-memcached".to_string(),
                "cloud.wait_until_cache_available:ether-sbx-1-memcached".to_string(),
                "runtime.list_containers".to_string(),
                "repo.save".to_string(),
                "events.emit:CACHE_PROVISIONED".to_string(),
                "events.emit:CACHE_PROVISIONED".to_string(),
                "events.emit:SEED_COMPLETED".to_string(),
                "repo.save".to_string(),
            ]
        );

        let requests = cloud.captured_cache_requests();
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[0].engine, CacheEngine::Redis);
        assert_eq!(requests[0].port, 6379);
        assert_eq!(requests[0].fallback_host_port, 16379);
        assert_eq!(requests[0].num_cache_nodes, 1);
        assert!(!requests[0].cluster_mode);
        assert_eq!(requests[1].engine, CacheEngine::Memcached);
        assert_eq!(requests[1].port, 11211);
        assert_eq!(requests[1].fallback_host_port, 16380);
        assert_eq!(requests[1].num_cache_nodes, 1);
        assert!(!requests[1].cluster_mode);

        let redis = record.redis.expect("redis record");
        assert_eq!(redis.host, "127.0.0.1");
        assert_eq!(redis.port, 16379);
        assert_eq!(redis.status, "available");
        let memcached = record.memcached.expect("memcached record");
        assert_eq!(memcached.host, "127.0.0.1");
        assert_eq!(memcached.port, 16380);
        assert_eq!(memcached.status, "available");

        let spec = runtime.captured_spec().expect("captured spec");
        assert_eq!(
            spec.env.get("ELASTICACHE_BASE_PORT").map(String::as_str),
            Some("16379")
        );
        assert!(spec
            .env
            .get("SERVICES")
            .is_some_and(|services| services.contains("elasticache")));
    }

    #[test]
    fn up_uses_published_host_port_from_nested_cache_container() {
        let calls = CallLog::new();
        let nested_name = "ministack-elasticache-ether-sbx-1-redis";
        let inspected = ContainerStatus::new("nested-1", nested_name, true, "running", None)
            .with_details(None, vec![PortBinding::new(6379, 16400)]);
        let runtime = RecordingRuntime::new(calls.clone())
            .with_list_containers(vec![ContainerStatus::new(
                "nested-1",
                nested_name,
                true,
                "running",
                None,
            )])
            .with_inspect(Some(inspected));
        let mut repository = RecordingRepository::new(calls.clone());
        let mut events = RecordingEventSink::new(calls.clone());
        let clock = FixedClock::new(1_700_000_000_123);
        let cloud = RecordingCloudProvisioner::new(calls.clone());
        let manifest = manifest_with_cache_services(
            Vec::new(),
            Vec::new(),
            services_redis(RedisConfig::new(true, None, None).expect("redis")),
        );

        let record = block_on(
            UpUseCase::new(&runtime, &mut repository, &mut events, &clock, &cloud)
                .execute(&manifest),
        )
        .expect("up succeeds");
        let redis = record.redis.expect("redis record");
        assert_eq!(redis.host, "127.0.0.1");
        assert_eq!(redis.port, 16400);
        assert_eq!(redis.nested_container_name.as_deref(), Some(nested_name));
        let recorded = calls.snapshot();
        assert!(recorded.contains(&"runtime.list_containers".to_string()));
        assert!(recorded.contains(&format!("runtime.inspect_container:{nested_name}")));

        let fallback_calls = CallLog::new();
        let fallback_runtime = RecordingRuntime::new(fallback_calls.clone());
        let mut fallback_repository = RecordingRepository::new(fallback_calls.clone());
        let mut fallback_events = RecordingEventSink::new(fallback_calls.clone());
        let fallback_cloud = RecordingCloudProvisioner::new(fallback_calls.clone());
        let record = block_on(
            UpUseCase::new(
                &fallback_runtime,
                &mut fallback_repository,
                &mut fallback_events,
                &clock,
                &fallback_cloud,
            )
            .execute(&manifest),
        )
        .expect("fallback up succeeds");
        assert_eq!(record.redis.expect("redis").port, 16379);
        assert!(!fallback_calls
            .snapshot()
            .iter()
            .any(|call| call.starts_with("runtime.inspect_container")));
    }

    #[test]
    fn up_provisions_cluster_mode_redis_and_sets_cluster_env() {
        let calls = CallLog::new();
        let runtime = RecordingRuntime::new(calls.clone());
        let mut repository = RecordingRepository::new(calls.clone());
        let mut events = RecordingEventSink::new(calls.clone());
        let clock = FixedClock::new(1_700_000_000_123);
        let cloud = RecordingCloudProvisioner::new(calls.clone());
        let redis = RedisConfig::from_parts(
            true,
            None,
            None,
            "redis",
            None,
            None,
            None,
            None,
            false,
            true,
            Some(3),
            Some(1),
        )
        .expect("cluster redis");
        let manifest = manifest_with_cache_services(Vec::new(), Vec::new(), services_redis(redis));

        let record = block_on(
            UpUseCase::new(&runtime, &mut repository, &mut events, &clock, &cloud)
                .execute(&manifest),
        )
        .expect("cluster up succeeds");
        let requests = cloud.captured_cache_requests();
        assert_eq!(requests.len(), 1);
        assert!(requests[0].cluster_mode);
        assert_eq!(requests[0].num_node_groups, 3);
        assert_eq!(requests[0].replicas_per_node_group, 1);
        assert_eq!(requests[0].engine, CacheEngine::Redis);

        let spec = runtime.captured_spec().expect("captured spec");
        for (key, value) in [
            ("DOCKER_NETWORK", "ether-net-sbx-1"),
            ("ELASTICACHE_CLUSTER_MODE_REAL", "1"),
            ("ELASTICACHE_BASE_PORT", "16379"),
        ] {
            assert_eq!(spec.env.get(key).map(String::as_str), Some(value));
        }
        assert!(spec
            .env
            .get("SERVICES")
            .is_some_and(|services| services.contains("elasticache")));
        let redis = record.redis.expect("redis record");
        assert!(redis.cluster_mode);
        assert_eq!(redis.cluster_endpoints.len(), 3);
        assert_eq!(redis.host, "172.18.0.10");
        assert_eq!(redis.port, 6379);
    }

    #[test]
    fn up_rejects_cache_configuration_without_nested_containers_and_cluster_fallback() {
        let nested = NestedContainerConfig::new(
            false, 15432, 16379, 14571, false, false, "local", false, false, false,
        )
        .expect("non-nested config");
        let cluster_redis = RedisConfig::from_parts(
            true,
            None,
            None,
            "redis",
            None,
            None,
            None,
            None,
            false,
            true,
            Some(3),
            None,
        )
        .expect("cluster redis");
        let manifest = manifest_with_ministack(ministack_config(false, &["s3"], nested.clone()))
            .with_services_for_test(Some(cluster_redis));
        let calls = CallLog::new();
        let runtime = RecordingRuntime::new(calls.clone());
        let mut repository = RecordingRepository::new(calls.clone());
        let mut events = RecordingEventSink::new(calls.clone());
        let clock = FixedClock::new(1_700_000_000_123);
        let cloud = RecordingCloudProvisioner::new(calls.clone());
        let result = block_on(
            UpUseCase::new(&runtime, &mut repository, &mut events, &clock, &cloud)
                .execute(&manifest),
        );
        assert!(matches!(result, Err(EtherError::InvalidManifest(_))));
        let message = result.expect_err("invalid").to_string();
        assert!(message.contains("cluster_mode"), "{message}");
        assert!(message.contains("nested_containers"), "{message}");
        assert!(events.events().is_empty());
        assert!(calls
            .snapshot()
            .iter()
            .all(|call| !call.contains("start_container") && !call.contains("cache_instance")));

        let memcached_manifest = manifest_with_cache_services(
            Vec::new(),
            Vec::new(),
            ServicesConfig::new(None, None)
                .with_memcached(Some(MemcachedConfig::new(true, None).expect("memcached"))),
        );
        let memcached_manifest = EtherManifest::new(
            memcached_manifest.sandbox().clone(),
            CloudConfig::new(ministack_config(false, &["s3"], nested)),
            memcached_manifest.services().clone(),
            None,
        );
        let memcached_calls = CallLog::new();
        let memcached_runtime = RecordingRuntime::new(memcached_calls.clone());
        let mut memcached_repository = RecordingRepository::new(memcached_calls.clone());
        let mut memcached_events = RecordingEventSink::new(memcached_calls.clone());
        let memcached_cloud = RecordingCloudProvisioner::new(memcached_calls.clone());
        let result = block_on(
            UpUseCase::new(
                &memcached_runtime,
                &mut memcached_repository,
                &mut memcached_events,
                &clock,
                &memcached_cloud,
            )
            .execute(&memcached_manifest),
        );
        assert!(matches!(result, Err(EtherError::InvalidManifest(_))));
        let message = result.expect_err("invalid").to_string();
        assert!(message.contains("nested_containers"), "{message}");
        assert!(memcached_events.events().is_empty());
        assert!(memcached_calls
            .snapshot()
            .iter()
            .all(|call| !call.contains("start_container") && !call.contains("cache_instance")));

        let unsupported_calls = CallLog::new();
        let unsupported_runtime = RecordingRuntime::new(unsupported_calls.clone())
            .with_unsupported_nested("unsupported nested runtime");
        let mut unsupported_repository = RecordingRepository::new(unsupported_calls.clone());
        let mut unsupported_events = RecordingEventSink::new(unsupported_calls.clone());
        let unsupported_cloud = RecordingCloudProvisioner::new(unsupported_calls.clone());
        let cluster_redis = RedisConfig::from_parts(
            true,
            None,
            None,
            "redis",
            None,
            None,
            None,
            None,
            false,
            true,
            Some(3),
            None,
        )
        .expect("cluster redis");
        let manifest =
            manifest_with_cache_services(Vec::new(), Vec::new(), services_redis(cluster_redis));
        let result = block_on(
            UpUseCase::new(
                &unsupported_runtime,
                &mut unsupported_repository,
                &mut unsupported_events,
                &clock,
                &unsupported_cloud,
            )
            .execute(&manifest),
        );
        assert!(result.is_err());
        let message = result.expect_err("unsupported nested").to_string();
        assert!(message.contains("DOCKER_NETWORK"), "{message}");
        assert!(message.contains("cluster_mode"), "{message}");
        assert!(unsupported_calls
            .snapshot()
            .iter()
            .all(|call| !call.contains("start_container") && !call.contains("cache_instance")));
    }

    trait WithServicesForTest {
        fn with_services_for_test(self, redis: Option<RedisConfig>) -> Self;
    }

    impl WithServicesForTest for EtherManifest {
        fn with_services_for_test(self, redis: Option<RedisConfig>) -> Self {
            let sandbox = self.sandbox().clone();
            let cloud = self.cloud().clone();
            EtherManifest::new(sandbox, cloud, ServicesConfig::new(None, redis), None)
        }
    }

    #[test]
    fn up_cleans_up_cache_instances_and_redacts_auth_token_on_failure() {
        let calls = CallLog::new();
        let runtime = RecordingRuntime::new(calls.clone());
        let mut repository = RecordingRepository::new(calls.clone());
        let mut events = RecordingEventSink::new(calls.clone());
        let clock = FixedClock::new(1_700_000_000_123);
        let cloud = RecordingCloudProvisioner::new(calls.clone())
            .with_cache_ready_error("wait failed for super-secret-token");
        let redis = RedisConfig::from_parts(
            true,
            None,
            None,
            "redis",
            None,
            None,
            None,
            Some("super-secret-token".to_string()),
            true,
            false,
            None,
            None,
        )
        .expect("redis auth");
        let manifest = manifest_with_cache_services(Vec::new(), Vec::new(), services_redis(redis));
        let id = SandboxId::new("sbx-1").expect("id");

        let result = block_on(
            UpUseCase::new(&runtime, &mut repository, &mut events, &clock, &cloud)
                .execute(&manifest),
        );
        assert!(result.is_err());
        let error = result.expect_err("wait failure");
        assert!(!error.to_string().contains("super-secret-token"));
        let recorded_events = events.events();
        let last = recorded_events.last().expect("last event");
        assert_eq!(last.kind, LifecycleEventKind::SandboxError);
        let detail = last.detail.as_deref().expect("detail");
        assert!(!detail.is_empty());
        assert!(!detail.contains("super-secret-token"), "{detail}");
        assert!(!detail.contains("REDIS_URL"), "{detail}");
        let recorded_calls = calls.snapshot();
        for expected in [
            "cloud.delete_cache_instance:ether-sbx-1-redis",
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
        let redis = saved.redis.expect("failed redis record");
        assert_eq!(redis.status, "failed");

        let memcached_calls = CallLog::new();
        let memcached_runtime = RecordingRuntime::new(memcached_calls.clone());
        let mut memcached_repository = RecordingRepository::new(memcached_calls.clone());
        let mut memcached_events = RecordingEventSink::new(memcached_calls.clone());
        let memcached_cloud = RecordingCloudProvisioner::new(memcached_calls.clone())
            .with_cache_ready_error("wait failed for memcached");
        let manifest = manifest_with_cache_services(
            Vec::new(),
            Vec::new(),
            ServicesConfig::new(None, None)
                .with_memcached(Some(MemcachedConfig::new(true, None).expect("memcached"))),
        );
        let result = block_on(
            UpUseCase::new(
                &memcached_runtime,
                &mut memcached_repository,
                &mut memcached_events,
                &clock,
                &memcached_cloud,
            )
            .execute(&manifest),
        );
        assert!(result.is_err());
        let recorded_calls = memcached_calls.snapshot();
        assert!(recorded_calls
            .iter()
            .any(|call| call == "cloud.delete_cache_instance:ether-sbx-1-memcached"));
        assert!(recorded_calls
            .iter()
            .any(|call| call == "runtime.remove_network:ether-net-sbx-1"));
        let saved = memcached_repository
            .load(&id)
            .expect("load")
            .expect("saved");
        assert_eq!(saved.state, SandboxState::Failed);
        assert_eq!(
            saved.memcached.expect("failed memcached record").status,
            "failed"
        );
    }

    use crate::domain::ResourcesConfig;

    fn resources_config() -> ResourcesConfig {
        use crate::domain::{
            EventBusConfig, EventRuleConfig, EventRuleState, EventTargetConfig, EventTargetSource,
            QueueConfig, SecretConfig, SubscriptionConfig, TopicConfig,
        };
        let z_dlq =
            QueueConfig::from_parts("z-dlq", false, false, None, None, None, None, None, None)
                .expect("dlq");
        let a_queue = QueueConfig::from_parts(
            "a-queue",
            false,
            false,
            Some(45),
            None,
            None,
            None,
            Some("z-dlq".to_string()),
            None,
        )
        .expect("queue");
        ResourcesConfig::new(
            vec![
                SecretConfig::new("app/custom", None, "super-secret-custom").expect("secret"),
                SecretConfig::new("app/env", None, "env-secret-value").expect("secret"),
            ],
            vec![a_queue, z_dlq],
            vec![TopicConfig::new("smoke-topic").expect("topic")],
            vec![SubscriptionConfig::new("smoke-topic", "a-queue", true).expect("subscription")],
            vec![EventBusConfig::new("smoke-bus").expect("bus")],
            vec![EventRuleConfig::new(
                "smoke-bus",
                "smoke-rule",
                "{\"source\":[\"test\"]}",
                EventRuleState::Enabled,
                None,
            )
            .expect("rule")],
            vec![EventTargetConfig::new(
                "smoke-bus",
                "smoke-rule",
                "smoke-target",
                EventTargetSource::Queue("a-queue".to_string()),
                Some("{\"constant\":true}".to_string()),
            )
            .expect("target")],
        )
        .expect("resources config")
    }

    fn manifest_with_resources() -> EtherManifest {
        manifest_with_ministack(ministack_config(
            false,
            &["s3", "dynamodb"],
            NestedContainerConfig::default(),
        ))
        .with_resources(resources_config())
    }

    #[test]
    fn up_provisions_messaging_resources_in_dependency_order_and_emits_resource_event() {
        let calls = CallLog::new();
        let runtime = RecordingRuntime::new(calls.clone());
        let mut repository = RecordingRepository::new(calls.clone());
        let mut events = RecordingEventSink::new(calls.clone());
        let clock = FixedClock::new(1_700_000_000_123);
        let cloud = RecordingCloudProvisioner::new(calls.clone());
        let manifest = manifest_with_resources();

        let record = block_on(
            UpUseCase::new(&runtime, &mut repository, &mut events, &clock, &cloud)
                .execute(&manifest),
        )
        .expect("up succeeds");
        let recorded_calls = calls.snapshot();
        let cache_position = recorded_calls
            .iter()
            .position(|call| call.starts_with("cloud.wait_until_ready"))
            .expect("wait ready");
        let provision_position = recorded_calls
            .iter()
            .position(|call| call == "cloud.ensure_secret:app/custom")
            .expect("first secret");
        let provisioned_event_position = recorded_calls
            .iter()
            .position(|call| call == "events.emit:RESOURCES_PROVISIONED")
            .expect("resources event");
        let seed_position = recorded_calls
            .iter()
            .position(|call| call == "events.emit:SEED_COMPLETED")
            .expect("seed event");
        assert!(cache_position < provision_position, "{recorded_calls:?}");
        assert!(
            provision_position < provisioned_event_position,
            "{recorded_calls:?}"
        );
        assert!(
            provisioned_event_position < seed_position,
            "{recorded_calls:?}"
        );

        let resource_calls: Vec<&str> = recorded_calls
            .iter()
            .map(String::as_str)
            .filter(|call| {
                call.starts_with("cloud.ensure_secret")
                    || call.starts_with("cloud.ensure_queue")
                    || call.starts_with("cloud.ensure_topic")
                    || call.starts_with("cloud.ensure_subscription")
                    || call.starts_with("cloud.ensure_event_bus")
                    || call.starts_with("cloud.ensure_event_rule")
                    || call.starts_with("cloud.ensure_event_target")
            })
            .collect();
        assert_eq!(
            resource_calls,
            vec![
                "cloud.ensure_secret:app/custom",
                "cloud.ensure_secret:app/env",
                "cloud.ensure_queue:z-dlq",
                "cloud.ensure_queue:a-queue",
                "cloud.ensure_topic:smoke-topic",
                "cloud.ensure_subscription:smoke-topic->a-queue",
                "cloud.ensure_event_bus:smoke-bus",
                "cloud.ensure_event_rule:smoke-bus/smoke-rule",
                "cloud.ensure_event_target:smoke-bus/smoke-rule/smoke-target",
            ]
        );
        let queue_requests = cloud.captured_queue_requests();
        assert_eq!(queue_requests[0].name, "z-dlq");
        assert_eq!(queue_requests[1].name, "a-queue");
        assert_eq!(
            queue_requests[1].dead_letter_queue_arn.as_deref(),
            Some("arn:aws:sqs:us-east-1:000000000000:z-dlq")
        );
        assert_eq!(queue_requests[1].max_receive_count, Some(5));
        assert_eq!(queue_requests[1].visibility_timeout_seconds, 45);
        let subscription_requests = cloud.captured_subscription_requests();
        assert_eq!(
            subscription_requests[0].topic_arn,
            "arn:aws:sns:us-east-1:000000000000:smoke-topic"
        );
        assert_eq!(
            subscription_requests[0].queue_arn,
            "arn:aws:sqs:us-east-1:000000000000:a-queue"
        );
        let target_requests = cloud.captured_event_target_requests();
        assert_eq!(
            target_requests[0].target_arn,
            "arn:aws:sqs:us-east-1:000000000000:a-queue"
        );
        assert_eq!(
            target_requests[0].input.as_deref(),
            Some("{\"constant\":true}")
        );

        let spec = runtime.captured_spec().expect("captured spec");
        assert_eq!(
            spec.env.get("SERVICES").map(String::as_str),
            Some("s3,dynamodb,secretsmanager,sqs,sns,eventbridge")
        );
        let recorded_events = events.events();
        let provisioned = recorded_events
            .iter()
            .find(|event| event.kind == LifecycleEventKind::ResourcesProvisioned)
            .expect("resources provisioned event");
        assert_eq!(
            provisioned.detail.as_deref(),
            Some(record.resources.event_detail_json().as_str())
        );
        assert!(
            recorded_events
                .iter()
                .position(|event| event.kind == LifecycleEventKind::ResourcesProvisioned)
                < recorded_events
                    .iter()
                    .position(|event| event.kind == LifecycleEventKind::SeedCompleted)
        );
        assert_eq!(record.resources.secrets.len(), 2);
        assert!(record
            .resources
            .secrets
            .iter()
            .all(|secret| secret.status == "available"));
        assert!(record
            .resources
            .queues
            .iter()
            .all(|queue| queue.status == "available"));
        for event in &recorded_events {
            if let Some(detail) = &event.detail {
                assert!(!detail.contains("super-secret-custom"), "{detail}");
                assert!(!detail.contains("env-secret-value"), "{detail}");
            }
        }
        let serialized = format!("{:?}", record.resources);
        assert!(!serialized.contains("super-secret-custom"));
        assert!(!serialized.contains("env-secret-value"));
    }

    #[test]
    fn up_cleans_up_partial_messaging_resources_in_reverse_order_and_redacts_secret_on_failure() {
        let calls = CallLog::new();
        let runtime = RecordingRuntime::new(calls.clone());
        let mut repository = RecordingRepository::new(calls.clone());
        let mut events = RecordingEventSink::new(calls.clone());
        let clock = FixedClock::new(1_700_000_000_123);
        let cloud = RecordingCloudProvisioner::new(calls.clone()).with_resource_ensure_error(
            "event_target:smoke-bus/smoke-rule/smoke-target",
            "target failed echoing super-secret-custom and env-secret-value",
        );
        let manifest = manifest_with_resources();

        let result = block_on(
            UpUseCase::new(&runtime, &mut repository, &mut events, &clock, &cloud)
                .execute(&manifest),
        );
        let error = result.expect_err("up fails");
        let message = error.to_string();
        assert!(message.contains("<redacted>"), "{message}");
        assert!(!message.contains("super-secret-custom"), "{message}");
        assert!(!message.contains("env-secret-value"), "{message}");
        let recorded_events = events.events();
        assert!(!recorded_events
            .iter()
            .any(|event| event.kind == LifecycleEventKind::ResourcesProvisioned));
        assert!(!recorded_events
            .iter()
            .any(|event| event.kind == LifecycleEventKind::SeedCompleted));
        let last = recorded_events.last().expect("last event");
        assert_eq!(last.kind, LifecycleEventKind::SandboxError);
        let detail = last.detail.as_deref().expect("error detail");
        assert!(detail.contains("<redacted>"), "{detail}");
        assert!(!detail.contains("super-secret-custom"), "{detail}");
        assert!(!detail.contains("env-secret-value"), "{detail}");

        let recorded_calls = calls.snapshot();
        let delete_calls: Vec<&str> = recorded_calls
            .iter()
            .map(String::as_str)
            .filter(|call| {
                call.starts_with("cloud.delete_event_target")
                    || call.starts_with("cloud.delete_event_rule")
                    || call.starts_with("cloud.delete_event_bus")
                    || call.starts_with("cloud.delete_subscription")
                    || call.starts_with("cloud.delete_topic")
                    || call.starts_with("cloud.delete_queue")
                    || call.starts_with("cloud.delete_secret")
            })
            .collect();
        assert_eq!(
            delete_calls,
            vec![
                "cloud.delete_event_rule:smoke-bus/smoke-rule",
                "cloud.delete_event_bus:smoke-bus",
                "cloud.delete_subscription:arn:aws:sns:us-east-1:000000000000:smoke-topic:a-queue",
                "cloud.delete_topic:arn:aws:sns:us-east-1:000000000000:smoke-topic",
                "cloud.delete_queue:http://localhost:4566/000000000000/a-queue",
                "cloud.delete_queue:http://localhost:4566/000000000000/z-dlq",
                "cloud.delete_secret:app/env",
                "cloud.delete_secret:app/custom",
            ]
        );
        assert!(recorded_calls
            .iter()
            .any(|call| call == "runtime.stop_and_remove_container:ether-sandbox-sbx-1-ministack"));
        assert!(recorded_calls
            .iter()
            .any(|call| call == "runtime.remove_network:ether-net-sbx-1"));
        let id = SandboxId::new("sbx-1").expect("id");
        let saved = repository.load(&id).expect("load").expect("failed record");
        assert_eq!(saved.state, SandboxState::Failed);
        assert!(saved
            .resources
            .secrets
            .iter()
            .all(|secret| secret.status == "deleted"));
        assert!(saved
            .resources
            .queues
            .iter()
            .all(|queue| queue.status == "deleted"));

        let secret_calls = CallLog::new();
        let secret_runtime = RecordingRuntime::new(secret_calls.clone());
        let mut secret_repository = RecordingRepository::new(secret_calls.clone());
        let mut secret_events = RecordingEventSink::new(secret_calls.clone());
        let secret_cloud = RecordingCloudProvisioner::new(secret_calls.clone())
            .with_resource_ensure_error("secret:app/custom", "leak super-secret-custom");
        let result = block_on(
            UpUseCase::new(
                &secret_runtime,
                &mut secret_repository,
                &mut secret_events,
                &clock,
                &secret_cloud,
            )
            .execute(&manifest),
        );
        let error = result.expect_err("secret failure");
        assert!(error.to_string().contains("<redacted>"), "{error}");
        assert!(
            !error.to_string().contains("super-secret-custom"),
            "{error}"
        );
        let recorded_events = secret_events.events();
        let last = recorded_events.last().expect("error event");
        assert_eq!(last.kind, LifecycleEventKind::SandboxError);
        let detail = last.detail.as_deref().expect("detail");
        assert!(detail.contains("<redacted>"), "{detail}");
        assert!(!detail.contains("super-secret-custom"), "{detail}");
        assert!(!recorded_events.iter().any(|event| event.kind
            == LifecycleEventKind::ResourcesProvisioned
            || event.kind == LifecycleEventKind::SeedCompleted));
    }

    fn ecs_manifest(
        services: &[&str],
        nested: bool,
        ecs: crate::domain::EcsConfig,
        with_secret: bool,
    ) -> EtherManifest {
        let nested_config = NestedContainerConfig::new(
            nested, 15432, 16379, 14571, false, false, "local", false, false, false,
        )
        .expect("nested");
        let ministack = MiniStackConfig::new(
            true,
            "ministackorg/ministack:latest",
            i64::from(MINISTACK_CONTAINER_PORT),
            services.iter().map(|item| (*item).to_string()).collect(),
            Vec::new(),
            Vec::new(),
        )
        .expect("ministack")
        .with_nested(nested_config);
        let resources = if with_secret {
            crate::domain::ResourcesConfig::new(
                vec![
                    crate::domain::SecretConfig::new("app/known", None, "secret-value")
                        .expect("secret"),
                ],
                Vec::new(),
                Vec::new(),
                Vec::new(),
                Vec::new(),
                Vec::new(),
                Vec::new(),
            )
            .expect("resources")
        } else {
            crate::domain::ResourcesConfig::default()
        };
        EtherManifest::new(
            SandboxConfig::new("sbx-1", false, 5000).expect("sandbox"),
            CloudConfig::new(ministack),
            ServicesConfig::new(None, None).with_ecs(Some(ecs)),
            None,
        )
        .with_resources(resources)
    }

    fn sample_ecs_config() -> crate::domain::EcsConfig {
        use crate::domain::{
            EcsConfig, EcsContainerConfig, EcsHealthCheckConfig, EcsTaskDefinitionConfig,
        };
        let mut env = BTreeMap::new();
        env.insert("B".to_string(), "value-b".to_string());
        env.insert("A".to_string(), "value-a".to_string());
        let mut secrets = BTreeMap::new();
        secrets.insert("KNOWN".to_string(), "app/known".to_string());
        let alpha_container = EcsContainerConfig::from_parts(
            "worker",
            "redis:7-alpine",
            vec![
                "redis-server".to_string(),
                "--save".to_string(),
                String::new(),
            ],
            env,
            secrets,
            vec![18081, 6379],
            true,
            Some(
                EcsHealthCheckConfig::new(
                    vec!["CMD-SHELL".to_string(), "true".to_string()],
                    Some(10),
                    Some(2),
                    Some(4),
                    Some(1),
                )
                .expect("health"),
            ),
        )
        .expect("alpha container");
        let beta_container = EcsContainerConfig::from_parts(
            "web",
            "redis:7-alpine",
            Vec::new(),
            BTreeMap::new(),
            BTreeMap::new(),
            vec![18080],
            true,
            None,
        )
        .expect("beta container");
        let alpha = EcsTaskDefinitionConfig::from_parts(
            "alpha",
            Some("run".to_string()),
            Some(1),
            None,
            Some(256),
            Some(512),
            vec![alpha_container],
        )
        .expect("alpha");
        let beta = EcsTaskDefinitionConfig::from_parts(
            "beta",
            Some("service".to_string()),
            Some(1),
            None,
            None,
            None,
            vec![beta_container],
        )
        .expect("beta");
        EcsConfig::new(true, None, Vec::new(), Vec::new(), vec![beta, alpha]).expect("ecs config")
    }

    #[test]
    fn up_provisions_ecs_in_deterministic_order_and_emits_ecs_provisioned() {
        use crate::domain::{EcsContainerDefinitionRequest, EcsLaunchRequest};
        let calls = CallLog::new();
        let runtime = RecordingRuntime::new(calls.clone());
        let mut repository = RecordingRepository::new(calls.clone());
        let mut events = RecordingEventSink::new(calls.clone());
        let clock = FixedClock::new(1_700_000_000_123);
        let cloud = RecordingCloudProvisioner::new(calls.clone());
        let manifest = ecs_manifest(&["s3", "dynamodb"], true, sample_ecs_config(), true);
        let record = block_on(
            UpUseCase::new(&runtime, &mut repository, &mut events, &clock, &cloud)
                .execute(&manifest),
        )
        .expect("up succeeds with ecs");

        let logged = calls.snapshot();
        let position = |needle: &str| {
            logged
                .iter()
                .position(|call| call == needle)
                .unwrap_or_else(|| panic!("missing call {needle} in {logged:?}"))
        };
        let resources_position = position("events.emit:RESOURCES_PROVISIONED");
        let cluster_position = position("cloud.ensure_ecs_cluster:ether-sbx-1");
        let alpha_td_position = position("cloud.ensure_ecs_task_definition:alpha");
        let beta_td_position = position("cloud.ensure_ecs_task_definition:beta");
        let alpha_run_position = position("cloud.run_ecs_tasks:alpha:1");
        let alpha_wait_position = position("cloud.wait_until_ecs_tasks_running:ether-sbx-1:1");
        let beta_service_position = position("cloud.ensure_ecs_service:beta:1");
        let beta_wait_position = position("cloud.wait_until_ecs_service_ready:ether-sbx-1:beta:1");
        let ecs_event_position = position("events.emit:ECS_PROVISIONED");
        let seed_position = position("events.emit:SEED_COMPLETED");
        assert!(resources_position < cluster_position, "{logged:?}");
        assert!(cluster_position < alpha_td_position, "{logged:?}");
        assert!(alpha_td_position < beta_td_position, "{logged:?}");
        assert!(beta_td_position < alpha_run_position, "{logged:?}");
        assert!(alpha_run_position < alpha_wait_position, "{logged:?}");
        assert!(alpha_wait_position < beta_service_position, "{logged:?}");
        assert!(beta_service_position < beta_wait_position, "{logged:?}");
        assert!(beta_wait_position < ecs_event_position, "{logged:?}");
        assert!(ecs_event_position < seed_position, "{logged:?}");

        let spec = runtime.captured_spec().expect("spec");
        assert_eq!(
            spec.env.get("SERVICES").map(String::as_str),
            Some("s3,dynamodb,secretsmanager,ecs")
        );
        let requests = cloud.captured_ecs_task_definition_requests();
        assert_eq!(
            requests
                .iter()
                .map(|item| item.family.as_str())
                .collect::<Vec<_>>(),
            vec!["alpha", "beta"]
        );
        let alpha = &requests[0];
        assert_eq!(alpha.cpu, Some(256));
        assert_eq!(alpha.memory, Some(512));
        let container: &EcsContainerDefinitionRequest = &alpha.containers[0];
        assert_eq!(
            container.secrets,
            vec![(
                "KNOWN".to_string(),
                "arn:aws:secretsmanager:us-east-1:000000000000:secret:app/known".to_string()
            )]
        );
        assert_eq!(
            container.environment,
            vec![
                ("A".to_string(), "value-a".to_string()),
                ("B".to_string(), "value-b".to_string())
            ]
        );
        assert_eq!(container.ports, vec![6379, 18081]);
        let health = container.health_check.as_ref().expect("health");
        assert_eq!(health.interval_seconds, 10);
        assert_eq!(health.timeout_seconds, 2);
        assert_eq!(health.retries, 4);
        assert_eq!(health.start_period_seconds, 1);
        let launch_requests: Vec<EcsLaunchRequest> = cloud.captured_ecs_launch_requests();
        assert_eq!(launch_requests.len(), 2);
        for launch in &launch_requests {
            assert_eq!(launch.cluster, "ether-sbx-1");
            assert_eq!(launch.subnets, vec!["subnet-ether-sbx-1".to_string()]);
            assert_eq!(launch.security_groups, vec!["sg-ether-sbx-1".to_string()]);
            assert_eq!(launch.desired_count, 1);
        }
        assert_eq!(
            launch_requests[0].task_definition,
            "arn:aws:ecs:us-east-1:000000000000:task-definition/alpha:1"
        );
        assert_eq!(
            launch_requests[1].task_definition,
            "arn:aws:ecs:us-east-1:000000000000:task-definition/beta:1"
        );
        assert!(launch_requests[1].service_name.is_some());

        assert_eq!(
            record.ecs.cluster.as_ref().map(|c| c.name.as_str()),
            Some("ether-sbx-1")
        );
        assert_eq!(
            record
                .ecs
                .task_definitions
                .iter()
                .map(|item| item.family.as_str())
                .collect::<Vec<_>>(),
            vec!["alpha", "beta"]
        );
        assert_eq!(record.ecs.services.len(), 1);
        assert_eq!(record.ecs.services[0].name, "beta");
        assert_eq!(record.ecs.tasks.len(), 2);
        assert_eq!(record.ecs.tasks[0].family, "alpha");
        assert_eq!(record.ecs.tasks[1].family, "beta");
        assert!(record.ecs.tasks[0].service_arn.is_none());
        assert!(record.ecs.tasks[1].service_arn.is_some());
        assert_eq!(
            record.ecs.tasks[0].containers[0].ports[1].url.as_deref(),
            Some("http://127.0.0.1:18081")
        );
        assert_eq!(
            record.ecs.tasks[1].containers[0].ports[0].url.as_deref(),
            Some("http://127.0.0.1:18080")
        );
        let recorded_events = events.events();
        let ecs_event = recorded_events
            .iter()
            .find(|event| event.kind == LifecycleEventKind::EcsProvisioned)
            .expect("ecs event");
        assert_eq!(
            ecs_event.detail.as_deref(),
            Some(record.ecs.event_detail_json().as_str())
        );
        let kinds: Vec<LifecycleEventKind> =
            recorded_events.iter().map(|event| event.kind).collect();
        assert!(
            kinds
                .iter()
                .position(|kind| *kind == LifecycleEventKind::ResourcesProvisioned)
                < kinds
                    .iter()
                    .position(|kind| *kind == LifecycleEventKind::EcsProvisioned)
        );
        assert!(
            kinds
                .iter()
                .position(|kind| *kind == LifecycleEventKind::EcsProvisioned)
                < kinds
                    .iter()
                    .position(|kind| *kind == LifecycleEventKind::SeedCompleted)
        );
        let checkpoint_raw = format!("{:?}", record.ecs);
        assert!(!checkpoint_raw.contains("secret-value"), "{checkpoint_raw}");
        assert!(!format!("{:?}", recorded_events).contains("secret-value"));
        let saved = repository
            .load(&SandboxId::new("sbx-1").expect("id"))
            .expect("load")
            .expect("saved");
        assert!(!saved.ecs.is_empty());
    }

    #[test]
    fn up_ecs_failure_cleans_partial_resources_and_sweeps_task_containers() {
        use crate::domain::{
            ContainerStatus, EcsConfig, EcsContainerConfig, EcsTaskDefinitionConfig,
        };
        let calls = CallLog::new();
        let mut task_labels = BTreeMap::new();
        task_labels.insert("ministack".to_string(), "ecs".to_string());
        task_labels.insert("ministack.instance".to_string(), "sbx-1:4566".to_string());
        let runtime = RecordingRuntime::new(calls.clone()).with_list_containers(vec![
            ContainerStatus::new(
                "ecs-1",
                "ministack-ecs-alpha-0-worker",
                true,
                "running",
                None,
            ),
            ContainerStatus::new("ecs-2", "ministack-ecs-created", false, "created", None)
                .with_labels(task_labels),
            ContainerStatus::new("other", "unrelated", true, "running", None),
        ]);
        let mut repository = RecordingRepository::new(calls.clone());
        let mut events = RecordingEventSink::new(calls.clone());
        let clock = FixedClock::new(1_700_000_000_123);
        let cloud = RecordingCloudProvisioner::new(calls.clone())
            .with_ecs_wait_error("wait failed secret-value")
            .with_ecs_delete_error("cluster:ether-sbx-1", "cluster delete failed");
        let config = EcsConfig::new(
            true,
            None,
            Vec::new(),
            Vec::new(),
            vec![EcsTaskDefinitionConfig::from_parts(
                "alpha",
                Some("run".to_string()),
                Some(1),
                None,
                None,
                None,
                vec![EcsContainerConfig::from_parts(
                    "worker",
                    "redis:7-alpine",
                    Vec::new(),
                    BTreeMap::new(),
                    BTreeMap::new(),
                    vec![18081],
                    true,
                    None,
                )
                .expect("container")],
            )
            .expect("task def")],
        )
        .expect("ecs");
        let manifest = ecs_manifest(&["s3", "dynamodb"], true, config, true);
        let result = block_on(
            UpUseCase::new(&runtime, &mut repository, &mut events, &clock, &cloud)
                .execute(&manifest),
        );
        let error = result.expect_err("ecs launch fails");
        assert!(!error.to_string().contains("secret-value"), "{error}");
        let logged = calls.snapshot();
        assert!(logged.contains(&"cloud.stop_ecs_task:ether-sbx-1:arn:aws:ecs:us-east-1:000000000000:task/ether-sbx-1/alpha-0".to_string()));
        assert!(logged.contains(&"cloud.deregister_ecs_task_definition:arn:aws:ecs:us-east-1:000000000000:task-definition/alpha:1".to_string()));
        assert!(logged.contains(&"cloud.delete_ecs_cluster:ether-sbx-1".to_string()));
        assert!(logged.contains(
            &"runtime.stop_and_remove_container:ministack-ecs-alpha-0-worker".to_string()
        ));
        assert!(
            logged.contains(&"runtime.stop_and_remove_container:ministack-ecs-created".to_string())
        );
        assert!(!logged.contains(&"runtime.stop_and_remove_container:unrelated".to_string()));
        assert!(logged.contains(
            &"runtime.stop_and_remove_container:ether-sandbox-sbx-1-ministack".to_string()
        ));
        assert!(logged.contains(&"runtime.remove_network:ether-net-sbx-1".to_string()));
        let recorded_events = events.events();
        assert_eq!(
            recorded_events
                .iter()
                .filter(|event| event.kind == LifecycleEventKind::SandboxError)
                .count(),
            1
        );
        assert!(!recorded_events
            .iter()
            .any(|event| event.kind == LifecycleEventKind::EcsProvisioned
                || event.kind == LifecycleEventKind::SeedCompleted));
        assert!(!format!("{:?}", recorded_events).contains("secret-value"));
        let saved = repository
            .load(&SandboxId::new("sbx-1").expect("id"))
            .expect("load")
            .expect("saved");
        assert_eq!(saved.state, SandboxState::Failed);
        assert_eq!(
            saved.ecs.cluster.as_ref().map(|c| c.status.as_str()),
            Some("failed")
        );
        assert!(saved
            .ecs
            .task_definitions
            .iter()
            .all(|item| item.status == "deleted"));
        assert!(saved.ecs.tasks.iter().all(|item| item.status == "deleted"));
    }

    #[test]
    fn up_ecs_requires_nested_containers_and_auto_adds_ecs_service_once() {
        use crate::domain::{EcsConfig, EcsContainerConfig, EcsTaskDefinitionConfig};
        let ecs = |enabled: bool| {
            EcsConfig::new(
                enabled,
                None,
                Vec::new(),
                Vec::new(),
                vec![EcsTaskDefinitionConfig::from_parts(
                    "alpha",
                    Some("run".to_string()),
                    Some(1),
                    None,
                    None,
                    None,
                    vec![EcsContainerConfig::from_parts(
                        "c",
                        "redis:7-alpine",
                        Vec::new(),
                        BTreeMap::new(),
                        BTreeMap::new(),
                        Vec::new(),
                        true,
                        None,
                    )
                    .expect("container")],
                )
                .expect("task def")],
            )
            .expect("ecs")
        };
        let calls = CallLog::new();
        let runtime = RecordingRuntime::new(calls.clone());
        let mut repository = RecordingRepository::new(calls.clone());
        let mut events = RecordingEventSink::new(calls.clone());
        let clock = FixedClock::new(1_700_000_000_123);
        let cloud = RecordingCloudProvisioner::new(calls.clone());
        let manifest = ecs_manifest(&["s3", "dynamodb"], false, ecs(true), false);
        let result = block_on(
            UpUseCase::new(&runtime, &mut repository, &mut events, &clock, &cloud)
                .execute(&manifest),
        );
        let error = result.expect_err("nested required");
        assert!(matches!(error, EtherError::InvalidManifest(_)), "{error:?}");
        let message = error.to_string();
        assert!(
            message.contains("[cloud.ministack].nested_containers"),
            "{message}"
        );
        assert!(message.contains("[services.ecs]"), "{message}");
        assert!(calls.snapshot().is_empty());

        for (services, expected) in [
            (vec!["s3", "dynamodb"], "s3,dynamodb,secretsmanager,ecs"),
            (vec!["s3", "ecs"], "s3,ecs,secretsmanager"),
        ] {
            let calls = CallLog::new();
            let runtime = RecordingRuntime::new(calls.clone());
            let mut repository = RecordingRepository::new(calls.clone());
            let mut events = RecordingEventSink::new(calls.clone());
            let cloud = RecordingCloudProvisioner::new(calls.clone());
            let manifest = ecs_manifest(&services, true, ecs(true), true);
            block_on(
                UpUseCase::new(&runtime, &mut repository, &mut events, &clock, &cloud)
                    .execute(&manifest),
            )
            .expect("up succeeds");
            let spec = runtime.captured_spec().expect("spec");
            let actual = spec
                .env
                .get("SERVICES")
                .map(String::as_str)
                .unwrap_or_default();
            if services.contains(&"ecs") {
                assert_eq!(actual.matches("ecs").count(), 1, "{actual}");
                assert_eq!(actual, "s3,ecs,secretsmanager");
            } else {
                assert_eq!(actual, expected);
            }
        }

        let calls = CallLog::new();
        let runtime = RecordingRuntime::new(calls.clone());
        let mut repository = RecordingRepository::new(calls.clone());
        let mut events = RecordingEventSink::new(calls.clone());
        let cloud = RecordingCloudProvisioner::new(calls.clone());
        let manifest = ecs_manifest(&["s3", "dynamodb"], true, ecs(false), false);
        let record = block_on(
            UpUseCase::new(&runtime, &mut repository, &mut events, &clock, &cloud)
                .execute(&manifest),
        )
        .expect("disabled ecs succeeds");
        assert!(record.ecs.is_empty());
        let spec = runtime.captured_spec().expect("spec");
        assert_eq!(
            spec.env.get("SERVICES").map(String::as_str),
            Some("s3,dynamodb")
        );
        assert!(!calls.snapshot().iter().any(|call| call.contains("ecs")));
        assert!(!events.events().iter().any(|event| matches!(
            event.kind,
            LifecycleEventKind::EcsProvisioned | LifecycleEventKind::EcsCleaned
        )));
    }

    use crate::domain::{
        ApiGatewayConfig, ApiGatewayRouteConfig, LambdaConfig, LambdaFunctionConfig,
        OpensearchConfig,
    };

    fn service_mesh_manifest(
        opensearch: Option<OpensearchConfig>,
        lambda: Option<LambdaConfig>,
        api_gateway: Option<ApiGatewayConfig>,
        nested_containers: bool,
    ) -> EtherManifest {
        let nested = if nested_containers {
            NestedContainerConfig::default()
        } else {
            NestedContainerConfig::new(
                false, 15432, 16379, 14571, false, false, "local", false, false, false,
            )
            .expect("non nested config")
        };
        let services = ServicesConfig::new(None, None)
            .with_opensearch(opensearch)
            .with_lambda(lambda)
            .with_api_gateway(api_gateway);
        EtherManifest::new(
            SandboxConfig::new("sbx-1", false, 5000).expect("sandbox"),
            CloudConfig::new(ministack_config(false, &["s3"], nested)),
            services,
            None,
        )
    }

    fn sample_opensearch_config(dashboards: bool) -> OpensearchConfig {
        OpensearchConfig::from_parts(true, None, None, None, None, dashboards)
            .expect("opensearch config")
    }

    fn sample_lambda_config(env_value: &str) -> LambdaConfig {
        let mut env = BTreeMap::new();
        env.insert("ETHER_SMOKE".to_string(), env_value.to_string());
        let function = LambdaFunctionConfig::from_parts(
            "echo",
            Some("python3.12".to_string()),
            Some("index.handler".to_string()),
            Some("def handler(event, context):\n    return 'ok'\n".to_string()),
            None,
            None,
            None,
            None,
            env,
            None,
            true,
        )
        .expect("lambda function");
        LambdaConfig::new(true, false, vec![function]).expect("lambda config")
    }

    fn sample_api_gateway_config() -> ApiGatewayConfig {
        let route = ApiGatewayRouteConfig::from_parts(
            "GET /hello",
            Some("echo".to_string()),
            None,
            None,
            None,
            None,
        )
        .expect("route");
        ApiGatewayConfig::from_parts(
            true,
            Some("ether-sbx-1-api".to_string()),
            Some("dev".to_string()),
            vec![route],
        )
        .expect("api gateway config")
    }

    #[test]
    fn up_provisions_opensearch_polls_health_and_sets_effective_nested_env() {
        let calls = CallLog::new();
        let runtime = RecordingRuntime::new(calls.clone());
        let mut repository = RecordingRepository::new(calls.clone());
        let mut events = RecordingEventSink::new(calls.clone());
        let clock = FixedClock::new(1_700_000_000_123);
        let cloud = RecordingCloudProvisioner::new(calls.clone());
        let manifest =
            service_mesh_manifest(Some(sample_opensearch_config(true)), None, None, true);
        let record = block_on(
            UpUseCase::new(&runtime, &mut repository, &mut events, &clock, &cloud)
                .execute(&manifest),
        )
        .expect("up succeeds");
        let opensearch = record.opensearch.as_ref().expect("opensearch record");
        assert_eq!(opensearch.domain_name, "ether-sbx-1-search");
        assert_eq!(opensearch.endpoint_url, "http://127.0.0.1:14571");
        assert_eq!(
            opensearch.dashboards_url.as_deref(),
            Some("http://127.0.0.1:15601")
        );
        assert!(opensearch.is_available());
        let spec = runtime.captured_spec().expect("spec");
        for (key, expected) in [
            ("OPENSEARCH_DATAPLANE", "1"),
            ("OPENSEARCH_DASHBOARDS", "1"),
            ("OPENSEARCH_BASE_PORT", "14571"),
            ("OPENSEARCH_DASHBOARDS_BASE_PORT", "15601"),
            ("SERVICES", "s3,opensearch"),
        ] {
            assert_eq!(
                spec.env.get(key).map(String::as_str),
                Some(expected),
                "env {key}"
            );
        }
        let logged = calls.snapshot();
        let position = |needle: &str| {
            logged
                .iter()
                .position(|call| call == needle)
                .unwrap_or_else(|| panic!("missing call {needle} in {logged:?}"))
        };
        let ensure = position("cloud.ensure_opensearch_domain:ether-sbx-1-search");
        let available = position("cloud.wait_until_opensearch_available:ether-sbx-1-search");
        let health = position("cloud.wait_until_opensearch_health:http://127.0.0.1:14571");
        let provisioned = position("events.emit:OPENSEARCH_PROVISIONED");
        let seeded = position("events.emit:SEED_COMPLETED");
        assert!(ensure < available, "{logged:?}");
        assert!(available < health, "{logged:?}");
        assert!(health < provisioned, "{logged:?}");
        assert!(provisioned < seeded, "{logged:?}");
        let requests = cloud.captured_opensearch_requests();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].domain_name, "ether-sbx-1-search");
        assert!(requests[0].dashboards);
        assert_eq!(requests[0].engine_version, "OpenSearch_2.15");

        let calls = CallLog::new();
        let runtime = RecordingRuntime::new(calls.clone());
        let mut repository = RecordingRepository::new(calls.clone());
        let mut events = RecordingEventSink::new(calls.clone());
        let cloud = RecordingCloudProvisioner::new(calls.clone());
        let manifest =
            service_mesh_manifest(Some(sample_opensearch_config(false)), None, None, false);
        let error = block_on(
            UpUseCase::new(&runtime, &mut repository, &mut events, &clock, &cloud)
                .execute(&manifest),
        )
        .expect_err("nested required");
        assert!(matches!(error, EtherError::InvalidManifest(_)), "{error:?}");
        let message = error.to_string();
        assert!(message.contains("[cloud.ministack].nested_containers"));
        assert!(message.contains("[services.opensearch]"));
        assert!(calls.snapshot().is_empty());
    }

    #[test]
    fn up_provisions_lambda_before_api_gateway_and_emits_dependency_ordered_events() {
        let calls = CallLog::new();
        let runtime = RecordingRuntime::new(calls.clone());
        let mut repository = RecordingRepository::new(calls.clone());
        let mut events = RecordingEventSink::new(calls.clone());
        let clock = FixedClock::new(1_700_000_000_123);
        let cloud = RecordingCloudProvisioner::new(calls.clone());
        let manifest = service_mesh_manifest(
            None,
            Some(sample_lambda_config("lambda-secret")),
            Some(sample_api_gateway_config()),
            true,
        );
        let record = block_on(
            UpUseCase::new(&runtime, &mut repository, &mut events, &clock, &cloud)
                .execute(&manifest),
        )
        .expect("up succeeds");
        let api_id = crate::domain::api_gateway_id(&SandboxId::new("sbx-1").expect("id"));
        let base_url = format!("http://localhost:4566/_aws/execute-api/{api_id}/dev");
        let function = &record.lambda.functions[0];
        assert_eq!(function.name, "echo");
        assert_eq!(function.status, "available");
        assert_eq!(
            function.arn,
            "arn:aws:lambda:us-east-1:000000000000:function:echo"
        );
        let api_gateway = record.api_gateway.as_ref().expect("api gateway");
        assert_eq!(api_gateway.api_id, api_id);
        assert_eq!(api_gateway.stage_name, "dev");
        assert_eq!(api_gateway.base_url, base_url);
        assert_eq!(api_gateway.status, "available");
        assert_eq!(api_gateway.routes.len(), 1);
        assert_eq!(api_gateway.routes[0].route_key, "GET /hello");
        assert_eq!(api_gateway.routes[0].url, format!("{base_url}/hello"));

        let logged = calls.snapshot();
        let position = |needle: &str| {
            logged
                .iter()
                .position(|call| call == needle)
                .unwrap_or_else(|| panic!("missing call {needle} in {logged:?}"))
        };
        let ensure_lambda = position("cloud.ensure_lambda_function:echo");
        let wait_lambda = position("cloud.wait_until_lambda_active:echo");
        let invoke_lambda = position("cloud.invoke_lambda_function:echo");
        let ensure_api = position(&format!("cloud.ensure_api_gateway_api:{api_id}"));
        let lambda_event = position("events.emit:LAMBDA_PROVISIONED");
        let api_event = position("events.emit:API_GATEWAY_PROVISIONED");
        let seeded = position("events.emit:SEED_COMPLETED");
        assert!(ensure_lambda < wait_lambda, "{logged:?}");
        assert!(wait_lambda < invoke_lambda, "{logged:?}");
        assert!(invoke_lambda < ensure_api, "{logged:?}");
        assert!(lambda_event < api_event, "{logged:?}");
        assert!(api_event < seeded, "{logged:?}");
        assert_eq!(
            cloud.captured_lambda_invocations(),
            vec![("echo".to_string(), "{}".to_string())]
        );
        let integration_requests = cloud.captured_api_gateway_integration_requests();
        assert_eq!(integration_requests.len(), 1);
        assert_eq!(
            integration_requests[0].integration_uri,
            "arn:aws:lambda:us-east-1:000000000000:function:echo"
        );
        assert_eq!(integration_requests[0].integration_type, "AWS_PROXY");
        let route_requests = cloud.captured_api_gateway_route_requests();
        assert_eq!(route_requests.len(), 1);
        assert_eq!(route_requests[0].target, "integrations/integ-1");
        let spec = runtime.captured_spec().expect("spec");
        assert_eq!(
            spec.env.get("LAMBDA_EXECUTOR").map(String::as_str),
            Some("docker")
        );
        assert_eq!(
            spec.env.get("SERVICES").map(String::as_str),
            Some("s3,lambda,apigateway")
        );
        assert!(!format!("{:?}", record).contains("lambda-secret"));
    }

    #[test]
    fn up_cleans_new_services_in_reverse_order_and_redacts_lambda_env_on_failure() {
        let calls = CallLog::new();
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
            ContainerStatus::new("other", "unrelated", true, "running", None),
        ]);
        let mut repository = RecordingRepository::new(calls.clone());
        let mut events = RecordingEventSink::new(calls.clone());
        let clock = FixedClock::new(1_700_000_000_123);
        let cloud = RecordingCloudProvisioner::new(calls.clone())
            .with_api_gateway_wait_error("api wait failed super-secret-lambda-value");
        let manifest = service_mesh_manifest(
            Some(sample_opensearch_config(true)),
            Some(sample_lambda_config("super-secret-lambda-value")),
            Some(sample_api_gateway_config()),
            true,
        );
        let error = block_on(
            UpUseCase::new(&runtime, &mut repository, &mut events, &clock, &cloud)
                .execute(&manifest),
        )
        .expect_err("api gateway wait fails");
        let message = error.to_string();
        assert!(!message.contains("super-secret-lambda-value"), "{message}");
        assert!(message.contains("<redacted>"), "{message}");
        let api_id = crate::domain::api_gateway_id(&SandboxId::new("sbx-1").expect("id"));
        let logged = calls.snapshot();
        let position = |needle: &str| {
            logged
                .iter()
                .position(|call| call == needle)
                .unwrap_or_else(|| panic!("missing call {needle} in {logged:?}"))
        };
        let delete_api = position(&format!("cloud.delete_api_gateway_api:{api_id}"));
        let delete_lambda = position("cloud.delete_lambda_function:echo");
        let delete_opensearch = position("cloud.delete_opensearch_domain:ether-sbx-1-search");
        assert!(delete_api < delete_lambda, "{logged:?}");
        assert!(delete_lambda < delete_opensearch, "{logged:?}");
        assert!(logged.iter().any(|call| {
            call == "runtime.stop_and_remove_container:ministack-opensearch-ether-sbx-1-search"
        }));
        assert!(logged
            .iter()
            .any(|call| call == "runtime.stop_and_remove_container:ministack-lambda-echo"));
        assert!(!logged
            .iter()
            .any(|call| call == "runtime.stop_and_remove_container:unrelated"));
        let recorded_events = events.events();
        assert!(!format!("{:?}", recorded_events).contains("super-secret-lambda-value"));
        assert_eq!(
            recorded_events
                .iter()
                .filter(|event| event.kind == LifecycleEventKind::SandboxError)
                .count(),
            1
        );
        let saved = repository
            .load(&SandboxId::new("sbx-1").expect("id"))
            .expect("load")
            .expect("saved");
        assert_eq!(saved.state, SandboxState::Failed);
        assert_eq!(
            saved.opensearch.as_ref().map(|item| item.status.as_str()),
            Some("failed")
        );
        assert_eq!(
            saved.api_gateway.as_ref().map(|item| item.status.as_str()),
            Some("failed")
        );
        assert!(saved
            .lambda
            .functions
            .iter()
            .all(|function| function.status == "failed"));
        assert!(!format!("{:?}", saved).contains("super-secret-lambda-value"));
    }

    #[test]
    fn up_failed_nested_service_provisioning_sweeps_nested_containers_networks_and_volumes() {
        use crate::domain::{NetworkStatus, VolumeStatus};
        let calls = CallLog::new();
        let sbx_labels = BTreeMap::from([
            ("ministack".to_string(), "rds".to_string()),
            ("ministack.instance".to_string(), "sbx-1:4566".to_string()),
        ]);
        let other_labels = BTreeMap::from([
            ("ministack".to_string(), "rds".to_string()),
            ("ministack.instance".to_string(), "sbx-2:4566".to_string()),
        ]);
        let runtime = RecordingRuntime::new(calls.clone())
            .with_list_containers(vec![
                ContainerStatus::new(
                    "rds-1",
                    "ministack-rds-281afe4a44d7-instance-ether-sbx-1-postgres",
                    true,
                    "running",
                    None,
                )
                .with_labels(sbx_labels.clone()),
                ContainerStatus::new(
                    "cache-1",
                    "ministack-elasticache-000000000000-us-east-1-ether-sbx-1-redis",
                    true,
                    "running",
                    None,
                )
                .with_labels(sbx_labels),
                ContainerStatus::new(
                    "other-rds",
                    "ministack-rds-111111111111-instance-ether-sbx-2-postgres",
                    true,
                    "running",
                    None,
                )
                .with_labels(other_labels),
                ContainerStatus::new("user", "user-container", true, "running", None),
            ])
            .with_list_networks(vec![
                NetworkStatus::new("sandbox-net", "ether-net-sbx-1"),
                NetworkStatus::new("owned-net", "ministack-net-sbx-1").with_labels(BTreeMap::from(
                    [("ether.sandbox".to_string(), "sbx-1".to_string())],
                )),
                NetworkStatus::new("other-net", "ether-net-sbx-2"),
                NetworkStatus::new("user-net", "user-network"),
            ])
            .with_list_volumes(vec![
                VolumeStatus::new("ministack-rds-ether-sbx-1-postgres"),
                VolumeStatus::new("ministack-elasticache-ether-sbx-1-redis"),
                VolumeStatus::new("ministack-rds-ether-sbx-2-postgres"),
                VolumeStatus::new("user-volume"),
            ]);
        let mut repository = RecordingRepository::new(calls.clone());
        let mut events = RecordingEventSink::new(calls.clone());
        let clock = FixedClock::new(1_700_000_000_123);
        let cloud =
            RecordingCloudProvisioner::new(calls.clone()).with_rds_ready_error("rds ready failed");
        let manifest = manifest_with_postgres(
            ministack_config(false, &["s3"], NestedContainerConfig::default()),
            postgres_configment(None, None, Vec::new()),
        );
        let id = SandboxId::new("sbx-1").expect("id");

        let result = block_on(
            UpUseCase::new(&runtime, &mut repository, &mut events, &clock, &cloud)
                .execute(&manifest),
        );
        assert!(result.is_err());
        let event_kinds: Vec<LifecycleEventKind> =
            events.events().iter().map(|event| event.kind).collect();
        assert_eq!(event_kinds.last(), Some(&LifecycleEventKind::SandboxError));
        assert!(!event_kinds.contains(&LifecycleEventKind::SeedCompleted));
        assert!(!event_kinds.contains(&LifecycleEventKind::DatabaseProvisioned));
        assert!(!event_kinds.contains(&LifecycleEventKind::CacheProvisioned));

        let logged = calls.snapshot();
        for expected in [
            "runtime.stop_and_remove_container:ministack-rds-281afe4a44d7-instance-ether-sbx-1-postgres",
            "runtime.stop_and_remove_container:ministack-elasticache-000000000000-us-east-1-ether-sbx-1-redis",
            "runtime.remove_network:ministack-net-sbx-1",
            "runtime.stop_and_remove_container:ether-sandbox-sbx-1-ministack",
            "runtime.remove_network:ether-net-sbx-1",
            "runtime.remove_volume:ministack-rds-ether-sbx-1-postgres",
            "runtime.remove_volume:ministack-elasticache-ether-sbx-1-redis",
        ] {
            assert!(
                logged.iter().any(|call| call == expected),
                "missing {expected} in {logged:?}"
            );
        }
        for untouched in [
            "runtime.stop_and_remove_container:other-rds",
            "runtime.stop_and_remove_container:user",
            "runtime.remove_network:other-net",
            "runtime.remove_network:user-net",
            "runtime.remove_volume:ministack-rds-ether-sbx-2-postgres",
            "runtime.remove_volume:user-volume",
        ] {
            assert!(!logged.iter().any(|call| call == untouched), "{logged:?}");
        }
        assert!(logged.contains(&"runtime.list_volumes".to_string()));
        let saved = repository.load(&id).expect("load").expect("saved");
        assert_eq!(saved.state, SandboxState::Failed);
    }

    #[test]
    fn service_events_and_errors_redact_passwords_tokens_secrets_and_lambda_env() {
        use crate::domain::{RedisConfig, SecretConfig};
        let calls = CallLog::new();
        let runtime = RecordingRuntime::new(calls.clone());
        let mut repository = RecordingRepository::new(calls.clone());
        let mut events = RecordingEventSink::new(calls.clone());
        let clock = FixedClock::new(1_700_000_000_123);
        let cloud = RecordingCloudProvisioner::new(calls.clone()).with_rds_ready_error(
            "ready failed super-secret-db-password super-secret-redis-token super-secret-resource-value super-secret-env-value super-secret-lambda-env",
        );
        let secrets = crate::domain::ResourcesConfig::new(
            vec![
                SecretConfig::new("app/custom", None, "super-secret-resource-value")
                    .expect("secret"),
                SecretConfig::new("app/env", None, "super-secret-env-value").expect("secret"),
            ],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )
        .expect("resources");
        let redis = RedisConfig::from_parts(
            true,
            None,
            None,
            "redis",
            None,
            None,
            None,
            Some("super-secret-redis-token".to_string()),
            true,
            false,
            None,
            None,
        )
        .expect("redis");
        let manifest = EtherManifest::new(
            SandboxConfig::new("sbx-1", false, 5000).expect("sandbox"),
            CloudConfig::new(ministack_config(
                false,
                &["s3"],
                NestedContainerConfig::default(),
            )),
            ServicesConfig::new(
                Some(postgres_configment(
                    Some("super-secret-db-password".to_string()),
                    None,
                    Vec::new(),
                )),
                Some(redis),
            )
            .with_lambda(Some(sample_lambda_config("super-secret-lambda-env"))),
            None,
        )
        .with_resources(secrets);
        let id = SandboxId::new("sbx-1").expect("id");

        let error = block_on(
            UpUseCase::new(&runtime, &mut repository, &mut events, &clock, &cloud)
                .execute(&manifest),
        )
        .expect_err("provisioning fails");
        let message = error.to_string();
        let secret_values = [
            "super-secret-db-password",
            "super-secret-redis-token",
            "super-secret-resource-value",
            "super-secret-env-value",
            "super-secret-lambda-env",
        ];
        for secret in secret_values {
            assert!(!message.contains(secret), "{message}");
        }
        assert!(message.contains("<redacted>"), "{message}");

        let recorded_events = events.events();
        let serialized_events = format!("{recorded_events:?}");
        for secret in secret_values {
            assert!(!serialized_events.contains(secret), "{serialized_events}");
        }
        let last = recorded_events.last().expect("error event");
        assert_eq!(last.kind, LifecycleEventKind::SandboxError);
        let detail = last.detail.as_deref().expect("detail");
        assert!(detail.contains("<redacted>"), "{detail}");

        let saved = repository.load(&id).expect("load").expect("saved");
        assert_eq!(saved.state, SandboxState::Failed);
        let serialized_checkpoint = format!("{saved:?}");
        for secret in secret_values {
            assert!(
                !serialized_checkpoint.contains(secret),
                "{serialized_checkpoint}"
            );
        }
    }
    #[test]
    fn short_secret_values_are_redacted_in_errors_events_and_checkpoints() {
        use crate::domain::{
            EcsConfig, EcsContainerConfig, EcsTaskDefinitionConfig, RedisConfig, SecretConfig,
        };
        let calls = CallLog::new();
        let runtime = RecordingRuntime::new(calls.clone());
        let mut repository = RecordingRepository::new(calls.clone());
        let mut events = RecordingEventSink::new(calls.clone());
        let clock = FixedClock::new(1_700_000_000_123);
        let cloud = RecordingCloudProvisioner::new(calls.clone())
            .with_rds_ready_error("ready failed abc z4k m2p v9r t3w");
        let secrets = crate::domain::ResourcesConfig::new(
            vec![SecretConfig::new("app/short", None, "m2p").expect("secret")],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )
        .expect("resources");
        let redis = RedisConfig::from_parts(
            true,
            None,
            None,
            "redis",
            None,
            None,
            None,
            Some("z4k".to_string()),
            true,
            false,
            None,
            None,
        )
        .expect("redis");
        let mut ecs_env = BTreeMap::new();
        ecs_env.insert("SHORT_ECS".to_string(), "t3w".to_string());
        let ecs_container = EcsContainerConfig::from_parts(
            "worker",
            "redis:7-alpine",
            Vec::new(),
            ecs_env,
            BTreeMap::new(),
            vec![18082],
            true,
            None,
        )
        .expect("ecs container");
        let ecs_task_definition = EcsTaskDefinitionConfig::from_parts(
            "short",
            Some("run".to_string()),
            Some(1),
            None,
            None,
            None,
            vec![ecs_container],
        )
        .expect("ecs task definition");
        let ecs = EcsConfig::new(
            true,
            None,
            Vec::new(),
            Vec::new(),
            vec![ecs_task_definition],
        )
        .expect("ecs config");
        let manifest = EtherManifest::new(
            SandboxConfig::new("sbx-1", false, 5000).expect("sandbox"),
            CloudConfig::new(ministack_config(
                false,
                &["s3"],
                NestedContainerConfig::default(),
            )),
            ServicesConfig::new(
                Some(postgres_configment(
                    Some("abc".to_string()),
                    None,
                    Vec::new(),
                )),
                Some(redis),
            )
            .with_lambda(Some(sample_lambda_config("v9r")))
            .with_ecs(Some(ecs)),
            None,
        )
        .with_resources(secrets);
        let id = SandboxId::new("sbx-1").expect("id");

        let error = block_on(
            UpUseCase::new(&runtime, &mut repository, &mut events, &clock, &cloud)
                .execute(&manifest),
        )
        .expect_err("provisioning fails");
        let message = error.to_string();
        let secret_values = ["abc", "z4k", "m2p", "v9r", "t3w"];
        for secret in secret_values {
            assert!(!message.contains(secret), "{message}");
        }
        assert!(message.contains("<redacted>"), "{message}");

        let recorded_events = events.events();
        let serialized_events = format!("{recorded_events:?}");
        for secret in secret_values {
            assert!(!serialized_events.contains(secret), "{serialized_events}");
        }
        let last = recorded_events.last().expect("error event");
        assert_eq!(last.kind, LifecycleEventKind::SandboxError);
        let detail = last.detail.as_deref().expect("detail");
        assert!(detail.contains("<redacted>"), "{detail}");

        let saved = repository.load(&id).expect("load").expect("saved");
        assert_eq!(saved.state, SandboxState::Failed);
        let serialized_checkpoint = format!("{saved:?}");
        for secret in secret_values {
            assert!(
                !serialized_checkpoint.contains(secret),
                "{serialized_checkpoint}"
            );
        }
    }
}
