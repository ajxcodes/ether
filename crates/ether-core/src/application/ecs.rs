use crate::domain::{
    ecs_cluster_name, EcsClusterRecord, EcsConfig, EcsContainerDefinitionRequest,
    EcsHealthCheckRequest, EcsLaunchMode, EcsLaunchRequest, EcsRecord, EcsServiceRecord,
    EcsTaskDefinitionConfig, EcsTaskDefinitionRecord, EcsTaskDefinitionRequest, EcsTaskRecord,
    EtherError, ResourcesRecord, SandboxId, ECS_TASK_ARN_LABEL_KEY, MINISTACK_CONTAINER_PORT,
    MINISTACK_ECS_CONTAINER_PREFIX, MINISTACK_ECS_LABEL_KEY, MINISTACK_ECS_LABEL_VALUE,
    MINISTACK_INSTANCE_LABEL_KEY,
};
use crate::ports::{CloudProvisioner, ContainerRuntime};

const ECS_WAIT_TIMEOUT_MS: u64 = 120_000;

pub(crate) fn provision_ecs(
    cloud: &dyn CloudProvisioner,
    endpoint: &str,
    sandbox_id: &SandboxId,
    config: &EcsConfig,
    resources: &ResourcesRecord,
    record: &mut EcsRecord,
) -> Result<(), EtherError> {
    if record.cluster.is_none() {
        let cluster_name = ecs_cluster_name(sandbox_id, config.cluster_name())?;
        let instance = cloud.ensure_ecs_cluster(endpoint, &cluster_name)?;
        record.cluster = Some(EcsClusterRecord::from_instance(&instance));
    }
    let cluster_name = record
        .cluster
        .as_ref()
        .map(|cluster| cluster.name.clone())
        .unwrap_or_else(|| ecs_cluster_name(sandbox_id, config.cluster_name()).unwrap_or_default());

    let subnets = config.resolved_subnets(sandbox_id);
    let security_groups = config.resolved_security_groups(sandbox_id);

    for task_definition in config.task_definitions() {
        let request = build_task_definition_request(task_definition, resources)?;
        if let Some(existing) = record
            .task_definitions
            .iter()
            .find(|item| item.family == task_definition.family())
        {
            let _ = existing;
        } else {
            let instance = cloud.ensure_ecs_task_definition(endpoint, &request)?;
            record
                .task_definitions
                .push(EcsTaskDefinitionRecord::from_instance(&request, &instance));
        }
    }
    record.sort_canonical();

    for task_definition in config.task_definitions() {
        let request = build_task_definition_request(task_definition, resources)?;
        let Some(task_definition_record) = record
            .task_definitions
            .iter()
            .find(|item| item.family == task_definition.family())
            .cloned()
        else {
            return Err(EtherError::Runtime(format!(
                "ECS task definition {:?} was not registered",
                task_definition.family()
            )));
        };
        let launch_request = EcsLaunchRequest {
            cluster: cluster_name.clone(),
            task_definition: task_definition_record.arn.clone(),
            launch: task_definition.launch(),
            desired_count: task_definition.desired_count(),
            service_name: if task_definition.launch() == EcsLaunchMode::Service {
                Some(task_definition.family().to_string())
            } else {
                None
            },
            network_mode: task_definition.network_mode(),
            subnets: subnets.clone(),
            security_groups: security_groups.clone(),
        };
        match task_definition.launch() {
            EcsLaunchMode::RunTask => {
                let provisional = cloud.run_ecs_tasks(endpoint, &launch_request)?;
                let arns: Vec<String> = provisional.iter().map(|task| task.arn.clone()).collect();
                for task in &provisional {
                    record.tasks.retain(|existing| existing.arn != task.arn);
                    record.tasks.push(EcsTaskRecord::from_instance(
                        task_definition.family(),
                        &request.containers,
                        task_definition.network_mode(),
                        None,
                        task,
                    ));
                }
                record.sort_canonical();
                let running = cloud.wait_until_ecs_tasks_running(
                    endpoint,
                    &launch_request.cluster,
                    &arns,
                    ECS_WAIT_TIMEOUT_MS,
                )?;
                record.tasks.retain(|existing| {
                    !(existing.family == task_definition.family() && arns.contains(&existing.arn))
                });
                for task in &running {
                    record.tasks.retain(|existing| existing.arn != task.arn);
                    record.tasks.push(EcsTaskRecord::from_instance(
                        task_definition.family(),
                        &request.containers,
                        task_definition.network_mode(),
                        None,
                        task,
                    ));
                }
                record.sort_canonical();
            }
            EcsLaunchMode::Service => {
                let service_instance = cloud.ensure_ecs_service(endpoint, &launch_request)?;
                record.services.retain(|existing| {
                    !(existing.family == task_definition.family()
                        && existing.name == service_instance.name)
                });
                record.services.push(EcsServiceRecord::from_instance(
                    task_definition.family(),
                    &service_instance,
                ));
                record.sort_canonical();
                let service_name = service_instance.name.clone();
                let (ready_service, tasks) = cloud.wait_until_ecs_service_ready(
                    endpoint,
                    &launch_request.cluster,
                    &service_name,
                    &task_definition_record.arn,
                    task_definition.desired_count(),
                    ECS_WAIT_TIMEOUT_MS,
                )?;
                record.services.retain(|existing| {
                    !(existing.family == task_definition.family() && existing.name == service_name)
                });
                record.services.push(EcsServiceRecord::from_instance(
                    task_definition.family(),
                    &ready_service,
                ));
                record
                    .tasks
                    .retain(|existing| existing.family != task_definition.family());
                for task in &tasks {
                    record.tasks.push(EcsTaskRecord::from_instance(
                        task_definition.family(),
                        &request.containers,
                        task_definition.network_mode(),
                        Some(ready_service.arn.clone()),
                        task,
                    ));
                }
                record.sort_canonical();
            }
        }
    }
    record.sort_canonical();
    Ok(())
}

fn build_task_definition_request(
    config: &EcsTaskDefinitionConfig,
    resources: &ResourcesRecord,
) -> Result<EcsTaskDefinitionRequest, EtherError> {
    let mut containers = Vec::with_capacity(config.containers().len());
    for container in config.containers() {
        let environment: Vec<(String, String)> = container
            .env()
            .iter()
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        let mut secrets = Vec::with_capacity(container.secrets().len());
        for (env_var, secret_name) in container.secrets() {
            let secret = resources
                .secrets
                .iter()
                .find(|secret| secret.name == *secret_name)
                .ok_or_else(|| {
                    EtherError::Runtime(format!(
                        "ECS task definition {:?} container {:?} references unprovisioned secret {:?}",
                        config.family(),
                        container.name(),
                        secret_name
                    ))
                })?;
            secrets.push((env_var.clone(), secret.arn.clone()));
        }
        let health_check = container
            .health_check()
            .map(|health| EcsHealthCheckRequest {
                command: health.command().to_vec(),
                interval_seconds: health.interval_seconds(),
                timeout_seconds: health.timeout_seconds(),
                retries: health.retries(),
                start_period_seconds: health.start_period_seconds(),
            });
        containers.push(EcsContainerDefinitionRequest {
            name: container.name().to_string(),
            image: container.image().to_string(),
            command: container.command().to_vec(),
            environment,
            secrets,
            ports: container.ports().to_vec(),
            essential: container.essential(),
            health_check,
        });
    }
    Ok(EcsTaskDefinitionRequest {
        family: config.family().to_string(),
        network_mode: config.network_mode(),
        cpu: config.cpu(),
        memory: config.memory(),
        containers,
    })
}

pub(crate) fn cleanup_ecs(
    cloud: &dyn CloudProvisioner,
    endpoint: &str,
    record: &mut EcsRecord,
    continue_on_error: bool,
) -> Result<(), EtherError> {
    let mut first_error: Option<EtherError> = None;
    let Some(cluster) = record.cluster.clone() else {
        return Ok(());
    };
    let cluster_name = cluster.name.as_str();
    for service in record.services.iter_mut().rev() {
        if service.status == "deleted" {
            continue;
        }
        match cloud.delete_ecs_service(endpoint, cluster_name, &service.name) {
            Ok(_) => service.mark_deleted(),
            Err(error) => handle_cleanup_error(&mut first_error, error, continue_on_error)?,
        }
    }
    for task in record.tasks.iter_mut().rev() {
        if task.status == "deleted" {
            continue;
        }
        match cloud.stop_ecs_task(endpoint, cluster_name, &task.arn) {
            Ok(_) => task.mark_deleted(),
            Err(error) => handle_cleanup_error(&mut first_error, error, continue_on_error)?,
        }
    }
    for task_definition in record.task_definitions.iter_mut().rev() {
        if task_definition.status == "deleted" {
            continue;
        }
        match cloud.deregister_ecs_task_definition(endpoint, &task_definition.arn) {
            Ok(_) => task_definition.mark_deleted(),
            Err(error) => handle_cleanup_error(&mut first_error, error, continue_on_error)?,
        }
    }
    if let Some(cluster) = record.cluster.as_mut() {
        if cluster.status != "deleted" {
            match cloud.delete_ecs_cluster(endpoint, &cluster.name) {
                Ok(_) => cluster.mark_deleted(),
                Err(error) => handle_cleanup_error(&mut first_error, error, continue_on_error)?,
            }
        }
    }
    match first_error {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

fn handle_cleanup_error(
    first_error: &mut Option<EtherError>,
    error: EtherError,
    continue_on_error: bool,
) -> Result<(), EtherError> {
    if continue_on_error {
        if first_error.is_none() {
            *first_error = Some(error);
        }
        Ok(())
    } else {
        Err(error)
    }
}

pub(crate) async fn sweep_ecs_containers(
    runtime: &dyn ContainerRuntime,
    sandbox_id: &SandboxId,
    record: &EcsRecord,
) -> Result<Vec<String>, EtherError> {
    if record.is_empty() {
        return Ok(Vec::new());
    }
    let statuses = runtime.list_containers().await?;
    let expected_instance = format!("{}:{}", sandbox_id.as_str(), MINISTACK_CONTAINER_PORT);
    let task_arns: Vec<&str> = record.tasks.iter().map(|task| task.arn.as_str()).collect();
    let task_prefixes: Vec<String> = task_arns
        .iter()
        .filter_map(|arn| arn.rsplit('/').next())
        .map(|task_id| {
            let prefix: String = task_id.chars().take(8).collect();
            format!("{MINISTACK_ECS_CONTAINER_PREFIX}{prefix}-")
        })
        .collect();
    let mut removed = Vec::new();
    for status in statuses {
        let name = status.name.trim_start_matches('/').to_string();
        let owned_by_name = task_prefixes.iter().any(|prefix| name.starts_with(prefix));
        let owned_by_task_label = status
            .labels
            .get(ECS_TASK_ARN_LABEL_KEY)
            .is_some_and(|arn| task_arns.contains(&arn.as_str()));
        let owned_by_instance = status
            .labels
            .get(MINISTACK_ECS_LABEL_KEY)
            .map(String::as_str)
            == Some(MINISTACK_ECS_LABEL_VALUE)
            && status
                .labels
                .get(MINISTACK_INSTANCE_LABEL_KEY)
                .map(String::as_str)
                == Some(expected_instance.as_str());
        if owned_by_name || owned_by_task_label || owned_by_instance {
            runtime.stop_and_remove_container(&name).await?;
            removed.push(name);
        }
    }
    Ok(removed)
}
