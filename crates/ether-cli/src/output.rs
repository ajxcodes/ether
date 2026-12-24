use ether_core::{
    ministack_container_name, sandbox_network_name, DatabaseEnvBindings, EtherCliError,
    EtherCliResponse, EtherManifest, InitOutcome, MemcachedEnvBindings, PruneReport,
    RedisEnvBindings, RuntimeHealthReport, SandboxEnvBindings, SandboxRecord, SandboxStatusReport,
};
use serde::Serialize;

#[derive(Debug, Serialize)]
pub struct EnvData {
    #[serde(rename = "AWS_ENDPOINT_URL")]
    pub aws_endpoint_url: String,
    #[serde(rename = "AWS_DEFAULT_REGION")]
    pub aws_default_region: String,
    #[serde(rename = "AWS_REGION")]
    pub aws_region: String,
    #[serde(rename = "AWS_ACCESS_KEY_ID")]
    pub aws_access_key_id: String,
    #[serde(rename = "AWS_SECRET_ACCESS_KEY")]
    pub aws_secret_access_key: String,
    #[serde(rename = "ETHER_SANDBOX_ID")]
    pub ether_sandbox_id: String,
    #[serde(rename = "DATABASE_URL", skip_serializing_if = "Option::is_none")]
    pub database_url: Option<String>,
    #[serde(rename = "PGHOST", skip_serializing_if = "Option::is_none")]
    pub pg_host: Option<String>,
    #[serde(rename = "PGPORT", skip_serializing_if = "Option::is_none")]
    pub pg_port: Option<String>,
    #[serde(rename = "PGUSER", skip_serializing_if = "Option::is_none")]
    pub pg_user: Option<String>,
    #[serde(rename = "PGPASSWORD", skip_serializing_if = "Option::is_none")]
    pub pg_password: Option<String>,
    #[serde(rename = "PGDATABASE", skip_serializing_if = "Option::is_none")]
    pub pg_database: Option<String>,
    #[serde(rename = "MYSQL_HOST", skip_serializing_if = "Option::is_none")]
    pub mysql_host: Option<String>,
    #[serde(rename = "MYSQL_TCP_PORT", skip_serializing_if = "Option::is_none")]
    pub mysql_tcp_port: Option<String>,
    #[serde(rename = "MYSQL_USER", skip_serializing_if = "Option::is_none")]
    pub mysql_user: Option<String>,
    #[serde(rename = "MYSQL_PASSWORD", skip_serializing_if = "Option::is_none")]
    pub mysql_password: Option<String>,
    #[serde(rename = "MYSQL_DATABASE", skip_serializing_if = "Option::is_none")]
    pub mysql_database: Option<String>,
    #[serde(rename = "REDIS_URL", skip_serializing_if = "Option::is_none")]
    pub redis_url: Option<String>,
    #[serde(rename = "REDIS_HOST", skip_serializing_if = "Option::is_none")]
    pub redis_host: Option<String>,
    #[serde(rename = "REDIS_PORT", skip_serializing_if = "Option::is_none")]
    pub redis_port: Option<String>,
    #[serde(rename = "REDIS_PASSWORD", skip_serializing_if = "Option::is_none")]
    pub redis_password: Option<String>,
    #[serde(rename = "REDIS_TLS", skip_serializing_if = "Option::is_none")]
    pub redis_tls: Option<String>,
    #[serde(rename = "MEMCACHED_SERVERS", skip_serializing_if = "Option::is_none")]
    pub memcached_servers: Option<String>,
    #[serde(rename = "MEMCACHED_HOST", skip_serializing_if = "Option::is_none")]
    pub memcached_host: Option<String>,
    #[serde(rename = "MEMCACHED_PORT", skip_serializing_if = "Option::is_none")]
    pub memcached_port: Option<String>,
}

impl EnvData {
    pub fn from_bindings(
        bindings: &SandboxEnvBindings,
        database: Option<&DatabaseEnvBindings>,
        redis: Option<&RedisEnvBindings>,
        memcached: Option<&MemcachedEnvBindings>,
    ) -> Self {
        let mut data = Self {
            aws_endpoint_url: bindings.aws_endpoint_url.clone(),
            aws_default_region: bindings.aws_default_region.clone(),
            aws_region: bindings.aws_region.clone(),
            aws_access_key_id: bindings.aws_access_key_id.clone(),
            aws_secret_access_key: bindings.aws_secret_access_key.clone(),
            ether_sandbox_id: bindings.ether_sandbox_id.clone(),
            database_url: None,
            pg_host: None,
            pg_port: None,
            pg_user: None,
            pg_password: None,
            pg_database: None,
            mysql_host: None,
            mysql_tcp_port: None,
            mysql_user: None,
            mysql_password: None,
            mysql_database: None,
            redis_url: None,
            redis_host: None,
            redis_port: None,
            redis_password: None,
            redis_tls: None,
            memcached_servers: None,
            memcached_host: None,
            memcached_port: None,
        };
        if let Some(database) = database {
            for (key, value) in database.env_pairs() {
                match key {
                    "DATABASE_URL" => data.database_url = Some(value),
                    "PGHOST" => data.pg_host = Some(value),
                    "PGPORT" => data.pg_port = Some(value),
                    "PGUSER" => data.pg_user = Some(value),
                    "PGPASSWORD" => data.pg_password = Some(value),
                    "PGDATABASE" => data.pg_database = Some(value),
                    "MYSQL_HOST" => data.mysql_host = Some(value),
                    "MYSQL_TCP_PORT" => data.mysql_tcp_port = Some(value),
                    "MYSQL_USER" => data.mysql_user = Some(value),
                    "MYSQL_PASSWORD" => data.mysql_password = Some(value),
                    "MYSQL_DATABASE" => data.mysql_database = Some(value),
                    _ => {}
                }
            }
        }
        if let Some(redis) = redis {
            for (key, value) in redis.env_pairs() {
                match key {
                    "REDIS_URL" => data.redis_url = Some(value),
                    "REDIS_HOST" => data.redis_host = Some(value),
                    "REDIS_PORT" => data.redis_port = Some(value),
                    "REDIS_PASSWORD" => data.redis_password = Some(value),
                    "REDIS_TLS" => data.redis_tls = Some(value),
                    _ => {}
                }
            }
        }
        if let Some(memcached) = memcached {
            for (key, value) in memcached.env_pairs() {
                match key {
                    "MEMCACHED_SERVERS" => data.memcached_servers = Some(value),
                    "MEMCACHED_HOST" => data.memcached_host = Some(value),
                    "MEMCACHED_PORT" => data.memcached_port = Some(value),
                    _ => {}
                }
            }
        }
        data
    }
}

#[derive(Debug, Serialize)]
pub struct PostgresServiceData {
    pub engine: String,
    pub engine_version: String,
    pub instance_class: String,
    pub allocated_storage: u16,
    pub instance_identifier: String,
    pub host: String,
    pub port: u16,
    pub database: String,
    pub user: String,
    pub password: String,
    pub local_dummy_credentials: bool,
    pub status: String,
    pub available: bool,
    pub extensions: Vec<String>,
    pub init_sql_applied: bool,
}

#[derive(Debug, Serialize)]
pub struct RedisServiceData {
    pub engine: String,
    pub engine_version: String,
    pub node_type: String,
    pub instance_identifier: String,
    pub host: String,
    pub port: u16,
    pub cluster_mode: bool,
    pub cluster_endpoints: Vec<String>,
    pub num_node_groups: u16,
    pub replicas_per_node_group: u16,
    pub auth_token_enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auth_token: Option<String>,
    pub local_dummy_credentials: bool,
    pub transit_encryption_enabled: bool,
    pub status: String,
    pub available: bool,
}

#[derive(Debug, Serialize)]
pub struct MemcachedServiceData {
    pub engine: String,
    pub engine_version: String,
    pub node_type: String,
    pub instance_identifier: String,
    pub host: String,
    pub port: u16,
    pub num_cache_nodes: u16,
    pub endpoints: Vec<String>,
    pub status: String,
    pub available: bool,
}

#[derive(Debug, Serialize)]
pub struct ServicesData {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub postgres: Option<PostgresServiceData>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub redis: Option<RedisServiceData>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memcached: Option<MemcachedServiceData>,
}

#[derive(Debug, Serialize)]
pub struct NestedData {
    pub enabled: bool,
    pub runtime_socket: Option<String>,
    pub full_image: bool,
    pub image: String,
    pub docker_network: String,
    pub ministack_hostname: String,
    pub services: String,
    pub rds_base_port: u16,
    pub elasticache_base_port: u16,
    pub opensearch_base_port: u16,
    pub opensearch_dataplane: bool,
    pub opensearch_dashboards: bool,
    pub lambda_executor: String,
    pub lambda_strict: bool,
    pub elasticache_cluster_mode_real: bool,
    pub ministack_rds_public_endpoint: bool,
}

#[derive(Debug, Serialize)]
pub struct UpData {
    pub status: String,
    pub worktree: Option<String>,
    pub edition: String,
    pub manifest_source: String,
    pub container_id: Option<String>,
    pub container_name: String,
    pub network_name: String,
    pub endpoint_url: String,
    pub port: u16,
    pub seeded_buckets: Vec<String>,
    pub seeded_tables: Vec<String>,
    pub env: EnvData,
    pub image: String,
    pub nested: NestedData,
    pub warnings: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub services: Option<ServicesData>,
}

impl UpData {
    pub fn build(
        record: &SandboxRecord,
        manifest: &EtherManifest,
        bindings: &SandboxEnvBindings,
        worktree: Option<&str>,
        edition: &str,
        manifest_source: &str,
    ) -> Self {
        let image = record
            .image
            .clone()
            .unwrap_or_else(|| manifest.ministack().image().to_string());
        let network_name = record
            .network_name
            .clone()
            .unwrap_or_else(|| sandbox_network_name(&record.id));
        let nested = manifest.ministack().nested();
        let database_bindings = record.database.as_ref().and_then(|database| {
            let (password, local_dummy_credentials) = match manifest.services().postgres() {
                Some(postgres) => (
                    postgres.resolved_password().to_string(),
                    postgres.local_dummy_credentials(),
                ),
                None => ("<redacted>".to_string(), false),
            };
            DatabaseEnvBindings::new(
                database.engine,
                database.host.clone(),
                database.port,
                database.database.clone(),
                database.user.clone(),
                password,
                local_dummy_credentials,
            )
            .ok()
        });
        let redis_bindings = record.redis.as_ref().and_then(|redis| {
            let (token, local_dummy_credentials, tls) = match manifest.services().redis() {
                Some(config) => (
                    config.resolved_auth_token().map(str::to_string),
                    config.local_dummy_credentials(),
                    config.transit_encryption_enabled(),
                ),
                None => {
                    let token = if redis.auth_token_enabled {
                        Some("<redacted>".to_string())
                    } else {
                        None
                    };
                    (token, false, redis.transit_encryption_enabled)
                }
            };
            RedisEnvBindings::new(
                redis.engine,
                redis.host.clone(),
                redis.port,
                token.as_deref(),
                local_dummy_credentials,
                tls,
            )
            .ok()
        });
        let memcached_bindings = record.memcached.as_ref().and_then(|memcached| {
            MemcachedEnvBindings::new_from_endpoints(&memcached.endpoints).ok()
        });
        let postgres_service = record.database.as_ref().map(|database| {
            let (password, local_dummy_credentials) = match manifest.services().postgres() {
                Some(postgres) => (
                    if postgres.local_dummy_credentials() {
                        postgres.resolved_password().to_string()
                    } else {
                        "<redacted>".to_string()
                    },
                    postgres.local_dummy_credentials(),
                ),
                None => ("<redacted>".to_string(), false),
            };
            PostgresServiceData {
                engine: database.engine.as_str().to_string(),
                engine_version: database.engine_version.clone(),
                instance_class: database.instance_class.clone(),
                allocated_storage: database.allocated_storage,
                instance_identifier: database.instance_identifier.clone(),
                host: database.host.clone(),
                port: database.port,
                database: database.database.clone(),
                user: database.user.clone(),
                password,
                local_dummy_credentials,
                status: database.status.clone(),
                available: database.is_available(),
                extensions: database.extensions.clone(),
                init_sql_applied: database.init_sql_applied,
            }
        });
        let redis_service = record.redis.as_ref().map(|redis| {
            let (auth_token, local_dummy_credentials) = match manifest.services().redis() {
                Some(config) => {
                    let local_dummy_credentials = config.local_dummy_credentials();
                    let auth_token = if redis.auth_token_enabled {
                        if local_dummy_credentials {
                            config
                                .resolved_auth_token()
                                .map(str::to_string)
                                .or_else(|| Some("ether-local".to_string()))
                        } else {
                            Some("<redacted>".to_string())
                        }
                    } else {
                        None
                    };
                    (auth_token, local_dummy_credentials)
                }
                None => {
                    let auth_token = if redis.auth_token_enabled {
                        Some("<redacted>".to_string())
                    } else {
                        None
                    };
                    (auth_token, false)
                }
            };
            RedisServiceData {
                engine: redis.engine.as_str().to_string(),
                engine_version: redis.engine_version.clone(),
                node_type: redis.node_type.clone(),
                instance_identifier: redis.instance_identifier.clone(),
                host: redis.host.clone(),
                port: redis.port,
                cluster_mode: redis.cluster_mode,
                cluster_endpoints: redis
                    .cluster_endpoints
                    .iter()
                    .map(|endpoint| endpoint.authority())
                    .collect(),
                num_node_groups: redis.num_node_groups,
                replicas_per_node_group: redis.replicas_per_node_group,
                auth_token_enabled: redis.auth_token_enabled,
                auth_token,
                local_dummy_credentials,
                transit_encryption_enabled: redis.transit_encryption_enabled,
                status: redis.status.clone(),
                available: redis.is_available(),
            }
        });
        let memcached_service = record
            .memcached
            .as_ref()
            .map(|memcached| MemcachedServiceData {
                engine: memcached.engine.as_str().to_string(),
                engine_version: memcached.engine_version.clone(),
                node_type: memcached.node_type.clone(),
                instance_identifier: memcached.instance_identifier.clone(),
                host: memcached.host.clone(),
                port: memcached.port,
                num_cache_nodes: memcached.num_cache_nodes,
                endpoints: memcached
                    .endpoints
                    .iter()
                    .map(|endpoint| endpoint.authority())
                    .collect(),
                status: memcached.status.clone(),
                available: memcached.is_available(),
            });
        let services =
            if postgres_service.is_none() && redis_service.is_none() && memcached_service.is_none()
            {
                None
            } else {
                Some(ServicesData {
                    postgres: postgres_service,
                    redis: redis_service,
                    memcached: memcached_service,
                })
            };
        Self {
            status: record.state.as_str().to_string(),
            worktree: worktree.map(str::to_string),
            edition: edition.to_string(),
            manifest_source: manifest_source.to_string(),
            container_id: record.container_id.clone(),
            container_name: record
                .container_name
                .clone()
                .unwrap_or_else(|| ministack_container_name(&record.id)),
            network_name: network_name.clone(),
            endpoint_url: record
                .endpoint_url
                .clone()
                .unwrap_or_else(|| bindings.aws_endpoint_url.clone()),
            port: record.port.unwrap_or(0),
            seeded_buckets: record.seeded_buckets.clone(),
            seeded_tables: record.seeded_tables.clone(),
            env: EnvData::from_bindings(
                bindings,
                database_bindings.as_ref(),
                redis_bindings.as_ref(),
                memcached_bindings.as_ref(),
            ),
            image: image.clone(),
            nested: NestedData {
                enabled: record.nested_containers,
                runtime_socket: record.runtime_socket.clone(),
                full_image: manifest.ministack().full_image(),
                image,
                docker_network: network_name,
                ministack_hostname: record.id.as_str().to_string(),
                services: manifest.ministack().services().join(","),
                rds_base_port: nested.rds_base_port(),
                elasticache_base_port: nested.elasticache_base_port(),
                opensearch_base_port: nested.opensearch_base_port(),
                opensearch_dataplane: nested.opensearch_dataplane(),
                opensearch_dashboards: nested.opensearch_dashboards(),
                lambda_executor: nested.lambda_executor().as_str().to_string(),
                lambda_strict: nested.lambda_strict(),
                elasticache_cluster_mode_real: manifest.effective_elasticache_cluster_mode_real(),
                ministack_rds_public_endpoint: nested.ministack_rds_public_endpoint(),
            },
            warnings: record.warnings.clone(),
            services,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct PortData {
    pub container_port: u16,
    pub host_port: u16,
}

#[derive(Debug, Serialize)]
pub struct StatusData {
    pub status: String,
    pub worktree: Option<String>,
    pub edition: String,
    pub sandbox_id: String,
    pub container_id: Option<String>,
    pub container_name: String,
    pub container_running: bool,
    pub container_state: String,
    pub health: String,
    pub uptime_seconds: Option<u64>,
    pub ports: Vec<PortData>,
    pub endpoint_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub database: Option<DatabaseData>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub redis: Option<RedisStatusData>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memcached: Option<MemcachedStatusData>,
}

#[derive(Debug, Serialize)]
pub struct RedisStatusData {
    pub engine: String,
    pub engine_version: String,
    pub node_type: String,
    pub instance_identifier: String,
    pub host: String,
    pub port: u16,
    pub cluster_mode: bool,
    pub cluster_endpoints: Vec<String>,
    pub num_node_groups: u16,
    pub replicas_per_node_group: u16,
    pub auth_token_enabled: bool,
    pub transit_encryption_enabled: bool,
    pub status: String,
    pub available: bool,
}

#[derive(Debug, Serialize)]
pub struct MemcachedStatusData {
    pub engine: String,
    pub engine_version: String,
    pub node_type: String,
    pub instance_identifier: String,
    pub host: String,
    pub port: u16,
    pub num_cache_nodes: u16,
    pub endpoints: Vec<String>,
    pub status: String,
    pub available: bool,
}

#[derive(Debug, Serialize)]
pub struct DatabaseData {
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

impl StatusData {
    pub fn build(report: &SandboxStatusReport, worktree: Option<&str>, edition: &str) -> Self {
        Self {
            status: report.state.as_str().to_string(),
            worktree: worktree.map(str::to_string),
            edition: edition.to_string(),
            sandbox_id: report.sandbox_id.as_str().to_string(),
            container_id: report.container_id.clone(),
            container_name: report.container_name.clone(),
            container_running: report.container_running,
            container_state: report.container_state.clone(),
            health: report.health.clone(),
            uptime_seconds: report.uptime_seconds,
            ports: report
                .ports
                .iter()
                .map(|port| PortData {
                    container_port: port.container_port,
                    host_port: port.host_port,
                })
                .collect(),
            endpoint_url: report.endpoint_url.clone(),
            database: report.database.as_ref().map(|database| DatabaseData {
                engine: database.engine.clone(),
                engine_version: database.engine_version.clone(),
                instance_class: database.instance_class.clone(),
                allocated_storage: database.allocated_storage,
                instance_identifier: database.instance_identifier.clone(),
                host: database.host.clone(),
                port: database.port,
                database: database.database.clone(),
                user: database.user.clone(),
                status: database.status.clone(),
                available: database.available,
            }),
            redis: report.redis.as_ref().map(|redis| RedisStatusData {
                engine: redis.engine.clone(),
                engine_version: redis.engine_version.clone(),
                node_type: redis.node_type.clone(),
                instance_identifier: redis.instance_identifier.clone(),
                host: redis.host.clone(),
                port: redis.port,
                cluster_mode: redis.cluster_mode,
                cluster_endpoints: redis.cluster_endpoints.clone(),
                num_node_groups: redis.num_node_groups,
                replicas_per_node_group: redis.replicas_per_node_group,
                auth_token_enabled: redis.auth_token_enabled,
                transit_encryption_enabled: redis.transit_encryption_enabled,
                status: redis.status.clone(),
                available: redis.available,
            }),
            memcached: report
                .memcached
                .as_ref()
                .map(|memcached| MemcachedStatusData {
                    engine: memcached.engine.clone(),
                    engine_version: memcached.engine_version.clone(),
                    node_type: memcached.node_type.clone(),
                    instance_identifier: memcached.instance_identifier.clone(),
                    host: memcached.host.clone(),
                    port: memcached.port,
                    num_cache_nodes: memcached.num_cache_nodes,
                    endpoints: memcached.endpoints.clone(),
                    status: memcached.status.clone(),
                    available: memcached.available,
                }),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct DownData {
    pub status: String,
    pub worktree: Option<String>,
    pub edition: String,
    pub sandbox_id: String,
    pub container_name: String,
    pub network_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rds_instance: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub redis_instance: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memcached_instance: Option<String>,
}

impl DownData {
    pub fn build(record: &SandboxRecord, worktree: Option<&str>, edition: &str) -> Self {
        Self {
            status: record.state.as_str().to_string(),
            worktree: worktree.map(str::to_string),
            edition: edition.to_string(),
            sandbox_id: record.id.as_str().to_string(),
            container_name: record
                .container_name
                .clone()
                .unwrap_or_else(|| ministack_container_name(&record.id)),
            network_name: record
                .network_name
                .clone()
                .unwrap_or_else(|| sandbox_network_name(&record.id)),
            rds_instance: record
                .database
                .as_ref()
                .map(|database| database.instance_identifier.clone()),
            redis_instance: record
                .redis
                .as_ref()
                .map(|redis| redis.instance_identifier.clone()),
            memcached_instance: record
                .memcached
                .as_ref()
                .map(|memcached| memcached.instance_identifier.clone()),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct PruneData {
    pub worktree: Option<String>,
    pub edition: String,
    pub removed_sandboxes: Vec<String>,
    pub removed_networks: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub removed_rds_instances: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub removed_cache_instances: Vec<String>,
}

impl PruneData {
    pub fn build(report: &PruneReport, worktree: Option<&str>, edition: &str) -> Self {
        Self {
            worktree: worktree.map(str::to_string),
            edition: edition.to_string(),
            removed_sandboxes: report
                .removed
                .iter()
                .map(|id| id.as_str().to_string())
                .collect(),
            removed_networks: report
                .removed_networks
                .iter()
                .map(|network| network.as_str().to_string())
                .collect(),
            removed_rds_instances: report.removed_rds_instances.clone(),
            removed_cache_instances: report.removed_cache_instances.clone(),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct DoctorData<'a> {
    pub edition: &'a str,
    pub status: &'a str,
    pub engine: &'a str,
    pub version: Option<&'a str>,
    pub socket_path: Option<&'a str>,
    pub rootless: bool,
    pub arch: &'a str,
    pub os: &'a str,
    pub warnings: &'a [String],
}

#[derive(Debug, Serialize)]
pub struct InitData<'a> {
    pub manifest: &'a str,
    pub gitignore: &'a str,
    pub manifest_written: bool,
    pub gitignore_updated: bool,
}

pub fn render_up_json(sandbox_id: &str, data: &UpData) -> String {
    EtherCliResponse::success("up", Some(sandbox_id.to_string()), data).to_json_line()
}

pub fn render_up_human(data: &UpData) -> String {
    let mut rendered = format!(
        "status: {}\nsandbox: {}\ncontainer: {}\nnetwork: {}\nendpoint: {}\n",
        data.status,
        data.env.ether_sandbox_id,
        data.container_name,
        data.network_name,
        data.endpoint_url
    );
    for warning in &data.warnings {
        rendered.push_str(&format!("warning: {warning}\n"));
    }
    if let Some(postgres) = data
        .services
        .as_ref()
        .and_then(|services| services.postgres.as_ref())
    {
        rendered.push_str(&format!(
            "database: {} {} {}:{}/{} user {}\n",
            postgres.engine,
            postgres.instance_identifier,
            postgres.host,
            postgres.port,
            postgres.database,
            postgres.user
        ));
    }
    if let Some(redis) = data
        .services
        .as_ref()
        .and_then(|services| services.redis.as_ref())
    {
        rendered.push_str(&format!(
            "redis: {} {} {}:{} ({})\n",
            redis.engine, redis.instance_identifier, redis.host, redis.port, redis.status
        ));
    }
    if let Some(memcached) = data
        .services
        .as_ref()
        .and_then(|services| services.memcached.as_ref())
    {
        rendered.push_str(&format!(
            "memcached: {} {} {}:{} ({})\n",
            memcached.engine,
            memcached.instance_identifier,
            memcached.host,
            memcached.port,
            memcached.status
        ));
    }
    rendered
}

pub fn render_status_json(data: &StatusData) -> String {
    EtherCliResponse::success("status", None, data).to_json_line()
}

pub fn render_status_human(data: &StatusData) -> String {
    let mut rendered = format!(
        "status: {}\nsandbox: {}\nhealth: {}\ncontainer: {} ({})\nuptime_seconds: {}\n",
        data.status,
        data.sandbox_id,
        data.health,
        data.container_name,
        data.container_state,
        data.uptime_seconds
            .map(|seconds| seconds.to_string())
            .unwrap_or_else(|| "none".to_string())
    );
    if let Some(database) = &data.database {
        rendered.push_str(&format!(
            "database: {} {} {}:{}/{} user {} ({})\n",
            database.engine,
            database.instance_identifier,
            database.host,
            database.port,
            database.database,
            database.user,
            database.status
        ));
    }
    if let Some(redis) = &data.redis {
        rendered.push_str(&format!(
            "redis: {} {} {}:{} ({})\n",
            redis.engine, redis.instance_identifier, redis.host, redis.port, redis.status
        ));
    }
    if let Some(memcached) = &data.memcached {
        rendered.push_str(&format!(
            "memcached: {} {} {}:{} ({})\n",
            memcached.engine,
            memcached.instance_identifier,
            memcached.host,
            memcached.port,
            memcached.status
        ));
    }
    rendered
}

pub fn render_down_json(data: &DownData) -> String {
    EtherCliResponse::success("down", None, data).to_json_line()
}

pub fn render_down_human(data: &DownData) -> String {
    let mut rendered = format!(
        "status: {}\nsandbox: {}\ncontainer: {}\nnetwork: {}\n",
        data.status, data.sandbox_id, data.container_name, data.network_name
    );
    if let Some(rds_instance) = &data.rds_instance {
        rendered.push_str(&format!("rds_instance: {rds_instance}\n"));
    }
    if let Some(redis_instance) = &data.redis_instance {
        rendered.push_str(&format!("redis_instance: {redis_instance}\n"));
    }
    if let Some(memcached_instance) = &data.memcached_instance {
        rendered.push_str(&format!("memcached_instance: {memcached_instance}\n"));
    }
    rendered
}

pub fn render_prune_json(data: &PruneData) -> String {
    EtherCliResponse::success("prune", None, data).to_json_line()
}

pub fn render_prune_human(data: &PruneData) -> String {
    let sandboxes = if data.removed_sandboxes.is_empty() {
        "none".to_string()
    } else {
        data.removed_sandboxes.join(", ")
    };
    let networks = if data.removed_networks.is_empty() {
        "none".to_string()
    } else {
        data.removed_networks.join(", ")
    };
    let mut rendered = format!("removed_sandboxes: {sandboxes}\nremoved_networks: {networks}\n");
    if !data.removed_rds_instances.is_empty() {
        rendered.push_str(&format!(
            "removed_rds_instances: {}\n",
            data.removed_rds_instances.join(", ")
        ));
    }
    if !data.removed_cache_instances.is_empty() {
        rendered.push_str(&format!(
            "removed_cache_instances: {}\n",
            data.removed_cache_instances.join(", ")
        ));
    }
    rendered
}

pub fn render_init_json(outcome: &InitOutcome) -> String {
    let data = InitData {
        manifest: ".ether.toml",
        gitignore: ".gitignore",
        manifest_written: outcome.manifest_written,
        gitignore_updated: outcome.gitignore_updated,
    };
    EtherCliResponse::success("init", None, data).to_json_line()
}

pub fn render_doctor_json(report: &RuntimeHealthReport, edition: &str) -> String {
    let data = DoctorData {
        edition,
        status: report.status.as_str(),
        engine: &report.engine,
        version: report.version.as_deref(),
        socket_path: report.socket_path.as_deref(),
        rootless: report.rootless,
        arch: &report.arch,
        os: &report.os,
        warnings: &report.warnings,
    };
    EtherCliResponse::success("doctor", None, data).to_json_line()
}

pub fn render_error_json(command: &str, sandbox_id: Option<&str>, error: &EtherCliError) -> String {
    EtherCliResponse::<serde_json::Value>::failure(
        command,
        sandbox_id.map(str::to_string),
        error.clone(),
    )
    .to_json_line()
}

pub fn render_init_human(outcome: &InitOutcome) -> String {
    let manifest_state = if outcome.manifest_written {
        "written"
    } else {
        "unchanged"
    };
    let gitignore_state = if outcome.gitignore_updated {
        "updated"
    } else {
        "unchanged"
    };
    format!("init: .ether.toml {manifest_state}, .gitignore {gitignore_state}\n")
}

pub fn render_doctor_human(report: &RuntimeHealthReport, _edition: &str) -> String {
    let mut rendered = String::new();
    rendered.push_str(&format!("status: {}\n", report.status.as_str()));
    rendered.push_str(&format!("engine: {}\n", report.engine));
    rendered.push_str(&format!(
        "version: {}\n",
        report.version.as_deref().unwrap_or("none")
    ));
    rendered.push_str(&format!(
        "socket_path: {}\n",
        report.socket_path.as_deref().unwrap_or("none")
    ));
    rendered.push_str(&format!("rootless: {}\n", report.rootless));
    rendered.push_str(&format!("arch: {}\n", report.arch));
    rendered.push_str(&format!("os: {}\n", report.os));
    if report.warnings.is_empty() {
        rendered.push_str("warnings: none\n");
    } else {
        rendered.push_str("warnings:\n");
        for warning in &report.warnings {
            rendered.push_str(&format!("  - {warning}\n"));
        }
    }
    rendered
}
