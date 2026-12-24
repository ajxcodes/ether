use super::{EtherError, SandboxId};

pub const DEFAULT_SANDBOX_NAME: &str = "ether";
pub const DEFAULT_STARTUP_TIMEOUT_MS: u64 = 15_000;
pub const DEFAULT_MINISTACK_IMAGE: &str = "ministackorg/ministack:latest";
pub const DEFAULT_MINISTACK_PORT: u16 = 4566;
pub const DEFAULT_MINISTACK_SERVICES: [&str; 5] =
    ["s3", "dynamodb", "sqs", "eventbridge", "lambda"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    name: String,
    image: String,
    worktree: Option<String>,
}

impl Manifest {
    pub fn new(
        name: impl Into<String>,
        image: impl Into<String>,
        worktree: Option<String>,
    ) -> Result<Self, EtherError> {
        let name = name.into().trim().to_string();
        if name.is_empty() {
            return Err(EtherError::InvalidManifest(
                "manifest name must not be empty".to_string(),
            ));
        }

        let image = image.into().trim().to_string();
        if image.is_empty() {
            return Err(EtherError::InvalidManifest(
                "manifest image must not be empty".to_string(),
            ));
        }

        let worktree = match worktree {
            Some(value) => {
                let value = value.trim().to_string();
                if value.is_empty() {
                    return Err(EtherError::InvalidManifest(
                        "manifest worktree must not be empty when provided".to_string(),
                    ));
                }
                Some(value)
            }
            None => None,
        };

        Ok(Self {
            name,
            image,
            worktree,
        })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn image(&self) -> &str {
        &self.image
    }

    pub fn worktree(&self) -> Option<&str> {
        self.worktree.as_deref()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EtherManifest {
    sandbox: SandboxConfig,
    cloud: CloudConfig,
    services: ServicesConfig,
    sink: Option<SinkConfig>,
}

impl EtherManifest {
    pub fn new(
        sandbox: SandboxConfig,
        cloud: CloudConfig,
        services: ServicesConfig,
        sink: Option<SinkConfig>,
    ) -> Self {
        Self {
            sandbox,
            cloud,
            services,
            sink,
        }
    }

    pub fn zero_file_default() -> Self {
        let sandbox = SandboxConfig {
            name: DEFAULT_SANDBOX_NAME.to_string(),
            airgap: false,
            startup_timeout_ms: DEFAULT_STARTUP_TIMEOUT_MS,
        };
        let ministack = MiniStackConfig {
            enabled: true,
            image: DEFAULT_MINISTACK_IMAGE.to_string(),
            port: DEFAULT_MINISTACK_PORT,
            services: DEFAULT_MINISTACK_SERVICES
                .iter()
                .map(|service| (*service).to_string())
                .collect(),
            init_buckets: Vec::new(),
            init_tables: Vec::new(),
        };
        Self {
            sandbox,
            cloud: CloudConfig { ministack },
            services: ServicesConfig {
                postgres: None,
                redis: None,
            },
            sink: None,
        }
    }

    pub fn sandbox(&self) -> &SandboxConfig {
        &self.sandbox
    }

    pub fn cloud(&self) -> &CloudConfig {
        &self.cloud
    }

    pub fn ministack(&self) -> &MiniStackConfig {
        self.cloud.ministack()
    }

    pub fn services(&self) -> &ServicesConfig {
        &self.services
    }

    pub fn sink(&self) -> Option<&SinkConfig> {
        self.sink.as_ref()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxConfig {
    name: String,
    airgap: bool,
    startup_timeout_ms: u64,
}

impl SandboxConfig {
    pub fn new(
        name: impl Into<String>,
        airgap: bool,
        startup_timeout_ms: u64,
    ) -> Result<Self, EtherError> {
        let raw_name = name.into();
        let name = raw_name.trim().to_string();
        if name.is_empty() {
            return Err(EtherError::InvalidManifest(
                "[sandbox].name must not be empty".to_string(),
            ));
        }
        if let Err(error) = SandboxId::new(name.clone()) {
            return Err(EtherError::InvalidManifest(format!(
                "[sandbox].name is not a valid sandbox id: {error}"
            )));
        }
        if startup_timeout_ms == 0 {
            return Err(EtherError::InvalidManifest(
                "[sandbox].startup_timeout_ms must be greater than 0".to_string(),
            ));
        }
        Ok(Self {
            name,
            airgap,
            startup_timeout_ms,
        })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn airgap(&self) -> bool {
        self.airgap
    }

    pub fn startup_timeout_ms(&self) -> u64 {
        self.startup_timeout_ms
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloudConfig {
    ministack: MiniStackConfig,
}

impl CloudConfig {
    pub fn new(ministack: MiniStackConfig) -> Self {
        Self { ministack }
    }

    pub fn ministack(&self) -> &MiniStackConfig {
        &self.ministack
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MiniStackConfig {
    enabled: bool,
    image: String,
    port: u16,
    services: Vec<String>,
    init_buckets: Vec<String>,
    init_tables: Vec<String>,
}

impl MiniStackConfig {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        enabled: bool,
        image: impl Into<String>,
        port: i64,
        services: Vec<String>,
        init_buckets: Vec<String>,
        init_tables: Vec<String>,
    ) -> Result<Self, EtherError> {
        let image = image.into().trim().to_string();
        if image.is_empty() {
            return Err(EtherError::InvalidManifest(
                "[cloud.ministack].image must not be empty".to_string(),
            ));
        }
        let port = validate_port("[cloud.ministack].port", port)?;
        let services = validate_services(services)?;
        let init_buckets = validate_string_list("[cloud.ministack].init_buckets", init_buckets)?;
        let init_tables = validate_string_list("[cloud.ministack].init_tables", init_tables)?;
        Ok(Self {
            enabled,
            image,
            port,
            services,
            init_buckets,
            init_tables,
        })
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    pub fn image(&self) -> &str {
        &self.image
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn services(&self) -> &[String] {
        &self.services
    }

    pub fn init_buckets(&self) -> &[String] {
        &self.init_buckets
    }

    pub fn init_tables(&self) -> &[String] {
        &self.init_tables
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServicesConfig {
    postgres: Option<PostgresConfig>,
    redis: Option<RedisConfig>,
}

impl ServicesConfig {
    pub fn new(postgres: Option<PostgresConfig>, redis: Option<RedisConfig>) -> Self {
        Self { postgres, redis }
    }

    pub fn postgres(&self) -> Option<&PostgresConfig> {
        self.postgres.as_ref()
    }

    pub fn redis(&self) -> Option<&RedisConfig> {
        self.redis.as_ref()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PostgresConfig {
    enabled: bool,
    image: Option<String>,
    port: Option<u16>,
    database: Option<String>,
    user: Option<String>,
}

impl PostgresConfig {
    pub fn new(
        enabled: bool,
        image: Option<String>,
        port: Option<i64>,
        database: Option<String>,
        user: Option<String>,
    ) -> Result<Self, EtherError> {
        Ok(Self {
            enabled,
            image: validate_optional_string("[services.postgres].image", image)?,
            port: validate_optional_port("[services.postgres].port", port)?,
            database: validate_optional_string("[services.postgres].database", database)?,
            user: validate_optional_string("[services.postgres].user", user)?,
        })
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    pub fn image(&self) -> Option<&str> {
        self.image.as_deref()
    }

    pub fn port(&self) -> Option<u16> {
        self.port
    }

    pub fn database(&self) -> Option<&str> {
        self.database.as_deref()
    }

    pub fn user(&self) -> Option<&str> {
        self.user.as_deref()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RedisConfig {
    enabled: bool,
    image: Option<String>,
    port: Option<u16>,
}

impl RedisConfig {
    pub fn new(
        enabled: bool,
        image: Option<String>,
        port: Option<i64>,
    ) -> Result<Self, EtherError> {
        Ok(Self {
            enabled,
            image: validate_optional_string("[services.redis].image", image)?,
            port: validate_optional_port("[services.redis].port", port)?,
        })
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    pub fn image(&self) -> Option<&str> {
        self.image.as_deref()
    }

    pub fn port(&self) -> Option<u16> {
        self.port
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SinkConfig {
    enabled: bool,
    webhook_url: Option<String>,
    smtp_host: Option<String>,
    smtp_port: Option<u16>,
    smtp_from: Option<String>,
    smtp_to: Vec<String>,
}

impl SinkConfig {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        enabled: bool,
        webhook_url: Option<String>,
        smtp_host: Option<String>,
        smtp_port: Option<i64>,
        smtp_from: Option<String>,
        smtp_to: Vec<String>,
    ) -> Result<Self, EtherError> {
        Ok(Self {
            enabled,
            webhook_url: validate_optional_string("[sink].webhook_url", webhook_url)?,
            smtp_host: validate_optional_string("[sink].smtp_host", smtp_host)?,
            smtp_port: validate_optional_port("[sink].smtp_port", smtp_port)?,
            smtp_from: validate_optional_string("[sink].smtp_from", smtp_from)?,
            smtp_to: validate_string_list("[sink].smtp_to", smtp_to)?,
        })
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    pub fn webhook_url(&self) -> Option<&str> {
        self.webhook_url.as_deref()
    }

    pub fn smtp_host(&self) -> Option<&str> {
        self.smtp_host.as_deref()
    }

    pub fn smtp_port(&self) -> Option<u16> {
        self.smtp_port
    }

    pub fn smtp_from(&self) -> Option<&str> {
        self.smtp_from.as_deref()
    }

    pub fn smtp_to(&self) -> &[String] {
        &self.smtp_to
    }
}

fn validate_port(field: &str, port: i64) -> Result<u16, EtherError> {
    if !(1..=65535).contains(&port) {
        return Err(EtherError::InvalidManifest(format!(
            "{field} must be in range 1..=65535 (got {port})"
        )));
    }
    Ok(port as u16)
}

fn validate_optional_port(field: &str, port: Option<i64>) -> Result<Option<u16>, EtherError> {
    match port {
        Some(value) => Ok(Some(validate_port(field, value)?)),
        None => Ok(None),
    }
}

fn validate_optional_string(
    field: &str,
    value: Option<String>,
) -> Result<Option<String>, EtherError> {
    match value {
        Some(raw) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return Err(EtherError::InvalidManifest(format!(
                    "{field} must not be empty when provided"
                )));
            }
            Ok(Some(trimmed.to_string()))
        }
        None => Ok(None),
    }
}

fn validate_services(services: Vec<String>) -> Result<Vec<String>, EtherError> {
    let mut validated = Vec::with_capacity(services.len());
    for raw in services {
        if raw != raw.trim() {
            return Err(EtherError::InvalidManifest(format!(
                "[cloud.ministack].services entry {raw:?} must be trimmed"
            )));
        }
        if raw.is_empty() || raw.len() > 32 {
            return Err(EtherError::InvalidManifest(format!(
                "[cloud.ministack].services entry {raw:?} must be 1..=32 characters"
            )));
        }
        let mut chars = raw.chars();
        let first = chars.next().expect("non-empty service name");
        if !first.is_ascii_lowercase() {
            return Err(EtherError::InvalidManifest(format!(
                "[cloud.ministack].services entry {raw:?} must start with an ASCII lowercase letter"
            )));
        }
        if !raw
            .chars()
            .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-' || ch == '_')
        {
            return Err(EtherError::InvalidManifest(format!(
                "[cloud.ministack].services entry {raw:?} may only contain ASCII lowercase letters, digits, '-' or '_'"
            )));
        }
        if validated.contains(&raw) {
            return Err(EtherError::InvalidManifest(format!(
                "[cloud.ministack].services contains duplicate entry {raw:?}"
            )));
        }
        validated.push(raw);
    }
    Ok(validated)
}

fn validate_string_list(field: &str, values: Vec<String>) -> Result<Vec<String>, EtherError> {
    let mut validated = Vec::with_capacity(values.len());
    for raw in values {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(EtherError::InvalidManifest(format!(
                "{field} entries must not be empty"
            )));
        }
        if validated.iter().any(|existing| existing == trimmed) {
            return Err(EtherError::InvalidManifest(format!(
                "{field} contains duplicate entry {trimmed:?}"
            )));
        }
        validated.push(trimmed.to_string());
    }
    Ok(validated)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_rejects_empty_name_or_image() {
        assert!(Manifest::new("   ", "image:1", None).is_err());
        assert!(Manifest::new("demo", " ", None).is_err());
        assert!(Manifest::new("demo", "image:1", Some("  ".to_string())).is_err());

        let manifest =
            Manifest::new(" demo ", " image:1 ", Some(" wt ".to_string())).expect("valid manifest");
        assert_eq!(manifest.name(), "demo");
        assert_eq!(manifest.image(), "image:1");
        assert_eq!(manifest.worktree(), Some("wt"));
    }

    #[test]
    fn zero_file_default_blueprint_matches_phase_one_defaults() {
        let manifest = EtherManifest::zero_file_default();

        assert_eq!(manifest.sandbox().name(), "ether");
        assert!(!manifest.sandbox().airgap());
        assert_eq!(manifest.sandbox().startup_timeout_ms(), 15000);

        let ministack = manifest.ministack();
        assert!(ministack.enabled());
        assert_eq!(ministack.image(), "ministackorg/ministack:latest");
        assert_eq!(ministack.port(), 4566);
        assert_eq!(
            ministack.services(),
            &[
                "s3".to_string(),
                "dynamodb".to_string(),
                "sqs".to_string(),
                "eventbridge".to_string(),
                "lambda".to_string()
            ]
        );
        assert!(ministack.init_buckets().is_empty());
        assert!(ministack.init_tables().is_empty());

        assert!(manifest.services().postgres().is_none());
        assert!(manifest.services().redis().is_none());
        assert!(manifest.sink().is_none());
    }

    #[test]
    fn ether_manifest_validation_rejects_malformed_services_and_ports() {
        for invalid_service in ["S3!", "", "s3 "] {
            let error = MiniStackConfig::new(
                true,
                DEFAULT_MINISTACK_IMAGE,
                DEFAULT_MINISTACK_PORT as i64,
                vec![invalid_service.to_string()],
                Vec::new(),
                Vec::new(),
            )
            .expect_err("invalid service name must fail");
            assert!(matches!(error, EtherError::InvalidManifest(_)));
            let message = error.to_string();
            assert!(message.contains("services"), "message: {message}");
            assert!(
                message.contains(invalid_service),
                "message must name offending value: {message}"
            );
        }

        let duplicate = MiniStackConfig::new(
            true,
            DEFAULT_MINISTACK_IMAGE,
            DEFAULT_MINISTACK_PORT as i64,
            vec!["s3".to_string(), "s3".to_string()],
            Vec::new(),
            Vec::new(),
        )
        .expect_err("duplicate service must fail");
        assert!(matches!(duplicate, EtherError::InvalidManifest(_)));

        for invalid_port in [0, 65536] {
            let error = MiniStackConfig::new(
                true,
                DEFAULT_MINISTACK_IMAGE,
                invalid_port,
                vec!["s3".to_string()],
                Vec::new(),
                Vec::new(),
            )
            .expect_err("invalid port must fail");
            assert!(matches!(error, EtherError::InvalidManifest(_)));
            let message = error.to_string();
            assert!(message.contains("[cloud.ministack].port"), "{message}");
            assert!(message.contains("1..=65535"), "{message}");
        }

        let timeout_error =
            SandboxConfig::new("demo", false, 0).expect_err("zero timeout must fail");
        assert!(matches!(timeout_error, EtherError::InvalidManifest(_)));

        let sandbox = SandboxConfig::new(" demo ", true, 1000).expect("valid sandbox");
        assert_eq!(sandbox.name(), "demo");
        assert!(sandbox.airgap());
        assert_eq!(sandbox.startup_timeout_ms(), 1000);

        let ministack = MiniStackConfig::new(
            false,
            " custom/image:1 ",
            4566,
            vec!["s3".to_string(), "dynamo_db-2".to_string()],
            vec!["bucket".to_string()],
            vec!["table".to_string()],
        )
        .expect("valid ministack");
        assert!(!ministack.enabled());
        assert_eq!(ministack.image(), "custom/image:1");
        assert_eq!(ministack.port(), 4566);
        assert_eq!(ministack.services().len(), 2);
    }
}
