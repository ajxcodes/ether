use std::collections::BTreeMap;
use std::fmt;

use super::{
    ApiGatewayRecord, CacheInstanceRecord, CacheStatusReport, EcsRecord, EtherError, LambdaRecord,
    OpensearchDomainRecord, OpensearchStatusReport, PortBinding, RdsInstanceRecord,
    ResourcesRecord,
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
    }
}
