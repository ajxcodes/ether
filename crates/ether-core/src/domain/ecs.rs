use std::collections::{BTreeMap, BTreeSet};

use super::messaging::normalize_env_key;
use super::{EtherError, ResourcesConfig, SandboxId};

pub const DEFAULT_ECS_LAUNCH: EcsLaunchMode = EcsLaunchMode::RunTask;
pub const DEFAULT_ECS_DESIRED_COUNT: u16 = 1;
pub const MAX_ECS_DESIRED_COUNT: u16 = 10;
pub const DEFAULT_ECS_NETWORK_MODE: EcsNetworkMode = EcsNetworkMode::Bridge;
pub const DEFAULT_ECS_ASSIGN_PUBLIC_IP: &str = "DISABLED";
pub const DEFAULT_ECS_HEALTH_INTERVAL_SECONDS: u32 = 30;
pub const DEFAULT_ECS_HEALTH_TIMEOUT_SECONDS: u32 = 5;
pub const DEFAULT_ECS_HEALTH_RETRIES: u16 = 3;
pub const DEFAULT_ECS_HEALTH_START_PERIOD_SECONDS: u32 = 0;
pub const MAX_ECS_CLUSTER_NAME_LEN: usize = 255;
pub const MAX_ECS_FAMILY_LEN: usize = 255;
pub const MAX_ECS_CONTAINER_NAME_LEN: usize = 255;
pub const MAX_ECS_IMAGE_LEN: usize = 512;
pub const MINISTACK_ECS_CONTAINER_PREFIX: &str = "ministack-ecs-";
pub const MINISTACK_ECS_LABEL_KEY: &str = "ministack";
pub const MINISTACK_ECS_LABEL_VALUE: &str = "ecs";
pub const MINISTACK_INSTANCE_LABEL_KEY: &str = "ministack.instance";
pub const ECS_CLUSTER_LABEL_KEY: &str = "com.amazonaws.ecs.cluster";
pub const ECS_TASK_ARN_LABEL_KEY: &str = "com.amazonaws.ecs.task-arn";
pub const ECS_TASK_FAMILY_LABEL_KEY: &str = "com.amazonaws.ecs.task-definition-family";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EcsLaunchMode {
    #[default]
    RunTask,
    Service,
}

impl EcsLaunchMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::RunTask => "run",
            Self::Service => "service",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, EtherError> {
        match raw {
            "run" => Ok(Self::RunTask),
            "service" => Ok(Self::Service),
            other => Err(EtherError::InvalidManifest(format!(
                "[services.ecs].task_definitions.launch must be \"run\" or \"service\" (got {other:?})"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EcsNetworkMode {
    #[default]
    Bridge,
    Awsvpc,
}

impl EcsNetworkMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Bridge => "bridge",
            Self::Awsvpc => "awsvpc",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, EtherError> {
        match raw {
            "bridge" => Ok(Self::Bridge),
            "awsvpc" => Ok(Self::Awsvpc),
            other => Err(EtherError::InvalidManifest(format!(
                "[services.ecs].task_definitions.network_mode must be \"bridge\" or \"awsvpc\" (got {other:?})"
            ))),
        }
    }
}

fn validate_ecs_name(field: &str, name: &str, max_len: usize) -> Result<(), EtherError> {
    if name.is_empty() || name.len() > max_len {
        return Err(EtherError::InvalidManifest(format!(
            "{field} must be 1..={max_len} characters"
        )));
    }
    let mut chars = name.chars();
    let first_ok = chars.next().is_some_and(|ch| ch.is_ascii_alphanumeric());
    if !first_ok || !chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-') {
        return Err(EtherError::InvalidManifest(format!(
            "{field} must match ^[A-Za-z0-9][A-Za-z0-9_-]*$ (got {name:?})"
        )));
    }
    Ok(())
}

fn validate_env_name(field: &str, name: &str) -> Result<(), EtherError> {
    let bytes = name.as_bytes();
    let Some(first) = bytes.first() else {
        return Err(EtherError::InvalidManifest(format!(
            "{field} must match ^[A-Za-z_][A-Za-z0-9_]*$ (got {name:?})"
        )));
    };
    if !(first.is_ascii_alphabetic() || *first == b'_')
        || !bytes[1..]
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
    {
        return Err(EtherError::InvalidManifest(format!(
            "{field} must match ^[A-Za-z_][A-Za-z0-9_]*$ (got {name:?})"
        )));
    }
    Ok(())
}

fn validate_range(field: &str, value: i64, min: i64, max: i64) -> Result<u32, EtherError> {
    if !(min..=max).contains(&value) {
        return Err(EtherError::InvalidManifest(format!(
            "{field} must be in range {min}..={max} (got {value})"
        )));
    }
    Ok(value as u32)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EcsHealthCheckConfig {
    command: Vec<String>,
    interval_seconds: u32,
    timeout_seconds: u32,
    retries: u16,
    start_period_seconds: u32,
}

impl EcsHealthCheckConfig {
    pub fn new(
        command: Vec<String>,
        interval_seconds: Option<i64>,
        timeout_seconds: Option<i64>,
        retries: Option<i64>,
        start_period_seconds: Option<i64>,
    ) -> Result<Self, EtherError> {
        let field = "[services.ecs].task_definitions.health_check";
        if command.is_empty() {
            return Err(EtherError::InvalidManifest(format!(
                "{field}.command must not be empty"
            )));
        }
        if command.iter().any(|entry| entry.is_empty()) {
            return Err(EtherError::InvalidManifest(format!(
                "{field}.command entries must not be empty"
            )));
        }
        if !matches!(
            command.first().map(String::as_str),
            Some("CMD" | "CMD-SHELL")
        ) {
            return Err(EtherError::InvalidManifest(format!(
                "{field}.command must start with \"CMD\" or \"CMD-SHELL\""
            )));
        }
        let interval_seconds = validate_range(
            &format!("{field}.interval_seconds"),
            interval_seconds.unwrap_or(i64::from(DEFAULT_ECS_HEALTH_INTERVAL_SECONDS)),
            1,
            3600,
        )?;
        let timeout_seconds = validate_range(
            &format!("{field}.timeout_seconds"),
            timeout_seconds.unwrap_or(i64::from(DEFAULT_ECS_HEALTH_TIMEOUT_SECONDS)),
            1,
            3600,
        )?;
        let retries = validate_range(
            &format!("{field}.retries"),
            retries.unwrap_or(i64::from(DEFAULT_ECS_HEALTH_RETRIES)),
            1,
            10,
        )? as u16;
        let start_period_seconds = validate_range(
            &format!("{field}.start_period_seconds"),
            start_period_seconds.unwrap_or(i64::from(DEFAULT_ECS_HEALTH_START_PERIOD_SECONDS)),
            0,
            3600,
        )?;
        Ok(Self {
            command,
            interval_seconds,
            timeout_seconds,
            retries,
            start_period_seconds,
        })
    }

    pub fn command(&self) -> &[String] {
        &self.command
    }

    pub fn interval_seconds(&self) -> u32 {
        self.interval_seconds
    }

    pub fn timeout_seconds(&self) -> u32 {
        self.timeout_seconds
    }

    pub fn retries(&self) -> u16 {
        self.retries
    }

    pub fn start_period_seconds(&self) -> u32 {
        self.start_period_seconds
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EcsContainerConfig {
    name: String,
    image: String,
    command: Vec<String>,
    env: BTreeMap<String, String>,
    secrets: BTreeMap<String, String>,
    ports: Vec<u16>,
    essential: bool,
    health_check: Option<EcsHealthCheckConfig>,
}

impl EcsContainerConfig {
    #[allow(clippy::too_many_arguments)]
    pub fn from_parts(
        name: impl Into<String>,
        image: impl Into<String>,
        command: Vec<String>,
        env: BTreeMap<String, String>,
        secrets: BTreeMap<String, String>,
        ports: Vec<i64>,
        essential: bool,
        health_check: Option<EcsHealthCheckConfig>,
    ) -> Result<Self, EtherError> {
        let name = name.into().trim().to_string();
        validate_ecs_name(
            "[services.ecs].task_definitions.containers.name",
            &name,
            MAX_ECS_CONTAINER_NAME_LEN,
        )?;
        let image = image.into().trim().to_string();
        let image_field = format!("[services.ecs].task_definitions.containers[{name}].image");
        if image.is_empty() || image.len() > MAX_ECS_IMAGE_LEN {
            return Err(EtherError::InvalidManifest(format!(
                "{image_field} must be 1..={MAX_ECS_IMAGE_LEN} bytes"
            )));
        }
        if image
            .chars()
            .any(|ch| ch.is_whitespace() || ch.is_control())
        {
            return Err(EtherError::InvalidManifest(format!(
                "{image_field} must not contain whitespace or control characters"
            )));
        }
        let command_field = format!("[services.ecs].task_definitions.containers[{name}].command");
        if command.len() > 128 {
            return Err(EtherError::InvalidManifest(format!(
                "{command_field} must contain at most 128 entries"
            )));
        }
        if command.iter().any(|entry| entry.len() > 4096) {
            return Err(EtherError::InvalidManifest(format!(
                "{command_field} entries must be at most 4096 characters"
            )));
        }
        for key in env.keys() {
            validate_env_name(
                &format!("[services.ecs].task_definitions.containers[{name}].env"),
                key,
            )?;
        }
        for value in env.values() {
            if value.len() > 4096 {
                return Err(EtherError::InvalidManifest(format!(
                    "[services.ecs].task_definitions.containers[{name}].env values must be at most 4096 characters"
                )));
            }
        }
        for key in secrets.keys() {
            validate_env_name(
                &format!("[services.ecs].task_definitions.containers[{name}].secrets"),
                key,
            )?;
            if env.contains_key(key) {
                return Err(EtherError::InvalidManifest(format!(
                    "[services.ecs].task_definitions.containers[{name}].secrets key {key:?} overlaps env"
                )));
            }
        }
        let ports_field = format!("[services.ecs].task_definitions.containers[{name}].ports");
        let mut resolved_ports = Vec::with_capacity(ports.len());
        let mut seen = BTreeSet::new();
        for port in ports {
            if !(1..=65535).contains(&port) {
                return Err(EtherError::InvalidManifest(format!(
                    "{ports_field} must be in range 1..=65535 (got {port})"
                )));
            }
            let port = port as u16;
            if !seen.insert(port) {
                return Err(EtherError::InvalidManifest(format!(
                    "{ports_field} contains duplicate port {port}"
                )));
            }
            resolved_ports.push(port);
        }
        resolved_ports.sort_unstable();
        Ok(Self {
            name,
            image,
            command,
            env,
            secrets,
            ports: resolved_ports,
            essential,
            health_check,
        })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn image(&self) -> &str {
        &self.image
    }

    pub fn command(&self) -> &[String] {
        &self.command
    }

    pub fn env(&self) -> &BTreeMap<String, String> {
        &self.env
    }

    pub fn secrets(&self) -> &BTreeMap<String, String> {
        &self.secrets
    }

    pub fn ports(&self) -> &[u16] {
        &self.ports
    }

    pub fn essential(&self) -> bool {
        self.essential
    }

    pub fn health_check(&self) -> Option<&EcsHealthCheckConfig> {
        self.health_check.as_ref()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EcsTaskDefinitionConfig {
    family: String,
    launch: EcsLaunchMode,
    desired_count: u16,
    network_mode: EcsNetworkMode,
    cpu: Option<u16>,
    memory: Option<u16>,
    containers: Vec<EcsContainerConfig>,
}

impl EcsTaskDefinitionConfig {
    #[allow(clippy::too_many_arguments)]
    pub fn from_parts(
        family: impl Into<String>,
        launch: Option<String>,
        desired_count: Option<i64>,
        network_mode: Option<String>,
        cpu: Option<i64>,
        memory: Option<i64>,
        containers: Vec<EcsContainerConfig>,
    ) -> Result<Self, EtherError> {
        let family = family.into().trim().to_string();
        validate_ecs_name(
            "[services.ecs].task_definitions.family",
            &family,
            MAX_ECS_FAMILY_LEN,
        )?;
        let launch = match launch {
            Some(raw) => EcsLaunchMode::parse(&raw)?,
            None => DEFAULT_ECS_LAUNCH,
        };
        let desired_count = validate_range(
            &format!("[services.ecs].task_definitions[{family}].desired_count"),
            desired_count.unwrap_or(i64::from(DEFAULT_ECS_DESIRED_COUNT)),
            1,
            i64::from(MAX_ECS_DESIRED_COUNT),
        )? as u16;
        let network_mode = match network_mode {
            Some(raw) => EcsNetworkMode::parse(&raw)?,
            None => DEFAULT_ECS_NETWORK_MODE,
        };
        let cpu = match cpu {
            Some(value) => Some(validate_range(
                &format!("[services.ecs].task_definitions[{family}].cpu"),
                value,
                1,
                65535,
            )? as u16),
            None => None,
        };
        let memory = match memory {
            Some(value) => Some(validate_range(
                &format!("[services.ecs].task_definitions[{family}].memory"),
                value,
                1,
                65535,
            )? as u16),
            None => None,
        };
        if containers.is_empty() {
            return Err(EtherError::InvalidManifest(format!(
                "[services.ecs].task_definitions[{family}].containers must not be empty"
            )));
        }
        let mut names = BTreeSet::new();
        for container in &containers {
            if !names.insert(container.name().to_string()) {
                return Err(EtherError::InvalidManifest(format!(
                    "[services.ecs].task_definitions[{family}].containers contains duplicate container name {:?}",
                    container.name()
                )));
            }
        }
        Ok(Self {
            family,
            launch,
            desired_count,
            network_mode,
            cpu,
            memory,
            containers,
        })
    }

    pub fn family(&self) -> &str {
        &self.family
    }

    pub fn launch(&self) -> EcsLaunchMode {
        self.launch
    }

    pub fn desired_count(&self) -> u16 {
        self.desired_count
    }

    pub fn network_mode(&self) -> EcsNetworkMode {
        self.network_mode
    }

    pub fn cpu(&self) -> Option<u16> {
        self.cpu
    }

    pub fn memory(&self) -> Option<u16> {
        self.memory
    }

    pub fn containers(&self) -> &[EcsContainerConfig] {
        &self.containers
    }

    pub fn env_key(&self) -> String {
        normalize_env_key(&self.family)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EcsConfig {
    enabled: bool,
    cluster_name: Option<String>,
    subnets: Vec<String>,
    security_groups: Vec<String>,
    task_definitions: Vec<EcsTaskDefinitionConfig>,
}

impl EcsConfig {
    pub fn new(
        enabled: bool,
        cluster_name: Option<String>,
        subnets: Vec<String>,
        security_groups: Vec<String>,
        mut task_definitions: Vec<EcsTaskDefinitionConfig>,
    ) -> Result<Self, EtherError> {
        let cluster_name = match cluster_name {
            Some(raw) => {
                let trimmed = raw.trim().to_string();
                validate_ecs_name(
                    "[services.ecs].cluster_name",
                    &trimmed,
                    MAX_ECS_CLUSTER_NAME_LEN,
                )?;
                Some(trimmed)
            }
            None => None,
        };
        let subnets = validate_id_list("[services.ecs].subnets", subnets)?;
        let security_groups = validate_id_list("[services.ecs].security_groups", security_groups)?;
        if task_definitions.is_empty() {
            return Err(EtherError::InvalidManifest(
                "[services.ecs].task_definitions must not be empty".to_string(),
            ));
        }
        let mut families = BTreeSet::new();
        let mut env_keys: BTreeMap<String, String> = BTreeMap::new();
        for task_definition in &task_definitions {
            if !families.insert(task_definition.family().to_string()) {
                return Err(EtherError::InvalidManifest(format!(
                    "[services.ecs].task_definitions contains duplicate family {:?}",
                    task_definition.family()
                )));
            }
            let key = task_definition.env_key();
            if let Some(existing) = env_keys.get(&key) {
                return Err(EtherError::InvalidManifest(format!(
                    "[services.ecs].task_definitions families {:?} and {:?} collide on environment key {key}",
                    existing,
                    task_definition.family()
                )));
            }
            env_keys.insert(key, task_definition.family().to_string());
        }
        task_definitions.sort_by(|left, right| left.family().cmp(right.family()));
        Ok(Self {
            enabled,
            cluster_name,
            subnets,
            security_groups,
            task_definitions,
        })
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    pub fn cluster_name(&self) -> Option<&str> {
        self.cluster_name.as_deref()
    }

    pub fn subnets(&self) -> &[String] {
        &self.subnets
    }

    pub fn security_groups(&self) -> &[String] {
        &self.security_groups
    }

    pub fn task_definitions(&self) -> &[EcsTaskDefinitionConfig] {
        &self.task_definitions
    }

    pub fn resolved_subnets(&self, sandbox_id: &SandboxId) -> Vec<String> {
        if self.subnets.is_empty() {
            vec![default_ecs_resource_id("subnet", sandbox_id)]
        } else {
            self.subnets.clone()
        }
    }

    pub fn resolved_security_groups(&self, sandbox_id: &SandboxId) -> Vec<String> {
        if self.security_groups.is_empty() {
            vec![default_ecs_resource_id("sg", sandbox_id)]
        } else {
            self.security_groups.clone()
        }
    }

    pub fn validate_secret_references(
        &self,
        resources: &ResourcesConfig,
    ) -> Result<(), EtherError> {
        for task_definition in &self.task_definitions {
            for container in task_definition.containers() {
                for (env_var, secret_name) in container.secrets() {
                    if !resources
                        .secrets()
                        .iter()
                        .any(|secret| secret.name() == secret_name)
                    {
                        return Err(EtherError::InvalidManifest(format!(
                            "[services.ecs].task_definitions.{}.containers.{}.secrets references undeclared secret {:?} for env var {:?}",
                            task_definition.family(),
                            container.name(),
                            secret_name,
                            env_var
                        )));
                    }
                }
            }
        }
        Ok(())
    }
}

fn validate_id_list(field: &str, values: Vec<String>) -> Result<Vec<String>, EtherError> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::with_capacity(values.len());
    for value in values {
        let trimmed = value.trim().to_string();
        validate_ecs_name(field, &trimmed, 64)?;
        if !seen.insert(trimmed.clone()) {
            return Err(EtherError::InvalidManifest(format!(
                "{field} contains duplicate value {trimmed:?}"
            )));
        }
        out.push(trimmed);
    }
    Ok(out)
}

fn fnv1a_32(bytes: &[u8]) -> u32 {
    let mut hash: u32 = 0x811c_9dc5;
    for byte in bytes {
        hash ^= u32::from(*byte);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    hash
}

fn truncated_with_hash(value: &str, max_len: usize, seed: &str) -> String {
    if value.len() <= max_len {
        return value.to_string();
    }
    let hash = fnv1a_32(seed.as_bytes());
    let suffix = format!("-{hash:08x}");
    let mut keep = max_len.saturating_sub(suffix.len());
    while keep > 0 && value.as_bytes().get(keep - 1) == Some(&b'-') {
        keep -= 1;
    }
    format!("{}{}", &value[..keep], suffix)
}

fn normalized_sandbox(sandbox_id: &SandboxId) -> String {
    sandbox_id.as_str().to_ascii_lowercase().replace('_', "-")
}

pub fn ecs_cluster_name(
    sandbox_id: &SandboxId,
    override_name: Option<&str>,
) -> Result<String, EtherError> {
    if let Some(raw) = override_name {
        let trimmed = raw.trim().to_string();
        validate_ecs_name(
            "[services.ecs].cluster_name",
            &trimmed,
            MAX_ECS_CLUSTER_NAME_LEN,
        )?;
        return Ok(trimmed);
    }
    let full = format!("ether-{}", normalized_sandbox(sandbox_id));
    Ok(truncated_with_hash(
        &full,
        MAX_ECS_CLUSTER_NAME_LEN,
        sandbox_id.as_str(),
    ))
}

fn default_ecs_resource_id(prefix: &str, sandbox_id: &SandboxId) -> String {
    let full = format!("{prefix}-ether-{}", normalized_sandbox(sandbox_id));
    truncated_with_hash(&full, 64, sandbox_id.as_str())
}

pub fn ecs_default_subnet_id(sandbox_id: &SandboxId) -> String {
    default_ecs_resource_id("subnet", sandbox_id)
}

pub fn ecs_default_security_group_id(sandbox_id: &SandboxId) -> String {
    default_ecs_resource_id("sg", sandbox_id)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EcsHealthCheckRequest {
    pub command: Vec<String>,
    pub interval_seconds: u32,
    pub timeout_seconds: u32,
    pub retries: u16,
    pub start_period_seconds: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EcsContainerDefinitionRequest {
    pub name: String,
    pub image: String,
    pub command: Vec<String>,
    pub environment: Vec<(String, String)>,
    pub secrets: Vec<(String, String)>,
    pub ports: Vec<u16>,
    pub essential: bool,
    pub health_check: Option<EcsHealthCheckRequest>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EcsTaskDefinitionRequest {
    pub family: String,
    pub network_mode: EcsNetworkMode,
    pub cpu: Option<u16>,
    pub memory: Option<u16>,
    pub containers: Vec<EcsContainerDefinitionRequest>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EcsLaunchRequest {
    pub cluster: String,
    pub task_definition: String,
    pub launch: EcsLaunchMode,
    pub desired_count: u16,
    pub service_name: Option<String>,
    pub network_mode: EcsNetworkMode,
    pub subnets: Vec<String>,
    pub security_groups: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EcsClusterInstance {
    pub name: String,
    pub arn: String,
    pub status: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EcsTaskDefinitionInstance {
    pub family: String,
    pub revision: u32,
    pub arn: String,
    pub status: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EcsPortBinding {
    pub container_port: u16,
    pub host_port: Option<u16>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EcsContainerInstance {
    pub name: String,
    pub arn: Option<String>,
    pub runtime_id: Option<String>,
    pub last_status: String,
    pub health_status: Option<String>,
    pub exit_code: Option<i32>,
    pub private_ip: Option<String>,
    pub ports: Vec<EcsPortBinding>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EcsTaskInstance {
    pub arn: String,
    pub task_definition_arn: String,
    pub last_status: String,
    pub desired_status: String,
    pub stop_code: Option<String>,
    pub stopped_reason: Option<String>,
    pub private_ip: Option<String>,
    pub containers: Vec<EcsContainerInstance>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EcsServiceInstance {
    pub name: String,
    pub arn: String,
    pub task_definition_arn: String,
    pub status: String,
    pub desired_count: u16,
    pub running_count: u16,
    pub pending_count: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EcsClusterRecord {
    pub name: String,
    pub arn: String,
    pub status: String,
}

impl EcsClusterRecord {
    pub fn from_instance(instance: &EcsClusterInstance) -> Self {
        Self {
            name: instance.name.clone(),
            arn: instance.arn.clone(),
            status: normalize_available_status(&instance.status),
        }
    }

    pub fn is_available(&self) -> bool {
        self.status == "available"
    }

    pub fn mark_deleted(&mut self) {
        self.status = "deleted".to_string();
    }

    pub fn mark_failed(&mut self) {
        if self.status != "deleted" {
            self.status = "failed".to_string();
        }
    }
}

fn normalize_available_status(raw: &str) -> String {
    if raw.eq_ignore_ascii_case("ACTIVE") || raw.eq_ignore_ascii_case("available") {
        "available".to_string()
    } else {
        raw.to_ascii_lowercase()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EcsTaskDefinitionRecord {
    pub family: String,
    pub revision: u32,
    pub arn: String,
    pub status: String,
}

impl EcsTaskDefinitionRecord {
    pub fn from_instance(
        request: &EcsTaskDefinitionRequest,
        instance: &EcsTaskDefinitionInstance,
    ) -> Self {
        Self {
            family: if instance.family.is_empty() {
                request.family.clone()
            } else {
                instance.family.clone()
            },
            revision: instance.revision,
            arn: instance.arn.clone(),
            status: normalize_available_status(&instance.status),
        }
    }

    pub fn is_available(&self) -> bool {
        self.status == "available"
    }

    pub fn mark_deleted(&mut self) {
        self.status = "deleted".to_string();
    }

    pub fn mark_failed(&mut self) {
        if self.status != "deleted" {
            self.status = "failed".to_string();
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EcsServiceRecord {
    pub family: String,
    pub name: String,
    pub arn: String,
    pub task_definition: String,
    pub desired_count: u16,
    pub running_count: u16,
    pub pending_count: u16,
    pub status: String,
}

impl EcsServiceRecord {
    pub fn from_request(
        family: impl Into<String>,
        request: &EcsLaunchRequest,
        instance: &EcsServiceInstance,
    ) -> Self {
        let mut record = Self::from_instance(family, instance);
        if record.name.is_empty() {
            record.name = request
                .service_name
                .clone()
                .unwrap_or_else(|| record.family.clone());
        }
        if record.task_definition.is_empty() {
            record.task_definition = request.task_definition.clone();
        }
        if record.desired_count == 0 {
            record.desired_count = request.desired_count;
        }
        record
    }

    pub fn from_instance(family: impl Into<String>, instance: &EcsServiceInstance) -> Self {
        Self {
            family: family.into(),
            name: instance.name.clone(),
            arn: instance.arn.clone(),
            task_definition: instance.task_definition_arn.clone(),
            desired_count: instance.desired_count,
            running_count: instance.running_count,
            pending_count: instance.pending_count,
            status: normalize_available_status(&instance.status),
        }
    }

    pub fn is_available(&self) -> bool {
        self.status == "available" && self.running_count >= self.desired_count
    }

    pub fn mark_deleted(&mut self) {
        self.status = "deleted".to_string();
    }

    pub fn mark_failed(&mut self) {
        if self.status != "deleted" {
            self.status = "failed".to_string();
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EcsPortRecord {
    pub container_port: u16,
    pub host_port: Option<u16>,
    pub url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EcsContainerRecord {
    pub name: String,
    pub image: String,
    pub arn: Option<String>,
    pub runtime_id: Option<String>,
    pub last_status: String,
    pub health_status: Option<String>,
    pub exit_code: Option<i32>,
    pub private_ip: Option<String>,
    pub ports: Vec<EcsPortRecord>,
}

impl EcsContainerRecord {
    pub fn is_available(&self) -> bool {
        self.last_status == "RUNNING" && self.health_status.as_deref() != Some("UNHEALTHY")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EcsTaskRecord {
    pub family: String,
    pub arn: String,
    pub task_definition: String,
    pub service_arn: Option<String>,
    pub last_status: String,
    pub desired_status: String,
    pub status: String,
    pub containers: Vec<EcsContainerRecord>,
}

impl EcsTaskRecord {
    pub fn from_instance(
        family: impl Into<String>,
        container_defs: &[EcsContainerDefinitionRequest],
        network_mode: EcsNetworkMode,
        service_arn: Option<String>,
        task: &EcsTaskInstance,
    ) -> Self {
        let mut containers = Vec::with_capacity(container_defs.len());
        for definition in container_defs {
            let matching = task
                .containers
                .iter()
                .find(|container| container.name == definition.name);
            let Some(instance) = matching else {
                containers.push(EcsContainerRecord {
                    name: definition.name.clone(),
                    image: definition.image.clone(),
                    arn: None,
                    runtime_id: None,
                    last_status: "UNKNOWN".to_string(),
                    health_status: None,
                    exit_code: None,
                    private_ip: None,
                    ports: Vec::new(),
                });
                continue;
            };
            let private_ip = match &instance.private_ip {
                Some(ip) => Some(ip.clone()),
                None if network_mode == EcsNetworkMode::Awsvpc => task.private_ip.clone(),
                None => None,
            };
            let mut ports = Vec::with_capacity(definition.ports.len());
            for port in &definition.ports {
                let host_port = instance
                    .ports
                    .iter()
                    .find(|binding| binding.container_port == *port)
                    .and_then(|binding| binding.host_port)
                    .or(match network_mode {
                        EcsNetworkMode::Bridge => Some(*port),
                        EcsNetworkMode::Awsvpc => None,
                    });
                let url = match network_mode {
                    EcsNetworkMode::Awsvpc => {
                        private_ip.as_ref().map(|ip| format!("http://{ip}:{port}"))
                    }
                    EcsNetworkMode::Bridge => {
                        host_port.map(|host| format!("http://127.0.0.1:{host}"))
                    }
                };
                ports.push(EcsPortRecord {
                    container_port: *port,
                    host_port,
                    url,
                });
            }
            containers.push(EcsContainerRecord {
                name: definition.name.clone(),
                image: definition.image.clone(),
                arn: instance.arn.clone(),
                runtime_id: instance.runtime_id.clone(),
                last_status: instance.last_status.clone(),
                health_status: instance.health_status.clone(),
                exit_code: instance.exit_code,
                private_ip,
                ports,
            });
        }
        Self {
            family: family.into(),
            arn: task.arn.clone(),
            task_definition: task.task_definition_arn.clone(),
            service_arn,
            last_status: task.last_status.clone(),
            desired_status: task.desired_status.clone(),
            status: "available".to_string(),
            containers,
        }
    }

    pub fn is_available(&self) -> bool {
        self.status == "available" && self.last_status == "RUNNING"
    }

    pub fn mark_deleted(&mut self) {
        if self.status != "deleted" {
            self.status = "deleted".to_string();
        }
    }

    pub fn mark_failed(&mut self) {
        if self.status != "deleted" {
            self.status = "failed".to_string();
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EcsRecord {
    pub cluster: Option<EcsClusterRecord>,
    pub task_definitions: Vec<EcsTaskDefinitionRecord>,
    pub services: Vec<EcsServiceRecord>,
    pub tasks: Vec<EcsTaskRecord>,
}

impl EcsRecord {
    pub fn is_empty(&self) -> bool {
        self.cluster.is_none()
            && self.task_definitions.is_empty()
            && self.services.is_empty()
            && self.tasks.is_empty()
    }

    pub fn mark_deleted(&mut self) {
        if let Some(cluster) = self.cluster.as_mut() {
            cluster.mark_deleted();
        }
        for task_definition in &mut self.task_definitions {
            task_definition.mark_deleted();
        }
        for service in &mut self.services {
            service.mark_deleted();
        }
        for task in &mut self.tasks {
            task.mark_deleted();
        }
    }

    pub fn mark_failed(&mut self) {
        if let Some(cluster) = self.cluster.as_mut() {
            cluster.mark_failed();
        }
        for task_definition in &mut self.task_definitions {
            task_definition.mark_failed();
        }
        for service in &mut self.services {
            service.mark_failed();
        }
        for task in &mut self.tasks {
            task.mark_failed();
        }
    }

    pub fn cleanup_pending(&self) -> bool {
        self.cluster
            .as_ref()
            .is_some_and(|cluster| cluster.status != "deleted")
            || self
                .task_definitions
                .iter()
                .any(|item| item.status != "deleted")
            || self.services.iter().any(|item| item.status != "deleted")
            || self.tasks.iter().any(|item| item.status != "deleted")
    }

    pub fn sort_canonical(&mut self) {
        self.task_definitions
            .sort_by(|left, right| left.family.cmp(&right.family));
        self.services.sort_by(|left, right| {
            (left.family.as_str(), left.name.as_str())
                .cmp(&(right.family.as_str(), right.name.as_str()))
        });
        self.tasks.sort_by(|left, right| {
            (left.family.as_str(), left.arn.as_str())
                .cmp(&(right.family.as_str(), right.arn.as_str()))
        });
    }

    pub fn event_detail_json(&self) -> String {
        let mut out = String::new();
        out.push_str("{\"cluster\":");
        match &self.cluster {
            Some(cluster) => {
                out.push_str("{\"name\":");
                push_json_string(&mut out, &cluster.name);
                out.push_str(",\"arn\":");
                push_json_string(&mut out, &cluster.arn);
                out.push('}');
            }
            None => out.push_str("null"),
        }
        out.push_str(",\"task_definitions\":[");
        for (index, record) in self.task_definitions.iter().enumerate() {
            if index > 0 {
                out.push(',');
            }
            out.push_str("{\"family\":");
            push_json_string(&mut out, &record.family);
            out.push_str(&format!(",\"revision\":{},\"arn\":", record.revision));
            push_json_string(&mut out, &record.arn);
            out.push('}');
        }
        out.push_str("],\"services\":[");
        for (index, service) in self.services.iter().enumerate() {
            if index > 0 {
                out.push(',');
            }
            out.push_str("{\"name\":");
            push_json_string(&mut out, &service.name);
            out.push_str(",\"arn\":");
            push_json_string(&mut out, &service.arn);
            out.push('}');
        }
        out.push_str("],\"tasks\":[");
        for (index, task) in self.tasks.iter().enumerate() {
            if index > 0 {
                out.push(',');
            }
            out.push_str("{\"arn\":");
            push_json_string(&mut out, &task.arn);
            out.push_str(",\"family\":");
            push_json_string(&mut out, &task.family);
            out.push_str(",\"last_status\":");
            push_json_string(&mut out, &task.last_status);
            out.push_str(",\"service_arn\":");
            match &task.service_arn {
                Some(value) => push_json_string(&mut out, value),
                None => out.push_str("null"),
            }
            out.push_str(",\"containers\":[");
            for (container_index, container) in task.containers.iter().enumerate() {
                if container_index > 0 {
                    out.push(',');
                }
                out.push_str("{\"name\":");
                push_json_string(&mut out, &container.name);
                out.push_str(",\"ip\":");
                match &container.private_ip {
                    Some(value) => push_json_string(&mut out, value),
                    None => out.push_str("null"),
                }
                out.push_str(",\"ports\":[");
                for (port_index, port) in container.ports.iter().enumerate() {
                    if port_index > 0 {
                        out.push(',');
                    }
                    out.push_str(&format!(
                        "{{\"container_port\":{},\"host_port\":",
                        port.container_port
                    ));
                    match port.host_port {
                        Some(value) => out.push_str(&value.to_string()),
                        None => out.push_str("null"),
                    }
                    out.push_str(",\"url\":");
                    match &port.url {
                        Some(value) => push_json_string(&mut out, value),
                        None => out.push_str("null"),
                    }
                    out.push('}');
                }
                out.push_str("]}");
            }
            out.push_str("]}");
        }
        out.push_str("]}");
        out
    }
}

fn push_json_string(out: &mut String, value: &str) {
    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ch if (ch as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", ch as u32));
            }
            ch => out.push(ch),
        }
    }
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{
        EventBusConfig, EventRuleConfig, EventTargetConfig, QueueConfig, SecretConfig,
        SubscriptionConfig, TopicConfig,
    };

    fn container(name: &str, image: &str) -> EcsContainerConfig {
        EcsContainerConfig::from_parts(
            name,
            image,
            Vec::new(),
            BTreeMap::new(),
            BTreeMap::new(),
            Vec::new(),
            true,
            None,
        )
        .expect("container")
    }

    fn invalid<T>(result: Result<T, EtherError>, token: &str) {
        let error = match result {
            Ok(_) => panic!("must reject"),
            Err(error) => error,
        };
        assert!(matches!(error, EtherError::InvalidManifest(_)), "{error:?}");
        assert!(error.to_string().contains(token), "{error}");
    }

    fn task_def(family: &str, containers: Vec<EcsContainerConfig>) -> EcsTaskDefinitionConfig {
        EcsTaskDefinitionConfig::from_parts(family, None, None, None, None, None, containers)
            .expect("task definition")
    }

    #[test]
    fn ecs_config_validates_cluster_task_definitions_containers_ports_and_ordering() {
        assert_eq!(EcsLaunchMode::default(), EcsLaunchMode::RunTask);
        assert_eq!(EcsNetworkMode::default(), EcsNetworkMode::Bridge);
        assert_eq!(DEFAULT_ECS_LAUNCH, EcsLaunchMode::RunTask);
        assert_eq!(DEFAULT_ECS_DESIRED_COUNT, 1);
        assert_eq!(DEFAULT_ECS_NETWORK_MODE, EcsNetworkMode::Bridge);
        assert_eq!(DEFAULT_ECS_ASSIGN_PUBLIC_IP, "DISABLED");
        let health = EcsHealthCheckConfig::new(
            vec!["CMD-SHELL".to_string(), "true".to_string()],
            None,
            None,
            None,
            None,
        )
        .expect("health");
        assert_eq!(health.interval_seconds(), 30);
        assert_eq!(health.timeout_seconds(), 5);
        assert_eq!(health.retries(), 3);
        assert_eq!(health.start_period_seconds(), 0);

        let id = SandboxId::new("smoke_17").expect("id");
        assert_eq!(
            ecs_cluster_name(&id, None).expect("cluster"),
            "ether-smoke-17"
        );
        assert_eq!(
            ecs_cluster_name(&id, Some(" custom-cluster ")).expect("override"),
            "custom-cluster"
        );
        let long_id = SandboxId::new("a".repeat(300)).expect("long id");
        let truncated = ecs_cluster_name(&long_id, None).expect("truncated");
        assert!(truncated.len() <= MAX_ECS_CLUSTER_NAME_LEN);
        assert!(truncated.starts_with("ether-aaaa"));
        assert_eq!(ecs_default_subnet_id(&id), "subnet-ether-smoke-17");
        assert_eq!(ecs_default_security_group_id(&id), "sg-ether-smoke-17");
        assert!(ecs_default_subnet_id(&long_id).len() <= 64);

        let mut env = BTreeMap::new();
        env.insert("B".to_string(), "2".to_string());
        env.insert("A".to_string(), "1".to_string());
        let mut secrets = BTreeMap::new();
        secrets.insert("SECRET".to_string(), "app/known".to_string());
        let container_config = EcsContainerConfig::from_parts(
            "web",
            "redis:7-alpine",
            vec![
                "redis-server".to_string(),
                "--port".to_string(),
                "18080".to_string(),
                "--save".to_string(),
                String::new(),
            ],
            env,
            secrets,
            vec![18080, 6379],
            true,
            Some(health),
        )
        .expect("container config");
        assert_eq!(container_config.ports(), &[6379, 18080]);
        assert_eq!(
            container_config.env().keys().next().map(String::as_str),
            Some("A")
        );
        assert_eq!(
            container_config.health_check().map(|h| h.retries()),
            Some(3)
        );

        let beta = task_def("beta", vec![container("b", "redis:7-alpine")]);
        let alpha = EcsTaskDefinitionConfig::from_parts(
            "alpha",
            Some("service".to_string()),
            Some(2),
            Some("awsvpc".to_string()),
            Some(256),
            Some(512),
            vec![container_config.clone()],
        )
        .expect("alpha");
        let config = EcsConfig::new(
            true,
            Some("demo".to_string()),
            vec!["subnet-a".to_string()],
            vec!["sg-a".to_string()],
            vec![beta, alpha],
        )
        .expect("ecs config");
        assert_eq!(
            config
                .task_definitions()
                .iter()
                .map(|item| item.family())
                .collect::<Vec<_>>(),
            vec!["alpha", "beta"]
        );
        assert_eq!(
            config.task_definitions()[0].launch(),
            EcsLaunchMode::Service
        );
        assert_eq!(config.task_definitions()[0].desired_count(), 2);
        assert_eq!(
            config.task_definitions()[0].network_mode(),
            EcsNetworkMode::Awsvpc
        );
        assert_eq!(config.task_definitions()[0].cpu(), Some(256));
        assert_eq!(config.task_definitions()[0].memory(), Some(512));
        assert_eq!(config.task_definitions()[0].containers()[0].name(), "web");
        assert_eq!(config.resolved_subnets(&id), vec!["subnet-a".to_string()]);
        assert_eq!(
            config.resolved_security_groups(&id),
            vec!["sg-a".to_string()]
        );

        let resources = ResourcesConfig::new(
            vec![SecretConfig::new("app/known", None, "value").expect("secret")],
            Vec::<QueueConfig>::new(),
            Vec::<TopicConfig>::new(),
            Vec::<SubscriptionConfig>::new(),
            Vec::<EventBusConfig>::new(),
            Vec::<EventRuleConfig>::new(),
            Vec::<EventTargetConfig>::new(),
        )
        .expect("resources");
        config
            .validate_secret_references(&resources)
            .expect("known secret");
        let missing = ResourcesConfig::default();
        let error = config
            .validate_secret_references(&missing)
            .expect_err("missing secret");
        assert!(matches!(error, EtherError::InvalidManifest(_)));
        let message = error.to_string();
        assert!(message.contains("alpha"), "{message}");
        assert!(message.contains("web"), "{message}");
        assert!(message.contains("secrets"), "{message}");
        assert!(message.contains("app/known"), "{message}");

        invalid(
            EcsConfig::new(
                true,
                Some("bad name".to_string()),
                Vec::new(),
                Vec::new(),
                vec![task_def("a", vec![container("c", "img")])],
            ),
            "cluster_name",
        );
        invalid(
            EcsConfig::new(
                true,
                Some("a".repeat(256)),
                Vec::new(),
                Vec::new(),
                vec![task_def("a", vec![container("c", "img")])],
            ),
            "cluster_name",
        );
        invalid(
            EcsConfig::new(
                true,
                None,
                vec!["subnet-a".to_string(), "subnet-a".to_string()],
                Vec::new(),
                vec![task_def("a", vec![container("c", "img")])],
            ),
            "subnets",
        );
        invalid(
            EcsConfig::new(
                true,
                None,
                Vec::new(),
                vec!["bad sg".to_string()],
                vec![task_def("a", vec![container("c", "img")])],
            ),
            "security_groups",
        );
        invalid(
            EcsConfig::new(true, None, Vec::new(), Vec::new(), Vec::new()),
            "task_definitions",
        );
        invalid(
            EcsConfig::new(
                true,
                None,
                Vec::new(),
                Vec::new(),
                vec![
                    task_def("dup", vec![container("c", "img")]),
                    task_def("dup", vec![container("c", "img")]),
                ],
            ),
            "dup",
        );
        invalid(
            EcsConfig::new(
                true,
                None,
                Vec::new(),
                Vec::new(),
                vec![
                    task_def("web", vec![container("c", "img")]),
                    task_def("WEB", vec![container("c", "img")]),
                ],
            ),
            "collide",
        );
        invalid(
            EcsTaskDefinitionConfig::from_parts(
                "bad",
                Some("daemon".to_string()),
                None,
                None,
                None,
                None,
                vec![container("c", "img")],
            ),
            "launch",
        );
        for mode in ["host", "none", "overlay"] {
            invalid(
                EcsTaskDefinitionConfig::from_parts(
                    "bad",
                    None,
                    None,
                    Some(mode.to_string()),
                    None,
                    None,
                    vec![container("c", "img")],
                ),
                "network_mode",
            );
        }
        for count in [0, 11] {
            invalid(
                EcsTaskDefinitionConfig::from_parts(
                    "bad",
                    None,
                    Some(count),
                    None,
                    None,
                    None,
                    vec![container("c", "img")],
                ),
                "desired_count",
            );
        }
        invalid(
            EcsTaskDefinitionConfig::from_parts(
                "bad",
                None,
                None,
                None,
                Some(0),
                None,
                vec![container("c", "img")],
            ),
            "cpu",
        );
        invalid(
            EcsTaskDefinitionConfig::from_parts(
                "bad",
                None,
                None,
                None,
                None,
                Some(0),
                vec![container("c", "img")],
            ),
            "memory",
        );
        invalid(
            EcsTaskDefinitionConfig::from_parts("bad", None, None, None, None, None, Vec::new()),
            "containers",
        );
        invalid(
            EcsTaskDefinitionConfig::from_parts(
                "bad",
                None,
                None,
                None,
                None,
                None,
                vec![container("c", "img"), container("c", "img")],
            ),
            "duplicate",
        );
        invalid(
            EcsContainerConfig::from_parts(
                " bad c",
                "img",
                Vec::new(),
                BTreeMap::new(),
                BTreeMap::new(),
                Vec::new(),
                true,
                None,
            ),
            "name",
        );
        for image in ["", "  ", "bad image", &"x".repeat(513)] {
            invalid(
                EcsContainerConfig::from_parts(
                    "c",
                    image,
                    Vec::new(),
                    BTreeMap::new(),
                    BTreeMap::new(),
                    Vec::new(),
                    true,
                    None,
                ),
                "image",
            );
        }
        invalid(
            EcsContainerConfig::from_parts(
                "c",
                "img",
                vec!["x".repeat(4097)],
                BTreeMap::new(),
                BTreeMap::new(),
                Vec::new(),
                true,
                None,
            ),
            "command",
        );
        invalid(
            EcsContainerConfig::from_parts(
                "c",
                "img",
                Vec::new(),
                BTreeMap::from([("BAD-KEY".to_string(), "v".to_string())]),
                BTreeMap::new(),
                Vec::new(),
                true,
                None,
            ),
            "env",
        );
        let mut overlap_env = BTreeMap::new();
        overlap_env.insert("KEY".to_string(), "v".to_string());
        invalid(
            EcsContainerConfig::from_parts(
                "c",
                "img",
                Vec::new(),
                overlap_env,
                BTreeMap::from([("KEY".to_string(), "s".to_string())]),
                Vec::new(),
                true,
                None,
            ),
            "overlap",
        );
        invalid(
            EcsContainerConfig::from_parts(
                "c",
                "img",
                Vec::new(),
                BTreeMap::new(),
                BTreeMap::from([("BAD-NAME".to_string(), "s".to_string())]),
                Vec::new(),
                true,
                None,
            ),
            "secrets",
        );
        for ports in [vec![0], vec![65536], vec![18080, 18080]] {
            invalid(
                EcsContainerConfig::from_parts(
                    "c",
                    "img",
                    Vec::new(),
                    BTreeMap::new(),
                    BTreeMap::new(),
                    ports,
                    true,
                    None,
                ),
                "ports",
            );
        }
        invalid(
            EcsHealthCheckConfig::new(Vec::new(), None, None, None, None),
            "command",
        );
        invalid(
            EcsHealthCheckConfig::new(vec!["NONE".to_string()], None, None, None, None),
            "command",
        );
        for args in [
            (Some(0), None, None, None),
            (Some(3601), None, None, None),
            (None, Some(0), None, None),
            (None, None, Some(0), None),
            (None, None, Some(11), None),
            (None, None, None, Some(3601)),
        ] {
            invalid(
                EcsHealthCheckConfig::new(
                    vec!["CMD".to_string(), "true".to_string()],
                    args.0,
                    args.1,
                    args.2,
                    args.3,
                ),
                "health_check",
            );
        }
    }

    #[test]
    fn ecs_record_event_detail_endpoints_and_cleanup_helpers_are_deterministic() {
        let defs = vec![
            EcsContainerDefinitionRequest {
                name: "one".to_string(),
                image: "redis:7-alpine".to_string(),
                command: Vec::new(),
                environment: Vec::new(),
                secrets: Vec::new(),
                ports: vec![18080, 18081],
                essential: true,
                health_check: None,
            },
            EcsContainerDefinitionRequest {
                name: "two".to_string(),
                image: "redis:7-alpine".to_string(),
                command: Vec::new(),
                environment: Vec::new(),
                secrets: Vec::new(),
                ports: vec![6379],
                essential: true,
                health_check: None,
            },
        ];
        let bridge_task = EcsTaskInstance {
            arn: "arn:aws:ecs:us-east-1:0:task/c/web-1".to_string(),
            task_definition_arn: "arn:aws:ecs:us-east-1:0:task-definition/web:1".to_string(),
            last_status: "RUNNING".to_string(),
            desired_status: "RUNNING".to_string(),
            stop_code: None,
            stopped_reason: None,
            private_ip: None,
            containers: vec![EcsContainerInstance {
                name: "one".to_string(),
                arn: Some("container-arn".to_string()),
                runtime_id: Some("runtime-1".to_string()),
                last_status: "RUNNING".to_string(),
                health_status: Some("UNKNOWN".to_string()),
                exit_code: None,
                private_ip: None,
                ports: vec![EcsPortBinding {
                    container_port: 18080,
                    host_port: Some(28080),
                }],
            }],
        };
        let record =
            EcsTaskRecord::from_instance("web", &defs, EcsNetworkMode::Bridge, None, &bridge_task);
        assert_eq!(record.containers.len(), 2);
        assert_eq!(record.containers[0].name, "one");
        assert_eq!(record.containers[0].ports[0].host_port, Some(28080));
        assert_eq!(
            record.containers[0].ports[0].url.as_deref(),
            Some("http://127.0.0.1:28080")
        );
        assert_eq!(record.containers[0].ports[1].host_port, Some(18081));
        assert_eq!(
            record.containers[0].ports[1].url.as_deref(),
            Some("http://127.0.0.1:18081")
        );
        assert_eq!(record.containers[1].last_status, "UNKNOWN");
        assert_eq!(record.last_status, "RUNNING");
        assert!(record.is_available());

        let awsvpc_task = EcsTaskInstance {
            arn: "arn:aws:ecs:us-east-1:0:task/c/api-0".to_string(),
            task_definition_arn: "arn:aws:ecs:us-east-1:0:task-definition/api:1".to_string(),
            last_status: "RUNNING".to_string(),
            desired_status: "RUNNING".to_string(),
            stop_code: None,
            stopped_reason: None,
            private_ip: Some("172.18.0.50".to_string()),
            containers: vec![EcsContainerInstance {
                name: "one".to_string(),
                arn: None,
                runtime_id: None,
                last_status: "RUNNING".to_string(),
                health_status: Some("HEALTHY".to_string()),
                exit_code: None,
                private_ip: None,
                ports: vec![EcsPortBinding {
                    container_port: 18080,
                    host_port: None,
                }],
            }],
        };
        let awsvpc = EcsTaskRecord::from_instance(
            "api",
            &defs,
            EcsNetworkMode::Awsvpc,
            Some("service-arn".to_string()),
            &awsvpc_task,
        );
        assert_eq!(
            awsvpc.containers[0].private_ip.as_deref(),
            Some("172.18.0.50")
        );
        assert_eq!(awsvpc.containers[0].ports[0].host_port, None);
        assert_eq!(
            awsvpc.containers[0].ports[0].url.as_deref(),
            Some("http://172.18.0.50:18080")
        );
        assert_eq!(
            awsvpc.containers[0].ports[1].url.as_deref(),
            Some("http://172.18.0.50:18081")
        );
        assert_eq!(awsvpc.service_arn.as_deref(), Some("service-arn"));

        let mut ecs = EcsRecord {
            cluster: Some(EcsClusterRecord {
                name: "cluster".to_string(),
                arn: "cluster-arn".to_string(),
                status: "available".to_string(),
            }),
            task_definitions: vec![
                EcsTaskDefinitionRecord {
                    family: "z".to_string(),
                    revision: 1,
                    arn: "td-z".to_string(),
                    status: "available".to_string(),
                },
                EcsTaskDefinitionRecord {
                    family: "a".to_string(),
                    revision: 2,
                    arn: "td-a".to_string(),
                    status: "deleted".to_string(),
                },
            ],
            services: vec![
                EcsServiceRecord {
                    family: "z".to_string(),
                    name: "z".to_string(),
                    arn: "svc-z".to_string(),
                    task_definition: "td-z".to_string(),
                    desired_count: 1,
                    running_count: 1,
                    pending_count: 0,
                    status: "available".to_string(),
                },
                EcsServiceRecord {
                    family: "a".to_string(),
                    name: "a".to_string(),
                    arn: "svc-a".to_string(),
                    task_definition: "td-a".to_string(),
                    desired_count: 1,
                    running_count: 0,
                    pending_count: 1,
                    status: "failed".to_string(),
                },
            ],
            tasks: vec![record.clone()],
        };
        assert!(!ecs.is_empty());
        assert!(ecs.cleanup_pending());
        ecs.sort_canonical();
        assert_eq!(ecs.task_definitions[0].family, "a");
        assert_eq!(ecs.services[0].family, "a");
        ecs.mark_deleted();
        assert!(!ecs.cleanup_pending());
        let detail = ecs.event_detail_json();
        assert!(detail.starts_with("{\"cluster\":{\"name\":\"cluster\",\"arn\":\"cluster-arn\"},\"task_definitions\":[{\"family\":\"a\",\"revision\":2,\"arn\":\"td-a\"}"), "{detail}");
        assert!(detail.contains("\"services\":[{\"name\":\"a\",\"arn\":\"svc-a\"},{\"name\":\"z\",\"arn\":\"svc-z\"}]"), "{detail}");
        assert!(detail.contains("\"tasks\":[{\"arn\":\"arn:aws:ecs:us-east-1:0:task/c/web-1\",\"family\":\"web\",\"last_status\":\"RUNNING\",\"service_arn\":null,\"containers\":[{\"name\":\"one\",\"ip\":null,\"ports\":[{\"container_port\":18080,\"host_port\":28080,\"url\":\"http://127.0.0.1:28080\"},{\"container_port\":18081,\"host_port\":18081,\"url\":\"http://127.0.0.1:18081\"}]},{\"name\":\"two\",\"ip\":null,\"ports\":[]}]}]}"), "{detail}");
        ecs.mark_failed();
        assert!(ecs.cluster.as_ref().is_some_and(|c| c.status == "deleted"));
        assert_eq!(ecs.task_definitions[0].status, "deleted");

        let mut empty = EcsRecord::default();
        assert!(empty.is_empty());
        assert!(!empty.cleanup_pending());
        empty.mark_deleted();
        empty.mark_failed();
        assert_eq!(
            empty.event_detail_json(),
            "{\"cluster\":null,\"task_definitions\":[],\"services\":[],\"tasks\":[]}"
        );
    }
}
