use std::collections::BTreeMap;
use std::fmt;

use super::ecs::{ECS_TASK_ARN_LABEL_KEY, MINISTACK_INSTANCE_LABEL_KEY};
use super::{
    ApiGatewayRecord, CacheInstanceRecord, CacheStatusReport, ContainerStatus, EcsRecord,
    EtherError, LambdaRecord, NetworkStatus, OpensearchDomainRecord, OpensearchStatusReport,
    PortBinding, RdsInstanceRecord, ResourcesRecord, VolumeStatus,
};

macro_rules! define_managed_label {
    ($key:literal, $value:literal) => {
        pub const LABEL_MANAGED_KEY: &str = $key;
        pub const MANAGED_LABEL_VALUE: &str = $value;
        pub const MANAGED_LABEL: &str = concat!($key, "=", $value);
    };
}

define_managed_label!("ether.managed", "true");

pub const LABEL_ROLE_KEY: &str = "ether.role";
pub const LABEL_SANDBOX_KEY: &str = "ether.sandbox";
pub const MINISTACK_LABEL_KEY: &str = "ministack";

pub const ROLE_MINISTACK: &str = "ministack";
pub const ROLE_NETWORK: &str = "network";

pub const SANDBOX_CONTAINER_PREFIX: &str = "ether-sandbox-";
pub const LEGACY_CONTAINER_PREFIX: &str = "codeloop-sandbox-";
pub const MINISTACK_CONTAINER_SUFFIX: &str = "-ministack";
pub const MINISTACK_CONTAINER_PORT: u16 = 4566;
pub const MINISTACK_SOCKET_TARGET: &str = "/var/run/docker.sock";

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SandboxId(String);

impl SandboxId {
    pub fn new(value: impl Into<String>) -> Result<Self, EtherError> {
        let value = value.into();
        if value.is_empty()
            || !value
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')
        {
            return Err(EtherError::InvalidSandboxId(value));
        }
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SandboxId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

pub fn ministack_container_name(id: &SandboxId) -> String {
    format!(
        "{}{}{}",
        SANDBOX_CONTAINER_PREFIX,
        id.as_str(),
        MINISTACK_CONTAINER_SUFFIX
    )
}

pub fn sandbox_network_name(id: &SandboxId) -> String {
    format!("ether-net-{}", id.as_str())
}

pub fn ministack_endpoint_url(port: u16) -> String {
    format!("http://localhost:{port}")
}

pub fn sandbox_label_filter(id: &SandboxId) -> String {
    format!("{LABEL_SANDBOX_KEY}={}", id.as_str())
}

pub fn is_sandbox_container_name(raw: &str) -> bool {
    let trimmed = raw.trim().trim_start_matches('/');
    trimmed.starts_with(SANDBOX_CONTAINER_PREFIX) || trimmed.starts_with(LEGACY_CONTAINER_PREFIX)
}

pub fn sandbox_id_from_container_name(raw: &str) -> Option<SandboxId> {
    let trimmed = raw.trim().trim_start_matches('/');
    if trimmed.is_empty() {
        return None;
    }
    let candidate = if let Some(rest) = trimmed.strip_prefix(SANDBOX_CONTAINER_PREFIX) {
        rest.strip_suffix(MINISTACK_CONTAINER_SUFFIX)
            .unwrap_or(rest)
    } else if let Some(rest) = trimmed.strip_prefix(LEGACY_CONTAINER_PREFIX) {
        rest
    } else {
        trimmed
    };
    SandboxId::new(candidate).ok()
}

pub fn managed_labels(id: &SandboxId, role: &str) -> BTreeMap<String, String> {
    let mut labels = BTreeMap::new();
    labels.insert(
        LABEL_MANAGED_KEY.to_string(),
        MANAGED_LABEL_VALUE.to_string(),
    );
    labels.insert(LABEL_SANDBOX_KEY.to_string(), id.as_str().to_string());
    labels.insert(LABEL_ROLE_KEY.to_string(), role.to_string());
    labels
}

pub fn ministack_instance_label_value(id: &SandboxId) -> String {
    format!("{}:{}", id.as_str(), MINISTACK_CONTAINER_PORT)
}

fn is_word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn contains_token(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return false;
    }
    let bytes = haystack.as_bytes();
    let needle_len = needle.len();
    let mut offset = 0;
    while let Some(position) = haystack[offset..].find(needle) {
        let index = offset + position;
        let before_ok = index == 0 || !is_word_byte(bytes[index - 1]);
        let after = index + needle_len;
        let after_ok = after >= bytes.len() || !is_word_byte(bytes[after]);
        if before_ok && after_ok {
            return true;
        }
        offset = index + 1;
        if offset >= haystack.len() {
            break;
        }
    }
    false
}

fn matches_sandbox_token(name: &str, id: &SandboxId) -> bool {
    let normalized = id.as_str().to_ascii_lowercase().replace('_', "-");
    contains_token(name, id.as_str()) || contains_token(name, &normalized)
}

fn is_managed_resource_prefix(name: &str) -> bool {
    name.starts_with("ministack-")
        || name.starts_with(SANDBOX_CONTAINER_PREFIX)
        || name.starts_with(LEGACY_CONTAINER_PREFIX)
        || name.starts_with("ether-")
}

fn label_owns_sandbox_instance(labels: &BTreeMap<String, String>, id: &SandboxId) -> Option<bool> {
    let expected = ministack_instance_label_value(id);
    if let Some(instance) = labels.get(MINISTACK_INSTANCE_LABEL_KEY) {
        return Some(instance == &expected);
    }
    if let Some(owner) = labels.get(LABEL_SANDBOX_KEY) {
        return Some(owner == id.as_str());
    }
    None
}

pub fn container_owned_by_sandbox(status: &ContainerStatus, id: &SandboxId) -> bool {
    container_owned_by_sandbox_with_identifiers(status, id, &[])
}

pub fn container_owned_by_sandbox_with_identifiers(
    status: &ContainerStatus,
    id: &SandboxId,
    identifiers: &[String],
) -> bool {
    if let Some(owned) = label_owns_sandbox_instance(&status.labels, id) {
        if owned && status.labels.contains_key(MINISTACK_INSTANCE_LABEL_KEY) {
            return true;
        }
        if status.labels.contains_key(MINISTACK_INSTANCE_LABEL_KEY) {
            return false;
        }
        let managed =
            status.labels.get(LABEL_MANAGED_KEY).map(String::as_str) == Some(MANAGED_LABEL_VALUE);
        if managed {
            return owned;
        }
        if !owned {
            return false;
        }
    }
    let name = status.name.trim().trim_start_matches('/');
    if is_sandbox_container_name(name) {
        return sandbox_id_from_container_name(name).as_ref() == Some(id);
    }
    if let Some(task_arn) = status.labels.get(ECS_TASK_ARN_LABEL_KEY) {
        return identifiers.iter().any(|identifier| identifier == task_arn);
    }
    if is_managed_resource_prefix(name)
        && identifiers
            .iter()
            .any(|identifier| contains_token(name, identifier))
    {
        return true;
    }
    is_managed_resource_prefix(name) && matches_sandbox_token(name, id)
}

pub fn network_owned_by_sandbox(status: &NetworkStatus, id: &SandboxId) -> bool {
    network_owned_by_sandbox_with_identifiers(status, id, &[])
}

pub fn network_owned_by_sandbox_with_identifiers(
    status: &NetworkStatus,
    id: &SandboxId,
    identifiers: &[String],
) -> bool {
    let name = status.name.trim();
    if name.is_empty() || matches!(name, "bridge" | "host" | "none") {
        return false;
    }
    if let Some(owned) = label_owns_sandbox_instance(&status.labels, id) {
        return owned;
    }
    if name == sandbox_network_name(id) {
        return true;
    }
    if is_managed_resource_prefix(name)
        && identifiers
            .iter()
            .any(|identifier| name == identifier || contains_token(name, identifier))
    {
        return true;
    }
    false
}

pub fn volume_owned_by_sandbox(status: &VolumeStatus, id: &SandboxId) -> bool {
    volume_owned_by_sandbox_with_identifiers(status, id, &[])
}

pub fn volume_owned_by_sandbox_with_identifiers(
    status: &VolumeStatus,
    id: &SandboxId,
    identifiers: &[String],
) -> bool {
    let name = status.name.trim();
    if name.is_empty() {
        return false;
    }
    if let Some(owned) = label_owns_sandbox_instance(&status.labels, id) {
        return owned;
    }
    if !is_managed_resource_prefix(name) {
        return false;
    }
    if identifiers
        .iter()
        .any(|identifier| contains_token(name, identifier))
    {
        return true;
    }
    matches_sandbox_token(name, id)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SandboxState {
    Defined,
    Running,
    Degraded,
    Stopped,
    Failed,
}

impl SandboxState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Defined => "DEFINED",
            Self::Running => "RUNNING",
            Self::Degraded => "DEGRADED",
            Self::Stopped => "STOPPED",
            Self::Failed => "FAILED",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxRecord {
    pub id: SandboxId,
    pub state: SandboxState,
    pub container_name: Option<String>,
    pub container_id: Option<String>,
    pub network_name: Option<String>,
    pub network_id: Option<String>,
    pub endpoint_url: Option<String>,
    pub port: Option<u16>,
    pub image: Option<String>,
    pub started_at_unix_secs: Option<u64>,
    pub updated_at_unix_secs: Option<u64>,
    pub seeded_buckets: Vec<String>,
    pub seeded_tables: Vec<String>,
    pub warnings: Vec<String>,
    pub nested_containers: bool,
    pub runtime_socket: Option<String>,
    pub database: Option<RdsInstanceRecord>,
    pub redis: Option<CacheInstanceRecord>,
    pub memcached: Option<CacheInstanceRecord>,
    pub resources: ResourcesRecord,
    pub ecs: EcsRecord,
    pub opensearch: Option<OpensearchDomainRecord>,
    pub api_gateway: Option<ApiGatewayRecord>,
    pub lambda: LambdaRecord,
}

impl SandboxRecord {
    pub fn new(id: SandboxId, state: SandboxState) -> Self {
        Self {
            id,
            state,
            container_name: None,
            container_id: None,
            network_name: None,
            network_id: None,
            endpoint_url: None,
            port: None,
            image: None,
            started_at_unix_secs: None,
            updated_at_unix_secs: None,
            seeded_buckets: Vec::new(),
            seeded_tables: Vec::new(),
            warnings: Vec::new(),
            nested_containers: false,
            runtime_socket: None,
            database: None,
            redis: None,
            memcached: None,
            resources: ResourcesRecord::default(),
            ecs: EcsRecord::default(),
            opensearch: None,
            api_gateway: None,
            lambda: LambdaRecord::default(),
        }
    }

    pub fn with_container(
        mut self,
        container_id: impl Into<String>,
        container_name: impl Into<String>,
    ) -> Self {
        self.container_id = Some(container_id.into());
        self.container_name = Some(container_name.into());
        self
    }

    pub fn with_network(
        mut self,
        network_id: impl Into<String>,
        network_name: impl Into<String>,
    ) -> Self {
        self.network_id = Some(network_id.into());
        self.network_name = Some(network_name.into());
        self
    }

    pub fn with_endpoint(mut self, endpoint_url: impl Into<String>, port: u16) -> Self {
        self.endpoint_url = Some(endpoint_url.into());
        self.port = Some(port);
        self
    }

    pub fn with_image(mut self, image: impl Into<String>) -> Self {
        self.image = Some(image.into());
        self
    }

    pub fn with_seeding(mut self, buckets: Vec<String>, tables: Vec<String>) -> Self {
        self.seeded_buckets = buckets;
        self.seeded_tables = tables;
        self
    }

    pub fn with_warnings(mut self, warnings: Vec<String>) -> Self {
        self.warnings = warnings;
        self
    }

    pub fn with_nested_runtime(
        mut self,
        nested_containers: bool,
        runtime_socket: Option<String>,
    ) -> Self {
        self.nested_containers = nested_containers;
        self.runtime_socket = runtime_socket;
        self
    }

    pub fn with_database(mut self, database: Option<RdsInstanceRecord>) -> Self {
        self.database = database;
        self
    }

    pub fn with_redis(mut self, redis: Option<CacheInstanceRecord>) -> Self {
        self.redis = redis;
        self
    }

    pub fn with_memcached(mut self, memcached: Option<CacheInstanceRecord>) -> Self {
        self.memcached = memcached;
        self
    }

    pub fn with_resources(mut self, resources: ResourcesRecord) -> Self {
        self.resources = resources;
        self
    }

    pub fn with_ecs(mut self, ecs: EcsRecord) -> Self {
        self.ecs = ecs;
        self
    }

    pub fn with_opensearch(mut self, opensearch: Option<OpensearchDomainRecord>) -> Self {
        self.opensearch = opensearch;
        self
    }

    pub fn with_api_gateway(mut self, api_gateway: Option<ApiGatewayRecord>) -> Self {
        self.api_gateway = api_gateway;
        self
    }

    pub fn with_lambda(mut self, lambda: LambdaRecord) -> Self {
        self.lambda = lambda;
        self
    }

    pub fn with_timestamps(
        mut self,
        started_at_unix_secs: Option<u64>,
        updated_at_unix_secs: Option<u64>,
    ) -> Self {
        self.started_at_unix_secs = started_at_unix_secs;
        self.updated_at_unix_secs = updated_at_unix_secs;
        self
    }

    pub fn mark_stopped(&mut self, now_unix_secs: u64) {
        self.state = SandboxState::Stopped;
        self.container_id = None;
        self.started_at_unix_secs = None;
        self.updated_at_unix_secs = Some(now_unix_secs);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxStatusReport {
    pub sandbox_id: SandboxId,
    pub state: SandboxState,
    pub container_id: Option<String>,
    pub container_name: String,
    pub container_running: bool,
    pub container_state: String,
    pub health: String,
    pub uptime_seconds: Option<u64>,
    pub ports: Vec<PortBinding>,
    pub endpoint_url: Option<String>,
    pub database: Option<DatabaseStatusReport>,
    pub redis: Option<CacheStatusReport>,
    pub memcached: Option<CacheStatusReport>,
    pub resources: ResourcesRecord,
    pub ecs: EcsRecord,
    pub opensearch: Option<OpensearchStatusReport>,
    pub api_gateway: Option<ApiGatewayRecord>,
    pub lambda: LambdaRecord,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DatabaseStatusReport {
    pub engine: String,
    pub engine_version: String,
    pub instance_class: String,
    pub allocated_storage: u16,
    pub instance_identifier: String,
    pub host: String,
    pub port: u16,
    pub database: String,
    pub user: String,
    pub status: String,
    pub available: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sandbox_id_rejects_empty_and_whitespace() {
        assert!(SandboxId::new("").is_err());
        assert!(SandboxId::new("   ").is_err());
        assert!(SandboxId::new("sbx 1").is_err());

        let id = SandboxId::new("sbx-1_ok").expect("valid sandbox id");
        assert_eq!(id.as_str(), "sbx-1_ok");
        assert_eq!(id.to_string(), "sbx-1_ok");
    }

    #[test]
    fn ministack_resource_names_and_sandbox_state_strings_are_stable() {
        let id = SandboxId::new("sbx-1").expect("valid sandbox id");
        assert_eq!(
            ministack_container_name(&id),
            "ether-sandbox-sbx-1-ministack"
        );
        assert_eq!(sandbox_network_name(&id), "ether-net-sbx-1");
        assert_eq!(
            sandbox_id_from_container_name("/ether-sandbox-sbx-1-ministack"),
            Some(id.clone())
        );
        assert_eq!(
            sandbox_id_from_container_name("codeloop-sandbox-demo")
                .expect("codeloop id")
                .as_str(),
            "demo"
        );
        assert!(is_sandbox_container_name("ether-sandbox-sbx-1-ministack"));
        assert!(is_sandbox_container_name("codeloop-sandbox-demo"));
        assert!(!is_sandbox_container_name("unrelated"));
        assert_eq!(sandbox_label_filter(&id), "ether.sandbox=sbx-1");
        assert_eq!(
            format!("{LABEL_MANAGED_KEY}={MANAGED_LABEL_VALUE}"),
            MANAGED_LABEL
        );
        assert_eq!(MINISTACK_CONTAINER_PORT, 4566);
        assert_eq!(SandboxState::Running.as_str(), "RUNNING");
        assert_eq!(SandboxState::Degraded.as_str(), "DEGRADED");
        assert_eq!(SandboxState::Stopped.as_str(), "STOPPED");
        assert_eq!(MINISTACK_LABEL_KEY, "ministack");
        assert_eq!(ministack_instance_label_value(&id), "sbx-1:4566");
    }

    #[test]
    fn ownership_predicates_are_scoped_to_one_sandbox() {
        let sbx1 = SandboxId::new("sbx-1").expect("id");
        let sbx2 = SandboxId::new("sbx-2").expect("id");
        let instance_labels = BTreeMap::from([(
            MINISTACK_INSTANCE_LABEL_KEY.to_string(),
            "sbx-1:4566".to_string(),
        )]);
        let other_labels = BTreeMap::from([(
            MINISTACK_INSTANCE_LABEL_KEY.to_string(),
            "sbx-2:4566".to_string(),
        )]);
        let managed = managed_labels(&sbx1, ROLE_MINISTACK);

        assert!(container_owned_by_sandbox(
            &ContainerStatus::new(
                "c1",
                "ministack-rds-ether-sbx-1-postgres",
                true,
                "running",
                None
            )
            .with_labels(instance_labels.clone()),
            &sbx1
        ));
        assert!(container_owned_by_sandbox(
            &ContainerStatus::new("c2", "ether-sandbox-sbx-1-ministack", true, "running", None)
                .with_labels(managed),
            &sbx1
        ));
        assert!(container_owned_by_sandbox(
            &ContainerStatus::new("c3", "ether-sbx-1-postgres", false, "exited", None),
            &sbx1
        ));
        assert!(container_owned_by_sandbox(
            &ContainerStatus::new(
                "c4",
                "ministack-rds-ether-sbx-2-postgres",
                true,
                "running",
                None
            )
            .with_labels(other_labels.clone()),
            &sbx2
        ));
        assert!(!container_owned_by_sandbox(
            &ContainerStatus::new(
                "c4",
                "ministack-rds-ether-sbx-2-postgres",
                true,
                "running",
                None
            )
            .with_labels(other_labels.clone()),
            &sbx1
        ));
        assert!(!container_owned_by_sandbox(
            &ContainerStatus::new("c5", "user-database", true, "running", None),
            &sbx1
        ));
        // sbx-1 must not match sbx-10 by loose substring checks.
        assert!(!container_owned_by_sandbox(
            &ContainerStatus::new(
                "c6",
                "ministack-rds-ether-sbx-10-postgres",
                true,
                "running",
                None
            ),
            &sbx1
        ));

        let network_labels = BTreeMap::from([(LABEL_SANDBOX_KEY.to_string(), "sbx-1".to_string())]);
        assert!(network_owned_by_sandbox(
            &NetworkStatus::new("n1", "ether-net-sbx-1"),
            &sbx1
        ));
        assert!(network_owned_by_sandbox(
            &NetworkStatus::new("n2", "custom-network").with_labels(network_labels.clone()),
            &sbx1
        ));
        assert!(!network_owned_by_sandbox(
            &NetworkStatus::new("n3", "bridge"),
            &sbx1
        ));
        assert!(!network_owned_by_sandbox(
            &NetworkStatus::new("n4", "user-network"),
            &sbx1
        ));
        assert!(!network_owned_by_sandbox(
            &NetworkStatus::new("n5", "ether-net-sbx-2"),
            &sbx1
        ));

        let volume_labels = BTreeMap::from([(LABEL_SANDBOX_KEY.to_string(), "sbx-1".to_string())]);
        assert!(volume_owned_by_sandbox(
            &VolumeStatus::new("v1").with_labels(volume_labels),
            &sbx1
        ));
        assert!(volume_owned_by_sandbox(
            &VolumeStatus::new("ministack-elasticache-ether-sbx-1-redis"),
            &sbx1
        ));
        assert!(volume_owned_by_sandbox(
            &VolumeStatus::new("ministack-volume").with_labels(instance_labels),
            &sbx1
        ));
        let _ = &sbx2;
        assert!(!volume_owned_by_sandbox(
            &VolumeStatus::new("user-volume"),
            &sbx1
        ));
        assert!(!volume_owned_by_sandbox(
            &VolumeStatus::new("ministack-elasticache-ether-sbx-2-redis"),
            &sbx1
        ));
        assert!(!volume_owned_by_sandbox(
            &VolumeStatus::new("ministack-volume").with_labels(other_labels),
            &sbx1
        ));
    }

    #[test]
    fn identifier_matching_does_not_claim_unlabeled_user_resources() {
        let sbx1 = SandboxId::new("sbx-1").expect("id");
        let identifiers = vec![
            "echo-helper".to_string(),
            "api-service".to_string(),
            "ether-sbx-1-postgres".to_string(),
            "ether-net-sbx-1".to_string(),
        ];
        let other_labels = BTreeMap::from([
            (
                LABEL_MANAGED_KEY.to_string(),
                MANAGED_LABEL_VALUE.to_string(),
            ),
            (LABEL_SANDBOX_KEY.to_string(), "sbx-2".to_string()),
        ]);

        // Unlabeled user containers/networks whose names merely contain an identifier stay untouched.
        for name in ["user-echo-helper", "user-api-service", "custom-network"] {
            assert!(
                !container_owned_by_sandbox_with_identifiers(
                    &ContainerStatus::new("u1", name, true, "running", None),
                    &sbx1,
                    &identifiers
                ),
                "unlabeled user container {name} must be preserved"
            );
            assert!(
                !network_owned_by_sandbox_with_identifiers(
                    &NetworkStatus::new("un1", name),
                    &sbx1,
                    &identifiers
                ),
                "unlabeled user network {name} must be preserved"
            );
        }

        // Labeled other-sandbox resources stay untouched even when their names contain identifiers.
        for name in [
            "user-echo-helper",
            "user-api-service",
            "ministack-echo-helper",
        ] {
            assert!(
                !container_owned_by_sandbox_with_identifiers(
                    &ContainerStatus::new("o1", name, true, "running", None)
                        .with_labels(other_labels.clone()),
                    &sbx1,
                    &identifiers
                ),
                "other-sandbox container {name} must be preserved"
            );
            assert!(
                !network_owned_by_sandbox_with_identifiers(
                    &NetworkStatus::new("on1", name).with_labels(other_labels.clone()),
                    &sbx1,
                    &identifiers
                ),
                "other-sandbox network {name} must be preserved"
            );
        }

        // Managed resource names may still match by checkpoint/service identifier.
        for name in [
            "ministack-lambda-echo-helper",
            "ether-api-service-runner",
            "ether-sbx-1-postgres",
        ] {
            assert!(
                container_owned_by_sandbox_with_identifiers(
                    &ContainerStatus::new("m1", name, true, "running", None),
                    &sbx1,
                    &identifiers
                ),
                "managed container {name} should be claimed"
            );
        }
        for name in ["ministack-net-echo-helper", "ether-net-sbx-1"] {
            assert!(
                network_owned_by_sandbox_with_identifiers(
                    &NetworkStatus::new("mn1", name),
                    &sbx1,
                    &identifiers
                ),
                "managed network {name} should be claimed"
            );
        }
    }
}
