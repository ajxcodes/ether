use std::fmt;

use serde::{Deserialize, Serialize};

use crate::domain::{
    ministack_endpoint_url, normalize_env_key, ApiGatewayRecord, CacheEndpoint, CacheEngine,
    DatabaseEngine, EcsRecord, EtherError, LambdaRecord, OpensearchDomainRecord, ResourcesRecord,
    SandboxId, LOCAL_DUMMY_SECRET_VALUE,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EtherCliResponse<T> {
    pub ok: bool,
    pub command: String,
    pub sandbox_id: Option<String>,
    pub timestamp: Option<String>,
    pub data: Option<T>,
    pub error: Option<EtherCliError>,
}

impl<T> EtherCliResponse<T> {
    pub fn success(command: impl Into<String>, sandbox_id: Option<String>, data: T) -> Self {
        Self {
            ok: true,
            command: command.into(),
            sandbox_id,
            timestamp: None,
            data: Some(data),
            error: None,
        }
    }

    pub fn failure(
        command: impl Into<String>,
        sandbox_id: Option<String>,
        error: EtherCliError,
    ) -> Self {
        Self {
            ok: false,
            command: command.into(),
            sandbox_id,
            timestamp: None,
            data: None,
            error: Some(error),
        }
    }

    pub fn to_json_line(&self) -> String
    where
        T: Serialize,
    {
        let mut rendered = serde_json::to_string(self).expect("JSON envelope serialization failed");
        rendered.push('\n');
        rendered
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EtherCliError {
    pub code: String,
    pub message: String,
}

impl EtherCliError {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }

    pub fn from_domain(error: &EtherError) -> Self {
        let code = match error {
            EtherError::InvalidSandboxId(_) => "invalid_sandbox_id",
            EtherError::InvalidManifest(_) => "invalid_manifest",
            EtherError::ManifestRead(_) => "manifest_read",
            EtherError::ManifestParse(_) => "manifest_parse",
            EtherError::Runtime(_) => "runtime",
            EtherError::State(_) => "state",
            EtherError::Event(_) => "event",
            EtherError::Socket(_) => "socket",
            EtherError::PortConflict(_) => "port_conflict",
            EtherError::SocketPermissionDenied(_) => "socket_permission_denied",
            EtherError::NotImplemented(_) => "not_implemented",
            EtherError::Workspace(_) => "workspace",
        };
        Self::new(code, error.to_string())
    }
}

impl fmt::Display for EtherCliError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SandboxEnvBindings {
    pub aws_endpoint_url: String,
    pub aws_default_region: String,
    pub aws_region: String,
    pub aws_access_key_id: String,
    pub aws_secret_access_key: String,
    pub ether_sandbox_id: String,
}

impl SandboxEnvBindings {
    pub fn for_ministack(sandbox_id: impl Into<String>, port: u16) -> Result<Self, EtherError> {
        let sandbox_id = SandboxId::new(sandbox_id.into())?;
        if port == 0 {
            return Err(EtherError::InvalidManifest(
                "ministack port must be in range 1..=65535 (got 0)".to_string(),
            ));
        }
        let endpoint = ministack_endpoint_url(port);
        Self::new(sandbox_id.as_str(), endpoint)
    }

    pub fn new(
        sandbox_id: impl Into<String>,
        endpoint_url: impl Into<String>,
    ) -> Result<Self, EtherError> {
        let sandbox_id = SandboxId::new(sandbox_id.into())?;
        let endpoint_url = endpoint_url.into();
        let endpoint_url = endpoint_url.trim();
        if endpoint_url.is_empty() {
            return Err(EtherError::InvalidManifest(
                "sandbox endpoint url must not be empty".to_string(),
            ));
        }
        Ok(Self {
            aws_endpoint_url: endpoint_url.to_string(),
            aws_default_region: "us-east-1".to_string(),
            aws_region: "us-east-1".to_string(),
            aws_access_key_id: "ether-local".to_string(),
            aws_secret_access_key: "ether-local".to_string(),
            ether_sandbox_id: sandbox_id.as_str().to_string(),
        })
    }

    pub fn env_pairs(&self) -> [(&'static str, &str); 6] {
        [
            ("AWS_ENDPOINT_URL", self.aws_endpoint_url.as_str()),
            ("AWS_DEFAULT_REGION", self.aws_default_region.as_str()),
            ("AWS_REGION", self.aws_region.as_str()),
            ("AWS_ACCESS_KEY_ID", self.aws_access_key_id.as_str()),
            ("AWS_SECRET_ACCESS_KEY", self.aws_secret_access_key.as_str()),
            ("ETHER_SANDBOX_ID", self.ether_sandbox_id.as_str()),
        ]
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DatabaseEnvBindings {
    pub database_url: String,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub password: String,
    pub database: String,
    pub engine: DatabaseEngine,
    pub local_dummy_credentials: bool,
}

impl DatabaseEnvBindings {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        engine: DatabaseEngine,
        host: impl Into<String>,
        port: u16,
        database: impl Into<String>,
        user: impl Into<String>,
        password: impl Into<String>,
        local_dummy_credentials: bool,
    ) -> Result<Self, EtherError> {
        let host = host.into().trim().to_string();
        if host.is_empty() {
            return Err(EtherError::InvalidManifest(
                "database host must not be empty".to_string(),
            ));
        }
        let database = database.into().trim().to_string();
        if database.is_empty() {
            return Err(EtherError::InvalidManifest(
                "database name must not be empty".to_string(),
            ));
        }
        let user = user.into().trim().to_string();
        if user.is_empty() {
            return Err(EtherError::InvalidManifest(
                "database user must not be empty".to_string(),
            ));
        }
        if port == 0 {
            return Err(EtherError::InvalidManifest(
                "database port must be in range 1..=65535 (got 0)".to_string(),
            ));
        }
        let raw_password = password.into();
        let password = if local_dummy_credentials {
            raw_password
        } else {
            "<redacted>".to_string()
        };
        let database_url = format!(
            "{}://{}:{}@{}:{}/{}",
            engine.url_scheme(),
            percent_encode(&user),
            percent_encode(&password),
            host,
            port,
            database
        );
        Ok(Self {
            database_url,
            host,
            port,
            user,
            password,
            database,
            engine,
            local_dummy_credentials,
        })
    }

    pub fn env_pairs(&self) -> Vec<(&'static str, String)> {
        if self.engine.is_postgres_family() {
            vec![
                ("DATABASE_URL", self.database_url.clone()),
                ("PGHOST", self.host.clone()),
                ("PGPORT", self.port.to_string()),
                ("PGUSER", self.user.clone()),
                ("PGPASSWORD", self.password.clone()),
                ("PGDATABASE", self.database.clone()),
            ]
        } else {
            vec![
                ("DATABASE_URL", self.database_url.clone()),
                ("MYSQL_HOST", self.host.clone()),
                ("MYSQL_TCP_PORT", self.port.to_string()),
                ("MYSQL_USER", self.user.clone()),
                ("MYSQL_PASSWORD", self.password.clone()),
                ("MYSQL_DATABASE", self.database.clone()),
            ]
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RedisEnvBindings {
    pub redis_url: String,
    pub host: String,
    pub port: u16,
    pub password: Option<String>,
    pub tls: bool,
    pub engine: CacheEngine,
    pub local_dummy_credentials: bool,
}

impl RedisEnvBindings {
    pub fn new(
        engine: CacheEngine,
        host: impl Into<String>,
        port: u16,
        auth_token: Option<&str>,
        local_dummy_credentials: bool,
        tls: bool,
    ) -> Result<Self, EtherError> {
        if !engine.is_redis_like() {
            return Err(EtherError::InvalidManifest(format!(
                "redis bindings require redis or valkey engine (got {})",
                engine.as_str()
            )));
        }
        let host = host.into().trim().to_string();
        if host.is_empty() {
            return Err(EtherError::InvalidManifest(
                "redis host must not be empty".to_string(),
            ));
        }
        if port == 0 {
            return Err(EtherError::InvalidManifest(
                "redis port must be in range 1..=65535 (got 0)".to_string(),
            ));
        }
        let password = match auth_token {
            Some(raw) => {
                let token = raw.trim();
                if token.is_empty() {
                    return Err(EtherError::InvalidManifest(
                        "redis auth token must not be empty when provided".to_string(),
                    ));
                }
                if local_dummy_credentials {
                    Some(token.to_string())
                } else {
                    Some("<redacted>".to_string())
                }
            }
            None => None,
        };
        let password_segment = password
            .as_deref()
            .map(|value| format!(":{}@", percent_encode(value)))
            .unwrap_or_default();
        let redis_url = format!(
            "{}://{}{}:{}/0",
            engine.url_scheme(tls),
            password_segment,
            host,
            port
        );
        Ok(Self {
            redis_url,
            host,
            port,
            password,
            tls,
            engine,
            local_dummy_credentials,
        })
    }

    pub fn env_pairs(&self) -> Vec<(&'static str, String)> {
        let mut pairs = vec![
            ("REDIS_URL", self.redis_url.clone()),
            ("REDIS_HOST", self.host.clone()),
            ("REDIS_PORT", self.port.to_string()),
        ];
        if let Some(password) = &self.password {
            pairs.push(("REDIS_PASSWORD", password.clone()));
        }
        if self.tls {
            pairs.push(("REDIS_TLS", "true".to_string()));
        }
        pairs
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemcachedEnvBindings {
    pub servers: String,
    pub host: String,
    pub port: u16,
}

impl MemcachedEnvBindings {
    pub fn new_from_endpoints(endpoints: &[CacheEndpoint]) -> Result<Self, EtherError> {
        if endpoints.is_empty() {
            return Err(EtherError::InvalidManifest(
                "memcached bindings require at least one endpoint".to_string(),
            ));
        }
        let mut unique: Vec<CacheEndpoint> = Vec::with_capacity(endpoints.len());
        for endpoint in endpoints {
            let host = endpoint.host.trim().to_string();
            if host.is_empty() {
                return Err(EtherError::InvalidManifest(
                    "memcached endpoint host must not be empty".to_string(),
                ));
            }
            if endpoint.port == 0 {
                return Err(EtherError::InvalidManifest(
                    "memcached endpoint port must be in range 1..=65535 (got 0)".to_string(),
                ));
            }
            let normalized = CacheEndpoint::new(host, endpoint.port);
            if !unique.contains(&normalized) {
                unique.push(normalized);
            }
        }
        let first = unique.first().expect("non-empty endpoints");
        let servers = unique
            .iter()
            .map(CacheEndpoint::authority)
            .collect::<Vec<_>>()
            .join(",");
        Ok(Self {
            servers,
            host: first.host.clone(),
            port: first.port,
        })
    }

    pub fn env_pairs(&self) -> Vec<(&'static str, String)> {
        vec![
            ("MEMCACHED_SERVERS", self.servers.clone()),
            ("MEMCACHED_HOST", self.host.clone()),
            ("MEMCACHED_PORT", self.port.to_string()),
        ]
    }
}

pub fn resource_environment_pairs(record: &ResourcesRecord) -> Vec<(String, String)> {
    let mut pairs = Vec::new();
    for secret in &record.secrets {
        let key = normalize_env_key(&secret.name);
        pairs.push((format!("ETHER_SECRET_{key}_ARN"), secret.arn.clone()));
        pairs.push((
            format!("ETHER_SECRET_{key}"),
            if secret.local_dummy_credentials {
                LOCAL_DUMMY_SECRET_VALUE.to_string()
            } else {
                "<redacted>".to_string()
            },
        ));
    }
    for queue in &record.queues {
        let key = normalize_env_key(&queue.name);
        pairs.push((format!("ETHER_QUEUE_{key}_URL"), queue.queue_url.clone()));
        pairs.push((format!("ETHER_QUEUE_{key}_ARN"), queue.queue_arn.clone()));
    }
    for topic in &record.topics {
        let key = normalize_env_key(&topic.name);
        pairs.push((format!("ETHER_TOPIC_{key}_ARN"), topic.topic_arn.clone()));
    }
    for bus in &record.event_buses {
        let key = normalize_env_key(&bus.name);
        pairs.push((format!("ETHER_EVENT_BUS_{key}"), bus.name.clone()));
    }
    pairs
}

pub fn ecs_environment_pairs(record: &EcsRecord) -> Vec<(String, String)> {
    if record.is_empty() {
        return Vec::new();
    }
    let mut pairs = Vec::new();
    if let Some(cluster) = &record.cluster {
        pairs.push(("ECS_CLUSTER".to_string(), cluster.name.clone()));
        pairs.push(("ECS_CLUSTER_ARN".to_string(), cluster.arn.clone()));
    }
    for task_definition in &record.task_definitions {
        let key = normalize_env_key(&task_definition.family);
        pairs.push((
            format!("ECS_TASK_DEFINITION_{key}"),
            task_definition.arn.clone(),
        ));
        let service = record
            .services
            .iter()
            .find(|service| service.family == task_definition.family);
        let tasks: Vec<_> = record
            .tasks
            .iter()
            .filter(|task| task.family == task_definition.family)
            .collect();
        let first_task = tasks.first().copied();
        let first_url = first_task
            .and_then(|task| task.containers.first())
            .and_then(|container| container.ports.first())
            .and_then(|port| port.url.clone());
        if let Some(service) = service {
            pairs.push((format!("ECS_SERVICE_{key}"), service.name.clone()));
            pairs.push((format!("ECS_SERVICE_{key}_ARN"), service.arn.clone()));
            if let Some(task) = first_task {
                pairs.push((format!("ECS_TASK_{key}_ARN"), task.arn.clone()));
            }
            if let Some(url) = first_url.clone() {
                pairs.push((format!("ECS_SERVICE_URL_{key}"), url));
            }
        } else {
            if let Some(task) = first_task {
                pairs.push((format!("ECS_TASK_{key}_ARN"), task.arn.clone()));
            }
            if let Some(url) = first_url {
                pairs.push((format!("ECS_TASK_URL_{key}"), url));
            }
        }
    }
    pairs
}

pub fn opensearch_environment_pairs(record: &OpensearchDomainRecord) -> Vec<(String, String)> {
    let mut pairs = vec![(
        "OPENSEARCH_ENDPOINT".to_string(),
        record.endpoint_url.clone(),
    )];
    if let Some(dashboards_url) = &record.dashboards_url {
        pairs.push((
            "OPENSEARCH_DASHBOARDS_URL".to_string(),
            dashboards_url.clone(),
        ));
    }
    pairs
}

pub fn api_gateway_environment_pairs(record: &ApiGatewayRecord) -> Vec<(String, String)> {
    vec![
        ("API_BASE_URL".to_string(), record.base_url.clone()),
        ("API_ID".to_string(), record.api_id.clone()),
        ("API_STAGE".to_string(), record.stage_name.clone()),
    ]
}

pub fn lambda_environment_pairs(record: &LambdaRecord) -> Vec<(String, String)> {
    let mut functions: Vec<_> = record.functions.iter().collect();
    functions.sort_by(|left, right| left.name.cmp(&right.name));
    let mut pairs = Vec::new();
    for function in functions {
        let key = normalize_env_key(&function.name);
        pairs.push((format!("LAMBDA_{key}_NAME"), function.name.clone()));
        pairs.push((format!("LAMBDA_{key}_ARN"), function.arn.clone()));
    }
    pairs
}

fn percent_encode(value: &str) -> String {
    let mut encoded = String::new();
    for byte in value.as_bytes() {
        let byte = *byte;
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            encoded.push(char::from(byte));
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn cli_response_serializes_fixed_envelope_field_order() {
        let success = EtherCliResponse::success("status", None, json!({"status": "stub"}));
        assert_eq!(
            success.to_json_line(),
            "{\"ok\":true,\"command\":\"status\",\"sandbox_id\":null,\"timestamp\":null,\"data\":{\"status\":\"stub\"},\"error\":null}\n"
        );

        let failure = EtherCliResponse::<serde_json::Value>::failure(
            "up",
            None,
            EtherCliError::new("invalid_manifest", "bad manifest"),
        );
        assert_eq!(
            failure.to_json_line(),
            "{\"ok\":false,\"command\":\"up\",\"sandbox_id\":null,\"timestamp\":null,\"data\":null,\"error\":{\"code\":\"invalid_manifest\",\"message\":\"bad manifest\"}}\n"
        );
    }

    #[test]
    fn sandbox_env_bindings_emit_ether_local_dummy_credentials() {
        let bindings = SandboxEnvBindings::for_ministack("ether", 4566).expect("valid bindings");
        assert_eq!(
            bindings.env_pairs(),
            [
                ("AWS_ENDPOINT_URL", "http://localhost:4566"),
                ("AWS_DEFAULT_REGION", "us-east-1"),
                ("AWS_REGION", "us-east-1"),
                ("AWS_ACCESS_KEY_ID", "ether-local"),
                ("AWS_SECRET_ACCESS_KEY", "ether-local"),
                ("ETHER_SANDBOX_ID", "ether"),
            ]
        );

        assert!(SandboxEnvBindings::for_ministack("bad id", 4566).is_err());
        assert!(SandboxEnvBindings::for_ministack("ether", 0).is_err());
    }

    #[test]
    fn cli_error_maps_domain_errors_to_stable_codes() {
        assert_eq!(
            EtherCliError::from_domain(&EtherError::InvalidManifest("x".to_string())).code,
            "invalid_manifest"
        );
        assert_eq!(
            EtherCliError::from_domain(&EtherError::ManifestParse("x".to_string())).code,
            "manifest_parse"
        );
        assert_eq!(
            EtherCliError::from_domain(&EtherError::ManifestRead("x".to_string())).code,
            "manifest_read"
        );
        assert_eq!(
            EtherCliError::from_domain(&EtherError::Workspace("x".to_string())).code,
            "workspace"
        );
        assert_eq!(
            EtherCliError::from_domain(&EtherError::InvalidSandboxId("x".to_string())).code,
            "invalid_sandbox_id"
        );
    }

    #[test]
    fn cli_error_maps_port_conflict_and_socket_permission_denied_to_stable_codes() {
        assert_eq!(
            EtherCliError::from_domain(&EtherError::PortConflict("x".to_string())).code,
            "port_conflict"
        );
        assert_eq!(
            EtherCliError::from_domain(&EtherError::SocketPermissionDenied("x".to_string())).code,
            "socket_permission_denied"
        );
    }

    #[test]
    fn database_env_bindings_order_and_redaction() {
        let postgres = DatabaseEnvBindings::new(
            DatabaseEngine::Postgres,
            "127.0.0.1",
            15432,
            "ether",
            "ether",
            "ether-local",
            true,
        )
        .expect("postgres bindings");
        let pairs = postgres.env_pairs();
        assert_eq!(
            pairs.iter().map(|(key, _)| *key).collect::<Vec<_>>(),
            vec![
                "DATABASE_URL",
                "PGHOST",
                "PGPORT",
                "PGUSER",
                "PGPASSWORD",
                "PGDATABASE"
            ]
        );
        assert_eq!(
            pairs[0].1,
            "postgres://ether:ether-local@127.0.0.1:15432/ether"
        );
        assert_eq!(pairs[1].1, "127.0.0.1");
        assert_eq!(pairs[2].1, "15432");
        assert_eq!(pairs[3].1, "ether");
        assert_eq!(pairs[4].1, "ether-local");
        assert_eq!(pairs[5].1, "ether");

        let mysql = DatabaseEnvBindings::new(
            DatabaseEngine::Mysql,
            "127.0.0.1",
            15432,
            "ether",
            "ether",
            "ether-local",
            true,
        )
        .expect("mysql bindings");
        let pairs = mysql.env_pairs();
        assert_eq!(
            pairs.iter().map(|(key, _)| *key).collect::<Vec<_>>(),
            vec![
                "DATABASE_URL",
                "MYSQL_HOST",
                "MYSQL_TCP_PORT",
                "MYSQL_USER",
                "MYSQL_PASSWORD",
                "MYSQL_DATABASE"
            ]
        );
        assert_eq!(
            pairs[0].1,
            "mysql://ether:ether-local@127.0.0.1:15432/ether"
        );

        let redacted = DatabaseEnvBindings::new(
            DatabaseEngine::Postgres,
            "127.0.0.1",
            15434,
            "ether",
            "ether",
            "s3cr3t/pw",
            false,
        )
        .expect("redacted bindings");
        assert_eq!(redacted.password, "<redacted>");
        let pairs = redacted.env_pairs();
        assert_eq!(pairs[4].1, "<redacted>");
        assert!(pairs[0].1.contains("%3Credacted%3E"), "{}", pairs[0].1);
        for (_, value) in &pairs {
            assert!(!value.contains("s3cr3t"), "{value}");
        }
        let mysql_redacted = DatabaseEnvBindings::new(
            DatabaseEngine::Mysql,
            "127.0.0.1",
            15434,
            "ether",
            "ether",
            "s3cr3t/pw",
            false,
        )
        .expect("mysql redacted bindings");
        let pairs = mysql_redacted.env_pairs();
        assert_eq!(pairs[4].1, "<redacted>");
        assert!(pairs[0].1.contains("%3Credacted%3E"), "{}", pairs[0].1);
        assert!(!pairs[0].1.contains("s3cr3t"), "{}", pairs[0].1);

        assert!(DatabaseEnvBindings::new(
            DatabaseEngine::Postgres,
            " ",
            15432,
            "ether",
            "ether",
            "ether-local",
            true
        )
        .is_err());
    }

    #[test]
    fn cache_env_bindings_order_redaction_and_urls() {
        let no_auth =
            RedisEnvBindings::new(CacheEngine::Redis, "127.0.0.1", 16379, None, true, false)
                .expect("no-auth redis bindings");
        let pairs = no_auth.env_pairs();
        assert_eq!(
            pairs.iter().map(|(key, _)| *key).collect::<Vec<_>>(),
            vec!["REDIS_URL", "REDIS_HOST", "REDIS_PORT"]
        );
        assert_eq!(pairs[0].1, "redis://127.0.0.1:16379/0");
        assert_eq!(pairs[1].1, "127.0.0.1");
        assert_eq!(pairs[2].1, "16379");

        let tls_dummy = RedisEnvBindings::new(
            CacheEngine::Redis,
            "127.0.0.1",
            16379,
            Some("ether-local"),
            true,
            true,
        )
        .expect("tls dummy bindings");
        let pairs = tls_dummy.env_pairs();
        assert_eq!(
            pairs.iter().map(|(key, _)| *key).collect::<Vec<_>>(),
            vec![
                "REDIS_URL",
                "REDIS_HOST",
                "REDIS_PORT",
                "REDIS_PASSWORD",
                "REDIS_TLS"
            ]
        );
        assert_eq!(pairs[0].1, "rediss://:ether-local@127.0.0.1:16379/0");
        assert_eq!(pairs[3].1, "ether-local");
        assert_eq!(pairs[4].1, "true");

        let valkey =
            RedisEnvBindings::new(CacheEngine::Valkey, "127.0.0.1", 16379, None, true, false)
                .expect("valkey bindings");
        assert_eq!(valkey.engine, CacheEngine::Valkey);
        assert_eq!(valkey.redis_url, "redis://127.0.0.1:16379/0");
        assert!(valkey.redis_url.starts_with("redis://"));

        let redacted = RedisEnvBindings::new(
            CacheEngine::Valkey,
            "127.0.0.1",
            16379,
            Some("s3cr3t/tok"),
            false,
            true,
        )
        .expect("redacted bindings");
        let pairs = redacted.env_pairs();
        assert_eq!(pairs[0].1, "rediss://:%3Credacted%3E@127.0.0.1:16379/0");
        assert!(pairs[0].1.contains("%3Credacted%3E"), "{}", pairs[0].1);
        let password_pair = pairs
            .iter()
            .find(|(key, _)| *key == "REDIS_PASSWORD")
            .expect("password pair");
        assert_eq!(password_pair.1, "<redacted>");
        for (_, value) in &pairs {
            assert!(!value.contains("s3cr3t"), "{value}");
        }

        let memcached = MemcachedEnvBindings::new_from_endpoints(&[
            CacheEndpoint::new("127.0.0.1", 16380),
            CacheEndpoint::new("127.0.0.1", 16380),
            CacheEndpoint::new("127.0.0.1", 16381),
        ])
        .expect("memcached bindings");
        assert_eq!(memcached.servers, "127.0.0.1:16380,127.0.0.1:16381");
        assert_eq!(memcached.host, "127.0.0.1");
        assert_eq!(memcached.port, 16380);
        let pairs = memcached.env_pairs();
        assert_eq!(
            pairs.iter().map(|(key, _)| *key).collect::<Vec<_>>(),
            vec!["MEMCACHED_SERVERS", "MEMCACHED_HOST", "MEMCACHED_PORT"]
        );
        assert_eq!(pairs[0].1, "127.0.0.1:16380,127.0.0.1:16381");
        assert_eq!(pairs[1].1, "127.0.0.1");
        assert_eq!(pairs[2].1, "16380");

        assert!(MemcachedEnvBindings::new_from_endpoints(&[]).is_err());
        assert!(
            MemcachedEnvBindings::new_from_endpoints(&[CacheEndpoint::new("", 16380)]).is_err()
        );
        assert!(
            MemcachedEnvBindings::new_from_endpoints(&[CacheEndpoint::new("127.0.0.1", 0)])
                .is_err()
        );
        assert!(RedisEnvBindings::new(
            CacheEngine::Memcached,
            "127.0.0.1",
            16379,
            None,
            true,
            false
        )
        .is_err());
        assert!(RedisEnvBindings::new(CacheEngine::Redis, " ", 16379, None, true, false).is_err());
        assert!(
            RedisEnvBindings::new(CacheEngine::Redis, "127.0.0.1", 0, None, true, false).is_err()
        );
        assert!(RedisEnvBindings::new(
            CacheEngine::Redis,
            "127.0.0.1",
            16379,
            Some(""),
            true,
            false
        )
        .is_err());
    }

    #[test]
    fn resource_env_bindings_order_local_dummy_and_redaction() {
        use crate::domain::{
            EventBusRecord, QueueRecord, ResourcesRecord, SecretRecord, TopicRecord,
        };
        let record = ResourcesRecord {
            secrets: vec![
                SecretRecord {
                    name: "ether/smoke/dummy".to_string(),
                    arn: "arn:aws:secretsmanager:us-east-1:0:secret:dummy".to_string(),
                    description: None,
                    local_dummy_credentials: true,
                    status: "available".to_string(),
                },
                SecretRecord {
                    name: "ether/smoke/custom".to_string(),
                    arn: "arn:aws:secretsmanager:us-east-1:0:secret:custom".to_string(),
                    description: None,
                    local_dummy_credentials: false,
                    status: "available".to_string(),
                },
            ],
            queues: vec![QueueRecord {
                name: "ether-smoke-queue".to_string(),
                queue_url: "http://localhost:4566/000000000000/ether-smoke-queue".to_string(),
                queue_arn: "arn:aws:sqs:us-east-1:0:ether-smoke-queue".to_string(),
                fifo: false,
                status: "available".to_string(),
            }],
            topics: vec![TopicRecord {
                name: "ether-smoke-topic".to_string(),
                topic_arn: "arn:aws:sns:us-east-1:0:ether-smoke-topic".to_string(),
                status: "available".to_string(),
            }],
            subscriptions: Vec::new(),
            event_buses: vec![EventBusRecord {
                name: "ether-smoke-bus".to_string(),
                status: "available".to_string(),
            }],
            event_rules: Vec::new(),
            event_targets: Vec::new(),
        };
        let pairs = resource_environment_pairs(&record);
        assert_eq!(
            pairs,
            vec![
                (
                    "ETHER_SECRET_ETHER_SMOKE_DUMMY_ARN".to_string(),
                    "arn:aws:secretsmanager:us-east-1:0:secret:dummy".to_string()
                ),
                (
                    "ETHER_SECRET_ETHER_SMOKE_DUMMY".to_string(),
                    "ether-local".to_string()
                ),
                (
                    "ETHER_SECRET_ETHER_SMOKE_CUSTOM_ARN".to_string(),
                    "arn:aws:secretsmanager:us-east-1:0:secret:custom".to_string()
                ),
                (
                    "ETHER_SECRET_ETHER_SMOKE_CUSTOM".to_string(),
                    "<redacted>".to_string()
                ),
                (
                    "ETHER_QUEUE_ETHER_SMOKE_QUEUE_URL".to_string(),
                    "http://localhost:4566/000000000000/ether-smoke-queue".to_string()
                ),
                (
                    "ETHER_QUEUE_ETHER_SMOKE_QUEUE_ARN".to_string(),
                    "arn:aws:sqs:us-east-1:0:ether-smoke-queue".to_string()
                ),
                (
                    "ETHER_TOPIC_ETHER_SMOKE_TOPIC_ARN".to_string(),
                    "arn:aws:sns:us-east-1:0:ether-smoke-topic".to_string()
                ),
                (
                    "ETHER_EVENT_BUS_ETHER_SMOKE_BUS".to_string(),
                    "ether-smoke-bus".to_string()
                ),
            ]
        );
        for (key, value) in &pairs {
            if key == "ETHER_SECRET_ETHER_SMOKE_CUSTOM" {
                assert_eq!(value, "<redacted>");
            }
            assert!(!value.contains("super-secret"));
        }
    }

    #[test]
    fn ecs_env_bindings_order_identifiers_and_service_urls() {
        use crate::domain::{
            EcsClusterRecord, EcsContainerRecord, EcsPortRecord, EcsRecord, EcsServiceRecord,
            EcsTaskDefinitionRecord, EcsTaskRecord,
        };
        assert!(ecs_environment_pairs(&EcsRecord::default()).is_empty());
        let mut record = EcsRecord {
            cluster: Some(EcsClusterRecord {
                name: "cluster".to_string(),
                arn: "cluster-arn".to_string(),
                status: "available".to_string(),
            }),
            task_definitions: vec![
                EcsTaskDefinitionRecord {
                    family: "worker".to_string(),
                    revision: 1,
                    arn: "td-worker".to_string(),
                    status: "available".to_string(),
                },
                EcsTaskDefinitionRecord {
                    family: "web-app".to_string(),
                    revision: 1,
                    arn: "td-web".to_string(),
                    status: "available".to_string(),
                },
            ],
            services: vec![EcsServiceRecord {
                family: "web-app".to_string(),
                name: "web-app".to_string(),
                arn: "svc-web".to_string(),
                task_definition: "td-web".to_string(),
                desired_count: 1,
                running_count: 1,
                pending_count: 0,
                status: "available".to_string(),
            }],
            tasks: vec![
                EcsTaskRecord {
                    family: "worker".to_string(),
                    arn: "task-worker".to_string(),
                    task_definition: "td-worker".to_string(),
                    service_arn: None,
                    last_status: "RUNNING".to_string(),
                    desired_status: "RUNNING".to_string(),
                    status: "available".to_string(),
                    containers: vec![EcsContainerRecord {
                        name: "worker".to_string(),
                        image: "redis".to_string(),
                        arn: None,
                        runtime_id: None,
                        last_status: "RUNNING".to_string(),
                        health_status: None,
                        exit_code: None,
                        private_ip: None,
                        ports: vec![EcsPortRecord {
                            container_port: 18081,
                            host_port: Some(18081),
                            url: Some("http://127.0.0.1:18081".to_string()),
                        }],
                    }],
                },
                EcsTaskRecord {
                    family: "web-app".to_string(),
                    arn: "task-web".to_string(),
                    task_definition: "td-web".to_string(),
                    service_arn: Some("svc-web".to_string()),
                    last_status: "RUNNING".to_string(),
                    desired_status: "RUNNING".to_string(),
                    status: "available".to_string(),
                    containers: vec![EcsContainerRecord {
                        name: "web".to_string(),
                        image: "redis".to_string(),
                        arn: None,
                        runtime_id: None,
                        last_status: "RUNNING".to_string(),
                        health_status: None,
                        exit_code: None,
                        private_ip: None,
                        ports: vec![EcsPortRecord {
                            container_port: 18080,
                            host_port: Some(18080),
                            url: Some("http://127.0.0.1:18080".to_string()),
                        }],
                    }],
                },
            ],
        };
        record.sort_canonical();
        let pairs = ecs_environment_pairs(&record);
        assert_eq!(
            pairs,
            vec![
                ("ECS_CLUSTER".to_string(), "cluster".to_string()),
                ("ECS_CLUSTER_ARN".to_string(), "cluster-arn".to_string()),
                (
                    "ECS_TASK_DEFINITION_WEB_APP".to_string(),
                    "td-web".to_string()
                ),
                ("ECS_SERVICE_WEB_APP".to_string(), "web-app".to_string()),
                ("ECS_SERVICE_WEB_APP_ARN".to_string(), "svc-web".to_string()),
                ("ECS_TASK_WEB_APP_ARN".to_string(), "task-web".to_string()),
                (
                    "ECS_SERVICE_URL_WEB_APP".to_string(),
                    "http://127.0.0.1:18080".to_string()
                ),
                (
                    "ECS_TASK_DEFINITION_WORKER".to_string(),
                    "td-worker".to_string()
                ),
                ("ECS_TASK_WORKER_ARN".to_string(), "task-worker".to_string()),
                (
                    "ECS_TASK_URL_WORKER".to_string(),
                    "http://127.0.0.1:18081".to_string()
                ),
            ]
        );

        record.tasks.clear();
        let pairs = ecs_environment_pairs(&record);
        assert_eq!(
            pairs,
            vec![
                ("ECS_CLUSTER".to_string(), "cluster".to_string()),
                ("ECS_CLUSTER_ARN".to_string(), "cluster-arn".to_string()),
                (
                    "ECS_TASK_DEFINITION_WEB_APP".to_string(),
                    "td-web".to_string()
                ),
                ("ECS_SERVICE_WEB_APP".to_string(), "web-app".to_string()),
                ("ECS_SERVICE_WEB_APP_ARN".to_string(), "svc-web".to_string()),
                (
                    "ECS_TASK_DEFINITION_WORKER".to_string(),
                    "td-worker".to_string()
                ),
            ]
        );
        assert!(resource_environment_pairs(&ResourcesRecord::default()).is_empty());
    }

    #[test]
    fn service_mesh_environment_pairs_are_ordered_and_hide_lambda_env() {
        let record = OpensearchDomainRecord {
            domain_name: "ether-sbx-1-search".to_string(),
            engine_version: "OpenSearch_2.15".to_string(),
            instance_type: "t3.small.search".to_string(),
            instance_count: 1,
            endpoint_url: "http://127.0.0.1:14571".to_string(),
            dashboards_url: Some("http://127.0.0.1:15601".to_string()),
            endpoint: Some("opensearch:9200".to_string()),
            dashboard_endpoint: Some("dashboards:5601".to_string()),
            arn: Some("arn:aws:es:us-east-1:000000000000:domain/ether-sbx-1-search".to_string()),
            status: "available".to_string(),
            nested_container_name: None,
        };
        assert_eq!(
            opensearch_environment_pairs(&record),
            vec![
                (
                    "OPENSEARCH_ENDPOINT".to_string(),
                    "http://127.0.0.1:14571".to_string()
                ),
                (
                    "OPENSEARCH_DASHBOARDS_URL".to_string(),
                    "http://127.0.0.1:15601".to_string()
                ),
            ]
        );
        let mut without_dashboards = record.clone();
        without_dashboards.dashboards_url = None;
        assert_eq!(
            opensearch_environment_pairs(&without_dashboards),
            vec![(
                "OPENSEARCH_ENDPOINT".to_string(),
                "http://127.0.0.1:14571".to_string()
            )]
        );

        let api = ApiGatewayRecord {
            api_id: "0a1b2c3d".to_string(),
            name: "ether-sbx-1-api".to_string(),
            stage_name: "dev".to_string(),
            base_url: "http://localhost:4566/_aws/execute-api/0a1b2c3d/dev".to_string(),
            api_endpoint: Some("http://localhost:4566".to_string()),
            routes: Vec::new(),
            status: "available".to_string(),
        };
        assert_eq!(
            api_gateway_environment_pairs(&api),
            vec![
                (
                    "API_BASE_URL".to_string(),
                    "http://localhost:4566/_aws/execute-api/0a1b2c3d/dev".to_string()
                ),
                ("API_ID".to_string(), "0a1b2c3d".to_string()),
                ("API_STAGE".to_string(), "dev".to_string()),
            ]
        );

        let lambda = LambdaRecord {
            functions: vec![
                crate::domain::LambdaFunctionRecord {
                    name: "zeta".to_string(),
                    arn: "arn:aws:lambda:us-east-1:000000000000:function:zeta".to_string(),
                    package_type: "Zip".to_string(),
                    runtime: Some("python3.12".to_string()),
                    handler: Some("index.handler".to_string()),
                    memory_mb: 128,
                    timeout_seconds: 3,
                    role_arn: "arn:aws:iam::000000000000:role/ether-lambda".to_string(),
                    status: "available".to_string(),
                },
                crate::domain::LambdaFunctionRecord {
                    name: "echo".to_string(),
                    arn: "arn:aws:lambda:us-east-1:000000000000:function:echo".to_string(),
                    package_type: "Zip".to_string(),
                    runtime: Some("python3.12".to_string()),
                    handler: Some("index.handler".to_string()),
                    memory_mb: 128,
                    timeout_seconds: 3,
                    role_arn: "arn:aws:iam::000000000000:role/ether-lambda".to_string(),
                    status: "available".to_string(),
                },
            ],
        };
        assert_eq!(
            lambda_environment_pairs(&lambda),
            vec![
                ("LAMBDA_ECHO_NAME".to_string(), "echo".to_string()),
                (
                    "LAMBDA_ECHO_ARN".to_string(),
                    "arn:aws:lambda:us-east-1:000000000000:function:echo".to_string()
                ),
                ("LAMBDA_ZETA_NAME".to_string(), "zeta".to_string()),
                (
                    "LAMBDA_ZETA_ARN".to_string(),
                    "arn:aws:lambda:us-east-1:000000000000:function:zeta".to_string()
                ),
            ]
        );
    }
}
