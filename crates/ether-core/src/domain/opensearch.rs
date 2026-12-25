use super::{EtherError, SandboxId};

pub const DEFAULT_OPENSEARCH_ENGINE_VERSION: &str = "OpenSearch_2.15";
pub const DEFAULT_OPENSEARCH_INSTANCE_TYPE: &str = "t3.small.search";
pub const DEFAULT_OPENSEARCH_INSTANCE_COUNT: u16 = 1;
pub const MAX_OPENSEARCH_DOMAIN_NAME_LEN: usize = 28;
pub const MAX_OPENSEARCH_INSTANCE_COUNT: u16 = 10;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpensearchConfig {
    enabled: bool,
    domain_name: Option<String>,
    engine_version: String,
    instance_type: String,
    instance_count: u16,
    dashboards: bool,
}

impl OpensearchConfig {
    pub fn new(
        enabled: bool,
        domain_name: Option<String>,
        dashboards: bool,
    ) -> Result<Self, EtherError> {
        Self::from_parts(enabled, domain_name, None, None, None, dashboards)
    }

    pub fn from_parts(
        enabled: bool,
        domain_name: Option<String>,
        engine_version: Option<String>,
        instance_type: Option<String>,
        instance_count: Option<i64>,
        dashboards: bool,
    ) -> Result<Self, EtherError> {
        let domain_name = match domain_name {
            Some(raw) => {
                let trimmed = raw.trim().to_string();
                validate_domain_name("[services.opensearch].domain_name", &trimmed)?;
                Some(trimmed)
            }
            None => None,
        };
        let engine_version = match engine_version {
            Some(raw) => {
                let trimmed = raw.trim().to_string();
                validate_engine_version("[services.opensearch].engine_version", &trimmed)?;
                trimmed
            }
            None => DEFAULT_OPENSEARCH_ENGINE_VERSION.to_string(),
        };
        let instance_type = match instance_type {
            Some(raw) => {
                let trimmed = raw.trim().to_string();
                validate_instance_type("[services.opensearch].instance_type", &trimmed)?;
                trimmed
            }
            None => DEFAULT_OPENSEARCH_INSTANCE_TYPE.to_string(),
        };
        let instance_count = match instance_count {
            Some(value) => {
                if !(1..=i64::from(MAX_OPENSEARCH_INSTANCE_COUNT)).contains(&value) {
                    return Err(EtherError::InvalidManifest(format!(
                        "[services.opensearch].instance_count must be in range 1..={MAX_OPENSEARCH_INSTANCE_COUNT} (got {value})"
                    )));
                }
                value as u16
            }
            None => DEFAULT_OPENSEARCH_INSTANCE_COUNT,
        };
        Ok(Self {
            enabled,
            domain_name,
            engine_version,
            instance_type,
            instance_count,
            dashboards,
        })
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    pub fn domain_name(&self) -> Option<&str> {
        self.domain_name.as_deref()
    }

    pub fn engine_version(&self) -> &str {
        &self.engine_version
    }

    pub fn instance_type(&self) -> &str {
        &self.instance_type
    }

    pub fn instance_count(&self) -> u16 {
        self.instance_count
    }

    pub fn dashboards(&self) -> bool {
        self.dashboards
    }
}

fn validate_domain_name(field: &str, name: &str) -> Result<(), EtherError> {
    let valid_len = name.len() >= 3 && name.len() <= MAX_OPENSEARCH_DOMAIN_NAME_LEN;
    let mut chars = name.chars();
    let valid_first = chars.next().is_some_and(|ch| ch.is_ascii_lowercase());
    let valid_rest = chars.all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-');
    if !valid_len || !valid_first || !valid_rest {
        return Err(EtherError::InvalidManifest(format!(
            "{field} must match ^[a-z][a-z0-9-]{{2,27}}$ (got {name:?})"
        )));
    }
    Ok(())
}

fn validate_engine_version(field: &str, version: &str) -> Result<(), EtherError> {
    let Some(rest) = version.strip_prefix("OpenSearch_") else {
        return Err(EtherError::InvalidManifest(format!(
            "{field} must look like OpenSearch_<major>.<minor> (got {version:?})"
        )));
    };
    let mut parts = rest.split('.');
    let major = parts.next().unwrap_or_default();
    let minor = parts.next().unwrap_or_default();
    let extra = parts.next();
    let valid = !major.is_empty()
        && !minor.is_empty()
        && extra.is_none()
        && major.bytes().all(|byte| byte.is_ascii_digit())
        && minor.bytes().all(|byte| byte.is_ascii_digit());
    if !valid {
        return Err(EtherError::InvalidManifest(format!(
            "{field} must look like OpenSearch_<major>.<minor> (got {version:?})"
        )));
    }
    Ok(())
}

fn validate_instance_type(field: &str, value: &str) -> Result<(), EtherError> {
    if value.is_empty()
        || value.len() > 64
        || value
            .chars()
            .any(|ch| ch.is_whitespace() || ch.is_control())
    {
        return Err(EtherError::InvalidManifest(format!(
            "{field} must be 1..=64 non-whitespace characters (got {value:?})"
        )));
    }
    Ok(())
}

fn fnv1a_32(bytes: &[u8]) -> u32 {
    let mut hash: u32 = 0x811c_9dc5;
    for byte in bytes {
        hash ^= u32::from(*byte);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    hash
}

fn normalized_sandbox(sandbox_id: &SandboxId) -> String {
    sandbox_id.as_str().to_ascii_lowercase().replace('_', "-")
}

pub fn opensearch_domain_name(
    sandbox_id: &SandboxId,
    override_name: Option<&str>,
) -> Result<String, EtherError> {
    if let Some(raw) = override_name {
        let trimmed = raw.trim().to_string();
        validate_domain_name("[services.opensearch].domain_name", &trimmed)?;
        return Ok(trimmed);
    }
    let full = format!("ether-{}-search", normalized_sandbox(sandbox_id));
    if full.len() <= MAX_OPENSEARCH_DOMAIN_NAME_LEN {
        return Ok(full);
    }
    let hash = fnv1a_32(sandbox_id.as_str().as_bytes());
    let suffix = format!("-{hash:08x}");
    let mut keep = MAX_OPENSEARCH_DOMAIN_NAME_LEN.saturating_sub(suffix.len());
    while keep > 0 && full.as_bytes().get(keep - 1) == Some(&b'-') {
        keep -= 1;
    }
    Ok(format!("{}{}", &full[..keep], suffix))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpensearchProvisionRequest {
    pub domain_name: String,
    pub engine_version: String,
    pub instance_type: String,
    pub instance_count: u16,
    pub dashboards: bool,
    pub timeout_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpensearchDomain {
    pub domain_name: String,
    pub engine_version: String,
    pub instance_type: String,
    pub instance_count: u16,
    pub endpoint: Option<String>,
    pub dashboard_endpoint: Option<String>,
    pub arn: Option<String>,
    pub processing: bool,
    pub domain_processing_status: Option<String>,
    pub status: String,
}

impl OpensearchDomain {
    pub fn is_available(&self) -> bool {
        self.status == "available"
            && self
                .endpoint
                .as_deref()
                .is_some_and(|endpoint| !endpoint.trim().is_empty())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpensearchDomainRecord {
    pub domain_name: String,
    pub engine_version: String,
    pub instance_type: String,
    pub instance_count: u16,
    pub endpoint_url: String,
    pub dashboards_url: Option<String>,
    pub endpoint: Option<String>,
    pub dashboard_endpoint: Option<String>,
    pub arn: Option<String>,
    pub status: String,
    pub nested_container_name: Option<String>,
}

impl OpensearchDomainRecord {
    pub fn from_instance(
        request: &OpensearchProvisionRequest,
        instance: &OpensearchDomain,
        endpoint_url: impl Into<String>,
        dashboards_url: Option<String>,
        nested_container_name: Option<String>,
    ) -> Self {
        Self {
            domain_name: if instance.domain_name.is_empty() {
                request.domain_name.clone()
            } else {
                instance.domain_name.clone()
            },
            engine_version: if instance.engine_version.is_empty() {
                request.engine_version.clone()
            } else {
                instance.engine_version.clone()
            },
            instance_type: if instance.instance_type.is_empty() {
                request.instance_type.clone()
            } else {
                instance.instance_type.clone()
            },
            instance_count: if instance.instance_count == 0 {
                request.instance_count
            } else {
                instance.instance_count
            },
            endpoint_url: endpoint_url.into(),
            dashboards_url,
            endpoint: instance.endpoint.clone(),
            dashboard_endpoint: instance.dashboard_endpoint.clone(),
            arn: instance.arn.clone(),
            status: if instance.status.is_empty() {
                "available".to_string()
            } else {
                instance.status.clone()
            },
            nested_container_name,
        }
    }

    pub fn is_available(&self) -> bool {
        self.status == "available" && !self.endpoint_url.is_empty()
    }

    pub fn mark_deleted(&mut self) {
        self.status = "deleted".to_string();
    }

    pub fn mark_failed(&mut self) {
        self.status = "failed".to_string();
    }

    pub fn status_report(&self) -> OpensearchStatusReport {
        OpensearchStatusReport {
            domain_name: self.domain_name.clone(),
            engine_version: self.engine_version.clone(),
            instance_type: self.instance_type.clone(),
            instance_count: self.instance_count,
            endpoint_url: self.endpoint_url.clone(),
            dashboards_url: self.dashboards_url.clone(),
            endpoint: self.endpoint.clone(),
            dashboard_endpoint: self.dashboard_endpoint.clone(),
            arn: self.arn.clone(),
            status: self.status.clone(),
            available: self.is_available(),
        }
    }

    pub fn event_detail_json(&self) -> String {
        let mut out = String::new();
        out.push_str("{\"domain_name\":");
        push_json_string(&mut out, &self.domain_name);
        out.push_str(",\"endpoint_url\":");
        push_json_string(&mut out, &self.endpoint_url);
        out.push_str(",\"dashboards_url\":");
        match &self.dashboards_url {
            Some(url) => push_json_string(&mut out, url),
            None => out.push_str("null"),
        }
        out.push('}');
        out
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpensearchStatusReport {
    pub domain_name: String,
    pub engine_version: String,
    pub instance_type: String,
    pub instance_count: u16,
    pub endpoint_url: String,
    pub dashboards_url: Option<String>,
    pub endpoint: Option<String>,
    pub dashboard_endpoint: Option<String>,
    pub arn: Option<String>,
    pub status: String,
    pub available: bool,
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

    fn invalid<T>(result: Result<T, EtherError>, token: &str) {
        let error = match result {
            Ok(_) => panic!("must reject"),
            Err(error) => error,
        };
        assert!(matches!(error, EtherError::InvalidManifest(_)), "{error:?}");
        assert!(error.to_string().contains(token), "{error}");
    }

    #[test]
    fn opensearch_config_defaults_validation_and_deterministic_name() {
        assert_eq!(DEFAULT_OPENSEARCH_ENGINE_VERSION, "OpenSearch_2.15");
        assert_eq!(DEFAULT_OPENSEARCH_INSTANCE_TYPE, "t3.small.search");
        assert_eq!(DEFAULT_OPENSEARCH_INSTANCE_COUNT, 1);

        let id = SandboxId::new("sbx-1").expect("sandbox id");
        assert_eq!(
            opensearch_domain_name(&id, None).expect("name"),
            "ether-sbx-1-search"
        );
        assert_eq!(
            opensearch_domain_name(&id, Some(" custom-search ")).expect("override"),
            "custom-search"
        );
        let long_id = SandboxId::new("a".repeat(80)).expect("long id");
        let long_name = opensearch_domain_name(&long_id, None).expect("long name");
        assert!(
            long_name.len() <= MAX_OPENSEARCH_DOMAIN_NAME_LEN,
            "{long_name}"
        );
        assert!(long_name.starts_with("ether-"), "{long_name}");
        let suffix = long_name.rsplit('-').next().expect("suffix");
        assert_eq!(suffix.len(), 8, "{long_name}");
        assert!(suffix.bytes().all(|byte| byte.is_ascii_hexdigit()));
        let long_name_lower = long_name
            .as_bytes()
            .iter()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || *byte == b'-');
        assert!(long_name_lower, "{long_name}");
        assert_eq!(
            opensearch_domain_name(&long_id, None).expect("repeat"),
            long_name
        );

        for invalid_name in [
            "",
            "A",
            "ab",
            "Bad-Name",
            "-search",
            "1search",
            &"a".repeat(29),
        ] {
            invalid(
                opensearch_domain_name(&id, Some(invalid_name)),
                "[services.opensearch].domain_name",
            );
        }
        for bad_version in [
            "",
            "2.15",
            "Elasticsearch_7.10",
            "OpenSearch_2",
            "OpenSearch_x.y",
        ] {
            invalid(
                OpensearchConfig::from_parts(
                    true,
                    None,
                    Some(bad_version.to_string()),
                    None,
                    None,
                    false,
                ),
                "[services.opensearch].engine_version",
            );
        }
        for bad_count in [0, 11, -1] {
            invalid(
                OpensearchConfig::from_parts(true, None, None, None, Some(bad_count), false),
                "[services.opensearch].instance_count",
            );
        }
        invalid(
            OpensearchConfig::from_parts(
                true,
                None,
                None,
                Some("bad type".to_string()),
                None,
                false,
            ),
            "[services.opensearch].instance_type",
        );

        let config = OpensearchConfig::from_parts(
            true,
            Some("ether-sbx-1-search".to_string()),
            Some("OpenSearch_2.15".to_string()),
            Some("t3.small.search".to_string()),
            Some(2),
            true,
        )
        .expect("config");
        assert!(config.enabled());
        assert_eq!(config.domain_name(), Some("ether-sbx-1-search"));
        assert_eq!(config.engine_version(), "OpenSearch_2.15");
        assert_eq!(config.instance_type(), "t3.small.search");
        assert_eq!(config.instance_count(), 2);
        assert!(config.dashboards());

        let request = OpensearchProvisionRequest {
            domain_name: "ether-sbx-1-search".to_string(),
            engine_version: "OpenSearch_2.15".to_string(),
            instance_type: "t3.small.search".to_string(),
            instance_count: 1,
            dashboards: true,
            timeout_ms: 1000,
        };
        let instance = OpensearchDomain {
            domain_name: "ether-sbx-1-search".to_string(),
            engine_version: "OpenSearch_2.15".to_string(),
            instance_type: "t3.small.search".to_string(),
            instance_count: 1,
            endpoint: Some("127.0.0.1:9200".to_string()),
            dashboard_endpoint: Some("127.0.0.1:5601".to_string()),
            arn: Some("arn:aws:es:us-east-1:000000000000:domain/ether-sbx-1-search".to_string()),
            processing: false,
            domain_processing_status: Some("Active".to_string()),
            status: "available".to_string(),
        };
        let mut record = OpensearchDomainRecord::from_instance(
            &request,
            &instance,
            "http://127.0.0.1:14571",
            Some("http://127.0.0.1:15601".to_string()),
            None,
        );
        assert!(record.is_available());
        assert_eq!(
            record.event_detail_json(),
            "{\"domain_name\":\"ether-sbx-1-search\",\"endpoint_url\":\"http://127.0.0.1:14571\",\"dashboards_url\":\"http://127.0.0.1:15601\"}"
        );
        let report = record.status_report();
        assert!(report.available);
        record.mark_deleted();
        assert_eq!(record.status, "deleted");
        assert!(!record.is_available());
        record.mark_failed();
        assert_eq!(record.status, "failed");
    }
}
