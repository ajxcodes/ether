use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use serde::Deserialize;

use crate::domain::{
    CloudConfig, EtherError, EtherManifest, Manifest, MemcachedConfig, MiniStackConfig,
    NestedContainerConfig, PostgresConfig, RedisConfig, SandboxConfig, ServicesConfig, SinkConfig,
    DEFAULT_DATABASE_ENGINE, DEFAULT_ELASTICACHE_BASE_PORT, DEFAULT_LAMBDA_EXECUTOR,
    DEFAULT_MINISTACK_IMAGE, DEFAULT_MINISTACK_PORT, DEFAULT_MINISTACK_SERVICES,
    DEFAULT_OPENSEARCH_BASE_PORT, DEFAULT_RDS_BASE_PORT, DEFAULT_REDIS_ENGINE,
    DEFAULT_STARTUP_TIMEOUT_MS,
};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ManifestDto {
    name: String,
    image: String,
    #[serde(default)]
    worktree: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct EtherManifestDto {
    sandbox: SandboxDto,
    #[serde(default)]
    cloud: CloudDto,
    #[serde(default)]
    services: ServicesDto,
    #[serde(default)]
    sink: Option<SinkDto>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SandboxDto {
    name: String,
    #[serde(default)]
    airgap: bool,
    #[serde(default = "default_startup_timeout_ms")]
    startup_timeout_ms: u64,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct CloudDto {
    #[serde(default)]
    ministack: MiniStackDto,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct MiniStackDto {
    #[serde(default = "default_true")]
    enabled: bool,
    #[serde(default)]
    image: Option<String>,
    #[serde(default = "default_ministack_port")]
    port: i64,
    #[serde(default = "default_ministack_services")]
    services: Vec<String>,
    #[serde(default)]
    init_buckets: Vec<String>,
    #[serde(default)]
    init_tables: Vec<String>,
    #[serde(default)]
    full_image: bool,
    #[serde(default = "default_true")]
    nested_containers: bool,
    #[serde(default = "default_rds_base_port")]
    rds_base_port: i64,
    #[serde(default = "default_elasticache_base_port")]
    elasticache_base_port: i64,
    #[serde(default = "default_opensearch_base_port")]
    opensearch_base_port: i64,
    #[serde(default)]
    opensearch_dataplane: bool,
    #[serde(default)]
    opensearch_dashboards: bool,
    #[serde(default = "default_lambda_executor")]
    lambda_executor: String,
    #[serde(default)]
    lambda_strict: bool,
    #[serde(default)]
    elasticache_cluster_mode_real: bool,
    #[serde(default)]
    ministack_rds_public_endpoint: bool,
}

impl Default for MiniStackDto {
    fn default() -> Self {
        Self {
            enabled: true,
            image: None,
            port: default_ministack_port(),
            services: default_ministack_services(),
            init_buckets: Vec::new(),
            init_tables: Vec::new(),
            full_image: false,
            nested_containers: true,
            rds_base_port: default_rds_base_port(),
            elasticache_base_port: default_elasticache_base_port(),
            opensearch_base_port: default_opensearch_base_port(),
            opensearch_dataplane: false,
            opensearch_dashboards: false,
            lambda_executor: default_lambda_executor(),
            lambda_strict: false,
            elasticache_cluster_mode_real: false,
            ministack_rds_public_endpoint: false,
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct ServicesDto {
    #[serde(default)]
    postgres: Option<PostgresDto>,
    #[serde(default)]
    redis: Option<RedisDto>,
    #[serde(default)]
    memcached: Option<MemcachedDto>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PostgresDto {
    #[serde(default = "default_true")]
    enabled: bool,
    #[serde(default)]
    image: Option<String>,
    #[serde(default)]
    port: Option<i64>,
    #[serde(default)]
    database: Option<String>,
    #[serde(default)]
    user: Option<String>,
    #[serde(default = "default_database_engine")]
    engine: String,
    #[serde(default)]
    engine_version: Option<String>,
    #[serde(default)]
    instance_class: Option<String>,
    #[serde(default)]
    allocated_storage: Option<i64>,
    #[serde(default)]
    password: Option<String>,
    #[serde(default)]
    instance_identifier: Option<String>,
    #[serde(default)]
    init_sql: Option<String>,
    #[serde(default)]
    extensions: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RedisDto {
    #[serde(default = "default_true")]
    enabled: bool,
    #[serde(default)]
    image: Option<String>,
    #[serde(default)]
    port: Option<i64>,
    #[serde(default = "default_redis_engine")]
    engine: String,
    #[serde(default)]
    engine_version: Option<String>,
    #[serde(default)]
    node_type: Option<String>,
    #[serde(default)]
    instance_identifier: Option<String>,
    #[serde(default)]
    auth_token: Option<String>,
    #[serde(default)]
    transit_encryption_enabled: bool,
    #[serde(default)]
    cluster_mode: bool,
    #[serde(default)]
    num_node_groups: Option<i64>,
    #[serde(default)]
    replicas_per_node_group: Option<i64>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct MemcachedDto {
    #[serde(default = "default_true")]
    enabled: bool,
    #[serde(default)]
    port: Option<i64>,
    #[serde(default)]
    engine_version: Option<String>,
    #[serde(default)]
    node_type: Option<String>,
    #[serde(default)]
    num_cache_nodes: Option<i64>,
    #[serde(default)]
    instance_identifier: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SinkDto {
    #[serde(default = "default_true")]
    enabled: bool,
    #[serde(default)]
    webhook_url: Option<String>,
    #[serde(default)]
    smtp_host: Option<String>,
    #[serde(default)]
    smtp_port: Option<i64>,
    #[serde(default)]
    smtp_from: Option<String>,
    #[serde(default)]
    smtp_to: Vec<String>,
}

fn default_true() -> bool {
    true
}

fn default_startup_timeout_ms() -> u64 {
    DEFAULT_STARTUP_TIMEOUT_MS
}

fn default_ministack_port() -> i64 {
    i64::from(DEFAULT_MINISTACK_PORT)
}

fn default_ministack_services() -> Vec<String> {
    DEFAULT_MINISTACK_SERVICES
        .iter()
        .map(|service| (*service).to_string())
        .collect()
}

fn default_rds_base_port() -> i64 {
    i64::from(DEFAULT_RDS_BASE_PORT)
}

fn default_elasticache_base_port() -> i64 {
    i64::from(DEFAULT_ELASTICACHE_BASE_PORT)
}

fn default_opensearch_base_port() -> i64 {
    i64::from(DEFAULT_OPENSEARCH_BASE_PORT)
}

fn default_lambda_executor() -> String {
    DEFAULT_LAMBDA_EXECUTOR.to_string()
}

fn default_database_engine() -> String {
    DEFAULT_DATABASE_ENGINE.to_string()
}

fn default_redis_engine() -> String {
    DEFAULT_REDIS_ENGINE.to_string()
}

impl EtherManifestDto {
    fn try_into_domain(self) -> Result<EtherManifest, EtherError> {
        let sandbox = SandboxConfig::new(
            self.sandbox.name,
            self.sandbox.airgap,
            self.sandbox.startup_timeout_ms,
        )?;

        let ministack_dto = self.cloud.ministack;
        let nested = NestedContainerConfig::new(
            ministack_dto.nested_containers,
            ministack_dto.rds_base_port,
            ministack_dto.elasticache_base_port,
            ministack_dto.opensearch_base_port,
            ministack_dto.opensearch_dataplane,
            ministack_dto.opensearch_dashboards,
            ministack_dto.lambda_executor,
            ministack_dto.lambda_strict,
            ministack_dto.elasticache_cluster_mode_real,
            ministack_dto.ministack_rds_public_endpoint,
        )?;
        let image = ministack_dto
            .image
            .unwrap_or_else(|| DEFAULT_MINISTACK_IMAGE.to_string());
        let ministack = MiniStackConfig::new(
            ministack_dto.enabled,
            image,
            ministack_dto.port,
            ministack_dto.services,
            ministack_dto.init_buckets,
            ministack_dto.init_tables,
        )?
        .with_full_image(ministack_dto.full_image)
        .with_nested(nested);
        let cloud = CloudConfig::new(ministack);

        let postgres = match self.services.postgres {
            Some(dto) => Some(PostgresConfig::from_parts(
                dto.enabled,
                dto.image,
                dto.port,
                dto.database,
                dto.user,
                dto.engine,
                dto.engine_version,
                dto.instance_class,
                dto.allocated_storage,
                dto.password,
                dto.instance_identifier,
                dto.init_sql,
                dto.extensions,
            )?),
            None => None,
        };
        let redis = match self.services.redis {
            Some(dto) => Some(RedisConfig::from_parts(
                dto.enabled,
                dto.image,
                dto.port,
                dto.engine,
                dto.engine_version,
                dto.node_type,
                dto.instance_identifier,
                dto.auth_token,
                dto.transit_encryption_enabled,
                dto.cluster_mode,
                dto.num_node_groups,
                dto.replicas_per_node_group,
            )?),
            None => None,
        };
        let memcached = match self.services.memcached {
            Some(dto) => Some(MemcachedConfig::from_parts(
                dto.enabled,
                dto.port,
                dto.engine_version,
                dto.node_type,
                dto.num_cache_nodes,
                dto.instance_identifier,
            )?),
            None => None,
        };
        let services = ServicesConfig::new(postgres, redis).with_memcached(memcached);

        let sink = match self.sink {
            Some(dto) => Some(SinkConfig::new(
                dto.enabled,
                dto.webhook_url,
                dto.smtp_host,
                dto.smtp_port,
                dto.smtp_from,
                dto.smtp_to,
            )?),
            None => None,
        };

        Ok(EtherManifest::new(sandbox, cloud, services, sink))
    }
}

fn parse_ether_manifest(content: &str) -> Result<EtherManifest, EtherError> {
    let dto: EtherManifestDto =
        toml::from_str(content).map_err(|error| EtherError::ManifestParse(error.to_string()))?;
    dto.try_into_domain()
}

pub struct FileManifestLoader;

impl FileManifestLoader {
    pub fn load(path: impl AsRef<Path>) -> Result<Manifest, EtherError> {
        let path = path.as_ref();
        let content = fs::read_to_string(path)
            .map_err(|error| EtherError::ManifestRead(format!("{}: {error}", path.display())))?;

        let dto: ManifestDto = toml::from_str(&content)
            .map_err(|error| EtherError::ManifestParse(error.to_string()))?;

        Manifest::new(dto.name, dto.image, dto.worktree)
    }

    pub fn load_ether_manifest(path: impl AsRef<Path>) -> Result<EtherManifest, EtherError> {
        let path = path.as_ref();
        let content = fs::read_to_string(path)
            .map_err(|error| EtherError::ManifestRead(format!("{}: {error}", path.display())))?;
        parse_ether_manifest(&content)
    }

    pub fn load_from_workspace(root: impl AsRef<Path>) -> Result<EtherManifest, EtherError> {
        let path = root.as_ref().join(".ether.toml");
        match fs::read_to_string(&path) {
            Ok(content) => parse_ether_manifest(&content),
            Err(error) if error.kind() == ErrorKind::NotFound => {
                Ok(EtherManifest::zero_file_default())
            }
            Err(error) => Err(EtherError::ManifestRead(format!(
                "{}: {error}",
                path.display()
            ))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::EtherError;
    use std::io::Write;

    fn write_manifest(contents: &str) -> tempfile::NamedTempFile {
        let mut file = tempfile::NamedTempFile::new().expect("temp manifest");
        file.write_all(contents.as_bytes()).expect("write manifest");
        file
    }

    #[test]
    fn loads_valid_ether_toml_manifest() {
        let file = write_manifest(
            "name = \"demo\"\nimage = \"ghcr.io/example/demo:1\"\nworktree = \"wt-demo\"\n",
        );

        let manifest = FileManifestLoader::load(file.path()).expect("valid manifest");
        assert_eq!(manifest.name(), "demo");
        assert_eq!(manifest.image(), "ghcr.io/example/demo:1");
        assert_eq!(manifest.worktree(), Some("wt-demo"));
    }

    #[test]
    fn rejects_invalid_manifest_values() {
        let invalid_values = write_manifest("name = \"   \"\nimage = \"ghcr.io/example/demo:1\"\n");
        let error = FileManifestLoader::load(invalid_values.path()).expect_err("invalid manifest");
        assert!(matches!(error, EtherError::InvalidManifest(_)));

        let malformed = write_manifest("name = [\n");
        let error = FileManifestLoader::load(malformed.path()).expect_err("malformed manifest");
        assert!(matches!(error, EtherError::ManifestParse(_)));

        let unknown =
            write_manifest("name = \"demo\"\nimage = \"ghcr.io/example/demo:1\"\nextra = true\n");
        let error = FileManifestLoader::load(unknown.path()).expect_err("unknown field");
        assert!(matches!(error, EtherError::ManifestParse(_)));
    }

    #[test]
    fn loads_minimal_manifest_and_applies_declared_defaults() {
        let file = write_manifest("[sandbox]\nname = \"demo\"\n");
        let manifest = FileManifestLoader::load_ether_manifest(file.path()).expect("valid");

        assert_eq!(manifest.sandbox().name(), "demo");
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
    fn rejects_unknown_toml_keys_with_manifest_parse_error() {
        let sandbox_unknown = write_manifest("[sandbox]\nname = \"demo\"\nbogus_key = true\n");
        let error = FileManifestLoader::load_ether_manifest(sandbox_unknown.path())
            .expect_err("unknown sandbox key");
        assert!(matches!(error, EtherError::ManifestParse(_)));
        assert!(error.to_string().contains("bogus_key"), "{error}");

        let top_level_unknown =
            write_manifest("[sandbox]\nname = \"demo\"\n\n[mystery]\nkey = 1\n");
        let error = FileManifestLoader::load_ether_manifest(top_level_unknown.path())
            .expect_err("unknown top-level key");
        assert!(matches!(error, EtherError::ManifestParse(_)));
        assert!(error.to_string().contains("mystery"), "{error}");
    }

    #[test]
    fn rejects_malformed_service_names_and_invalid_port_ranges() {
        let bad_service = write_manifest(
            "[sandbox]\nname = \"demo\"\n\n[cloud.ministack]\nservices = [\"s3\", \"S3!\"]\n",
        );
        let error = FileManifestLoader::load_ether_manifest(bad_service.path())
            .expect_err("invalid service");
        assert!(matches!(error, EtherError::InvalidManifest(_)));
        let message = error.to_string();
        assert!(message.contains("services"), "{message}");
        assert!(message.contains("S3!"), "{message}");

        let bad_port =
            write_manifest("[sandbox]\nname = \"demo\"\n\n[cloud.ministack]\nport = 70000\n");
        let error =
            FileManifestLoader::load_ether_manifest(bad_port.path()).expect_err("invalid port");
        assert!(matches!(error, EtherError::InvalidManifest(_)));
        let message = error.to_string();
        assert!(message.contains("[cloud.ministack].port"), "{message}");
        assert!(message.contains("65535"), "{message}");
    }

    #[test]
    fn loads_forward_compatible_postgres_redis_and_sink_sections() {
        let file = write_manifest(
            "[sandbox]\nname = \"demo\"\n\
             \n[services.postgres]\nimage = \"postgres:16\"\nport = 5432\ndatabase = \"ether\"\nuser = \"ether\"\n\
             \n[services.redis]\nport = 6379\n\
             \n[sink]\nwebhook_url = \"https://example.invalid/hook\"\nsmtp_host = \"localhost\"\nsmtp_port = 1025\nsmtp_from = \"ether@example.invalid\"\nsmtp_to = [\"dev@example.invalid\"]\n",
        );
        let manifest = FileManifestLoader::load_ether_manifest(file.path()).expect("valid");
        let services = manifest.services();

        let postgres = services.postgres().expect("postgres config");
        assert!(postgres.enabled());
        assert_eq!(postgres.image(), Some("postgres:16"));
        assert_eq!(postgres.port(), Some(5432));
        assert_eq!(postgres.database(), Some("ether"));
        assert_eq!(postgres.user(), Some("ether"));

        let redis = services.redis().expect("redis config");
        assert!(redis.enabled());
        assert_eq!(redis.image(), None);
        assert_eq!(redis.port(), Some(6379));

        let sink = manifest.sink().expect("sink config");
        assert!(sink.enabled());
        assert_eq!(sink.webhook_url(), Some("https://example.invalid/hook"));
        assert_eq!(sink.smtp_host(), Some("localhost"));
        assert_eq!(sink.smtp_port(), Some(1025));
        assert_eq!(sink.smtp_from(), Some("ether@example.invalid"));
        assert_eq!(sink.smtp_to(), &["dev@example.invalid".to_string()]);
    }

    #[test]
    fn loads_nested_container_and_full_image_manifest_configuration() {
        let file = write_manifest(
            "[sandbox]\nname = \"demo\"\n\
             \n[cloud.ministack]\nfull_image = true\nnested_containers = true\n\
             rds_base_port = 25432\nelasticache_base_port = 26379\nopensearch_base_port = 24571\n\
             opensearch_dataplane = true\nopensearch_dashboards = true\n\
             lambda_executor = \"docker\"\nlambda_strict = true\n\
             elasticache_cluster_mode_real = true\nministack_rds_public_endpoint = true\n",
        );
        let manifest = FileManifestLoader::load_ether_manifest(file.path()).expect("valid");
        let ministack = manifest.ministack();
        assert_eq!(ministack.image(), "ministackorg/ministack:full");
        assert!(ministack.full_image());
        let nested = ministack.nested();
        assert!(nested.nested_containers());
        assert_eq!(nested.rds_base_port(), 25432);
        assert_eq!(nested.elasticache_base_port(), 26379);
        assert_eq!(nested.opensearch_base_port(), 24571);
        assert!(nested.opensearch_dataplane());
        assert!(nested.opensearch_dashboards());
        assert_eq!(
            nested.lambda_executor(),
            crate::domain::LambdaExecutor::Docker
        );
        assert!(nested.lambda_strict());
        assert!(nested.elasticache_cluster_mode_real());
        assert!(nested.ministack_rds_public_endpoint());

        let bad_port =
            write_manifest("[sandbox]\nname = \"demo\"\n\n[cloud.ministack]\nrds_base_port = 0\n");
        let error =
            FileManifestLoader::load_ether_manifest(bad_port.path()).expect_err("invalid rds port");
        assert!(matches!(error, EtherError::InvalidManifest(_)));
        assert!(error
            .to_string()
            .contains("[cloud.ministack].rds_base_port"));

        let unknown_key = write_manifest(
            "[sandbox]\nname = \"demo\"\n\n[cloud.ministack]\nbogus_nested = true\n",
        );
        let error = FileManifestLoader::load_ether_manifest(unknown_key.path())
            .expect_err("unknown nested key");
        assert!(matches!(error, EtherError::ManifestParse(_)));

        let minimal = write_manifest("[sandbox]\nname = \"demo\"\n");
        let manifest = FileManifestLoader::load_ether_manifest(minimal.path()).expect("valid");
        let nested = manifest.ministack().nested();
        assert!(nested.nested_containers());
        assert_eq!(nested.rds_base_port(), 15432);
        assert_eq!(nested.elasticache_base_port(), 16379);
        assert_eq!(nested.opensearch_base_port(), 14571);
        assert!(!nested.opensearch_dataplane());
        assert!(!nested.opensearch_dashboards());
        assert_eq!(nested.lambda_executor().as_str(), "local");
        assert!(!nested.lambda_strict());
        assert!(!nested.elasticache_cluster_mode_real());
        assert!(!nested.ministack_rds_public_endpoint());
    }

    #[test]
    fn generated_template_parses_to_zero_file_default() {
        let file = write_manifest(crate::application::ETHER_MANIFEST_TEMPLATE);
        let manifest =
            FileManifestLoader::load_ether_manifest(file.path()).expect("valid template");
        assert_eq!(manifest, EtherManifest::zero_file_default());
    }

    #[test]
    fn missing_manifest_in_workspace_root_returns_zero_file_default() {
        let dir = tempfile::tempdir().expect("tempdir");
        let manifest = FileManifestLoader::load_from_workspace(dir.path()).expect("default");
        assert_eq!(manifest, EtherManifest::zero_file_default());
        assert!(!dir.path().join(".ether.toml").exists());

        let missing_path = dir.path().join(".ether.toml");
        let error =
            FileManifestLoader::load_ether_manifest(&missing_path).expect_err("missing file");
        assert!(matches!(error, EtherError::ManifestRead(_)));
    }

    #[test]
    fn loads_postgres_database_options_engines_and_rejects_invalid_values() {
        let file = write_manifest(
            "[sandbox]\nname = \"demo\"\n\n[services.postgres]\nenabled = true\n\
             engine = \"mysql\"\nengine_version = \"8.0\"\ninstance_class = \"db.t3.small\"\n\
             allocated_storage = 40\ndatabase = \"app\"\nuser = \"appuser\"\npassword = \"secret\"\n\
             instance_identifier = \"custom-db\"\ninit_sql = \"SELECT 1\"\nextensions = []\n",
        );
        let manifest = FileManifestLoader::load_ether_manifest(file.path()).expect("valid");
        let postgres = manifest.services().postgres().expect("postgres config");
        assert!(postgres.enabled());
        assert_eq!(postgres.engine().as_str(), "mysql");
        assert_eq!(postgres.engine_version(), "8.0");
        assert_eq!(postgres.instance_class(), "db.t3.small");
        assert_eq!(postgres.allocated_storage(), 40);
        assert_eq!(postgres.resolved_database(), "app");
        assert_eq!(postgres.resolved_user(), "appuser");
        assert_eq!(postgres.password(), Some("secret"));
        assert_eq!(postgres.resolved_password(), "secret");
        assert!(!postgres.local_dummy_credentials());
        assert_eq!(postgres.instance_identifier(), Some("custom-db"));
        assert_eq!(postgres.init_sql(), "SELECT 1");
        assert!(postgres.extensions().is_empty());

        let vector = write_manifest(
            "[sandbox]\nname = \"demo\"\n\n[services.postgres]\nenabled = true\nextensions = [\"vector\"]\n",
        );
        let manifest = FileManifestLoader::load_ether_manifest(vector.path()).expect("vector");
        let postgres = manifest.services().postgres().expect("postgres config");
        assert_eq!(postgres.extensions(), &["vector".to_string()]);

        let bad_storage = write_manifest(
            "[sandbox]\nname = \"demo\"\n\n[services.postgres]\nallocated_storage = 0\n",
        );
        let error = FileManifestLoader::load_ether_manifest(bad_storage.path())
            .expect_err("invalid storage");
        assert!(matches!(error, EtherError::InvalidManifest(_)));
        assert!(error
            .to_string()
            .contains("[services.postgres].allocated_storage"));

        let bad_engine = write_manifest(
            "[sandbox]\nname = \"demo\"\n\n[services.postgres]\nengine = \"bogus\"\n",
        );
        let error =
            FileManifestLoader::load_ether_manifest(bad_engine.path()).expect_err("invalid engine");
        assert!(matches!(error, EtherError::InvalidManifest(_)));
        assert!(error.to_string().contains("[services.postgres].engine"));
        assert!(error.to_string().contains("bogus"));

        let mysql_vector = write_manifest(
            "[sandbox]\nname = \"demo\"\n\n[services.postgres]\nengine = \"mysql\"\nextensions = [\"vector\"]\n",
        );
        let error = FileManifestLoader::load_ether_manifest(mysql_vector.path())
            .expect_err("vector on mysql");
        assert!(matches!(error, EtherError::InvalidManifest(_)));
        assert!(error.to_string().contains("[services.postgres].extensions"));

        let unknown =
            write_manifest("[sandbox]\nname = \"demo\"\n\n[services.postgres]\nbogus = true\n");
        let error =
            FileManifestLoader::load_ether_manifest(unknown.path()).expect_err("unknown field");
        assert!(matches!(error, EtherError::ManifestParse(_)));
    }

    #[test]
    fn loads_redis_valkey_and_memcached_options_and_rejects_invalid_values() {
        let file = write_manifest(
            "[sandbox]\nname = \"demo\"\n\n[services.redis]\nenabled = true\n\
             engine = \"valkey\"\nengine_version = \"8.0\"\nnode_type = \"cache.t3.small\"\n\
             port = 6380\ninstance_identifier = \"custom-redis\"\n\
             auth_token = \"token-123\"\ntransit_encryption_enabled = true\n\
             cluster_mode = true\nnum_node_groups = 3\nreplicas_per_node_group = 1\n\
             \n[services.memcached]\nport = 11212\nengine_version = \"1.6.18\"\n\
             node_type = \"cache.t3.micro\"\nnum_cache_nodes = 3\n\
             instance_identifier = \"custom-memcached\"\n",
        );
        let manifest = FileManifestLoader::load_ether_manifest(file.path()).expect("valid");
        let redis = manifest.services().redis().expect("redis config");
        assert_eq!(redis.engine(), crate::domain::CacheEngine::Valkey);
        assert_eq!(redis.engine_version(), "8.0");
        assert_eq!(redis.node_type(), "cache.t3.small");
        assert_eq!(redis.port(), Some(6380));
        assert_eq!(redis.engine_port(), 6380);
        assert_eq!(redis.instance_identifier(), Some("custom-redis"));
        assert_eq!(redis.auth_token(), Some("token-123"));
        assert!(redis.transit_encryption_enabled());
        assert!(redis.cluster_mode());
        assert_eq!(redis.num_node_groups(), 3);
        assert_eq!(redis.replicas_per_node_group(), 1);
        assert!(!redis.local_dummy_credentials());

        let memcached = manifest.services().memcached().expect("memcached config");
        assert!(memcached.enabled());
        assert_eq!(memcached.port(), Some(11212));
        assert_eq!(memcached.engine_port(), 11212);
        assert_eq!(memcached.engine_version(), "1.6.18");
        assert_eq!(memcached.node_type(), "cache.t3.micro");
        assert_eq!(memcached.num_cache_nodes(), 3);
        assert_eq!(memcached.instance_identifier(), Some("custom-memcached"));

        let omitted = write_manifest("[sandbox]\nname = \"demo\"\n");
        let manifest = FileManifestLoader::load_ether_manifest(omitted.path()).expect("omitted");
        assert!(manifest.services().redis().is_none());
        assert!(manifest.services().memcached().is_none());

        for (body, field) in [
            (
                "[services.redis]\nenabled = true\nengine = \"bogus\"\n",
                "[services.redis].engine",
            ),
            ("[services.redis]\nport = 0\n", "[services.redis].port"),
            (
                "[services.redis]\ncluster_mode = true\nnum_node_groups = 2\n",
                "[services.redis].num_node_groups",
            ),
            (
                "[services.redis]\nauth_token = \"token\"\ntransit_encryption_enabled = false\n",
                "transit_encryption_enabled",
            ),
            (
                "[services.memcached]\nnum_cache_nodes = 0\n",
                "[services.memcached].num_cache_nodes",
            ),
        ] {
            let manifest_text = format!("[sandbox]\nname = \"demo\"\n\n{body}");
            let file = write_manifest(&manifest_text);
            let error =
                FileManifestLoader::load_ether_manifest(file.path()).expect_err("invalid config");
            assert!(matches!(error, EtherError::InvalidManifest(_)), "{error}");
            assert!(error.to_string().contains(field), "{error}");
        }

        for unknown in [
            "[sandbox]\nname = \"demo\"\n\n[services.redis]\nbogus = true\n",
            "[sandbox]\nname = \"demo\"\n\n[services.memcached]\nauth_token = \"x\"\n",
        ] {
            let file = write_manifest(unknown);
            let error =
                FileManifestLoader::load_ether_manifest(file.path()).expect_err("unknown key");
            assert!(matches!(error, EtherError::ManifestParse(_)), "{error}");
        }
    }
}
