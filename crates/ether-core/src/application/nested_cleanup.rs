use std::collections::BTreeSet;

use crate::domain::{
    container_owned_by_sandbox_with_identifiers, ministack_container_name,
    ministack_instance_label_value, network_owned_by_sandbox_with_identifiers,
    sandbox_network_name, volume_owned_by_sandbox_with_identifiers, EtherError, SandboxId,
    SandboxRecord,
};
use crate::ports::ContainerRuntime;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NestedCleanupTarget {
    pub sandbox_id: SandboxId,
    pub ministack_instance: String,
    pub ministack_container_name: String,
    pub network_name: String,
    pub identifiers: Vec<String>,
}

impl NestedCleanupTarget {
    pub fn from_sandbox_id(id: &SandboxId) -> Self {
        let ministack_container_name = ministack_container_name(id);
        let network_name = sandbox_network_name(id);
        let mut target = Self {
            sandbox_id: id.clone(),
            ministack_instance: ministack_instance_label_value(id),
            ministack_container_name: ministack_container_name.clone(),
            network_name: network_name.clone(),
            identifiers: Vec::new(),
        };
        target.insert_identifier(ministack_container_name);
        target.insert_identifier(network_name);
        target.normalize();
        target
    }

    pub fn from_record(record: &SandboxRecord) -> Self {
        let mut target = Self::from_sandbox_id(&record.id);
        if let Some(name) = &record.container_name {
            target.ministack_container_name = name.clone();
            target.insert_identifier(name.clone());
        }
        if let Some(name) = &record.network_name {
            target.network_name = name.clone();
            target.insert_identifier(name.clone());
        }
        if let Some(database) = &record.database {
            target.insert_identifier(database.instance_identifier.clone());
            if let Some(name) = &database.nested_container_name {
                target.insert_identifier(name.clone());
            }
        }
        for cache in [record.redis.as_ref(), record.memcached.as_ref()]
            .into_iter()
            .flatten()
        {
            target.insert_identifier(cache.instance_identifier.clone());
            if let Some(name) = &cache.nested_container_name {
                target.insert_identifier(name.clone());
            }
        }
        if let Some(opensearch) = &record.opensearch {
            target.insert_identifier(opensearch.domain_name.clone());
            if let Some(name) = &opensearch.nested_container_name {
                target.insert_identifier(name.clone());
            }
        }
        if let Some(cluster) = &record.ecs.cluster {
            target.insert_identifier(cluster.name.clone());
        }
        for task in &record.ecs.tasks {
            target.insert_identifier(task.arn.clone());
            if let Some(task_id) = task.arn.rsplit('/').next() {
                target.insert_identifier(task_id.to_string());
                if task_id.len() > 8 {
                    target.insert_identifier(task_id[..8].to_string());
                }
            }
        }
        for function in &record.lambda.functions {
            target.insert_identifier(function.name.clone());
        }
        if let Some(api_gateway) = &record.api_gateway {
            target.insert_identifier(api_gateway.api_id.clone());
            target.insert_identifier(api_gateway.name.clone());
        }
        target.normalize();
        target
    }

    pub fn with_identifier(mut self, identifier: impl Into<String>) -> Self {
        let identifier = identifier.into();
        self.insert_identifier(identifier);
        self.normalize();
        self
    }

    fn insert_identifier(&mut self, identifier: impl Into<String>) {
        let identifier = identifier.into().trim().to_string();
        if !identifier.is_empty() && !self.identifiers.contains(&identifier) {
            self.identifiers.push(identifier);
        }
    }

    fn normalize(&mut self) {
        self.identifiers.sort();
        self.identifiers.dedup();
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NestedCleanupReport {
    pub removed_containers: Vec<String>,
    pub removed_networks: Vec<String>,
    pub removed_volumes: Vec<String>,
    pub verified: bool,
}

impl NestedCleanupReport {
    pub fn is_empty(&self) -> bool {
        self.removed_containers.is_empty()
            && self.removed_networks.is_empty()
            && self.removed_volumes.is_empty()
    }

    pub fn merge(&mut self, other: NestedCleanupReport) {
        self.removed_containers.extend(other.removed_containers);
        self.removed_networks.extend(other.removed_networks);
        self.removed_volumes.extend(other.removed_volumes);
        self.removed_containers.sort();
        self.removed_containers.dedup();
        self.removed_networks.sort();
        self.removed_networks.dedup();
        self.removed_volumes.sort();
        self.removed_volumes.dedup();
        self.verified = other.verified;
    }

    pub fn event_detail_json(&self) -> String {
        let mut out = String::new();
        out.push_str("{\"containers\":");
        push_json_string_array(&mut out, &self.removed_containers);
        out.push_str(",\"networks\":");
        push_json_string_array(&mut out, &self.removed_networks);
        out.push_str(",\"volumes\":");
        push_json_string_array(&mut out, &self.removed_volumes);
        out.push_str(",\"verified\":");
        out.push_str(if self.verified { "true" } else { "false" });
        out.push('}');
        out
    }
}

fn push_json_string_array(out: &mut String, values: &[String]) {
    out.push('[');
    for (index, value) in values.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push('"');
        for ch in value.chars() {
            match ch {
                '"' => out.push_str("\\\""),
                '\\' => out.push_str("\\\\"),
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '\t' => out.push_str("\\t"),
                ch if (ch as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", ch as u32)),
                ch => out.push(ch),
            }
        }
        out.push('"');
    }
    out.push(']');
}

pub fn sandbox_has_nested_services(record: &SandboxRecord) -> bool {
    record.database.is_some()
        || record.redis.is_some()
        || record.memcached.is_some()
        || record.opensearch.is_some()
        || record.api_gateway.is_some()
        || !record.lambda.is_empty()
        || !record.ecs.is_empty()
        || !record.resources.is_empty()
}

pub async fn sweep_nested_resources(
    runtime: &dyn ContainerRuntime,
    target: &NestedCleanupTarget,
) -> Result<NestedCleanupReport, EtherError> {
    sweep_impl(runtime, target, false).await
}

pub async fn verify_nested_cleanup_after_ministack_stop(
    runtime: &dyn ContainerRuntime,
    target: &NestedCleanupTarget,
) -> Result<NestedCleanupReport, EtherError> {
    sweep_impl(runtime, target, true).await
}

async fn sweep_impl(
    runtime: &dyn ContainerRuntime,
    target: &NestedCleanupTarget,
    include_lifecycle_owned: bool,
) -> Result<NestedCleanupReport, EtherError> {
    let mut report = NestedCleanupReport::default();
    let skip_container = if include_lifecycle_owned {
        None
    } else {
        Some(target.ministack_container_name.as_str())
    };
    let skip_network = if include_lifecycle_owned {
        None
    } else {
        Some(target.network_name.as_str())
    };

    let mut container_names: BTreeSet<String> = BTreeSet::new();
    for status in runtime.list_containers().await? {
        let name = status.name.trim().trim_start_matches('/').to_string();
        if skip_container == Some(name.as_str()) {
            continue;
        }
        if container_owned_by_sandbox_with_identifiers(
            &status,
            &target.sandbox_id,
            &target.identifiers,
        ) {
            container_names.insert(name);
        }
    }
    for name in &container_names {
        remove_container_with_retry(runtime, name).await?;
        report.removed_containers.push(name.clone());
    }
    report.removed_containers.sort();

    let mut network_names: BTreeSet<String> = BTreeSet::new();
    for network in runtime.list_networks().await? {
        let name = network.name.trim().to_string();
        if skip_network == Some(name.as_str()) {
            continue;
        }
        if network_owned_by_sandbox_with_identifiers(
            &network,
            &target.sandbox_id,
            &target.identifiers,
        ) {
            network_names.insert(name);
        }
    }
    for name in &network_names {
        remove_network_with_retry(runtime, name).await?;
        report.removed_networks.push(name.clone());
    }
    report.removed_networks.sort();

    let mut volume_names: BTreeSet<String> = BTreeSet::new();
    for volume in runtime.list_volumes().await? {
        let name = volume.name.trim().to_string();
        if volume_owned_by_sandbox_with_identifiers(
            &volume,
            &target.sandbox_id,
            &target.identifiers,
        ) {
            volume_names.insert(name);
        }
    }
    for name in &volume_names {
        remove_volume_with_retry(runtime, name).await?;
        report.removed_volumes.push(name.clone());
    }
    report.removed_volumes.sort();

    let residual_containers: Vec<String> = runtime
        .list_containers()
        .await?
        .into_iter()
        .filter_map(|status| {
            let name = status.name.trim().trim_start_matches('/').to_string();
            if skip_container == Some(name.as_str()) {
                return None;
            }
            container_owned_by_sandbox_with_identifiers(
                &status,
                &target.sandbox_id,
                &target.identifiers,
            )
            .then_some(name)
        })
        .collect();
    let residual_networks: Vec<String> = runtime
        .list_networks()
        .await?
        .into_iter()
        .filter_map(|network| {
            let name = network.name.trim().to_string();
            if skip_network == Some(name.as_str()) {
                return None;
            }
            network_owned_by_sandbox_with_identifiers(
                &network,
                &target.sandbox_id,
                &target.identifiers,
            )
            .then_some(name)
        })
        .collect();
    let residual_volumes: Vec<String> = runtime
        .list_volumes()
        .await?
        .into_iter()
        .filter_map(|volume| {
            let name = volume.name.trim().to_string();
            volume_owned_by_sandbox_with_identifiers(
                &volume,
                &target.sandbox_id,
                &target.identifiers,
            )
            .then_some(name)
        })
        .collect();
    if !residual_containers.is_empty()
        || !residual_networks.is_empty()
        || !residual_volumes.is_empty()
    {
        let mut residual = residual_containers;
        residual.extend(residual_networks);
        residual.extend(residual_volumes);
        residual.sort();
        residual.dedup();
        return Err(EtherError::Runtime(format!(
            "nested cleanup verification found residual resources: {}",
            residual.join(", ")
        )));
    }
    report.verified = true;
    Ok(report)
}

async fn remove_container_with_retry(
    runtime: &dyn ContainerRuntime,
    name: &str,
) -> Result<(), EtherError> {
    let mut attempt = 0;
    loop {
        match runtime.stop_and_remove_container(name).await {
            Ok(()) => return Ok(()),
            Err(error) if attempt == 0 => {
                attempt += 1;
                let _ = error;
            }
            Err(error) => return Err(error),
        }
    }
}

async fn remove_network_with_retry(
    runtime: &dyn ContainerRuntime,
    name: &str,
) -> Result<(), EtherError> {
    let mut attempt = 0;
    loop {
        match runtime.remove_network(name).await {
            Ok(()) => return Ok(()),
            Err(error) if attempt == 0 => {
                attempt += 1;
                let _ = error;
            }
            Err(error) => return Err(error),
        }
    }
}

async fn remove_volume_with_retry(
    runtime: &dyn ContainerRuntime,
    name: &str,
) -> Result<(), EtherError> {
    let mut attempt = 0;
    loop {
        match runtime.remove_volume(name).await {
            Ok(()) => return Ok(()),
            Err(error) if attempt == 0 => {
                attempt += 1;
                let _ = error;
            }
            Err(error) => return Err(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::test_support::{block_on, CallLog, RecordingRuntime};
    use crate::domain::{ContainerStatus, NetworkStatus, VolumeStatus};

    fn labels(pairs: &[(&str, &str)]) -> std::collections::BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(key, value)| ((*key).to_string(), (*value).to_string()))
            .collect()
    }

    #[test]
    fn cleanup_sweeps_nested_containers_networks_volumes_by_sandbox_instance_label() {
        let calls = CallLog::new();
        let target = NestedCleanupTarget::from_sandbox_id(&SandboxId::new("sbx-1").expect("id"))
            .with_identifier("ether-sbx-1-postgres");
        let runtime = RecordingRuntime::new(calls.clone())
            .with_list_containers(vec![
                ContainerStatus::new(
                    "c1",
                    "ministack-rds-ether-sbx-1-postgres",
                    true,
                    "running",
                    None,
                )
                .with_labels(labels(&[("ministack.instance", "sbx-1:4566")])),
                ContainerStatus::new("c2", "ether-sandbox-sbx-1-ministack", true, "running", None)
                    .with_labels(labels(&[
                        ("ether.managed", "true"),
                        ("ether.sandbox", "sbx-1"),
                    ])),
                ContainerStatus::new(
                    "c3",
                    "ministack-rds-ether-sbx-2-postgres",
                    true,
                    "running",
                    None,
                )
                .with_labels(labels(&[("ministack.instance", "sbx-2:4566")])),
                ContainerStatus::new("c4", "user-container", true, "running", None),
            ])
            .with_list_networks(vec![
                NetworkStatus::new("n1", "ether-net-sbx-1"),
                NetworkStatus::new("n2", "ministack-net-sbx-1")
                    .with_labels(labels(&[("ether.sandbox", "sbx-1")])),
                NetworkStatus::new("n3", "ether-net-sbx-2")
                    .with_labels(labels(&[("ether.sandbox", "sbx-2")])),
                NetworkStatus::new("n4", "bridge"),
                NetworkStatus::new("n5", "user-network"),
            ])
            .with_list_volumes(vec![
                VolumeStatus::new("ministack-rds-ether-sbx-1-postgres"),
                VolumeStatus::new("ministack-labeled-sbx-1")
                    .with_labels(labels(&[("ether.sandbox", "sbx-1")])),
                VolumeStatus::new("ministack-labeled-sbx-2")
                    .with_labels(labels(&[("ether.sandbox", "sbx-2")])),
                VolumeStatus::new("user-volume"),
            ]);

        let report = block_on(sweep_nested_resources(&runtime, &target)).expect("sweep");
        assert_eq!(
            report.removed_containers,
            vec!["ministack-rds-ether-sbx-1-postgres".to_string()]
        );
        assert_eq!(
            report.removed_networks,
            vec!["ministack-net-sbx-1".to_string()]
        );
        assert_eq!(
            report.removed_volumes,
            vec![
                "ministack-labeled-sbx-1".to_string(),
                "ministack-rds-ether-sbx-1-postgres".to_string(),
            ]
        );
        assert!(report.verified);
        let calls_logged = calls.snapshot();
        assert!(calls_logged.contains(&"runtime.list_networks".to_string()));
        assert!(calls_logged.contains(&"runtime.list_volumes".to_string()));
        assert!(calls_logged
            .contains(&"runtime.remove_volume:ministack-rds-ether-sbx-1-postgres".to_string()));
        for untouched in [
            "runtime.stop_and_remove_container:ministack-rds-ether-sbx-2-postgres",
            "runtime.stop_and_remove_container:user-container",
            "runtime.stop_and_remove_container:ether-sandbox-sbx-1-ministack",
            "runtime.remove_network:ether-net-sbx-2",
            "runtime.remove_network:user-network",
            "runtime.remove_network:ether-net-sbx-1",
            "runtime.remove_volume:ministack-labeled-sbx-2",
            "runtime.remove_volume:user-volume",
        ] {
            assert!(
                !calls_logged.contains(&untouched.to_string()),
                "unexpected call {untouched} in {calls_logged:?}"
            );
        }

        let post_stop = block_on(verify_nested_cleanup_after_ministack_stop(
            &runtime, &target,
        ))
        .expect("post-stop verify");
        assert_eq!(
            post_stop.removed_containers,
            vec!["ether-sandbox-sbx-1-ministack".to_string()]
        );
        assert_eq!(
            post_stop.removed_networks,
            vec!["ether-net-sbx-1".to_string()]
        );
        assert!(!calls
            .snapshot()
            .iter()
            .any(|call| call.contains("sbx-2") || call.contains("user-")));
    }

    #[test]
    fn cleanup_preserves_unlabeled_user_resources_sharing_identifier_tokens() {
        let calls = CallLog::new();
        let target = NestedCleanupTarget::from_sandbox_id(&SandboxId::new("sbx-1").expect("id"))
            .with_identifier("echo-helper")
            .with_identifier("api-service");
        let runtime = RecordingRuntime::new(calls.clone())
            .with_list_containers(vec![
                ContainerStatus::new("u1", "user-echo-helper", true, "running", None),
                ContainerStatus::new("u2", "user-api-service", true, "running", None),
                ContainerStatus::new("u3", "ministack-lambda-echo-helper", true, "running", None),
            ])
            .with_list_networks(vec![
                NetworkStatus::new("un1", "user-echo-helper"),
                NetworkStatus::new("un2", "user-api-service"),
                NetworkStatus::new("un3", "ministack-net-api-service"),
            ])
            .with_list_volumes(vec![
                VolumeStatus::new("user-echo-helper"),
                VolumeStatus::new("ministack-volume-echo-helper"),
            ]);

        let report = block_on(sweep_nested_resources(&runtime, &target)).expect("sweep");
        assert_eq!(
            report.removed_containers,
            vec!["ministack-lambda-echo-helper".to_string()]
        );
        assert_eq!(
            report.removed_networks,
            vec!["ministack-net-api-service".to_string()]
        );
        assert_eq!(
            report.removed_volumes,
            vec!["ministack-volume-echo-helper".to_string()]
        );
        let calls_logged = calls.snapshot();
        for untouched in [
            "runtime.stop_and_remove_container:user-echo-helper",
            "runtime.stop_and_remove_container:user-api-service",
            "runtime.remove_network:user-echo-helper",
            "runtime.remove_network:user-api-service",
            "runtime.remove_volume:user-echo-helper",
        ] {
            assert!(
                !calls_logged.contains(&untouched.to_string()),
                "unexpected call {untouched} in {calls_logged:?}"
            );
        }
    }

    #[test]
    fn cleanup_reports_residual_owned_resources_retryably() {
        let calls = CallLog::new();
        let target = NestedCleanupTarget::from_sandbox_id(&SandboxId::new("sbx-1").expect("id"));
        let runtime = RecordingRuntime::new(calls.clone())
            .with_list_volumes(vec![VolumeStatus::new("ministack-volume-sbx-1")
                .with_labels(labels(&[("ether.sandbox", "sbx-1")]))])
            .with_remove_volume_error("volume busy");
        let error = block_on(sweep_nested_resources(&runtime, &target))
            .expect_err("residual volume must fail verification");
        assert!(matches!(error, EtherError::Runtime(_)));
        assert!(error.to_string().contains("volume busy"));
    }
}
