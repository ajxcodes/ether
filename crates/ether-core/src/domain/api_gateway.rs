use super::{EtherError, LambdaConfig, SandboxId};

pub const DEFAULT_API_GATEWAY_STAGE_NAME: &str = "$default";
pub const API_GATEWAY_METHODS: [&str; 8] = [
    "GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS", "ANY",
];

fn validate_route_method(raw: &str) -> Result<String, EtherError> {
    let method = raw.trim().to_ascii_uppercase();
    if !API_GATEWAY_METHODS.contains(&method.as_str()) {
        return Err(EtherError::InvalidManifest(format!(
            "[services.api_gateway.routes].route_key method must be GET, POST, PUT, PATCH, DELETE, HEAD, OPTIONS, or ANY (got {raw:?})"
        )));
    }
    Ok(method)
}

fn validate_route_key(raw: &str) -> Result<String, EtherError> {
    let trimmed = raw.trim();
    if trimmed == "$default" {
        return Ok(trimmed.to_string());
    }
    let Some((method, path)) = trimmed.split_once(' ') else {
        return Err(EtherError::InvalidManifest(format!(
            "[services.api_gateway.routes].route_key must be \"$default\" or \"<METHOD> <path>\" (got {raw:?})"
        )));
    };
    let method = validate_route_method(method)?;
    let path = path.trim();
    if !path.starts_with('/')
        || path.len() > 512
        || path.chars().any(|ch| ch.is_whitespace() || ch.is_control())
    {
        return Err(EtherError::InvalidManifest(format!(
            "[services.api_gateway.routes].route_key path must start with '/' and contain no whitespace (got {raw:?})"
        )));
    }
    Ok(format!("{method} {path}"))
}

fn validate_stage_name(raw: &str) -> Result<String, EtherError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 128 {
        return Err(EtherError::InvalidManifest(
            "[services.api_gateway].stage_name must be 1..=128 characters".to_string(),
        ));
    }
    if !trimmed
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '$'))
    {
        return Err(EtherError::InvalidManifest(format!(
            "[services.api_gateway].stage_name must contain only ASCII letters, digits, '_', '-', or '$' (got {raw:?})"
        )));
    }
    Ok(trimmed.to_string())
}

fn validate_gateway_name(raw: &str) -> Result<String, EtherError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 128 || trimmed.chars().any(|ch| ch.is_control()) {
        return Err(EtherError::InvalidManifest(
            "[services.api_gateway].name must be 1..=128 non-control characters".to_string(),
        ));
    }
    Ok(trimmed.to_string())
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

pub fn api_gateway_id(sandbox_id: &SandboxId) -> String {
    format!("{:08x}", fnv1a_32(sandbox_id.as_str().as_bytes()))
}

pub fn api_gateway_name(
    sandbox_id: &SandboxId,
    override_name: Option<&str>,
) -> Result<String, EtherError> {
    if let Some(raw) = override_name {
        return validate_gateway_name(raw);
    }
    Ok(format!("ether-{}-api", normalized_sandbox(sandbox_id)))
}

pub fn api_gateway_base_url(ministack_port: u16, api_id: &str, stage_name: &str) -> String {
    format!("http://localhost:{ministack_port}/_aws/execute-api/{api_id}/{stage_name}")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiGatewayRouteConfig {
    route_key: String,
    lambda: Option<String>,
    uri: Option<String>,
    integration_type: String,
    integration_method: String,
    payload_format_version: String,
}

impl ApiGatewayRouteConfig {
    #[allow(clippy::too_many_arguments)]
    pub fn from_parts(
        route_key: impl Into<String>,
        lambda: Option<String>,
        uri: Option<String>,
        integration_type: Option<String>,
        integration_method: Option<String>,
        payload_format_version: Option<String>,
    ) -> Result<Self, EtherError> {
        let route_key = validate_route_key(&route_key.into())?;
        let lambda = match lambda {
            Some(raw) => {
                let trimmed = raw.trim().to_string();
                if trimmed.is_empty() {
                    return Err(EtherError::InvalidManifest(format!(
                        "[services.api_gateway.routes[{route_key}]].lambda must not be empty when provided"
                    )));
                }
                Some(trimmed)
            }
            None => None,
        };
        let uri = match uri {
            Some(raw) => {
                let trimmed = raw.trim().to_string();
                if !(trimmed.starts_with("http://") || trimmed.starts_with("https://"))
                    || trimmed.len() <= "http://".len()
                {
                    return Err(EtherError::InvalidManifest(format!(
                        "[services.api_gateway.routes[{route_key}]].uri must be an http:// or https:// URL"
                    )));
                }
                Some(trimmed)
            }
            None => None,
        };
        match (&lambda, &uri) {
            (Some(_), Some(_)) | (None, None) => {
                return Err(EtherError::InvalidManifest(format!(
                "[services.api_gateway.routes[{route_key}]] must set exactly one of lambda or uri"
            )))
            }
            _ => {}
        }
        let default_integration_type = if lambda.is_some() {
            "AWS_PROXY"
        } else {
            "HTTP_PROXY"
        };
        let integration_type = match integration_type {
            Some(raw) => {
                let trimmed = raw.trim().to_ascii_uppercase();
                if trimmed != "AWS_PROXY" && trimmed != "HTTP_PROXY" {
                    return Err(EtherError::InvalidManifest(format!(
                        "[services.api_gateway.routes[{route_key}]].integration_type must be AWS_PROXY or HTTP_PROXY (got {raw:?})"
                    )));
                }
                trimmed
            }
            None => default_integration_type.to_string(),
        };
        if lambda.is_some() && integration_type != "AWS_PROXY" {
            return Err(EtherError::InvalidManifest(format!(
                "[services.api_gateway.routes[{route_key}]].integration_type must be AWS_PROXY for lambda routes"
            )));
        }
        if uri.is_some() && integration_type != "HTTP_PROXY" {
            return Err(EtherError::InvalidManifest(format!(
                "[services.api_gateway.routes[{route_key}]].integration_type must be HTTP_PROXY for uri routes"
            )));
        }
        let integration_method = match integration_method {
            Some(raw) => validate_route_method(&raw)?,
            None => {
                if lambda.is_some() {
                    "POST".to_string()
                } else {
                    "ANY".to_string()
                }
            }
        };
        let payload_format_version = match payload_format_version {
            Some(raw) => {
                let trimmed = raw.trim().to_string();
                if !matches!(trimmed.as_str(), "1.0" | "2.0") {
                    return Err(EtherError::InvalidManifest(format!(
                        "[services.api_gateway.routes[{route_key}]].payload_format_version must be \"1.0\" or \"2.0\" (got {raw:?})"
                    )));
                }
                trimmed
            }
            None => {
                if integration_type == "AWS_PROXY" {
                    "2.0".to_string()
                } else {
                    "1.0".to_string()
                }
            }
        };
        Ok(Self {
            route_key,
            lambda,
            uri,
            integration_type,
            integration_method,
            payload_format_version,
        })
    }

    pub fn route_key(&self) -> &str {
        &self.route_key
    }

    pub fn lambda(&self) -> Option<&str> {
        self.lambda.as_deref()
    }

    pub fn uri(&self) -> Option<&str> {
        self.uri.as_deref()
    }

    pub fn integration_type(&self) -> &str {
        &self.integration_type
    }

    pub fn integration_method(&self) -> &str {
        &self.integration_method
    }

    pub fn payload_format_version(&self) -> &str {
        &self.payload_format_version
    }

    pub fn path(&self) -> String {
        if self.route_key == "$default" {
            return "/*".to_string();
        }
        self.route_key
            .split_once(' ')
            .map(|(_, path)| path.to_string())
            .unwrap_or_else(|| "/*".to_string())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiGatewayConfig {
    enabled: bool,
    name: Option<String>,
    stage_name: String,
    routes: Vec<ApiGatewayRouteConfig>,
}

impl ApiGatewayConfig {
    pub fn from_parts(
        enabled: bool,
        name: Option<String>,
        stage_name: Option<String>,
        mut routes: Vec<ApiGatewayRouteConfig>,
    ) -> Result<Self, EtherError> {
        let name = match name {
            Some(raw) => Some(validate_gateway_name(&raw)?),
            None => None,
        };
        let stage_name = match stage_name {
            Some(raw) => validate_stage_name(&raw)?,
            None => DEFAULT_API_GATEWAY_STAGE_NAME.to_string(),
        };
        let mut seen = std::collections::BTreeSet::new();
        for route in &routes {
            if !seen.insert(route.route_key().to_string()) {
                return Err(EtherError::InvalidManifest(format!(
                    "[services.api_gateway.routes] contains duplicate route_key {:?}",
                    route.route_key()
                )));
            }
        }
        routes.sort_by(|left, right| left.route_key().cmp(right.route_key()));
        Ok(Self {
            enabled,
            name,
            stage_name,
            routes,
        })
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    pub fn stage_name(&self) -> &str {
        &self.stage_name
    }

    pub fn routes(&self) -> &[ApiGatewayRouteConfig] {
        &self.routes
    }

    pub fn resolved_name(&self, sandbox_id: &SandboxId) -> Result<String, EtherError> {
        api_gateway_name(sandbox_id, self.name.as_deref())
    }

    pub fn validate_lambda_references(
        &self,
        lambda: Option<&LambdaConfig>,
    ) -> Result<(), EtherError> {
        for route in &self.routes {
            let Some(function_name) = route.lambda() else {
                continue;
            };
            let declared = lambda
                .filter(|config| config.enabled())
                .is_some_and(|config| {
                    config
                        .functions()
                        .iter()
                        .any(|function| function.name() == function_name)
                });
            if !declared {
                return Err(EtherError::InvalidManifest(format!(
                    "[services.api_gateway.routes[{}]].lambda references undeclared or disabled [services.lambda] function {:?}",
                    route.route_key(),
                    function_name
                )));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiGatewayProvisionRequest {
    pub api_id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiGatewayIntegrationRequest {
    pub api_id: String,
    pub integration_type: String,
    pub integration_uri: String,
    pub integration_method: String,
    pub payload_format_version: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiGatewayRouteRequest {
    pub api_id: String,
    pub route_key: String,
    pub target: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiGatewayApiInstance {
    pub api_id: String,
    pub name: String,
    pub api_endpoint: Option<String>,
    pub protocol_type: String,
    pub status: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiGatewayIntegrationInstance {
    pub integration_id: String,
    pub integration_type: String,
    pub integration_uri: String,
    pub integration_method: String,
    pub payload_format_version: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiGatewayRouteInstance {
    pub route_id: String,
    pub route_key: String,
    pub target: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiGatewayStageInstance {
    pub stage_name: String,
    pub deployment_id: Option<String>,
    pub status: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiGatewayRouteRecord {
    pub route_key: String,
    pub path: String,
    pub url: String,
    pub lambda: Option<String>,
    pub uri: Option<String>,
    pub integration_id: String,
    pub route_id: String,
    pub status: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiGatewayRecord {
    pub api_id: String,
    pub name: String,
    pub stage_name: String,
    pub base_url: String,
    pub api_endpoint: Option<String>,
    pub routes: Vec<ApiGatewayRouteRecord>,
    pub status: String,
}

impl ApiGatewayRecord {
    pub fn is_available(&self) -> bool {
        self.status == "available" && !self.api_id.is_empty() && !self.base_url.is_empty()
    }

    pub fn mark_deleted(&mut self) {
        self.status = "deleted".to_string();
    }

    pub fn mark_failed(&mut self) {
        self.status = "failed".to_string();
    }

    pub fn event_detail_json(&self) -> String {
        let mut out = String::from("{\"api_id\":");
        push_json_string(&mut out, &self.api_id);
        out.push_str(",\"base_url\":");
        push_json_string(&mut out, &self.base_url);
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
    use crate::domain::LambdaFunctionConfig;
    use std::collections::BTreeMap;

    fn invalid<T>(result: Result<T, EtherError>, token: &str) {
        let error = match result {
            Ok(_) => panic!("must reject"),
            Err(error) => error,
        };
        assert!(matches!(error, EtherError::InvalidManifest(_)), "{error:?}");
        assert!(error.to_string().contains(token), "{error}");
    }

    fn route(
        route_key: &str,
        lambda: Option<&str>,
        uri: Option<&str>,
    ) -> Result<ApiGatewayRouteConfig, EtherError> {
        ApiGatewayRouteConfig::from_parts(
            route_key,
            lambda.map(str::to_string),
            uri.map(str::to_string),
            None,
            None,
            None,
        )
    }

    fn lambda_config(name: &str) -> LambdaConfig {
        let function = LambdaFunctionConfig::from_parts(
            name,
            Some("python3.12".to_string()),
            Some("index.handler".to_string()),
            Some("def handler(event, context):\n    return 'ok'\n".to_string()),
            None,
            None,
            None,
            None,
            BTreeMap::new(),
            None,
            true,
        )
        .expect("function");
        LambdaConfig::new(true, false, vec![function]).expect("lambda config")
    }

    #[test]
    fn api_gateway_validates_routes_lambda_references_and_deterministic_id() {
        let id = SandboxId::new("sbx-1").expect("sandbox id");
        let api_id = api_gateway_id(&id);
        assert_eq!(api_id.len(), 8);
        assert!(api_id.bytes().all(|byte| byte.is_ascii_hexdigit()));
        assert_eq!(api_gateway_id(&id), api_id);
        assert_eq!(
            api_gateway_name(&id, None).expect("name"),
            "ether-sbx-1-api"
        );
        assert_eq!(
            api_gateway_name(&id, Some(" custom-api ")).expect("override"),
            "custom-api"
        );

        let default_route = route("$default", Some("echo"), None).expect("default route");
        assert_eq!(default_route.path(), "/*");
        assert_eq!(default_route.integration_type(), "AWS_PROXY");
        assert_eq!(default_route.integration_method(), "POST");
        assert_eq!(default_route.payload_format_version(), "2.0");

        let hello = route("GET /hello", Some("echo"), None).expect("route");
        assert_eq!(hello.path(), "/hello");
        let http_route =
            route("post /items", None, Some("https://example.invalid/items")).expect("http route");
        assert_eq!(http_route.route_key(), "POST /items");
        assert_eq!(http_route.integration_type(), "HTTP_PROXY");
        assert_eq!(http_route.integration_method(), "ANY");
        assert_eq!(http_route.payload_format_version(), "1.0");

        let explicit = ApiGatewayRouteConfig::from_parts(
            "GET /explicit",
            None,
            Some("http://example.invalid".to_string()),
            Some("HTTP_PROXY".to_string()),
            Some("GET".to_string()),
            Some("2.0".to_string()),
        )
        .expect("explicit");
        assert_eq!(explicit.integration_method(), "GET");
        assert_eq!(explicit.payload_format_version(), "2.0");

        for (bad_key, token) in [
            ("GET", "route_key"),
            ("BAD /hello", "method"),
            ("GET hello", "path"),
            ("GET /hello world", "path"),
            ("$bogus", "route_key"),
        ] {
            invalid(route(bad_key, Some("echo"), None), token);
        }
        invalid(route("GET /hello", None, None), "exactly one");
        invalid(
            route("GET /hello", Some("echo"), Some("https://example.invalid")),
            "exactly one",
        );
        invalid(
            ApiGatewayRouteConfig::from_parts(
                "GET /hello",
                Some("echo".to_string()),
                None,
                Some("HTTP_PROXY".to_string()),
                None,
                None,
            ),
            "integration_type",
        );
        invalid(
            ApiGatewayRouteConfig::from_parts(
                "GET /hello",
                None,
                Some("ftp://example.invalid".to_string()),
                None,
                None,
                None,
            ),
            "uri",
        );
        invalid(
            ApiGatewayRouteConfig::from_parts(
                "GET /hello",
                Some("echo".to_string()),
                None,
                None,
                None,
                Some("3.0".to_string()),
            ),
            "payload_format_version",
        );

        let config = ApiGatewayConfig::from_parts(
            true,
            Some("ether-sbx-1-api".to_string()),
            Some("dev".to_string()),
            vec![
                route("GET /zeta", Some("echo"), None).expect("zeta"),
                route("GET /alpha", Some("echo"), None).expect("alpha"),
                http_route.clone(),
            ],
        )
        .expect("api config");
        assert!(config.enabled());
        assert_eq!(config.name(), Some("ether-sbx-1-api"));
        assert_eq!(config.stage_name(), "dev");
        assert_eq!(
            config
                .routes()
                .iter()
                .map(ApiGatewayRouteConfig::route_key)
                .collect::<Vec<_>>(),
            vec!["GET /alpha", "GET /zeta", "POST /items"]
        );
        assert_eq!(
            config.resolved_name(&id).expect("resolved name"),
            "ether-sbx-1-api"
        );
        let default_stage =
            ApiGatewayConfig::from_parts(true, None, None, Vec::new()).expect("default stage");
        assert_eq!(default_stage.stage_name(), "$default");

        invalid(
            ApiGatewayConfig::from_parts(true, None, Some("bad stage".to_string()), Vec::new()),
            "stage_name",
        );
        invalid(
            ApiGatewayConfig::from_parts(
                true,
                None,
                None,
                vec![
                    route("GET /a", Some("echo"), None).expect("a"),
                    route("GET /a", Some("echo"), None).expect("b"),
                ],
            ),
            "duplicate",
        );

        let declared = lambda_config("echo");
        config
            .validate_lambda_references(Some(&declared))
            .expect("declared lambda references");
        let undeclared = lambda_config("other");
        invalid(
            config.validate_lambda_references(Some(&undeclared)),
            "undeclared",
        );
        invalid(config.validate_lambda_references(None), "undeclared");
        let disabled = LambdaConfig::new(false, false, declared.functions().to_vec())
            .expect("disabled lambda");
        invalid(
            config.validate_lambda_references(Some(&disabled)),
            "undeclared",
        );

        let record = ApiGatewayRecord {
            api_id: api_id.clone(),
            name: "ether-sbx-1-api".to_string(),
            stage_name: "dev".to_string(),
            base_url: format!("http://localhost:4566/_aws/execute-api/{api_id}/dev"),
            api_endpoint: Some("http://localhost:4566".to_string()),
            routes: vec![ApiGatewayRouteRecord {
                route_key: "GET /hello".to_string(),
                path: "/hello".to_string(),
                url: format!("http://localhost:4566/_aws/execute-api/{api_id}/dev/hello"),
                lambda: Some("echo".to_string()),
                uri: None,
                integration_id: "integ-1".to_string(),
                route_id: "route-1".to_string(),
                status: "available".to_string(),
            }],
            status: "available".to_string(),
        };
        assert!(record.is_available());
        assert_eq!(api_gateway_base_url(4566, &api_id, "dev"), record.base_url);
        assert!(record.event_detail_json().contains(&api_id));
        let mut record = record;
        record.mark_deleted();
        assert_eq!(record.status, "deleted");
        assert!(!record.is_available());
        record.mark_failed();
        assert_eq!(record.status, "failed");
    }
}
