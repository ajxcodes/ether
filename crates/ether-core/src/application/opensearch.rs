use crate::domain::{
    opensearch_domain_name, EtherError, OpensearchConfig, OpensearchDomainRecord,
    OpensearchProvisionRequest, PortBinding, SandboxId,
};
use crate::ports::{CloudProvisioner, ContainerRuntime};

const OPENSEARCH_CONTAINER_PORT: u16 = 9200;
const OPENSEARCH_DASHBOARDS_CONTAINER_PORT: u16 = 5601;

#[allow(clippy::too_many_arguments)]
pub(crate) async fn provision_opensearch(
    cloud: &dyn CloudProvisioner,
    runtime: &dyn ContainerRuntime,
    endpoint: &str,
    sandbox_id: &SandboxId,
    config: &OpensearchConfig,
    timeout_ms: u64,
    opensearch_base_port: u16,
    dashboards_base_port: u16,
    record: &mut Option<OpensearchDomainRecord>,
) -> Result<(), EtherError> {
    let domain_name = opensearch_domain_name(sandbox_id, config.domain_name())?;
    let request = OpensearchProvisionRequest {
        domain_name: domain_name.clone(),
        engine_version: config.engine_version().to_string(),
        instance_type: config.instance_type().to_string(),
        instance_count: config.instance_count(),
        dashboards: config.dashboards(),
        timeout_ms,
    };
    let ensured = cloud.ensure_opensearch_domain(endpoint, &request)?;
    *record = Some(OpensearchDomainRecord::from_instance(
        &request,
        &ensured,
        String::new(),
        None,
        None,
    ));
    let available = cloud.wait_until_opensearch_available(endpoint, &request)?;

    let mut opensearch_ports: Vec<PortBinding> = Vec::new();
    let mut dashboard_ports: Vec<PortBinding> = Vec::new();
    let mut nested_container_name: Option<String> = None;
    let target = domain_name.to_ascii_lowercase();
    if let Ok(statuses) = runtime.list_containers().await {
        for status in statuses {
            let name = status.name.trim_start_matches('/').to_string();
            let lower = name.to_ascii_lowercase();
            if !lower.contains("opensearch") || !lower.contains(&target) {
                continue;
            }
            let ports = match runtime.inspect_container(&status.name).await {
                Ok(Some(inspected)) => inspected.ports,
                _ => status.ports.clone(),
            };
            let is_dashboard = lower.contains("dashboards");
            if is_dashboard {
                dashboard_ports.extend(ports);
            } else {
                if nested_container_name.is_none() {
                    nested_container_name = Some(name.clone());
                }
                opensearch_ports.extend(ports);
            }
        }
    }

    let host_port = resolve_published_port(
        &opensearch_ports,
        OPENSEARCH_CONTAINER_PORT,
        opensearch_base_port,
    );
    let endpoint_url = format!("http://127.0.0.1:{host_port}");
    let dashboards_url = if config.dashboards() {
        let dashboard_port = resolve_published_port(
            &dashboard_ports,
            OPENSEARCH_DASHBOARDS_CONTAINER_PORT,
            dashboards_base_port,
        );
        Some(format!("http://127.0.0.1:{dashboard_port}"))
    } else {
        None
    };
    cloud.wait_until_opensearch_health(&endpoint_url, timeout_ms)?;

    *record = Some(OpensearchDomainRecord::from_instance(
        &request,
        &available,
        endpoint_url,
        dashboards_url,
        nested_container_name,
    ));
    Ok(())
}

fn resolve_published_port(bindings: &[PortBinding], container_port: u16, fallback: u16) -> u16 {
    bindings
        .iter()
        .find(|binding| binding.container_port == container_port)
        .map(|binding| binding.host_port)
        .or_else(|| {
            bindings
                .iter()
                .find(|binding| binding.host_port == fallback)
                .map(|binding| binding.host_port)
        })
        .unwrap_or(fallback)
}

pub(crate) fn cleanup_opensearch(
    cloud: &dyn CloudProvisioner,
    endpoint: &str,
    record: &mut OpensearchDomainRecord,
    _continue_on_error: bool,
) -> Result<(), EtherError> {
    if record.status == "deleted" {
        return Ok(());
    }
    match cloud.delete_opensearch_domain(endpoint, &record.domain_name) {
        Ok(_) => {
            record.mark_deleted();
            Ok(())
        }
        Err(error) => Err(error),
    }
}

pub(crate) async fn sweep_opensearch_containers(
    runtime: &dyn ContainerRuntime,
    sandbox_id: &SandboxId,
    domain_names: &[String],
) -> Result<Vec<String>, EtherError> {
    if domain_names.is_empty() {
        return Ok(Vec::new());
    }
    let statuses = runtime.list_containers().await?;
    let expected_instance_prefix = format!("{}:", sandbox_id.as_str());
    let mut removed = Vec::new();
    for status in statuses {
        let name = status.name.trim_start_matches('/').to_string();
        let lower = name.to_ascii_lowercase();
        if let Some(owner) = status.labels.get("ether.sandbox") {
            if owner != sandbox_id.as_str() {
                continue;
            }
        }
        if let Some(instance) = status.labels.get("ministack.instance") {
            if !instance.starts_with(&expected_instance_prefix) {
                continue;
            }
        }
        let name_match = (lower.starts_with("ministack-opensearch-")
            || lower.starts_with("ministack-opensearch-dashboards-"))
            && domain_names
                .iter()
                .any(|domain| name.contains(domain.as_str()));
        let label_match = status
            .labels
            .get("com.ministack.service")
            .map(String::as_str)
            == Some("opensearch")
            && status
                .labels
                .get("com.ministack.domain")
                .is_some_and(|domain| domain_names.iter().any(|name| name == domain));
        if name_match || label_match {
            runtime.stop_and_remove_container(&name).await?;
            removed.push(name);
        }
    }
    Ok(removed)
}
