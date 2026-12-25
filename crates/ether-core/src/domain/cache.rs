use super::database::{generate_service_instance_identifier, validate_instance_identifier_for};
use super::{EtherError, PortBinding, SandboxId};

pub const REDIS_INSTANCE_IDENTIFIER_FIELD: &str = "[services.redis].instance_identifier";
pub const MEMCACHED_INSTANCE_IDENTIFIER_FIELD: &str = "[services.memcached].instance_identifier";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CacheEngine {
    Redis,
    Valkey,
    Memcached,
}

impl CacheEngine {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Redis => "redis",
            Self::Valkey => "valkey",
            Self::Memcached => "memcached",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, EtherError> {
        match raw {
            "redis" => Ok(Self::Redis),
            "valkey" => Ok(Self::Valkey),
            "memcached" => Ok(Self::Memcached),
            other => Err(EtherError::InvalidManifest(format!(
                "cache engine must be one of redis, valkey, or memcached (got {other:?})"
            ))),
        }
    }

    pub const fn default_port(self) -> u16 {
        match self {
            Self::Redis | Self::Valkey => 6379,
            Self::Memcached => 11211,
        }
    }

    pub const fn default_engine_version(self) -> &'static str {
        match self {
            Self::Redis => "7.0.12",
            Self::Valkey => "8.0",
            Self::Memcached => "1.6.17",
        }
    }

    pub const fn is_redis_like(self) -> bool {
        matches!(self, Self::Redis | Self::Valkey)
    }

    pub const fn is_memcached(self) -> bool {
        matches!(self, Self::Memcached)
    }

    pub const fn service_name(self) -> &'static str {
        match self {
            Self::Redis | Self::Valkey => "redis",
            Self::Memcached => "memcached",
        }
    }

    pub const fn url_scheme(self, tls: bool) -> &'static str {
        if self.is_memcached() {
            "memcached"
        } else if tls {
            "rediss"
        } else {
            "redis"
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CacheEndpoint {
    pub host: String,
    pub port: u16,
}

impl CacheEndpoint {
    pub fn new(host: impl Into<String>, port: u16) -> Self {
        Self {
            host: host.into(),
            port,
        }
    }

    pub fn authority(&self) -> String {
        format!("{}:{}", self.host, self.port)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CacheProvisionRequest {
    pub service: String,
    pub instance_identifier: String,
    pub engine: CacheEngine,
    pub engine_version: String,
    pub node_type: String,
    pub port: u16,
    pub auth_token: Option<String>,
    pub local_dummy_credentials: bool,
    pub transit_encryption_enabled: bool,
    pub cluster_mode: bool,
    pub num_node_groups: u16,
    pub replicas_per_node_group: u16,
    pub num_cache_nodes: u16,
    pub elasticache_base_port: u16,
    pub fallback_host_port: u16,
    pub timeout_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CacheInstance {
    pub instance_identifier: String,
    pub engine: CacheEngine,
    pub engine_version: String,
    pub node_type: String,
    pub status: String,
    pub auth_token_enabled: bool,
    pub transit_encryption_enabled: bool,
    pub cluster_mode: bool,
    pub endpoints: Vec<CacheEndpoint>,
    pub configuration_endpoint: Option<CacheEndpoint>,
    pub arn: Option<String>,
    pub num_node_groups: u16,
    pub replicas_per_node_group: u16,
    pub num_cache_nodes: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedCacheEndpoints {
    pub primary: CacheEndpoint,
    pub endpoints: Vec<CacheEndpoint>,
    pub cluster_endpoints: Vec<CacheEndpoint>,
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

fn validate_raw_endpoint(
    endpoint: &CacheEndpoint,
    identifier: &str,
    label: &str,
) -> Result<(String, u16), EtherError> {
    let address = endpoint.host.trim();
    if address.is_empty() {
        return Err(EtherError::Runtime(format!(
            "ElastiCache instance {identifier} is missing {label} address"
        )));
    }
    if endpoint.port == 0 {
        return Err(EtherError::Runtime(format!(
            "ElastiCache instance {identifier} is missing {label} port"
        )));
    }
    Ok((address.to_string(), endpoint.port))
}

fn resolve_raw_endpoint(
    raw: &CacheEndpoint,
    request: &CacheProvisionRequest,
    published_ports: &[PortBinding],
    cluster_mode: bool,
    identifier: &str,
    label: &str,
) -> Result<CacheEndpoint, EtherError> {
    let (address, port) = validate_raw_endpoint(raw, identifier, label)?;

    if let Some(binding) = published_ports
        .iter()
        .find(|binding| binding.container_port == port || binding.container_port == request.port)
    {
        return Ok(CacheEndpoint::new("127.0.0.1", binding.host_port));
    }

    if cluster_mode {
        let host = if is_loopback_host_alias(&address) {
            "127.0.0.1".to_string()
        } else {
            address
        };
        return Ok(CacheEndpoint::new(host, port));
    }

    if port == request.port {
        return Ok(CacheEndpoint::new("127.0.0.1", request.fallback_host_port));
    }

    let host = if is_loopback_host_alias(&address) {
        "127.0.0.1".to_string()
    } else {
        address
    };
    Ok(CacheEndpoint::new(host, port))
}

fn dedupe_endpoints(endpoints: Vec<CacheEndpoint>) -> Vec<CacheEndpoint> {
    let mut unique: Vec<CacheEndpoint> = Vec::with_capacity(endpoints.len());
    for endpoint in endpoints {
        if !unique.contains(&endpoint) {
            unique.push(endpoint);
        }
    }
    unique
}

impl CacheInstance {
    pub fn resolve_endpoints(
        &self,
        request: &CacheProvisionRequest,
        published_ports: &[PortBinding],
    ) -> Result<ResolvedCacheEndpoints, EtherError> {
        if self.endpoints.is_empty() {
            return Err(EtherError::Runtime(format!(
                "ElastiCache instance {} has no endpoints",
                self.instance_identifier
            )));
        }

        if self.cluster_mode {
            let configuration_endpoint = self.configuration_endpoint.as_ref().ok_or_else(|| {
                EtherError::Runtime(format!(
                    "ElastiCache cluster instance {} is missing a configuration endpoint",
                    self.instance_identifier
                ))
            })?;
            let primary_raw = resolve_raw_endpoint(
                configuration_endpoint,
                request,
                published_ports,
                true,
                &self.instance_identifier,
                "configuration endpoint",
            )?;
            let mut cluster_endpoints = Vec::with_capacity(self.endpoints.len());
            for raw in &self.endpoints {
                cluster_endpoints.push(resolve_raw_endpoint(
                    raw,
                    request,
                    published_ports,
                    true,
                    &self.instance_identifier,
                    "node group endpoint",
                )?);
            }
            let cluster_endpoints = dedupe_endpoints(cluster_endpoints);
            return Ok(ResolvedCacheEndpoints {
                primary: primary_raw,
                endpoints: cluster_endpoints.clone(),
                cluster_endpoints,
            });
        }

        let mut resolved = Vec::with_capacity(self.endpoints.len());
        for raw in &self.endpoints {
            resolved.push(resolve_raw_endpoint(
                raw,
                request,
                published_ports,
                false,
                &self.instance_identifier,
                "endpoint",
            )?);
        }
        let resolved = dedupe_endpoints(resolved);
        let primary = resolved.first().cloned().ok_or_else(|| {
            EtherError::Runtime(format!(
                "ElastiCache instance {} has no endpoints",
                self.instance_identifier
            ))
        })?;
        Ok(ResolvedCacheEndpoints {
            primary,
            endpoints: resolved,
            cluster_endpoints: Vec::new(),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CacheInstanceRecord {
    pub service: String,
    pub engine: CacheEngine,
    pub engine_version: String,
    pub node_type: String,
    pub instance_identifier: String,
    pub host: String,
    pub port: u16,
    pub endpoints: Vec<CacheEndpoint>,
    pub cluster_mode: bool,
    pub cluster_endpoints: Vec<CacheEndpoint>,
    pub num_node_groups: u16,
    pub replicas_per_node_group: u16,
    pub num_cache_nodes: u16,
    pub auth_token_enabled: bool,
    pub transit_encryption_enabled: bool,
    pub status: String,
    pub nested_container_name: Option<String>,
}

impl CacheInstanceRecord {
    pub fn from_instance(
        request: &CacheProvisionRequest,
        instance: &CacheInstance,
        resolved: &ResolvedCacheEndpoints,
        nested_container_name: Option<String>,
    ) -> Self {
        let num_node_groups = if instance.num_node_groups == 0 {
            if request.cluster_mode {
                request.num_node_groups
            } else {
                1
            }
        } else {
            instance.num_node_groups
        };
        let replicas_per_node_group =
            if request.cluster_mode && instance.replicas_per_node_group == 0 {
                request.replicas_per_node_group
            } else {
                instance.replicas_per_node_group
            };
        let num_cache_nodes = if instance.num_cache_nodes == 0 {
            request.num_cache_nodes
        } else {
            instance.num_cache_nodes
        };
        Self {
            service: request.service.clone(),
            engine: instance.engine,
            engine_version: if instance.engine_version.is_empty() {
                request.engine_version.clone()
            } else {
                instance.engine_version.clone()
            },
            node_type: if instance.node_type.is_empty() {
                request.node_type.clone()
            } else {
                instance.node_type.clone()
            },
            instance_identifier: if instance.instance_identifier.is_empty() {
                request.instance_identifier.clone()
            } else {
                instance.instance_identifier.clone()
            },
            host: resolved.primary.host.clone(),
            port: resolved.primary.port,
            endpoints: resolved.endpoints.clone(),
            cluster_mode: instance.cluster_mode,
            cluster_endpoints: resolved.cluster_endpoints.clone(),
            num_node_groups,
            replicas_per_node_group,
            num_cache_nodes,
            auth_token_enabled: instance.auth_token_enabled || request.auth_token.is_some(),
            transit_encryption_enabled: instance.transit_encryption_enabled
                || request.transit_encryption_enabled,
            status: instance.status.clone(),
            nested_container_name,
        }
    }

    pub fn is_available(&self) -> bool {
        self.status == "available"
    }

    pub fn mark_deleted(&mut self) {
        self.status = "deleted".to_string();
    }

    pub fn mark_failed(&mut self) {
        self.status = "failed".to_string();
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CacheStatusReport {
    pub engine: String,
    pub engine_version: String,
    pub node_type: String,
    pub instance_identifier: String,
    pub host: String,
    pub port: u16,
    pub endpoints: Vec<String>,
    pub cluster_mode: bool,
    pub cluster_endpoints: Vec<String>,
    pub num_node_groups: u16,
    pub replicas_per_node_group: u16,
    pub num_cache_nodes: u16,
    pub auth_token_enabled: bool,
    pub transit_encryption_enabled: bool,
    pub status: String,
    pub available: bool,
}

pub fn redis_instance_identifier(
    sandbox_id: &SandboxId,
    override_id: Option<&str>,
) -> Result<String, EtherError> {
    if let Some(override_id) = override_id {
        return validate_instance_identifier_for(REDIS_INSTANCE_IDENTIFIER_FIELD, override_id);
    }
    Ok(generate_service_instance_identifier(sandbox_id, "redis"))
}

pub fn memcached_instance_identifier(
    sandbox_id: &SandboxId,
    override_id: Option<&str>,
) -> Result<String, EtherError> {
    if let Some(override_id) = override_id {
        return validate_instance_identifier_for(MEMCACHED_INSTANCE_IDENTIFIER_FIELD, override_id);
    }
    Ok(generate_service_instance_identifier(
        sandbox_id,
        "memcached",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_engines_and_identifiers_are_deterministic_and_valid() {
        for (raw, engine) in [
            ("redis", CacheEngine::Redis),
            ("valkey", CacheEngine::Valkey),
            ("memcached", CacheEngine::Memcached),
        ] {
            assert_eq!(CacheEngine::parse(raw).expect("engine"), engine);
            assert_eq!(engine.as_str(), raw);
        }
        let unknown = CacheEngine::parse("bogus").expect_err("unknown engine");
        assert!(matches!(unknown, EtherError::InvalidManifest(_)));
        assert!(unknown.to_string().contains("cache engine"));

        assert_eq!(CacheEngine::Redis.default_port(), 6379);
        assert_eq!(CacheEngine::Valkey.default_port(), 6379);
        assert_eq!(CacheEngine::Memcached.default_port(), 11211);
        assert_eq!(CacheEngine::Redis.default_engine_version(), "7.0.12");
        assert_eq!(CacheEngine::Valkey.default_engine_version(), "8.0");
        assert_eq!(CacheEngine::Memcached.default_engine_version(), "1.6.17");
        assert_eq!(CacheEngine::Redis.service_name(), "redis");
        assert_eq!(CacheEngine::Valkey.service_name(), "redis");
        assert_eq!(CacheEngine::Memcached.service_name(), "memcached");
        assert_eq!(CacheEngine::Redis.url_scheme(false), "redis");
        assert_eq!(CacheEngine::Redis.url_scheme(true), "rediss");
        assert_eq!(CacheEngine::Valkey.url_scheme(false), "redis");
        assert!(CacheEngine::Valkey.is_redis_like());
        assert!(CacheEngine::Memcached.is_memcached());

        let id = SandboxId::new("smoke_18").expect("sandbox id");
        assert_eq!(
            redis_instance_identifier(&id, None).expect("identifier"),
            "ether-smoke-18-redis"
        );
        assert_eq!(
            memcached_instance_identifier(&id, None).expect("identifier"),
            "ether-smoke-18-memcached"
        );
        assert_eq!(
            redis_instance_identifier(&id, None).expect("repeat"),
            "ether-smoke-18-redis"
        );

        let long_id = SandboxId::new("a".repeat(80)).expect("long sandbox id");
        for (identifier, field) in [
            (
                redis_instance_identifier(&long_id, None).expect("long redis"),
                "[services.redis].instance_identifier",
            ),
            (
                memcached_instance_identifier(&long_id, None).expect("long memcached"),
                "[services.memcached].instance_identifier",
            ),
        ] {
            assert!(identifier.len() <= 63, "{identifier}");
            assert!(identifier.starts_with("ether-"), "{identifier}");
            assert!(identifier
                .bytes()
                .next()
                .is_some_and(|byte| byte.is_ascii_lowercase()));
            assert!(identifier
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-'));
            let suffix = identifier.rsplit('-').next().expect("hash suffix");
            assert_eq!(suffix.len(), 8, "{identifier}");
            assert!(
                suffix.bytes().all(|byte| byte.is_ascii_hexdigit()),
                "{identifier}"
            );
            assert!(field.starts_with("[services."));
        }
        assert_eq!(
            redis_instance_identifier(&long_id, None).expect("repeat"),
            redis_instance_identifier(&long_id, None).expect("repeat")
        );

        assert_eq!(
            redis_instance_identifier(&id, Some("custom-redis")).expect("override"),
            "custom-redis"
        );
        assert_eq!(
            memcached_instance_identifier(&id, Some("custom-memcached")).expect("override"),
            "custom-memcached"
        );
        let long_override = "a".repeat(64);
        for invalid in ["UPPER", "-bad", "", long_override.as_str()] {
            let redis_error =
                redis_instance_identifier(&id, Some(invalid)).expect_err("invalid redis override");
            assert!(matches!(redis_error, EtherError::InvalidManifest(_)));
            assert!(redis_error
                .to_string()
                .contains("[services.redis].instance_identifier"));
            let memcached_error = memcached_instance_identifier(&id, Some(invalid))
                .expect_err("invalid memcached override");
            assert!(matches!(memcached_error, EtherError::InvalidManifest(_)));
            assert!(memcached_error
                .to_string()
                .contains("[services.memcached].instance_identifier"));
        }
    }

    fn request(engine: CacheEngine, port: u16, fallback: u16) -> CacheProvisionRequest {
        CacheProvisionRequest {
            service: engine.service_name().to_string(),
            instance_identifier: "ether-sbx-1-redis".to_string(),
            engine,
            engine_version: engine.default_engine_version().to_string(),
            node_type: "cache.t3.micro".to_string(),
            port,
            auth_token: None,
            local_dummy_credentials: true,
            transit_encryption_enabled: false,
            cluster_mode: false,
            num_node_groups: 1,
            replicas_per_node_group: 0,
            num_cache_nodes: 1,
            elasticache_base_port: fallback,
            fallback_host_port: fallback,
            timeout_ms: 1000,
        }
    }

    fn instance(
        engine: CacheEngine,
        endpoints: Vec<CacheEndpoint>,
        configuration_endpoint: Option<CacheEndpoint>,
        cluster_mode: bool,
    ) -> CacheInstance {
        CacheInstance {
            instance_identifier: "ether-sbx-1-redis".to_string(),
            engine,
            engine_version: engine.default_engine_version().to_string(),
            node_type: "cache.t3.micro".to_string(),
            status: "available".to_string(),
            auth_token_enabled: false,
            transit_encryption_enabled: false,
            cluster_mode,
            endpoints,
            configuration_endpoint,
            arn: None,
            num_node_groups: if cluster_mode { 3 } else { 1 },
            replicas_per_node_group: 0,
            num_cache_nodes: 1,
        }
    }

    #[test]
    fn cache_endpoint_resolution_covers_published_ports_fallback_and_cluster_mode() {
        let redis_request = request(CacheEngine::Redis, 6379, 16379);
        let standalone = instance(
            CacheEngine::Redis,
            vec![CacheEndpoint::new("cache-internal", 6379)],
            None,
            false,
        );
        let resolved = standalone
            .resolve_endpoints(&redis_request, &[])
            .expect("fallback");
        assert_eq!(resolved.primary, CacheEndpoint::new("127.0.0.1", 16379));
        assert_eq!(resolved.endpoints, vec![resolved.primary.clone()]);
        assert!(resolved.cluster_endpoints.is_empty());

        let published = standalone
            .resolve_endpoints(&redis_request, &[PortBinding::new(6379, 16385)])
            .expect("published");
        assert_eq!(published.primary, CacheEndpoint::new("127.0.0.1", 16385));

        let loopback = instance(
            CacheEngine::Redis,
            vec![CacheEndpoint::new("127.0.0.1", 16390)],
            None,
            false,
        );
        assert_eq!(
            loopback
                .resolve_endpoints(&redis_request, &[])
                .expect("loopback")
                .primary,
            CacheEndpoint::new("127.0.0.1", 16390)
        );

        let memcached_request = request(CacheEngine::Memcached, 11211, 16380);
        let memcached = instance(
            CacheEngine::Memcached,
            vec![CacheEndpoint::new("memcached-internal", 11211)],
            None,
            false,
        );
        assert_eq!(
            memcached
                .resolve_endpoints(&memcached_request, &[])
                .expect("memcached")
                .primary,
            CacheEndpoint::new("127.0.0.1", 16380)
        );

        let duplicate = instance(
            CacheEngine::Memcached,
            vec![
                CacheEndpoint::new("memcached-internal", 11211),
                CacheEndpoint::new("memcached-internal", 11211),
            ],
            None,
            false,
        );
        assert_eq!(
            duplicate
                .resolve_endpoints(&memcached_request, &[])
                .expect("dedupe")
                .endpoints
                .len(),
            1
        );

        let mut cluster_request = request(CacheEngine::Redis, 6379, 16545);
        cluster_request.cluster_mode = true;
        cluster_request.num_node_groups = 3;
        let cluster = instance(
            CacheEngine::Redis,
            vec![
                CacheEndpoint::new("172.18.0.11", 6379),
                CacheEndpoint::new("172.18.0.12", 6379),
                CacheEndpoint::new("172.18.0.13", 6379),
            ],
            Some(CacheEndpoint::new("172.18.0.10", 6379)),
            true,
        );
        let resolved = cluster
            .resolve_endpoints(&cluster_request, &[])
            .expect("cluster");
        assert_eq!(resolved.primary, CacheEndpoint::new("172.18.0.10", 6379));
        assert_eq!(
            resolved
                .cluster_endpoints
                .iter()
                .map(CacheEndpoint::authority)
                .collect::<Vec<_>>(),
            vec![
                "172.18.0.11:6379".to_string(),
                "172.18.0.12:6379".to_string(),
                "172.18.0.13:6379".to_string(),
            ]
        );
        assert_eq!(resolved.endpoints, resolved.cluster_endpoints);

        for (broken, request) in [
            (
                instance(
                    CacheEngine::Redis,
                    vec![CacheEndpoint::new("", 6379)],
                    None,
                    false,
                ),
                redis_request.clone(),
            ),
            (
                instance(
                    CacheEngine::Redis,
                    vec![CacheEndpoint::new("cache-internal", 0)],
                    None,
                    false,
                ),
                redis_request.clone(),
            ),
            (
                instance(CacheEngine::Redis, Vec::new(), None, false),
                redis_request.clone(),
            ),
            (
                instance(
                    CacheEngine::Redis,
                    vec![CacheEndpoint::new("172.18.0.11", 6379)],
                    None,
                    true,
                ),
                cluster_request,
            ),
        ] {
            let error = broken
                .resolve_endpoints(&request, &[])
                .expect_err("broken endpoints must fail");
            assert!(matches!(error, EtherError::Runtime(_)), "{error:?}");
            assert!(error.to_string().contains("ether-sbx-1-redis"), "{error}");
        }
    }
}
