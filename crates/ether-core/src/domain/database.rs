use super::manifest::{DEFAULT_MYSQL_DATABASE_PORT, DEFAULT_POSTGRES_DATABASE_PORT};
use super::{EtherError, SandboxId};

pub const RDS_INSTANCE_IDENTIFIER_FIELD: &str = "[services.postgres].instance_identifier";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DatabaseEngine {
    Postgres,
    Mysql,
    Mariadb,
    AuroraPostgresql,
}

impl DatabaseEngine {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Postgres => "postgres",
            Self::Mysql => "mysql",
            Self::Mariadb => "mariadb",
            Self::AuroraPostgresql => "aurora-postgresql",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, EtherError> {
        match raw {
            "postgres" => Ok(Self::Postgres),
            "mysql" => Ok(Self::Mysql),
            "mariadb" => Ok(Self::Mariadb),
            "aurora-postgresql" => Ok(Self::AuroraPostgresql),
            other => Err(EtherError::InvalidManifest(format!(
                "[services.postgres].engine must be one of postgres, mysql, mariadb, or aurora-postgresql (got {other:?})"
            ))),
        }
    }

    pub const fn default_port(self) -> u16 {
        match self {
            Self::Postgres | Self::AuroraPostgresql => DEFAULT_POSTGRES_DATABASE_PORT,
            Self::Mysql | Self::Mariadb => DEFAULT_MYSQL_DATABASE_PORT,
        }
    }

    pub const fn default_engine_version(self) -> &'static str {
        match self {
            Self::Postgres | Self::AuroraPostgresql => "16",
            Self::Mysql => "8.0",
            Self::Mariadb => "10.11",
        }
    }

    pub const fn url_scheme(self) -> &'static str {
        match self {
            Self::Postgres | Self::AuroraPostgresql => "postgres",
            Self::Mysql | Self::Mariadb => "mysql",
        }
    }

    pub const fn is_postgres_family(self) -> bool {
        matches!(self, Self::Postgres | Self::AuroraPostgresql)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RdsProvisionRequest {
    pub instance_identifier: String,
    pub engine: DatabaseEngine,
    pub engine_version: String,
    pub instance_class: String,
    pub allocated_storage: u16,
    pub database: String,
    pub user: String,
    pub password: String,
    pub database_port: u16,
    pub rds_base_port: u16,
    pub public_endpoint: bool,
    pub full_image: bool,
    pub timeout_ms: u64,
    pub seed_statements: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecuteSqlRequest {
    pub instance_identifier: String,
    pub resource_arn: Option<String>,
    pub engine: DatabaseEngine,
    pub database: String,
    pub sql: String,
    pub full_image: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RdsInstance {
    pub instance_identifier: String,
    pub engine: DatabaseEngine,
    pub engine_version: String,
    pub instance_class: String,
    pub allocated_storage: u16,
    pub status: String,
    pub endpoint_address: Option<String>,
    pub endpoint_port: Option<u16>,
    pub database: Option<String>,
    pub user: Option<String>,
    pub arn: Option<String>,
}

impl RdsInstance {
    pub fn resolve_host_port(
        &self,
        request: &RdsProvisionRequest,
    ) -> Result<(String, u16), EtherError> {
        let address = self
            .endpoint_address
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| {
                EtherError::Runtime(format!(
                    "RDS instance {} is missing an endpoint address",
                    self.instance_identifier
                ))
            })?;
        let port = self.endpoint_port.ok_or_else(|| {
            EtherError::Runtime(format!(
                "RDS instance {} is missing an endpoint port",
                self.instance_identifier
            ))
        })?;

        if request.public_endpoint {
            let host = if is_loopback_host_alias(address) {
                "127.0.0.1".to_string()
            } else {
                address.to_string()
            };
            Ok((host, port))
        } else {
            let host_port = if port == request.database_port {
                request.rds_base_port
            } else {
                port
            };
            Ok(("127.0.0.1".to_string(), host_port))
        }
    }
}

fn is_loopback_host_alias(address: &str) -> bool {
    matches!(
        address.to_ascii_lowercase().as_str(),
        "localhost"
            | "127.0.0.1"
            | "::1"
            | "0.0.0.0"
            | "host.docker.internal"
            | "host.containers.internal"
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RdsInstanceRecord {
    pub service: String,
    pub engine: DatabaseEngine,
    pub engine_version: String,
    pub instance_class: String,
    pub allocated_storage: u16,
    pub instance_identifier: String,
    pub host: String,
    pub port: u16,
    pub database: String,
    pub user: String,
    pub status: String,
    pub nested_container_name: Option<String>,
    pub extensions: Vec<String>,
    pub init_sql_applied: bool,
}

impl RdsInstanceRecord {
    #[allow(clippy::too_many_arguments)]
    pub fn from_instance(
        service: impl Into<String>,
        request: &RdsProvisionRequest,
        instance: &RdsInstance,
        host: impl Into<String>,
        port: u16,
        nested_container_name: Option<String>,
        extensions: Vec<String>,
    ) -> Self {
        Self {
            service: service.into(),
            engine: instance.engine,
            engine_version: if instance.engine_version.is_empty() {
                request.engine_version.clone()
            } else {
                instance.engine_version.clone()
            },
            instance_class: if instance.instance_class.is_empty() {
                request.instance_class.clone()
            } else {
                instance.instance_class.clone()
            },
            allocated_storage: if instance.allocated_storage == 0 {
                request.allocated_storage
            } else {
                instance.allocated_storage
            },
            instance_identifier: instance.instance_identifier.clone(),
            host: host.into(),
            port,
            database: instance
                .database
                .clone()
                .unwrap_or_else(|| request.database.clone()),
            user: instance
                .user
                .clone()
                .unwrap_or_else(|| request.user.clone()),
            status: instance.status.clone(),
            nested_container_name,
            extensions,
            init_sql_applied: false,
        }
    }

    pub fn default_identifier(
        sandbox_id: &SandboxId,
        override_id: Option<&str>,
    ) -> Result<String, EtherError> {
        rds_instance_identifier(sandbox_id, override_id)
    }

    pub fn is_available(&self) -> bool {
        self.status == "available"
    }

    pub fn mark_deleted(&mut self) {
        self.status = "deleted".to_string();
    }

    pub fn event_detail_json(&self) -> String {
        let mut out = String::new();
        out.push_str("{\"engine\":");
        push_json_string(&mut out, self.engine.as_str());
        out.push_str(",\"instance_identifier\":");
        push_json_string(&mut out, &self.instance_identifier);
        out.push_str(",\"port\":");
        out.push_str(&self.port.to_string());
        out.push_str(",\"status\":");
        push_json_string(&mut out, &self.status);
        out.push_str(",\"available\":");
        out.push_str(if self.is_available() { "true" } else { "false" });
        out.push('}');
        out
    }
}

fn push_json_string(out: &mut String, value: &str) {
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

pub fn rds_instance_identifier(
    sandbox_id: &SandboxId,
    override_id: Option<&str>,
) -> Result<String, EtherError> {
    if let Some(override_id) = override_id {
        return validate_instance_identifier(override_id);
    }
    Ok(generate_service_instance_identifier(sandbox_id, "postgres"))
}

pub(crate) fn generate_service_instance_identifier(sandbox_id: &SandboxId, suffix: &str) -> String {
    let normalized = sandbox_id.as_str().to_ascii_lowercase().replace('_', "-");
    let full = format!("ether-{normalized}-{suffix}");
    if full.len() <= 63 {
        return full;
    }

    let hash = fnv1a_32(sandbox_id.as_str().as_bytes());
    let mut truncated = full[..54].to_string();
    while truncated.ends_with('-') {
        truncated.pop();
    }
    format!("{truncated}-{hash:08x}")
}

pub(crate) fn validate_instance_identifier(raw: &str) -> Result<String, EtherError> {
    validate_instance_identifier_for(RDS_INSTANCE_IDENTIFIER_FIELD, raw)
}

pub(crate) fn validate_instance_identifier_for(
    field: &str,
    raw: &str,
) -> Result<String, EtherError> {
    let mut bytes = raw.bytes();
    let valid = match bytes.next() {
        Some(first) if first.is_ascii_lowercase() => {
            raw.len() <= 63
                && bytes
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        }
        _ => false,
    };
    if !valid {
        return Err(EtherError::InvalidManifest(format!(
            "{field} must match ^[a-z][a-z0-9-]{{0,62}}$ (got {raw:?})"
        )));
    }
    Ok(raw.to_string())
}

fn fnv1a_32(bytes: &[u8]) -> u32 {
    let mut hash: u32 = 0x811c_9dc5;
    for byte in bytes {
        hash ^= u32::from(*byte);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rds_instance_identifier_is_deterministic_and_valid() {
        let id = SandboxId::new("smoke_17").expect("sandbox id");
        assert_eq!(
            rds_instance_identifier(&id, None).expect("identifier"),
            "ether-smoke-17-postgres"
        );
        assert_eq!(
            rds_instance_identifier(&id, None).expect("identifier"),
            rds_instance_identifier(&id, None).expect("identifier")
        );

        let long_id = SandboxId::new("a".repeat(80)).expect("long sandbox id");
        let identifier = rds_instance_identifier(&long_id, None).expect("long identifier");
        assert!(identifier.len() <= 63, "identifier too long: {identifier}");
        assert!(identifier.starts_with("ether-"), "{identifier}");
        assert!(
            identifier
                .bytes()
                .next()
                .is_some_and(|b| b.is_ascii_lowercase()),
            "{identifier}"
        );
        assert!(
            identifier
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'),
            "{identifier}"
        );
        let suffix = identifier.rsplit('-').next().expect("hash suffix");
        assert_eq!(suffix.len(), 8, "{identifier}");
        assert!(
            suffix.bytes().all(|b| b.is_ascii_hexdigit()),
            "{identifier}"
        );
        assert_eq!(
            rds_instance_identifier(&long_id, None).expect("repeat"),
            identifier
        );

        assert_eq!(
            rds_instance_identifier(&id, Some("custom-db")).expect("override"),
            "custom-db"
        );
        for invalid in ["UPPER", "-bad", "", &"a".repeat(64)] {
            let error = rds_instance_identifier(&id, Some(invalid))
                .expect_err("invalid override must fail");
            assert!(matches!(error, EtherError::InvalidManifest(_)), "{error:?}");
            let message = error.to_string();
            assert!(
                message.contains("[services.postgres].instance_identifier"),
                "{message}"
            );
        }
    }

    fn request(public_endpoint: bool, database_port: u16) -> RdsProvisionRequest {
        RdsProvisionRequest {
            instance_identifier: "ether-sbx-1-postgres".to_string(),
            engine: DatabaseEngine::Postgres,
            engine_version: "16".to_string(),
            instance_class: "db.t3.micro".to_string(),
            allocated_storage: 20,
            database: "ether".to_string(),
            user: "ether".to_string(),
            password: "ether-local".to_string(),
            database_port,
            rds_base_port: 15432,
            public_endpoint,
            full_image: false,
            timeout_ms: 1000,
            seed_statements: Vec::new(),
        }
    }

    fn instance(address: Option<&str>, port: Option<u16>) -> RdsInstance {
        RdsInstance {
            instance_identifier: "ether-sbx-1-postgres".to_string(),
            engine: DatabaseEngine::Postgres,
            engine_version: "16".to_string(),
            instance_class: "db.t3.micro".to_string(),
            allocated_storage: 20,
            status: "available".to_string(),
            endpoint_address: address.map(str::to_string),
            endpoint_port: port,
            database: Some("ether".to_string()),
            user: Some("ether".to_string()),
            arn: None,
        }
    }

    #[test]
    fn rds_endpoint_resolution_covers_public_endpoint_and_rootless() {
        assert_eq!(
            instance(Some("rds-container"), Some(5432))
                .resolve_host_port(&request(false, 5432))
                .expect("resolve"),
            ("127.0.0.1".to_string(), 15432)
        );
        assert_eq!(
            instance(Some("host.containers.internal"), Some(5432))
                .resolve_host_port(&request(false, 5432))
                .expect("resolve"),
            ("127.0.0.1".to_string(), 15432)
        );
        assert_eq!(
            instance(Some("localhost"), Some(15432))
                .resolve_host_port(&request(false, 5432))
                .expect("resolve"),
            ("127.0.0.1".to_string(), 15432)
        );
        assert_eq!(
            instance(Some("192.0.2.10"), Some(25432))
                .resolve_host_port(&request(true, 5432))
                .expect("resolve"),
            ("192.0.2.10".to_string(), 25432)
        );
        assert_eq!(
            instance(Some("localhost"), Some(25432))
                .resolve_host_port(&request(true, 5432))
                .expect("resolve"),
            ("127.0.0.1".to_string(), 25432)
        );
        assert_eq!(
            instance(Some("mysql-internal"), Some(3306))
                .resolve_host_port(&request(false, 3306))
                .expect("resolve"),
            ("127.0.0.1".to_string(), 15432)
        );
        let missing_address = instance(None, Some(5432))
            .resolve_host_port(&request(false, 5432))
            .expect_err("missing address");
        assert!(matches!(missing_address, EtherError::Runtime(_)));
        let missing_port = instance(Some("rds-container"), None)
            .resolve_host_port(&request(false, 5432))
            .expect_err("missing port");
        assert!(matches!(missing_port, EtherError::Runtime(_)));
    }
}
