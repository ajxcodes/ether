use std::collections::BTreeMap;

use super::{EtherError, SandboxId};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeCapabilities {
    backend: String,
    version: Option<String>,
    worktree_support: bool,
}

impl RuntimeCapabilities {
    pub fn new(
        backend: impl Into<String>,
        version: Option<String>,
        worktree_support: bool,
    ) -> Result<Self, EtherError> {
        let backend = backend.into().trim().to_string();
        if backend.is_empty() {
            return Err(EtherError::Runtime(
                "runtime backend name must not be empty".to_string(),
            ));
        }
        Ok(Self {
            backend,
            version,
            worktree_support,
        })
    }

    pub fn backend(&self) -> &str {
        &self.backend
    }

    pub fn version(&self) -> Option<&str> {
        self.version.as_deref()
    }

    pub fn worktree_support(&self) -> bool {
        self.worktree_support
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PortBinding {
    pub container_port: u16,
    pub host_port: u16,
}

impl PortBinding {
    pub const fn new(container_port: u16, host_port: u16) -> Self {
        Self {
            container_port,
            host_port,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PruneReport {
    pub removed: Vec<SandboxId>,
    pub removed_networks: Vec<NetworkId>,
    pub removed_rds_instances: Vec<String>,
    pub removed_cache_instances: Vec<String>,
    pub removed_secrets: Vec<String>,
    pub removed_queues: Vec<String>,
    pub removed_topics: Vec<String>,
    pub removed_subscriptions: Vec<String>,
    pub removed_event_buses: Vec<String>,
    pub removed_event_rules: Vec<String>,
    pub removed_event_targets: Vec<String>,
    pub removed_ecs_clusters: Vec<String>,
    pub removed_ecs_services: Vec<String>,
    pub removed_ecs_tasks: Vec<String>,
    pub removed_ecs_task_definitions: Vec<String>,
    pub removed_opensearch_domains: Vec<String>,
    pub removed_api_gateway_apis: Vec<String>,
    pub removed_lambda_functions: Vec<String>,
}

impl PruneReport {
    pub fn new(removed: Vec<SandboxId>) -> Self {
        Self {
            removed,
            removed_networks: Vec::new(),
            removed_rds_instances: Vec::new(),
            removed_cache_instances: Vec::new(),
            removed_secrets: Vec::new(),
            removed_queues: Vec::new(),
            removed_topics: Vec::new(),
            removed_subscriptions: Vec::new(),
            removed_event_buses: Vec::new(),
            removed_event_rules: Vec::new(),
            removed_event_targets: Vec::new(),
            removed_ecs_clusters: Vec::new(),
            removed_ecs_services: Vec::new(),
            removed_ecs_tasks: Vec::new(),
            removed_ecs_task_definitions: Vec::new(),
            removed_opensearch_domains: Vec::new(),
            removed_api_gateway_apis: Vec::new(),
            removed_lambda_functions: Vec::new(),
        }
    }

    pub fn from_parts(removed: Vec<SandboxId>, removed_networks: Vec<NetworkId>) -> Self {
        Self {
            removed,
            removed_networks,
            removed_rds_instances: Vec::new(),
            removed_cache_instances: Vec::new(),
            removed_secrets: Vec::new(),
            removed_queues: Vec::new(),
            removed_topics: Vec::new(),
            removed_subscriptions: Vec::new(),
            removed_event_buses: Vec::new(),
            removed_event_rules: Vec::new(),
            removed_event_targets: Vec::new(),
            removed_ecs_clusters: Vec::new(),
            removed_ecs_services: Vec::new(),
            removed_ecs_tasks: Vec::new(),
            removed_ecs_task_definitions: Vec::new(),
            removed_opensearch_domains: Vec::new(),
            removed_api_gateway_apis: Vec::new(),
            removed_lambda_functions: Vec::new(),
        }
    }

    pub fn with_removed_rds_instances(mut self, removed_rds_instances: Vec<String>) -> Self {
        self.removed_rds_instances = removed_rds_instances;
        self
    }

    pub fn with_removed_cache_instances(mut self, removed_cache_instances: Vec<String>) -> Self {
        self.removed_cache_instances = removed_cache_instances;
        self
    }

    #[allow(clippy::too_many_arguments)]
    pub fn with_removed_resources(
        mut self,
        removed_secrets: Vec<String>,
        removed_queues: Vec<String>,
        removed_topics: Vec<String>,
        removed_subscriptions: Vec<String>,
        removed_event_buses: Vec<String>,
        removed_event_rules: Vec<String>,
        removed_event_targets: Vec<String>,
    ) -> Self {
        self.removed_secrets = removed_secrets;
        self.removed_queues = removed_queues;
        self.removed_topics = removed_topics;
        self.removed_subscriptions = removed_subscriptions;
        self.removed_event_buses = removed_event_buses;
        self.removed_event_rules = removed_event_rules;
        self.removed_event_targets = removed_event_targets;
        self
    }

    pub fn with_removed_ecs(
        mut self,
        removed_ecs_clusters: Vec<String>,
        removed_ecs_services: Vec<String>,
        removed_ecs_tasks: Vec<String>,
        removed_ecs_task_definitions: Vec<String>,
    ) -> Self {
        self.removed_ecs_clusters = removed_ecs_clusters;
        self.removed_ecs_services = removed_ecs_services;
        self.removed_ecs_tasks = removed_ecs_tasks;
        self.removed_ecs_task_definitions = removed_ecs_task_definitions;
        self
    }

    pub fn with_removed_opensearch_domains(
        mut self,
        removed_opensearch_domains: Vec<String>,
    ) -> Self {
        self.removed_opensearch_domains = removed_opensearch_domains;
        self
    }

    pub fn with_removed_api_gateway_apis(mut self, removed_api_gateway_apis: Vec<String>) -> Self {
        self.removed_api_gateway_apis = removed_api_gateway_apis;
        self
    }

    pub fn with_removed_lambda_functions(mut self, removed_lambda_functions: Vec<String>) -> Self {
        self.removed_lambda_functions = removed_lambda_functions;
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuntimeStatus {
    Ok,
    Degraded,
    Unavailable,
}

impl RuntimeStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Degraded => "degraded",
            Self::Unavailable => "unavailable",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeHealthReport {
    pub status: RuntimeStatus,
    pub engine: String,
    pub version: Option<String>,
    pub socket_path: Option<String>,
    pub rootless: bool,
    pub arch: String,
    pub os: String,
    pub warnings: Vec<String>,
}

impl RuntimeHealthReport {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        status: RuntimeStatus,
        engine: impl Into<String>,
        version: Option<String>,
        socket_path: Option<String>,
        rootless: bool,
        arch: impl Into<String>,
        os: impl Into<String>,
        warnings: Vec<String>,
    ) -> Result<Self, EtherError> {
        let engine = engine.into().trim().to_string();
        let arch = arch.into().trim().to_string();
        let os = os.into().trim().to_string();
        if engine.is_empty() || arch.is_empty() || os.is_empty() {
            return Err(EtherError::Runtime(
                "runtime health report requires non-empty engine, arch, and os".to_string(),
            ));
        }
        Ok(Self {
            status,
            engine,
            version,
            socket_path,
            rootless,
            arch,
            os,
            warnings,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageInfo {
    pub image: String,
    pub id: Option<String>,
}

impl ImageInfo {
    pub fn new(image: impl Into<String>, id: Option<String>) -> Self {
        Self {
            image: image.into(),
            id,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkId(String);

impl NetworkId {
    pub fn new(value: impl Into<String>) -> Result<Self, EtherError> {
        let value = value.into();
        let value = value.trim().to_string();
        if value.is_empty() {
            return Err(EtherError::Runtime(
                "network id must not be empty".to_string(),
            ));
        }
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VolumeMount {
    pub source: String,
    pub target: String,
    pub readonly: bool,
    pub options: Vec<String>,
}

impl VolumeMount {
    pub fn new(source: impl Into<String>, target: impl Into<String>, readonly: bool) -> Self {
        Self {
            source: source.into(),
            target: target.into(),
            readonly,
            options: Vec::new(),
        }
    }

    pub fn with_option(mut self, option: impl Into<String>) -> Self {
        self.options.push(option.into());
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeSocketMount {
    pub host_path: String,
    pub container_path: String,
    pub relabel_private: bool,
}

impl RuntimeSocketMount {
    pub fn new(
        host_path: impl Into<String>,
        container_path: impl Into<String>,
        relabel_private: bool,
    ) -> Result<Self, EtherError> {
        let host_path = host_path.into().trim().to_string();
        let container_path = container_path.into().trim().to_string();
        if host_path.is_empty() || container_path.is_empty() {
            return Err(EtherError::Runtime(
                "runtime socket mount requires non-empty host and container paths".to_string(),
            ));
        }
        Ok(Self {
            host_path,
            container_path,
            relabel_private,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NestedContainerSupport {
    Supported(RuntimeSocketMount),
    Unsupported { warning: String },
}

impl NestedContainerSupport {
    pub fn unsupported(warning: impl Into<String>) -> Self {
        Self::Unsupported {
            warning: warning.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContainerSpec {
    pub name: String,
    pub image: String,
    pub labels: BTreeMap<String, String>,
    pub env: BTreeMap<String, String>,
    pub mounts: Vec<VolumeMount>,
    pub network: Option<String>,
    pub ports: Vec<PortBinding>,
}

impl ContainerSpec {
    pub fn new(
        name: impl Into<String>,
        image: impl Into<String>,
        labels: BTreeMap<String, String>,
        env: BTreeMap<String, String>,
        mounts: Vec<VolumeMount>,
        network: Option<String>,
    ) -> Result<Self, EtherError> {
        let name = name.into().trim().to_string();
        if name.is_empty() {
            return Err(EtherError::Runtime(
                "container name must not be empty".to_string(),
            ));
        }
        let image = image.into().trim().to_string();
        if image.is_empty() {
            return Err(EtherError::Runtime(
                "container image must not be empty".to_string(),
            ));
        }
        Ok(Self {
            name,
            image,
            labels,
            env,
            mounts,
            network,
            ports: Vec::new(),
        })
    }

    pub fn with_port_binding(mut self, binding: PortBinding) -> Self {
        self.ports.push(binding);
        self
    }

    pub fn with_network(mut self, network: impl Into<String>) -> Self {
        self.network = Some(network.into());
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContainerInstance {
    pub id: String,
    pub name: String,
    pub image: String,
}

impl ContainerInstance {
    pub fn new(id: impl Into<String>, name: impl Into<String>, image: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            image: image.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkStatus {
    pub id: String,
    pub name: String,
    pub labels: BTreeMap<String, String>,
}

impl NetworkStatus {
    pub fn new(id: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            labels: BTreeMap::new(),
        }
    }

    pub fn with_labels(mut self, labels: BTreeMap<String, String>) -> Self {
        self.labels = labels;
        self
    }

    pub fn label(&self, key: &str) -> Option<&str> {
        self.labels.get(key).map(String::as_str)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VolumeStatus {
    pub name: String,
    pub labels: BTreeMap<String, String>,
}

impl VolumeStatus {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            labels: BTreeMap::new(),
        }
    }

    pub fn with_labels(mut self, labels: BTreeMap<String, String>) -> Self {
        self.labels = labels;
        self
    }

    pub fn label(&self, key: &str) -> Option<&str> {
        self.labels.get(key).map(String::as_str)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContainerStatus {
    pub id: String,
    pub name: String,
    pub running: bool,
    pub state: String,
    pub exit_code: Option<i32>,
    pub started_at: Option<String>,
    pub ports: Vec<PortBinding>,
    pub labels: BTreeMap<String, String>,
}

impl ContainerStatus {
    pub fn new(
        id: impl Into<String>,
        name: impl Into<String>,
        running: bool,
        state: impl Into<String>,
        exit_code: Option<i32>,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            running,
            state: state.into(),
            exit_code,
            started_at: None,
            ports: Vec::new(),
            labels: BTreeMap::new(),
        }
    }

    pub fn with_details(mut self, started_at: Option<String>, ports: Vec<PortBinding>) -> Self {
        self.started_at = started_at;
        self.ports = ports;
        self
    }

    pub fn with_labels(mut self, labels: BTreeMap<String, String>) -> Self {
        self.labels = labels;
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runtime_status_maps_to_stable_strings() {
        assert_eq!(RuntimeStatus::Ok.as_str(), "ok");
        assert_eq!(RuntimeStatus::Degraded.as_str(), "degraded");
        assert_eq!(RuntimeStatus::Unavailable.as_str(), "unavailable");
    }

    #[test]
    fn runtime_health_report_rejects_empty_required_fields() {
        assert!(RuntimeHealthReport::new(
            RuntimeStatus::Ok,
            " ",
            None,
            None,
            false,
            "x86_64",
            "linux",
            Vec::new(),
        )
        .is_err());
        assert!(RuntimeHealthReport::new(
            RuntimeStatus::Ok,
            "podman",
            None,
            None,
            false,
            "",
            "linux",
            Vec::new(),
        )
        .is_err());
        assert!(RuntimeHealthReport::new(
            RuntimeStatus::Ok,
            "podman",
            None,
            None,
            false,
            "x86_64",
            "  ",
            Vec::new(),
        )
        .is_err());
    }

    #[test]
    fn network_and_container_spec_validate_required_fields() {
        assert!(NetworkId::new("  ").is_err());
        assert_eq!(
            NetworkId::new(" net-1 ").expect("network id").as_str(),
            "net-1"
        );

        let spec = ContainerSpec::new(
            " sbx-1 ",
            " image:1 ",
            BTreeMap::new(),
            BTreeMap::new(),
            Vec::new(),
            None,
        )
        .expect("valid container spec");
        assert_eq!(spec.name, "sbx-1");
        assert_eq!(spec.image, "image:1");

        assert!(ContainerSpec::new(
            " ",
            "image:1",
            BTreeMap::new(),
            BTreeMap::new(),
            Vec::new(),
            None,
        )
        .is_err());
        assert!(ContainerSpec::new(
            "sbx-1",
            " ",
            BTreeMap::new(),
            BTreeMap::new(),
            Vec::new(),
            None,
        )
        .is_err());
    }
}
