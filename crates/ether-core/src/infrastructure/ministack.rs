use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::thread;
use std::time::{Duration, Instant};

use crate::domain::{
    CacheEndpoint, CacheEngine, CacheInstance, CacheProvisionRequest, DatabaseEngine, EtherError,
    ExecuteSqlRequest, RdsInstance, RdsProvisionRequest,
};
use crate::infrastructure::socket::decode_response;
use crate::ports::CloudProvisioner;

const BACKOFF_BASE_MS: u64 = 25;
const BACKOFF_CAP_MS: u64 = 500;

#[derive(Debug, Clone, PartialEq, Eq)]
struct HttpResponse {
    status: u16,
    body: String,
}

fn parse_endpoint(endpoint_url: &str) -> Result<SocketAddr, EtherError> {
    let rest = endpoint_url.strip_prefix("http://").ok_or_else(|| {
        EtherError::Runtime(format!(
            "unsupported ministack endpoint url: {endpoint_url}"
        ))
    })?;
    let authority = rest.split('/').next().unwrap_or(rest);
    let (host, port_text) = authority.rsplit_once(':').ok_or_else(|| {
        EtherError::Runtime(format!(
            "ministack endpoint must include a port: {endpoint_url}"
        ))
    })?;
    if host != "localhost" && host != "127.0.0.1" {
        return Err(EtherError::Runtime(format!(
            "ministack endpoint must target localhost: {endpoint_url}"
        )));
    }
    let port = port_text.parse::<u16>().map_err(|_| {
        EtherError::Runtime(format!("invalid ministack endpoint port: {port_text}"))
    })?;
    format!("127.0.0.1:{port}")
        .parse::<SocketAddr>()
        .map_err(|error| EtherError::Runtime(error.to_string()))
}

const DEFAULT_IO_TIMEOUT: Duration = Duration::from_millis(1000);
const RDS_REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

fn exchange(
    endpoint_url: &str,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &[u8],
) -> Result<HttpResponse, EtherError> {
    exchange_with_timeout(
        endpoint_url,
        method,
        path,
        headers,
        body,
        DEFAULT_IO_TIMEOUT,
    )
}

fn exchange_with_timeout(
    endpoint_url: &str,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &[u8],
    io_timeout: Duration,
) -> Result<HttpResponse, EtherError> {
    let addr = parse_endpoint(endpoint_url)?;
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_millis(500))
        .map_err(|error| EtherError::Runtime(format!("ministack request failed: {error}")))?;
    let _ = stream.set_read_timeout(Some(io_timeout));
    let _ = stream.set_write_timeout(Some(io_timeout));

    let mut request = format!(
        "{method} {path} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\nContent-Length: {}\r\n",
        addr,
        body.len()
    );
    for (name, value) in headers {
        request.push_str(&format!("{name}: {value}\r\n"));
    }
    request.push_str("\r\n");
    stream
        .write_all(request.as_bytes())
        .and_then(|_| stream.write_all(body))
        .and_then(|_| stream.flush())
        .map_err(|error| EtherError::Runtime(format!("ministack request failed: {error}")))?;

    let mut raw = Vec::new();
    let mut buffer = [0u8; 4096];
    loop {
        match stream.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => raw.extend_from_slice(&buffer[..read]),
            Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                if raw.is_empty() {
                    return Err(EtherError::Runtime(
                        "ministack response timed out".to_string(),
                    ));
                }
                break;
            }
            Err(error) => {
                return Err(EtherError::Runtime(format!(
                    "ministack response failed: {error}"
                )))
            }
        }
    }

    let response = decode_response(&raw).map_err(|error| {
        EtherError::Runtime(format!("invalid ministack HTTP response: {error}"))
    })?;
    Ok(HttpResponse {
        status: response.status().as_u16(),
        body: String::from_utf8_lossy(response.body()).into_owned(),
    })
}

const RDS_API_VERSION: &str = "2014-10-31";
const ELASTICACHE_API_VERSION: &str = "2015-02-02";

fn form_encode_component(value: &str) -> String {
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

fn form_encode_pairs(params: &[(&str, &str)]) -> String {
    let mut encoded = String::new();
    for (index, (key, value)) in params.iter().enumerate() {
        if index > 0 {
            encoded.push('&');
        }
        encoded.push_str(&form_encode_component(key));
        encoded.push('=');
        encoded.push_str(&form_encode_component(value));
    }
    encoded
}

fn rds_call(
    endpoint_url: &str,
    action: &str,
    params: &[(&str, &str)],
) -> Result<HttpResponse, EtherError> {
    let mut all_params: Vec<(&str, &str)> = Vec::with_capacity(params.len() + 2);
    all_params.push(("Action", action));
    all_params.push(("Version", RDS_API_VERSION));
    all_params.extend_from_slice(params);
    let body = form_encode_pairs(&all_params);
    exchange_with_timeout(
        endpoint_url,
        "POST",
        "/",
        &[("Content-Type", "application/x-www-form-urlencoded")],
        body.as_bytes(),
        RDS_REQUEST_TIMEOUT,
    )
    .map_err(|error| EtherError::Runtime(format!("ministack RDS {action} request failed: {error}")))
}

fn cache_call(
    endpoint_url: &str,
    action: &str,
    params: &[(&str, &str)],
) -> Result<HttpResponse, EtherError> {
    let mut all_params: Vec<(&str, &str)> = Vec::with_capacity(params.len() + 2);
    all_params.push(("Action", action));
    all_params.push(("Version", ELASTICACHE_API_VERSION));
    all_params.extend_from_slice(params);
    let body = form_encode_pairs(&all_params);
    exchange_with_timeout(
        endpoint_url,
        "POST",
        "/",
        &[("Content-Type", "application/x-www-form-urlencoded")],
        body.as_bytes(),
        RDS_REQUEST_TIMEOUT,
    )
    .map_err(|error| {
        EtherError::Runtime(format!(
            "ministack ElastiCache {action} request failed: {error}"
        ))
    })
}

fn xml_unescape(value: &str) -> String {
    value
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

fn find_open_tag(xml: &str, tag: &str, from: usize) -> Option<(usize, usize)> {
    let pattern = format!("<{tag}");
    let mut search = from;
    while search < xml.len() {
        let relative = xml[search..].find(&pattern)?;
        let start = search + relative;
        let after = start + pattern.len();
        let boundary = xml[after..].chars().next();
        if matches!(boundary, Some(ch) if ch == '>' || ch == '/' || ch.is_ascii_whitespace()) {
            let gt = after + xml[after..].find('>')?;
            if xml[start..gt].trim_end().ends_with('/') {
                search = gt + 1;
                continue;
            }
            return Some((start, gt + 1));
        }
        search = after;
    }
    None
}

fn extract_tag(xml: &str, tag: &str) -> Option<String> {
    let (_, content_start) = find_open_tag(xml, tag, 0)?;
    let close = format!("</{tag}>");
    let relative_end = xml[content_start..].find(&close)?;
    let raw = &xml[content_start..content_start + relative_end];
    Some(xml_unescape(raw.trim()))
}

fn extract_tag_blocks(xml: &str, tag: &str) -> Vec<String> {
    let close = format!("</{tag}>");
    let mut blocks = Vec::new();
    let mut cursor = 0usize;
    while let Some((_, content_start)) = find_open_tag(xml, tag, cursor) {
        let Some(relative_end) = xml[content_start..].find(&close) else {
            break;
        };
        let end = content_start + relative_end;
        blocks.push(xml[content_start..end].to_string());
        cursor = end + close.len();
    }
    blocks
}

fn parse_rds_error(body: &str) -> Option<(String, String)> {
    let error_block = extract_tag(body, "Error")?;
    let code = extract_tag(&error_block, "Code")?;
    let message = extract_tag(&error_block, "Message").unwrap_or_default();
    Some((code, message))
}

fn redact_secret(text: &str, secret: Option<&str>) -> String {
    match secret {
        Some(secret) if !secret.is_empty() => text.replace(secret, "<redacted>"),
        _ => text.to_string(),
    }
}

fn rds_failure(action: &str, status: u16, body: &str, secret: Option<&str>) -> EtherError {
    let (code, message) = parse_rds_error(body).unwrap_or_default();
    let detail = match (code.is_empty(), message.is_empty()) {
        (true, true) => format!("HTTP {status}"),
        (false, true) => format!("HTTP {status} ({code})"),
        (true, false) => format!("HTTP {status}: {message}"),
        (false, false) => format!("HTTP {status} ({code}): {message}"),
    };
    let rendered = format!("ministack RDS {action} failed: {detail}");
    let mut sanitized = redact_secret(&rendered, secret);
    if let Some(secret) = secret {
        if !secret.is_empty() {
            let encoded = form_encode_component(secret);
            if encoded != secret {
                sanitized = sanitized.replace(&encoded, "<redacted>");
            }
        }
    }
    EtherError::Runtime(sanitized)
}

fn is_rds_not_found(body: &str) -> bool {
    parse_rds_error(body)
        .map(|(code, _)| code == "DBInstanceNotFound" || code == "DBInstanceNotFoundFault")
        .unwrap_or(false)
}

fn cache_failure(action: &str, status: u16, body: &str, secret: Option<&str>) -> EtherError {
    let (code, message) = parse_rds_error(body).unwrap_or_default();
    let detail = match (code.is_empty(), message.is_empty()) {
        (true, true) => format!("HTTP {status}"),
        (false, true) => format!("HTTP {status} ({code})"),
        (true, false) => format!("HTTP {status}: {message}"),
        (false, false) => format!("HTTP {status} ({code}): {message}"),
    };
    let rendered = format!("ministack ElastiCache {action} failed: {detail}");
    let secrets: Vec<&str> = secret.into_iter().collect();
    EtherError::Runtime(redact_many(&rendered, &secrets))
}

fn cache_error_code(body: &str) -> Option<String> {
    parse_rds_error(body).map(|(code, _)| code)
}

fn is_cache_cluster_not_found(body: &str) -> bool {
    matches!(
        cache_error_code(body).as_deref(),
        Some("CacheClusterNotFound" | "CacheClusterNotFoundFault")
    )
}

fn is_replication_group_not_found(body: &str) -> bool {
    matches!(
        cache_error_code(body).as_deref(),
        Some("ReplicationGroupNotFound" | "ReplicationGroupNotFoundFault")
    )
}

fn is_cache_cluster_already_exists(body: &str) -> bool {
    matches!(
        cache_error_code(body).as_deref(),
        Some("CacheClusterAlreadyExists" | "CacheClusterAlreadyExistsFault")
    )
}

fn is_replication_group_already_exists(body: &str) -> bool {
    matches!(
        cache_error_code(body).as_deref(),
        Some("ReplicationGroupAlreadyExists" | "ReplicationGroupAlreadyExistsFault")
    )
}

fn bool_tag(block: &str, tag: &str) -> bool {
    extract_tag(block, tag)
        .map(|value| value.eq_ignore_ascii_case("true"))
        .unwrap_or(false)
}

fn optional_bool_tag(block: &str, tag: &str) -> Option<bool> {
    extract_tag(block, tag).map(|value| value.eq_ignore_ascii_case("true"))
}

fn parse_cache_endpoint_xml(block: &str) -> CacheEndpoint {
    let host = extract_tag(block, "Address")
        .unwrap_or_default()
        .trim()
        .to_string();
    let port = extract_tag(block, "Port")
        .and_then(|value| value.trim().parse::<u16>().ok())
        .unwrap_or(0);
    CacheEndpoint::new(host, port)
}

fn parse_cache_engine(engine_raw: &str, identifier: &str) -> Result<CacheEngine, EtherError> {
    CacheEngine::parse(engine_raw.trim()).map_err(|_| {
        EtherError::Runtime(format!(
            "ministack ElastiCache returned unsupported engine {engine_raw:?} for instance {identifier}"
        ))
    })
}

fn parse_cache_cluster(block: &str) -> Result<CacheInstance, EtherError> {
    let identifier = extract_tag(block, "CacheClusterId").unwrap_or_default();
    let engine_raw = extract_tag(block, "Engine").unwrap_or_default();
    let engine = parse_cache_engine(&engine_raw, &identifier)?;
    let mut endpoints: Vec<CacheEndpoint> = Vec::new();
    for node in extract_tag_blocks(block, "CacheNode") {
        if let Some(endpoint_block) = extract_tag(&node, "Endpoint") {
            endpoints.push(parse_cache_endpoint_xml(&endpoint_block));
        }
    }
    if endpoints.is_empty() {
        if let Some(endpoint_block) = extract_tag(block, "Endpoint") {
            endpoints.push(parse_cache_endpoint_xml(&endpoint_block));
        }
    }
    Ok(CacheInstance {
        instance_identifier: identifier,
        engine,
        engine_version: extract_tag(block, "EngineVersion").unwrap_or_default(),
        node_type: extract_tag(block, "CacheNodeType").unwrap_or_default(),
        status: extract_tag(block, "CacheClusterStatus").unwrap_or_default(),
        auth_token_enabled: bool_tag(block, "AuthTokenEnabled"),
        transit_encryption_enabled: bool_tag(block, "TransitEncryptionEnabled"),
        cluster_mode: false,
        endpoints,
        configuration_endpoint: None,
        arn: extract_tag(block, "ARN").filter(|value| !value.is_empty()),
        num_node_groups: 1,
        replicas_per_node_group: 0,
        num_cache_nodes: extract_tag(block, "NumCacheNodes")
            .and_then(|value| value.trim().parse::<u16>().ok())
            .unwrap_or(0),
    })
}

fn parse_replication_group(block: &str) -> Result<CacheInstance, EtherError> {
    let identifier = extract_tag(block, "ReplicationGroupId").unwrap_or_default();
    let engine_raw = extract_tag(block, "Engine").unwrap_or_default();
    let engine = parse_cache_engine(&engine_raw, &identifier)?;
    let endpoints: Vec<CacheEndpoint> = extract_tag_blocks(block, "NodeGroup")
        .iter()
        .filter_map(|node_group| extract_tag(node_group, "PrimaryEndpoint"))
        .map(|endpoint_block| parse_cache_endpoint_xml(&endpoint_block))
        .collect();
    let configuration_endpoint = extract_tag(block, "ConfigurationEndpoint")
        .map(|endpoint_block| parse_cache_endpoint_xml(&endpoint_block));
    let cluster_mode =
        match extract_tag(block, "ClusterMode").map(|value| value.trim().to_ascii_lowercase()) {
            Some(value) if value == "enabled" || value == "true" => true,
            Some(value) if value == "disabled" || value == "false" => false,
            _ => optional_bool_tag(block, "ClusterEnabled").unwrap_or(true),
        };
    let num_node_groups = extract_tag(block, "NumNodeGroups")
        .and_then(|value| value.trim().parse::<u16>().ok())
        .unwrap_or(endpoints.len() as u16);
    let replicas_per_node_group = extract_tag(block, "ReplicasPerNodeGroup")
        .and_then(|value| value.trim().parse::<u16>().ok())
        .unwrap_or(0);
    Ok(CacheInstance {
        instance_identifier: identifier,
        engine,
        engine_version: extract_tag(block, "EngineVersion").unwrap_or_default(),
        node_type: extract_tag(block, "CacheNodeType").unwrap_or_default(),
        status: extract_tag(block, "Status").unwrap_or_default(),
        auth_token_enabled: bool_tag(block, "AuthTokenEnabled"),
        transit_encryption_enabled: bool_tag(block, "TransitEncryptionEnabled"),
        cluster_mode,
        endpoints,
        configuration_endpoint,
        arn: extract_tag(block, "ARN").filter(|value| !value.is_empty()),
        num_node_groups,
        replicas_per_node_group,
        num_cache_nodes: 0,
    })
}

fn parse_cache_clusters(body: &str) -> Result<Vec<CacheInstance>, EtherError> {
    extract_tag_blocks(body, "CacheCluster")
        .iter()
        .map(|block| parse_cache_cluster(block))
        .collect()
}

fn parse_replication_groups(body: &str) -> Result<Vec<CacheInstance>, EtherError> {
    extract_tag_blocks(body, "ReplicationGroup")
        .iter()
        .map(|block| parse_replication_group(block))
        .collect()
}

fn pending_cache_instance(request: &CacheProvisionRequest) -> CacheInstance {
    CacheInstance {
        instance_identifier: request.instance_identifier.clone(),
        engine: request.engine,
        engine_version: request.engine_version.clone(),
        node_type: request.node_type.clone(),
        status: "creating".to_string(),
        auth_token_enabled: request.auth_token.is_some(),
        transit_encryption_enabled: request.transit_encryption_enabled,
        cluster_mode: request.cluster_mode,
        endpoints: Vec::new(),
        configuration_endpoint: None,
        arn: None,
        num_node_groups: if request.cluster_mode {
            request.num_node_groups
        } else {
            1
        },
        replicas_per_node_group: if request.cluster_mode {
            request.replicas_per_node_group
        } else {
            0
        },
        num_cache_nodes: request.num_cache_nodes,
    }
}

fn cache_endpoint_present(endpoint: &CacheEndpoint) -> bool {
    !endpoint.host.trim().is_empty() && endpoint.port > 0
}

fn cache_required_endpoints_present(
    instance: &CacheInstance,
    request: &CacheProvisionRequest,
) -> bool {
    if request.cluster_mode {
        instance
            .configuration_endpoint
            .as_ref()
            .is_some_and(cache_endpoint_present)
            && instance.endpoints.iter().any(cache_endpoint_present)
    } else {
        instance.endpoints.iter().any(cache_endpoint_present)
    }
}

fn evaluate_cache_wait(
    described: Option<CacheInstance>,
    request: &CacheProvisionRequest,
) -> Result<(Option<CacheInstance>, String), EtherError> {
    match described {
        Some(instance) => {
            let status = instance.status.clone();
            let lower = status.to_ascii_lowercase();
            if matches!(lower.as_str(), "failed" | "create-failed" | "deleting") {
                return Err(EtherError::Runtime(format!(
                    "ElastiCache instance {} entered status {status}",
                    request.instance_identifier
                )));
            }
            if lower == "available" && cache_required_endpoints_present(&instance, request) {
                Ok((Some(instance), status))
            } else {
                Ok((None, status))
            }
        }
        None => Ok((None, "missing".to_string())),
    }
}

fn describe_cache_cluster_direct(
    endpoint_url: &str,
    identifier: &str,
) -> Result<Option<CacheInstance>, EtherError> {
    let response = cache_call(
        endpoint_url,
        "DescribeCacheClusters",
        &[("CacheClusterId", identifier)],
    )?;
    if (200..300).contains(&response.status) && parse_rds_error(&response.body).is_none() {
        let instances = parse_cache_clusters(&response.body)?;
        return Ok(instances
            .into_iter()
            .find(|instance| instance.instance_identifier == identifier));
    }
    if is_cache_cluster_not_found(&response.body) {
        return Ok(None);
    }
    Err(cache_failure(
        "DescribeCacheClusters",
        response.status,
        &response.body,
        None,
    ))
}

fn describe_replication_group_direct(
    endpoint_url: &str,
    identifier: &str,
) -> Result<Option<CacheInstance>, EtherError> {
    let response = cache_call(
        endpoint_url,
        "DescribeReplicationGroups",
        &[("ReplicationGroupId", identifier)],
    )?;
    if (200..300).contains(&response.status) && parse_rds_error(&response.body).is_none() {
        let groups = parse_replication_groups(&response.body)?;
        return Ok(groups
            .into_iter()
            .find(|group| group.instance_identifier == identifier));
    }
    if is_replication_group_not_found(&response.body) {
        return Ok(None);
    }
    Err(cache_failure(
        "DescribeReplicationGroups",
        response.status,
        &response.body,
        None,
    ))
}

fn parse_db_instance(block: &str) -> Result<RdsInstance, EtherError> {
    let identifier = extract_tag(block, "DBInstanceIdentifier").unwrap_or_default();
    let engine_raw = extract_tag(block, "Engine").unwrap_or_else(|| "postgres".to_string());
    let engine = DatabaseEngine::parse(engine_raw.trim()).map_err(|_| {
        EtherError::Runtime(format!(
            "ministack RDS returned unsupported engine {engine_raw:?} for instance {identifier}"
        ))
    })?;
    let endpoint_block = extract_tag(block, "Endpoint");
    let (endpoint_address, endpoint_port) = match endpoint_block.as_deref() {
        Some(endpoint) => {
            let address = extract_tag(endpoint, "Address")
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty());
            let port =
                extract_tag(endpoint, "Port").and_then(|value| value.trim().parse::<u16>().ok());
            (address, port)
        }
        None => (None, None),
    };
    Ok(RdsInstance {
        instance_identifier: identifier,
        engine,
        engine_version: extract_tag(block, "EngineVersion").unwrap_or_default(),
        instance_class: extract_tag(block, "DBInstanceClass").unwrap_or_default(),
        allocated_storage: extract_tag(block, "AllocatedStorage")
            .and_then(|value| value.trim().parse::<u16>().ok())
            .unwrap_or(0),
        status: extract_tag(block, "DBInstanceStatus").unwrap_or_default(),
        endpoint_address,
        endpoint_port,
        database: extract_tag(block, "DBName").filter(|value| !value.is_empty()),
        user: extract_tag(block, "MasterUsername").filter(|value| !value.is_empty()),
        arn: extract_tag(block, "DBInstanceArn").filter(|value| !value.is_empty()),
    })
}

fn parse_db_instances(body: &str) -> Result<Vec<RdsInstance>, EtherError> {
    extract_tag_blocks(body, "DBInstance")
        .iter()
        .map(|block| parse_db_instance(block))
        .collect()
}

fn pick_instance(instances: Vec<RdsInstance>, identifier: &str) -> Option<RdsInstance> {
    instances
        .into_iter()
        .find(|instance| instance.instance_identifier == identifier)
}

fn json_error_details(body: &str) -> Option<(String, String)> {
    let value: serde_json::Value = serde_json::from_str(body).ok()?;
    let code = value
        .get("__type")
        .and_then(|value| value.as_str())
        .or_else(|| value.get("code").and_then(|value| value.as_str()))
        .or_else(|| value.get("error").and_then(|value| value.as_str()))?
        .to_string();
    let message = value
        .get("message")
        .and_then(|value| value.as_str())
        .or_else(|| value.get("Message").and_then(|value| value.as_str()))
        .unwrap_or_default()
        .to_string();
    Some((code, message))
}

fn redact_many(text: &str, secrets: &[&str]) -> String {
    let mut redacted = text.to_string();
    for secret in secrets {
        if secret.is_empty() {
            continue;
        }
        redacted = redacted.replace(secret, "<redacted>");
        let encoded = form_encode_component(secret);
        if encoded != *secret {
            redacted = redacted.replace(&encoded, "<redacted>");
        }
    }
    redacted
}

fn json_rds_failure(action: &str, status: u16, body: &str, secrets: &[&str]) -> EtherError {
    let (code, message) = json_error_details(body).unwrap_or_default();
    let detail = match (code.is_empty(), message.is_empty()) {
        (true, true) => format!("HTTP {status}"),
        (false, true) => format!("HTTP {status} ({code})"),
        (true, false) => format!("HTTP {status}: {message}"),
        (false, false) => format!("HTTP {status} ({code}): {message}"),
    };
    EtherError::Runtime(redact_many(
        &format!("ministack RDS {action} failed: {detail}"),
        secrets,
    ))
}

fn data_api_secret_name(identifier: &str, sql: &str) -> String {
    let mut hash: u32 = 0x811c_9dc5;
    for byte in identifier.bytes().chain(sql.bytes()) {
        hash ^= u32::from(byte);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    let prefix = &identifier[..identifier.len().min(40)];
    format!("ether-rds-{prefix}-{hash:08x}")
}

fn create_data_api_secret(
    endpoint_url: &str,
    name: &str,
    username: &str,
    password: &str,
    sql: &str,
) -> Result<String, EtherError> {
    let secrets = [password, sql];
    let secret_string = serde_json::json!({"username": username, "password": password}).to_string();
    let body = serde_json::json!({"Name": name, "SecretString": secret_string}).to_string();
    let response = exchange_with_timeout(
        endpoint_url,
        "POST",
        "/",
        &[
            ("Content-Type", "application/x-amz-json-1.1"),
            ("X-Amz-Target", "secretsmanager.CreateSecret"),
        ],
        body.as_bytes(),
        RDS_REQUEST_TIMEOUT,
    )
    .map_err(|error| {
        EtherError::Runtime(redact_many(
            &format!("ministack RDS ExecuteStatement secret request failed: {error}"),
            &secrets,
        ))
    })?;
    if (200..300).contains(&response.status) {
        let value: serde_json::Value = serde_json::from_str(&response.body).map_err(|_| {
            EtherError::Runtime(
                "ministack RDS ExecuteStatement secret response was not valid JSON".to_string(),
            )
        })?;
        let arn = value
            .get("ARN")
            .and_then(|value| value.as_str())
            .ok_or_else(|| {
                EtherError::Runtime(
                    "ministack RDS ExecuteStatement secret response missing ARN".to_string(),
                )
            })?;
        return Ok(arn.to_string());
    }
    let exists = json_error_details(&response.body)
        .map(|(code, _)| code == "ResourceExistsException")
        .unwrap_or(false);
    if !exists {
        return Err(json_rds_failure(
            "ExecuteStatement",
            response.status,
            &response.body,
            &secrets,
        ));
    }
    let delete_body =
        serde_json::json!({"SecretId": name, "ForceDeleteWithoutRecovery": true}).to_string();
    let _ = exchange_with_timeout(
        endpoint_url,
        "POST",
        "/",
        &[
            ("Content-Type", "application/x-amz-json-1.1"),
            ("X-Amz-Target", "secretsmanager.DeleteSecret"),
        ],
        delete_body.as_bytes(),
        RDS_REQUEST_TIMEOUT,
    );
    let retry = exchange_with_timeout(
        endpoint_url,
        "POST",
        "/",
        &[
            ("Content-Type", "application/x-amz-json-1.1"),
            ("X-Amz-Target", "secretsmanager.CreateSecret"),
        ],
        serde_json::json!({"Name": name, "SecretString": secret_string})
            .to_string()
            .as_bytes(),
        RDS_REQUEST_TIMEOUT,
    )
    .map_err(|error| {
        EtherError::Runtime(redact_many(
            &format!("ministack RDS ExecuteStatement secret request failed: {error}"),
            &secrets,
        ))
    })?;
    if !(200..300).contains(&retry.status) {
        return Err(json_rds_failure(
            "ExecuteStatement",
            retry.status,
            &retry.body,
            &secrets,
        ));
    }
    let value: serde_json::Value = serde_json::from_str(&retry.body).map_err(|_| {
        EtherError::Runtime(
            "ministack RDS ExecuteStatement secret response was not valid JSON".to_string(),
        )
    })?;
    let arn = value
        .get("ARN")
        .and_then(|value| value.as_str())
        .ok_or_else(|| {
            EtherError::Runtime(
                "ministack RDS ExecuteStatement secret response missing ARN".to_string(),
            )
        })?;
    Ok(arn.to_string())
}

fn evaluate_db_wait(
    described: Option<RdsInstance>,
    identifier: &str,
) -> Result<(Option<RdsInstance>, String), EtherError> {
    match described {
        Some(instance) => {
            let status = instance.status.clone();
            if status == "failed" || status == "deleting" {
                return Err(EtherError::Runtime(format!(
                    "RDS instance {identifier} entered status {status}"
                )));
            }
            let has_endpoint = instance
                .endpoint_address
                .as_deref()
                .is_some_and(|address| !address.trim().is_empty())
                && instance.endpoint_port.is_some();
            if status == "available" && has_endpoint {
                Ok((Some(instance), status))
            } else {
                Ok((None, status))
            }
        }
        None => Ok((None, "missing".to_string())),
    }
}

fn tcp_connect_probe(endpoint_url: &str) -> Result<bool, EtherError> {
    let addr = parse_endpoint(endpoint_url)?;
    Ok(TcpStream::connect_timeout(&addr, Duration::from_millis(500)).is_ok())
}

pub fn next_backoff_ms(attempt: usize) -> u64 {
    let shift = attempt.min(20) as u32;
    BACKOFF_BASE_MS
        .saturating_mul(1u64 << shift)
        .min(BACKOFF_CAP_MS)
}

pub fn backoff_delays_until_timeout(timeout_ms: u64) -> Vec<u64> {
    let mut delays = Vec::new();
    let mut elapsed = 0u64;
    let mut attempt = 0usize;
    while elapsed < timeout_ms {
        let delay = next_backoff_ms(attempt);
        delays.push(delay);
        elapsed = elapsed.saturating_add(delay);
        attempt += 1;
    }
    delays
}

#[derive(Debug, Default, Clone, Copy)]
pub struct HttpMinistackClient;

impl HttpMinistackClient {
    pub const fn new() -> Self {
        Self
    }
}

impl CloudProvisioner for HttpMinistackClient {
    fn probe_health(&self, endpoint_url: &str) -> Result<bool, EtherError> {
        let response = match exchange(endpoint_url, "GET", "/_ministack/health", &[], &[]) {
            Ok(response) => response,
            Err(_) => return Ok(false),
        };
        if (200..300).contains(&response.status) {
            return Ok(true);
        }
        if response.status != 404 && response.status != 405 {
            return Ok(false);
        }
        let fallback = match exchange(endpoint_url, "GET", "/_localstack/health", &[], &[]) {
            Ok(response) => response,
            Err(_) => return Ok(false),
        };
        if (200..300).contains(&fallback.status) {
            return Ok(true);
        }
        if fallback.status == 404 || fallback.status == 405 {
            return tcp_connect_probe(endpoint_url);
        }
        Ok(false)
    }

    fn wait_until_ready(&self, endpoint_url: &str, timeout_ms: u64) -> Result<(), EtherError> {
        let start = Instant::now();
        for delay in backoff_delays_until_timeout(timeout_ms) {
            if self.probe_health(endpoint_url)? {
                return Ok(());
            }
            let elapsed = start.elapsed().as_millis() as u64;
            if elapsed >= timeout_ms {
                break;
            }
            let sleep_ms = delay.min(timeout_ms - elapsed);
            if sleep_ms > 0 {
                thread::sleep(Duration::from_millis(sleep_ms));
            }
        }
        if self.probe_health(endpoint_url)? {
            return Ok(());
        }
        Err(EtherError::Runtime(format!(
            "ministack healthcheck timed out after {timeout_ms}ms"
        )))
    }

    fn ensure_bucket(&self, endpoint_url: &str, bucket: &str) -> Result<(), EtherError> {
        let path = format!("/{bucket}");
        let response = exchange(
            endpoint_url,
            "PUT",
            &path,
            &[
                ("x-amz-content-sha256", "UNSIGNED-PAYLOAD"),
                (
                    "Authorization",
                    "AWS4-HMAC-SHA256 Credential=ether-local/20260101/us-east-1/s3/aws4_request, SignedHeaders=host;x-amz-content-sha256, Signature=unsigned",
                ),
            ],
            &[],
        )?;
        if (200..300).contains(&response.status) || response.status == 409 {
            Ok(())
        } else {
            Err(EtherError::Runtime(format!(
                "bucket seeding failed for {bucket}: HTTP {}",
                response.status
            )))
        }
    }

    fn ensure_table(&self, endpoint_url: &str, table: &str) -> Result<(), EtherError> {
        let body = serde_json::json!({
            "TableName": table,
            "KeySchema": [{"AttributeName": "pk", "KeyType": "HASH"}],
            "AttributeDefinitions": [{"AttributeName": "pk", "AttributeType": "S"}],
            "BillingMode": "PAY_PER_REQUEST",
        })
        .to_string();
        let response = exchange(
            endpoint_url,
            "POST",
            "/",
            &[
                ("X-Amz-Target", "DynamoDB_20120810.CreateTable"),
                ("Content-Type", "application/x-amz-json-1.0"),
                (
                    "Authorization",
                    "AWS4-HMAC-SHA256 Credential=ether-local/20260101/us-east-1/dynamodb/aws4_request, SignedHeaders=host;x-amz-target, Signature=unsigned",
                ),
            ],
            body.as_bytes(),
        )?;
        if (200..300).contains(&response.status) {
            return Ok(());
        }
        if response.status == 400 && response.body.contains("ResourceInUseException") {
            return Ok(());
        }
        Err(EtherError::Runtime(format!(
            "table seeding failed for {table}: HTTP {}",
            response.status
        )))
    }

    fn ensure_db_instance(
        &self,
        endpoint_url: &str,
        request: &RdsProvisionRequest,
    ) -> Result<RdsInstance, EtherError> {
        if let Some(existing) =
            self.describe_db_instance(endpoint_url, &request.instance_identifier)?
        {
            return Ok(existing);
        }
        let allocated_storage = request.allocated_storage.to_string();
        let port = request.database_port.to_string();
        let publicly_accessible = if request.public_endpoint {
            "true"
        } else {
            "false"
        };
        let params = [
            ("DBInstanceIdentifier", request.instance_identifier.as_str()),
            ("DBInstanceClass", request.instance_class.as_str()),
            ("Engine", request.engine.as_str()),
            ("EngineVersion", request.engine_version.as_str()),
            ("AllocatedStorage", allocated_storage.as_str()),
            ("MasterUsername", request.user.as_str()),
            ("MasterUserPassword", request.password.as_str()),
            ("DBName", request.database.as_str()),
            ("Port", port.as_str()),
            ("PubliclyAccessible", publicly_accessible),
        ];
        let response = rds_call(endpoint_url, "CreateDBInstance", &params)?;
        if (200..300).contains(&response.status) && parse_rds_error(&response.body).is_none() {
            let instances = parse_db_instances(&response.body)?;
            if let Some(instance) = pick_instance(instances, &request.instance_identifier) {
                return Ok(instance);
            }
            return Err(EtherError::Runtime(format!(
                "ministack RDS CreateDBInstance response for {} did not include a DBInstance",
                request.instance_identifier
            )));
        }
        let code = parse_rds_error(&response.body).map(|(code, _)| code);
        if code.as_deref() == Some("DBInstanceAlreadyExists") {
            if let Some(existing) =
                self.describe_db_instance(endpoint_url, &request.instance_identifier)?
            {
                return Ok(existing);
            }
        }
        Err(rds_failure(
            "CreateDBInstance",
            response.status,
            &response.body,
            Some(&request.password),
        ))
    }

    fn wait_until_db_available(
        &self,
        endpoint_url: &str,
        request: &RdsProvisionRequest,
    ) -> Result<RdsInstance, EtherError> {
        let start = Instant::now();
        let identifier = &request.instance_identifier;
        for delay in backoff_delays_until_timeout(request.timeout_ms) {
            let described = self.describe_db_instance(endpoint_url, identifier)?;
            let (ready, _status) = evaluate_db_wait(described, identifier)?;
            if let Some(instance) = ready {
                return Ok(instance);
            }
            let elapsed = start.elapsed().as_millis() as u64;
            if elapsed >= request.timeout_ms {
                break;
            }
            let sleep_ms = delay.min(request.timeout_ms - elapsed);
            if sleep_ms > 0 {
                thread::sleep(Duration::from_millis(sleep_ms));
            }
        }
        let described = self.describe_db_instance(endpoint_url, identifier)?;
        let (ready, status) = evaluate_db_wait(described, identifier)?;
        if let Some(instance) = ready {
            return Ok(instance);
        }
        Err(EtherError::Runtime(format!(
            "RDS instance {identifier} did not become available within {}ms (last status: {status})",
            request.timeout_ms
        )))
    }

    fn describe_db_instance(
        &self,
        endpoint_url: &str,
        identifier: &str,
    ) -> Result<Option<RdsInstance>, EtherError> {
        let response = rds_call(
            endpoint_url,
            "DescribeDBInstances",
            &[("DBInstanceIdentifier", identifier)],
        )?;
        if (200..300).contains(&response.status) && parse_rds_error(&response.body).is_none() {
            let instances = parse_db_instances(&response.body)?;
            return Ok(pick_instance(instances, identifier));
        }
        if is_rds_not_found(&response.body) {
            return Ok(None);
        }
        Err(rds_failure(
            "DescribeDBInstances",
            response.status,
            &response.body,
            None,
        ))
    }

    fn delete_db_instance(&self, endpoint_url: &str, identifier: &str) -> Result<bool, EtherError> {
        let response = rds_call(
            endpoint_url,
            "DeleteDBInstance",
            &[
                ("DBInstanceIdentifier", identifier),
                ("SkipFinalSnapshot", "true"),
                ("DeleteAutomatedBackups", "true"),
            ],
        )?;
        if (200..300).contains(&response.status) && parse_rds_error(&response.body).is_none() {
            return Ok(true);
        }
        if is_rds_not_found(&response.body) {
            return Ok(false);
        }
        Err(rds_failure(
            "DeleteDBInstance",
            response.status,
            &response.body,
            None,
        ))
    }

    fn execute_db_sql(
        &self,
        endpoint_url: &str,
        request: &ExecuteSqlRequest,
    ) -> Result<(), EtherError> {
        if !request.full_image {
            return Err(EtherError::Runtime(format!(
                "ministack RDS ExecuteStatement requires [cloud.ministack].full_image = true when init_sql or extensions seeding is configured (instance {})",
                request.instance_identifier
            )));
        }
        let resource_arn = request
            .resource_arn
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| {
                EtherError::Runtime(format!(
                    "ministack RDS ExecuteStatement for instance {} requires a DBInstanceArn resource_arn",
                    request.instance_identifier
                ))
            })?;
        let response = rds_call(
            endpoint_url,
            "ExecuteStatement",
            &[
                ("resourceArn", resource_arn),
                ("database", request.database.as_str()),
                ("sql", request.sql.as_str()),
            ],
        )?;
        if (200..300).contains(&response.status) && parse_rds_error(&response.body).is_none() {
            return Ok(());
        }
        Err(rds_failure(
            "ExecuteStatement",
            response.status,
            &response.body,
            Some(request.sql.as_str()),
        ))
    }

    fn execute_db_sql_with_credentials(
        &self,
        endpoint_url: &str,
        request: &ExecuteSqlRequest,
        username: &str,
        password: &str,
    ) -> Result<(), EtherError> {
        if !request.full_image {
            return Err(EtherError::Runtime(format!(
                "ministack RDS ExecuteStatement requires [cloud.ministack].full_image = true when init_sql or extensions seeding is configured (instance {})",
                request.instance_identifier
            )));
        }
        let resource_arn = request
            .resource_arn
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| {
                EtherError::Runtime(format!(
                    "ministack RDS ExecuteStatement for instance {} requires a DBInstanceArn resource_arn",
                    request.instance_identifier
                ))
            })?;
        let secret_name = data_api_secret_name(&request.instance_identifier, &request.sql);
        let secret_arn =
            create_data_api_secret(endpoint_url, &secret_name, username, password, &request.sql)?;
        let body = serde_json::json!({
            "resourceArn": resource_arn,
            "secretArn": secret_arn,
            "database": request.database,
            "sql": request.sql,
        })
        .to_string();
        let secrets = [password, request.sql.as_str()];
        let response = exchange_with_timeout(
            endpoint_url,
            "POST",
            "/Execute",
            &[("Content-Type", "application/json")],
            body.as_bytes(),
            RDS_REQUEST_TIMEOUT,
        )
        .map_err(|error| {
            EtherError::Runtime(redact_many(
                &format!("ministack RDS ExecuteStatement request failed: {error}"),
                &secrets,
            ))
        })?;
        let result = if (200..300).contains(&response.status)
            && json_error_details(&response.body).is_none()
        {
            Ok(())
        } else {
            Err(json_rds_failure(
                "ExecuteStatement",
                response.status,
                &response.body,
                &secrets,
            ))
        };
        let delete_body =
            serde_json::json!({"SecretId": secret_name, "ForceDeleteWithoutRecovery": true})
                .to_string();
        let _ = exchange_with_timeout(
            endpoint_url,
            "POST",
            "/",
            &[
                ("Content-Type", "application/x-amz-json-1.1"),
                ("X-Amz-Target", "secretsmanager.DeleteSecret"),
            ],
            delete_body.as_bytes(),
            RDS_REQUEST_TIMEOUT,
        );
        result
    }

    fn ensure_cache_instance(
        &self,
        endpoint_url: &str,
        request: &CacheProvisionRequest,
    ) -> Result<CacheInstance, EtherError> {
        if request.cluster_mode {
            if let Some(existing) =
                describe_replication_group_direct(endpoint_url, &request.instance_identifier)?
            {
                return Ok(existing);
            }
            let description = format!("ether {}", request.instance_identifier);
            let num_node_groups = request.num_node_groups.to_string();
            let replicas = request.replicas_per_node_group.to_string();
            let transit = if request.transit_encryption_enabled {
                "true"
            } else {
                "false"
            };
            let mut params: Vec<(&str, &str)> = vec![
                ("ReplicationGroupId", request.instance_identifier.as_str()),
                ("ReplicationGroupDescription", description.as_str()),
                ("Engine", request.engine.as_str()),
                ("EngineVersion", request.engine_version.as_str()),
                ("CacheNodeType", request.node_type.as_str()),
                ("NumNodeGroups", num_node_groups.as_str()),
                ("ReplicasPerNodeGroup", replicas.as_str()),
                ("TransitEncryptionEnabled", transit),
            ];
            if request.transit_encryption_enabled {
                params.push(("TransitEncryptionMode", "required"));
            }
            if let Some(token) = request.auth_token.as_deref() {
                params.push(("AuthToken", token));
            }
            let response = cache_call(endpoint_url, "CreateReplicationGroup", &params)?;
            if (200..300).contains(&response.status) && parse_rds_error(&response.body).is_none() {
                let groups = parse_replication_groups(&response.body)?;
                if let Some(group) = groups
                    .into_iter()
                    .find(|group| group.instance_identifier == request.instance_identifier)
                {
                    return Ok(group);
                }
                return Ok(pending_cache_instance(request));
            }
            if is_replication_group_already_exists(&response.body) {
                if let Some(existing) =
                    describe_replication_group_direct(endpoint_url, &request.instance_identifier)?
                {
                    return Ok(existing);
                }
            }
            return Err(cache_failure(
                "CreateReplicationGroup",
                response.status,
                &response.body,
                request.auth_token.as_deref(),
            ));
        }

        if let Some(existing) =
            describe_cache_cluster_direct(endpoint_url, &request.instance_identifier)?
        {
            return Ok(existing);
        }
        let port = request.port.to_string();
        let num_cache_nodes = request.num_cache_nodes.to_string();
        let transit = if request.transit_encryption_enabled {
            "true"
        } else {
            "false"
        };
        let mut params: Vec<(&str, &str)> = vec![
            ("CacheClusterId", request.instance_identifier.as_str()),
            ("Engine", request.engine.as_str()),
            ("EngineVersion", request.engine_version.as_str()),
            ("CacheNodeType", request.node_type.as_str()),
            ("NumCacheNodes", num_cache_nodes.as_str()),
            ("Port", port.as_str()),
            ("TransitEncryptionEnabled", transit),
        ];
        if let Some(token) = request.auth_token.as_deref() {
            params.push(("AuthToken", token));
        }
        let response = cache_call(endpoint_url, "CreateCacheCluster", &params)?;
        if (200..300).contains(&response.status) && parse_rds_error(&response.body).is_none() {
            let clusters = parse_cache_clusters(&response.body)?;
            if let Some(cluster) = clusters
                .into_iter()
                .find(|cluster| cluster.instance_identifier == request.instance_identifier)
            {
                return Ok(cluster);
            }
            return Ok(pending_cache_instance(request));
        }
        if is_cache_cluster_already_exists(&response.body) {
            if let Some(existing) =
                describe_cache_cluster_direct(endpoint_url, &request.instance_identifier)?
            {
                return Ok(existing);
            }
        }
        Err(cache_failure(
            "CreateCacheCluster",
            response.status,
            &response.body,
            request.auth_token.as_deref(),
        ))
    }

    fn wait_until_cache_available(
        &self,
        endpoint_url: &str,
        request: &CacheProvisionRequest,
    ) -> Result<CacheInstance, EtherError> {
        let start = Instant::now();
        let identifier = &request.instance_identifier;
        for delay in backoff_delays_until_timeout(request.timeout_ms) {
            let described = if request.cluster_mode {
                describe_replication_group_direct(endpoint_url, identifier)?
            } else {
                describe_cache_cluster_direct(endpoint_url, identifier)?
            };
            let (ready, _status) = evaluate_cache_wait(described, request)?;
            if let Some(instance) = ready {
                return Ok(instance);
            }
            let elapsed = start.elapsed().as_millis() as u64;
            if elapsed >= request.timeout_ms {
                break;
            }
            let sleep_ms = delay.min(request.timeout_ms - elapsed);
            if sleep_ms > 0 {
                thread::sleep(Duration::from_millis(sleep_ms));
            }
        }
        let described = if request.cluster_mode {
            describe_replication_group_direct(endpoint_url, identifier)?
        } else {
            describe_cache_cluster_direct(endpoint_url, identifier)?
        };
        let (ready, status) = evaluate_cache_wait(described, request)?;
        if let Some(instance) = ready {
            return Ok(instance);
        }
        Err(EtherError::Runtime(format!(
            "ElastiCache instance {identifier} did not become available within {}ms (last status: {status})",
            request.timeout_ms
        )))
    }

    fn describe_cache_instance(
        &self,
        endpoint_url: &str,
        identifier: &str,
    ) -> Result<Option<CacheInstance>, EtherError> {
        let response = cache_call(
            endpoint_url,
            "DescribeCacheClusters",
            &[("CacheClusterId", identifier)],
        )?;
        if (200..300).contains(&response.status) && parse_rds_error(&response.body).is_none() {
            let clusters = parse_cache_clusters(&response.body)?;
            return Ok(clusters
                .into_iter()
                .find(|cluster| cluster.instance_identifier == identifier));
        }
        if is_cache_cluster_not_found(&response.body) {
            return describe_replication_group_direct(endpoint_url, identifier);
        }
        Err(cache_failure(
            "DescribeCacheClusters",
            response.status,
            &response.body,
            None,
        ))
    }

    fn delete_cache_instance(
        &self,
        endpoint_url: &str,
        identifier: &str,
    ) -> Result<bool, EtherError> {
        let response = cache_call(
            endpoint_url,
            "DeleteCacheCluster",
            &[("CacheClusterId", identifier)],
        )?;
        if (200..300).contains(&response.status) && parse_rds_error(&response.body).is_none() {
            return Ok(true);
        }
        if is_cache_cluster_not_found(&response.body) {
            let response = cache_call(
                endpoint_url,
                "DeleteReplicationGroup",
                &[("ReplicationGroupId", identifier)],
            )?;
            if (200..300).contains(&response.status) && parse_rds_error(&response.body).is_none() {
                return Ok(true);
            }
            if is_replication_group_not_found(&response.body) {
                return Ok(false);
            }
            return Err(cache_failure(
                "DeleteReplicationGroup",
                response.status,
                &response.body,
                None,
            ));
        }
        Err(cache_failure(
            "DeleteCacheCluster",
            response.status,
            &response.body,
            None,
        ))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    use super::*;

    #[derive(Debug, Clone)]
    struct RecordedHttpRequest {
        method: String,
        path: String,
        headers: BTreeMap<String, String>,
        body: String,
    }

    fn read_http_request(stream: &mut TcpStream) -> Option<RecordedHttpRequest> {
        let mut raw = Vec::new();
        let mut buffer = [0u8; 1024];
        let header_end = loop {
            let read = stream.read(&mut buffer).ok()?;
            if read == 0 {
                return None;
            }
            raw.extend_from_slice(&buffer[..read]);
            if let Some(position) = raw.windows(4).position(|window| window == b"\r\n\r\n") {
                break position;
            }
        };
        let head = String::from_utf8_lossy(&raw[..header_end]).into_owned();
        let mut lines = head.lines();
        let request_line = lines.next()?;
        let mut parts = request_line.split_whitespace();
        let method = parts.next()?.to_string();
        let path = parts.next()?.to_string();
        let mut headers = BTreeMap::new();
        for line in lines {
            if let Some((name, value)) = line.split_once(':') {
                headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_string());
            }
        }
        let content_length = headers
            .get("content-length")
            .and_then(|value| value.parse::<usize>().ok())
            .unwrap_or(0);
        let body_start = header_end + 4;
        let mut body_len = raw.len().saturating_sub(body_start);
        while body_len < content_length {
            let read = stream.read(&mut buffer).ok()?;
            if read == 0 {
                break;
            }
            raw.extend_from_slice(&buffer[..read]);
            body_len += read;
        }
        let body_end = (body_start + content_length).min(raw.len());
        let body = String::from_utf8_lossy(&raw[body_start..body_end]).into_owned();
        Some(RecordedHttpRequest {
            method,
            path,
            headers,
            body,
        })
    }

    fn write_http_response(stream: &mut TcpStream, status: u16, body: &str) {
        let reason = match status {
            200 => "OK",
            400 => "Bad Request",
            409 => "Conflict",
            503 => "Service Unavailable",
            _ => "OK",
        };
        let response = format!(
            "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let _ = stream.write_all(response.as_bytes());
        let _ = stream.flush();
    }

    fn spawn_server<F>(handler: F) -> (u16, Arc<Mutex<Vec<RecordedHttpRequest>>>)
    where
        F: Fn(&RecordedHttpRequest, usize) -> (u16, String) + Send + Sync + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback server");
        let port = listener.local_addr().expect("local addr").port();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let recorded = requests.clone();
        let handler = Arc::new(handler);
        thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let Some(request) = read_http_request(&mut stream) else {
                    continue;
                };
                let index = {
                    let mut guard = recorded.lock().expect("requests mutex");
                    guard.push(request.clone());
                    guard.len() - 1
                };
                let (status, body) = handler(&request, index);
                write_http_response(&mut stream, status, &body);
            }
        });
        (port, requests)
    }

    #[test]
    fn ministack_client_seeds_bucket_and_table_over_local_http() {
        let bucket_calls = Arc::new(AtomicUsize::new(0));
        let table_calls = Arc::new(AtomicUsize::new(0));
        let bucket_counter = bucket_calls.clone();
        let table_counter = table_calls.clone();
        let (port, requests) = spawn_server(move |request, _| {
            if request.method == "GET" && request.path == "/_ministack/health" {
                return (200, "{\"status\":\"ok\"}".to_string());
            }
            if request.method == "PUT" && request.path == "/smoke-bucket" {
                let count = bucket_counter.fetch_add(1, Ordering::SeqCst);
                if count == 0 {
                    return (200, String::new());
                }
                return (409, "{\"message\":\"BucketAlreadyExists\"}".to_string());
            }
            if request.method == "POST" && request.path == "/" {
                let count = table_counter.fetch_add(1, Ordering::SeqCst);
                if count == 0 {
                    return (200, "{\"TableDescription\":{}}".to_string());
                }
                return (
                    400,
                    "{\"__type\":\"com.amazonaws.dynamodb.v20120810#ResourceInUseException\"}"
                        .to_string(),
                );
            }
            (404, "{\"message\":\"unhandled\"}".to_string())
        });
        let endpoint = format!("http://localhost:{port}");
        let client = HttpMinistackClient::new();

        assert!(client.probe_health(&endpoint).expect("probe health"));
        client
            .ensure_bucket(&endpoint, "smoke-bucket")
            .expect("seed bucket");
        client
            .ensure_bucket(&endpoint, "smoke-bucket")
            .expect("duplicate bucket is idempotent");
        client
            .ensure_table(&endpoint, "smoke-table")
            .expect("seed table");
        client
            .ensure_table(&endpoint, "smoke-table")
            .expect("duplicate table is idempotent");

        let recorded = requests.lock().expect("requests mutex").clone();
        assert!(recorded
            .iter()
            .any(|request| request.method == "GET" && request.path == "/_ministack/health"));
        let put = recorded
            .iter()
            .find(|request| request.method == "PUT" && request.path == "/smoke-bucket")
            .expect("PUT bucket request");
        assert_eq!(
            put.headers.get("x-amz-content-sha256").map(String::as_str),
            Some("UNSIGNED-PAYLOAD")
        );
        let post = recorded
            .iter()
            .find(|request| request.method == "POST" && request.path == "/")
            .expect("POST table request");
        assert_eq!(
            post.headers.get("x-amz-target").map(String::as_str),
            Some("DynamoDB_20120810.CreateTable")
        );
    }

    #[test]
    fn ministack_client_polls_with_exponential_backoff_until_healthy() {
        assert_eq!(
            &backoff_delays_until_timeout(1000)[..6],
            &[25, 50, 100, 200, 400, 500]
        );
        assert_eq!(next_backoff_ms(10), 500);

        let health_calls = Arc::new(AtomicUsize::new(0));
        let health_counter = health_calls.clone();
        let (flaky_port, _) = spawn_server(move |request, _| {
            if request.method == "GET" && request.path == "/_ministack/health" {
                let count = health_counter.fetch_add(1, Ordering::SeqCst);
                if count == 0 {
                    return (503, "{\"status\":\"starting\"}".to_string());
                }
                return (200, "{\"status\":\"ok\"}".to_string());
            }
            (404, "{\"message\":\"unhandled\"}".to_string())
        });
        let client = HttpMinistackClient::new();
        client
            .wait_until_ready(&format!("http://localhost:{flaky_port}"), 1000)
            .expect("flaky server becomes healthy");

        let (unhealthy_port, _) = spawn_server(move |request, _| {
            if request.method == "GET" && request.path == "/_ministack/health" {
                return (503, "{\"status\":\"starting\"}".to_string());
            }
            (404, "{\"message\":\"unhandled\"}".to_string())
        });
        let error = client
            .wait_until_ready(&format!("http://localhost:{unhealthy_port}"), 120)
            .expect_err("always unhealthy server must time out");
        assert!(error.to_string().contains("timed out"), "{error}");
    }

    #[test]
    fn exchange_decodes_chunked_responses_with_extensions_and_trailers() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback server");
        let port = listener.local_addr().expect("local addr").port();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept connection");
            let request = read_http_request(&mut stream).expect("read request");
            assert_eq!(request.method, "POST");
            assert_eq!(request.path, "/chunked");
            let raw = concat!(
                "HTTP/1.1 200 OK\r\n",
                "Content-Type: application/json\r\n",
                "Transfer-Encoding: chunked\r\n\r\n",
                "5;foo=bar\r\n{\"sta\r\n",
                "a\r\ntus\":\"ok\"}\r\n",
                "0\r\nX-Stream: done\r\nX-Other: 1\r\n\r\n",
            );
            stream.write_all(raw.as_bytes()).expect("write response");
            stream.flush().expect("flush response");
        });

        let endpoint = format!("http://localhost:{port}");
        let response =
            exchange(&endpoint, "POST", "/chunked", &[], b"{\"probe\":true}").expect("exchange");
        server.join().expect("server thread");

        assert_eq!(response.status, 200);
        assert_eq!(response.body, "{\"status\":\"ok\"}");
    }

    fn rds_instance_xml(
        identifier: &str,
        engine: &str,
        status: &str,
        endpoint: Option<(&str, u16)>,
    ) -> String {
        let endpoint_xml = match endpoint {
            Some((address, port)) => {
                format!("<Endpoint><Address>{address}</Address><Port>{port}</Port></Endpoint>")
            }
            None => String::new(),
        };
        format!(
            "<DBInstance><DBInstanceIdentifier>{identifier}</DBInstanceIdentifier><DBInstanceStatus>{status}</DBInstanceStatus><Engine>{engine}</Engine><EngineVersion>16</EngineVersion><DBInstanceClass>db.t3.micro</DBInstanceClass><AllocatedStorage>20</AllocatedStorage><MasterUsername>ether</MasterUsername><DBName>ether</DBName><DBInstanceArn>arn:aws:rds:us-east-1:000000000000:db:{identifier}</DBInstanceArn>{endpoint_xml}</DBInstance>"
        )
    }

    fn rds_error_xml(code: &str, message: &str) -> String {
        format!(
            "<ErrorResponse><Error><Type>Sender</Type><Code>{code}</Code><Message>{message}</Message></Error></ErrorResponse>"
        )
    }

    fn describe_response(instance_xml: &str) -> String {
        format!(
            "<DescribeDBInstancesResponse xmlns=\"http://rds.amazonaws.com/doc/2014-10-31/\"><DescribeDBInstancesResult><DBInstances>{instance_xml}</DBInstances></DescribeDBInstancesResult></DescribeDBInstancesResponse>"
        )
    }

    fn rds_request() -> RdsProvisionRequest {
        RdsProvisionRequest {
            instance_identifier: "ether-sbx-1-postgres".to_string(),
            engine: DatabaseEngine::Postgres,
            engine_version: "16".to_string(),
            instance_class: "db.t3.micro".to_string(),
            allocated_storage: 20,
            database: "ether".to_string(),
            user: "ether".to_string(),
            password: "ether-local".to_string(),
            database_port: 5432,
            rds_base_port: 15432,
            public_endpoint: false,
            full_image: false,
            timeout_ms: 200,
            seed_statements: Vec::new(),
        }
    }

    #[test]
    fn ministack_rds_ensure_creates_describes_waits_and_is_idempotent() {
        let describe_calls = Arc::new(AtomicUsize::new(0));
        let create_calls = Arc::new(AtomicUsize::new(0));
        let describe_counter = describe_calls.clone();
        let create_counter = create_calls.clone();
        let (port, requests) = spawn_server(move |request, _| {
            if request.body.contains("Action=DescribeDBInstances") {
                let count = describe_counter.fetch_add(1, Ordering::SeqCst);
                if count == 0 {
                    return (400, rds_error_xml("DBInstanceNotFound", "not found"));
                }
                if count == 1 {
                    return (
                        200,
                        describe_response(&rds_instance_xml(
                            "ether-sbx-1-postgres",
                            "postgres",
                            "creating",
                            None,
                        )),
                    );
                }
                return (
                    200,
                    describe_response(&rds_instance_xml(
                        "ether-sbx-1-postgres",
                        "postgres",
                        "available",
                        Some(("rds-internal", 5432)),
                    )),
                );
            }
            if request.body.contains("Action=CreateDBInstance") {
                create_counter.fetch_add(1, Ordering::SeqCst);
                return (
                    200,
                    format!(
                        "<CreateDBInstanceResponse><CreateDBInstanceResult>{}</CreateDBInstanceResult></CreateDBInstanceResponse>",
                        rds_instance_xml(
                            "ether-sbx-1-postgres",
                            "postgres",
                            "creating",
                            None,
                        )
                    ),
                );
            }
            (404, "unhandled".to_string())
        });
        let endpoint = format!("http://localhost:{port}");
        let client = HttpMinistackClient::new();
        let request = rds_request();

        let created = client
            .ensure_db_instance(&endpoint, &request)
            .expect("ensure creates");
        assert_eq!(created.instance_identifier, "ether-sbx-1-postgres");
        let available = client
            .wait_until_db_available(&endpoint, &request)
            .expect("wait available");
        assert_eq!(available.status, "available");
        assert_eq!(
            available.resolve_host_port(&request).expect("resolve"),
            ("127.0.0.1".to_string(), 15432)
        );
        let existing = client
            .ensure_db_instance(&endpoint, &request)
            .expect("ensure idempotent");
        assert_eq!(existing.status, "available");
        assert_eq!(create_calls.load(Ordering::SeqCst), 1);

        let recorded = requests.lock().expect("requests mutex").clone();
        let first = recorded.first().expect("first request");
        assert!(first.body.contains("Action=DescribeDBInstances"));
        let create = recorded
            .iter()
            .find(|request| request.body.contains("Action=CreateDBInstance"))
            .expect("create request");
        assert_eq!(create.path, "/");
        assert_eq!(
            create.headers.get("content-type").map(String::as_str),
            Some("application/x-www-form-urlencoded")
        );
        for token in [
            "Action=CreateDBInstance",
            "DBInstanceIdentifier=ether-sbx-1-postgres",
            "Engine=postgres",
            "EngineVersion=16",
            "DBInstanceClass=db.t3.micro",
            "AllocatedStorage=20",
            "MasterUsername=ether",
            "MasterUserPassword=ether-local",
            "DBName=ether",
            "Port=5432",
            "PubliclyAccessible=false",
        ] {
            assert!(
                create.body.contains(token),
                "missing {token}: {}",
                create.body
            );
        }
        let create_count = recorded
            .iter()
            .filter(|request| request.body.contains("Action=CreateDBInstance"))
            .count();
        assert_eq!(create_count, 1);
        assert!(recorded
            .iter()
            .any(|request| request.body.contains("Action=DescribeDBInstances")));
    }

    #[test]
    fn ministack_rds_create_already_exists_falls_back_to_describe() {
        let describe_calls = Arc::new(AtomicUsize::new(0));
        let describe_counter = describe_calls.clone();
        let (port, requests) = spawn_server(move |request, _| {
            if request.body.contains("Action=DescribeDBInstances") {
                let count = describe_counter.fetch_add(1, Ordering::SeqCst);
                if count == 0 {
                    return (400, rds_error_xml("DBInstanceNotFound", "not found"));
                }
                return (
                    200,
                    describe_response(&rds_instance_xml(
                        "ether-sbx-1-postgres",
                        "postgres",
                        "available",
                        Some(("rds-internal", 5432)),
                    )),
                );
            }
            if request.body.contains("Action=CreateDBInstance") {
                return (
                    400,
                    rds_error_xml("DBInstanceAlreadyExists", "already exists"),
                );
            }
            (404, "unhandled".to_string())
        });
        let endpoint = format!("http://localhost:{port}");
        let client = HttpMinistackClient::new();
        let instance = client
            .ensure_db_instance(&endpoint, &rds_request())
            .expect("already exists falls back to describe");
        assert_eq!(instance.instance_identifier, "ether-sbx-1-postgres");
        assert_eq!(instance.status, "available");

        let recorded = requests.lock().expect("requests mutex").clone();
        let actions: Vec<&str> = recorded
            .iter()
            .map(|request| {
                if request.body.contains("Action=CreateDBInstance") {
                    "create"
                } else {
                    "describe"
                }
            })
            .collect();
        assert_eq!(actions, vec!["describe", "create", "describe"]);
    }

    #[test]
    fn ministack_rds_delete_is_idempotent_and_execute_sql_requires_full_image() {
        let (port, requests) = spawn_server(move |request, _| {
            if request.body.contains("Action=DeleteDBInstance") {
                if request.body.contains("DBInstanceIdentifier=missing-db") {
                    return (400, rds_error_xml("DBInstanceNotFound", "not found"));
                }
                return (
                    200,
                    format!(
                        "<DeleteDBInstanceResponse><DeleteDBInstanceResult>{}</DeleteDBInstanceResult></DeleteDBInstanceResponse>",
                        rds_instance_xml(
                            "ether-sbx-1-postgres",
                            "postgres",
                            "deleting",
                            None,
                        )
                    ),
                );
            }
            if request.body.contains("Action=ExecuteStatement") {
                if request.body.contains("bad") {
                    return (500, rds_error_xml("BadSql", "failed"));
                }
                return (
                    200,
                    "<ExecuteStatementResponse><ExecuteStatementResult><records>[]</records></ExecuteStatementResult></ExecuteStatementResponse>".to_string(),
                );
            }
            (404, "unhandled".to_string())
        });
        let endpoint = format!("http://localhost:{port}");
        let client = HttpMinistackClient::new();

        assert!(client
            .delete_db_instance(&endpoint, "ether-sbx-1-postgres")
            .expect("delete succeeds"));
        assert!(!client
            .delete_db_instance(&endpoint, "missing-db")
            .expect("not found is idempotent"));

        let not_full = ExecuteSqlRequest {
            instance_identifier: "ether-sbx-1-postgres".to_string(),
            resource_arn: Some(
                "arn:aws:rds:us-east-1:000000000000:db:ether-sbx-1-postgres".to_string(),
            ),
            engine: DatabaseEngine::Postgres,
            database: "ether".to_string(),
            sql: "SELECT 1".to_string(),
            full_image: false,
        };
        let error = client
            .execute_db_sql(&endpoint, &not_full)
            .expect_err("full image required");
        assert!(error.to_string().contains("[cloud.ministack].full_image"));

        let mut ok = not_full.clone();
        ok.full_image = true;
        client.execute_db_sql(&endpoint, &ok).expect("execute sql");

        let mut bad = ok.clone();
        bad.sql = "SELECT bad".to_string();
        let error = client
            .execute_db_sql(&endpoint, &bad)
            .expect_err("non-2xx fails");
        assert!(error.to_string().contains("ExecuteStatement"), "{error}");
        assert!(error.to_string().contains("BadSql"), "{error}");

        let recorded = requests.lock().expect("requests mutex").clone();
        let delete = recorded
            .iter()
            .find(|request| request.body.contains("Action=DeleteDBInstance"))
            .expect("delete request");
        assert!(delete
            .body
            .contains("DBInstanceIdentifier=ether-sbx-1-postgres"));
        assert!(delete.body.contains("SkipFinalSnapshot=true"));
        assert!(delete.body.contains("DeleteAutomatedBackups=true"));
        let execute = recorded
            .iter()
            .find(|request| request.body.contains("sql=SELECT%201"))
            .expect("execute request");
        assert!(execute.body.contains("Action=ExecuteStatement"));
        assert!(execute.body.contains(
            "resourceArn=arn%3Aaws%3Ards%3Aus-east-1%3A000000000000%3Adb%3Aether-sbx-1-postgres"
        ));
        assert!(execute.body.contains("database=ether"));
    }

    #[test]
    fn ministack_rds_errors_do_not_echo_password() {
        let (port, _requests) = spawn_server(move |request, _| {
            if request.body.contains("Action=DescribeDBInstances") {
                return (400, rds_error_xml("DBInstanceNotFound", "not found"));
            }
            if request.body.contains("Action=CreateDBInstance") {
                return (
                    400,
                    rds_error_xml("InternalFailure", "echo MasterUserPassword=super-secret"),
                );
            }
            if request.body.contains("Action=ExecuteStatement") {
                return (
                    500,
                    rds_error_xml("InternalFailure", &format!("echo {}", request.body)),
                );
            }
            (404, "unhandled".to_string())
        });
        let endpoint = format!("http://localhost:{port}");
        let client = HttpMinistackClient::new();
        let mut request = rds_request();
        request.password = "super-secret".to_string();
        let error = client
            .ensure_db_instance(&endpoint, &request)
            .expect_err("create fails");
        let message = error.to_string();
        assert!(matches!(error, EtherError::Runtime(_)));
        assert!(message.contains("CreateDBInstance"), "{message}");
        assert!(message.contains("InternalFailure"), "{message}");
        assert!(message.contains("400"), "{message}");
        assert!(!message.contains("super-secret"), "{message}");
        assert!(message.contains("<redacted>"), "{message}");

        let execute = ExecuteSqlRequest {
            instance_identifier: "ether-sbx-1-postgres".to_string(),
            resource_arn: Some(
                "arn:aws:rds:us-east-1:000000000000:db:ether-sbx-1-postgres".to_string(),
            ),
            engine: DatabaseEngine::Postgres,
            database: "ether".to_string(),
            sql: "SELECT 'super-secret'".to_string(),
            full_image: true,
        };
        let error = client
            .execute_db_sql(&endpoint, &execute)
            .expect_err("execute fails");
        let message = error.to_string();
        assert!(matches!(error, EtherError::Runtime(_)));
        assert!(message.contains("ExecuteStatement"), "{message}");
        assert!(message.contains("InternalFailure"), "{message}");
        assert!(message.contains("500"), "{message}");
        assert!(!message.contains("super-secret"), "{message}");
    }

    fn cache_error_xml(code: &str, message: &str) -> String {
        format!(
            "<ErrorResponse><Error><Type>Sender</Type><Code>{code}</Code><Message>{message}</Message></Error></ErrorResponse>"
        )
    }

    fn cache_cluster_xml(
        identifier: &str,
        engine: &str,
        status: &str,
        endpoint: Option<(&str, u16)>,
        num_nodes: u16,
    ) -> String {
        let nodes = match endpoint {
            Some((address, port)) => format!(
                "<CacheNode><Endpoint><Address>{address}</Address><Port>{port}</Port></Endpoint></CacheNode>"
            ),
            None => String::new(),
        };
        format!(
            "<CacheCluster><CacheClusterId>{identifier}</CacheClusterId><CacheClusterStatus>{status}</CacheClusterStatus><Engine>{engine}</Engine><EngineVersion>7.0.12</EngineVersion><CacheNodeType>cache.t3.micro</CacheNodeType><NumCacheNodes>{num_nodes}</NumCacheNodes><ARN>arn:aws:elasticache:us-east-1:000000000000:cluster:{identifier}</ARN><TransitEncryptionEnabled>false</TransitEncryptionEnabled><CacheNodes>{nodes}</CacheNodes></CacheCluster>"
        )
    }

    fn describe_cache_clusters_response(cluster_xml: &str) -> String {
        format!(
            "<DescribeCacheClustersResponse><DescribeCacheClustersResult><CacheClusters>{cluster_xml}</CacheClusters></DescribeCacheClustersResult></DescribeCacheClustersResponse>"
        )
    }

    fn replication_group_xml(identifier: &str, engine: &str, status: &str) -> String {
        format!(
            "<ReplicationGroup><ReplicationGroupId>{identifier}</ReplicationGroupId><Status>{status}</Status><Engine>{engine}</Engine><EngineVersion>8.0</EngineVersion><CacheNodeType>cache.t3.micro</CacheNodeType><ClusterEnabled>true</ClusterEnabled><ClusterMode>enabled</ClusterMode><AuthTokenEnabled>true</AuthTokenEnabled><TransitEncryptionEnabled>true</TransitEncryptionEnabled><ARN>arn:aws:elasticache:us-east-1:000000000000:replicationgroup:{identifier}</ARN><ConfigurationEndpoint><Address>172.18.0.10</Address><Port>6379</Port></ConfigurationEndpoint><NodeGroups><NodeGroup><PrimaryEndpoint><Address>172.18.0.11</Address><Port>6379</Port></PrimaryEndpoint></NodeGroup><NodeGroup><PrimaryEndpoint><Address>172.18.0.12</Address><Port>6379</Port></PrimaryEndpoint></NodeGroup><NodeGroup><PrimaryEndpoint><Address>172.18.0.13</Address><Port>6379</Port></PrimaryEndpoint></NodeGroup></NodeGroups></ReplicationGroup>"
        )
    }

    fn describe_replication_groups_response(group_xml: &str) -> String {
        format!(
            "<DescribeReplicationGroupsResponse><DescribeReplicationGroupsResult><ReplicationGroups>{group_xml}</ReplicationGroups></DescribeReplicationGroupsResult></DescribeReplicationGroupsResponse>"
        )
    }

    fn standalone_cache_request(
        engine: CacheEngine,
        identifier: &str,
        port: u16,
    ) -> CacheProvisionRequest {
        CacheProvisionRequest {
            service: engine.service_name().to_string(),
            instance_identifier: identifier.to_string(),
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
            elasticache_base_port: 16379,
            fallback_host_port: 16379,
            timeout_ms: 200,
        }
    }

    #[test]
    fn ministack_elasticache_ensure_creates_describes_waits_and_is_idempotent() {
        let description_calls = Arc::new(AtomicUsize::new(0));
        let description_counter = description_calls.clone();
        let (port, requests) = spawn_server(move |request, _| {
            if request.body.contains("Action=DescribeCacheClusters") {
                let count = description_counter.fetch_add(1, Ordering::SeqCst);
                if count == 0 {
                    return (400, cache_error_xml("CacheClusterNotFound", "not found"));
                }
                return (
                    200,
                    describe_cache_clusters_response(&cache_cluster_xml(
                        "ether-sbx-1-redis",
                        "redis",
                        "available",
                        Some(("cache-internal", 6379)),
                        1,
                    )),
                );
            }
            if request.body.contains("Action=CreateCacheCluster") {
                return (
                    200,
                    format!(
                        "<CreateCacheClusterResponse><CreateCacheClusterResult>{}</CreateCacheClusterResult></CreateCacheClusterResponse>",
                        cache_cluster_xml(
                            "ether-sbx-1-redis",
                            "redis",
                            "creating",
                            None,
                            1
                        )
                    ),
                );
            }
            (404, "unhandled".to_string())
        });
        let endpoint = format!("http://localhost:{port}");
        let client = HttpMinistackClient::new();
        let request = standalone_cache_request(CacheEngine::Redis, "ether-sbx-1-redis", 6379);

        let created = client
            .ensure_cache_instance(&endpoint, &request)
            .expect("ensure creates");
        assert_eq!(created.instance_identifier, "ether-sbx-1-redis");
        let available = client
            .wait_until_cache_available(&endpoint, &request)
            .expect("wait available");
        assert_eq!(available.status, "available");
        assert_eq!(
            available
                .resolve_endpoints(&request, &[])
                .expect("resolve")
                .primary,
            CacheEndpoint::new("127.0.0.1", 16379)
        );
        let existing = client
            .ensure_cache_instance(&endpoint, &request)
            .expect("ensure idempotent");
        assert_eq!(existing.status, "available");

        let recorded = requests.lock().expect("requests mutex").clone();
        let bodies: Vec<&str> = recorded
            .iter()
            .map(|request| request.body.as_str())
            .collect();
        assert!(
            bodies[0].contains("Action=DescribeCacheClusters"),
            "{bodies:?}"
        );
        let creates: Vec<&&str> = bodies
            .iter()
            .filter(|body| body.contains("Action=CreateCacheCluster"))
            .collect();
        assert_eq!(creates.len(), 1, "{bodies:?}");
        for token in [
            "Action=CreateCacheCluster",
            "CacheClusterId=ether-sbx-1-redis",
            "Engine=redis",
            "EngineVersion=7.0.12",
            "CacheNodeType=cache.t3.micro",
            "NumCacheNodes=1",
            "Port=6379",
            "TransitEncryptionEnabled=false",
        ] {
            assert!(
                creates[0].contains(token),
                "missing {token}: {}",
                creates[0]
            );
        }
        assert!(!creates[0].contains("AuthToken="), "{}", creates[0]);
        assert!(
            bodies
                .iter()
                .filter(|body| body.contains("Action=DescribeCacheClusters"))
                .count()
                >= 3
        );

        let (memcached_port, memcached_requests) = spawn_server(move |request, _| {
            if request.body.contains("Action=DescribeCacheClusters") {
                return (400, cache_error_xml("CacheClusterNotFound", "not found"));
            }
            if request.body.contains("Action=CreateCacheCluster") {
                return (
                    200,
                    format!(
                        "<CreateCacheClusterResponse><CreateCacheClusterResult>{}</CreateCacheClusterResult></CreateCacheClusterResponse>",
                        cache_cluster_xml(
                            "ether-sbx-1-memcached",
                            "memcached",
                            "creating",
                            None,
                            2
                        )
                    ),
                );
            }
            (404, "unhandled".to_string())
        });
        let mut memcached_request =
            standalone_cache_request(CacheEngine::Memcached, "ether-sbx-1-memcached", 11211);
        memcached_request.num_cache_nodes = 2;
        client
            .ensure_cache_instance(
                &format!("http://localhost:{memcached_port}"),
                &memcached_request,
            )
            .expect("memcached create");
        let recorded = memcached_requests.lock().expect("requests").clone();
        let create = recorded
            .iter()
            .find(|request| request.body.contains("Action=CreateCacheCluster"))
            .expect("memcached create body");
        for token in ["Engine=memcached", "Port=11211", "NumCacheNodes=2"] {
            assert!(
                create.body.contains(token),
                "missing {token}: {}",
                create.body
            );
        }
        assert!(!create.body.contains("AuthToken="));
    }

    #[test]
    fn ministack_elasticache_cluster_mode_uses_replication_group_and_parses_endpoints() {
        let describe_calls = Arc::new(AtomicUsize::new(0));
        let describe_counter = describe_calls.clone();
        let (port, requests) = spawn_server(move |request, _| {
            if request.body.contains("Action=DescribeReplicationGroups") {
                let count = describe_counter.fetch_add(1, Ordering::SeqCst);
                if count == 0 {
                    return (
                        400,
                        cache_error_xml("ReplicationGroupNotFoundFault", "not found"),
                    );
                }
                return (
                    200,
                    describe_replication_groups_response(&replication_group_xml(
                        "ether-sbx-1-redis",
                        "valkey",
                        "available",
                    )),
                );
            }
            if request.body.contains("Action=CreateReplicationGroup") {
                return (
                    200,
                    format!(
                        "<CreateReplicationGroupResponse><CreateReplicationGroupResult>{}</CreateReplicationGroupResult></CreateReplicationGroupResponse>",
                        replication_group_xml("ether-sbx-1-redis", "valkey", "creating")
                    ),
                );
            }
            (404, "unhandled".to_string())
        });
        let endpoint = format!("http://localhost:{port}");
        let client = HttpMinistackClient::new();
        let mut request = standalone_cache_request(CacheEngine::Valkey, "ether-sbx-1-redis", 6379);
        request.engine_version = "8.0".to_string();
        request.cluster_mode = true;
        request.num_node_groups = 3;
        request.replicas_per_node_group = 1;
        request.transit_encryption_enabled = true;
        request.auth_token = Some("cluster-secret".to_string());
        request.local_dummy_credentials = false;
        request.fallback_host_port = 16545;

        client
            .ensure_cache_instance(&endpoint, &request)
            .expect("cluster ensure");
        let available = client
            .wait_until_cache_available(&endpoint, &request)
            .expect("cluster available");
        assert_eq!(available.endpoints.len(), 3);
        assert_eq!(
            available.configuration_endpoint,
            Some(CacheEndpoint::new("172.18.0.10", 6379))
        );
        let resolved = available
            .resolve_endpoints(&request, &[])
            .expect("cluster resolve");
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
        client
            .ensure_cache_instance(&endpoint, &request)
            .expect("second ensure");
        let recorded = requests.lock().expect("requests").clone();
        let bodies: Vec<&str> = recorded
            .iter()
            .map(|request| request.body.as_str())
            .collect();
        assert!(bodies[0].contains("Action=DescribeReplicationGroups"));
        let creates: Vec<&&str> = bodies
            .iter()
            .filter(|body| body.contains("Action=CreateReplicationGroup"))
            .collect();
        assert_eq!(creates.len(), 1, "{bodies:?}");
        for token in [
            "Action=CreateReplicationGroup",
            "ReplicationGroupId=ether-sbx-1-redis",
            "Engine=valkey",
            "EngineVersion=8.0",
            "CacheNodeType=cache.t3.micro",
            "NumNodeGroups=3",
            "ReplicasPerNodeGroup=1",
            "TransitEncryptionEnabled=true",
            "AuthToken=cluster-secret",
        ] {
            assert!(
                creates[0].contains(token),
                "missing {token}: {}",
                creates[0]
            );
        }
    }

    #[test]
    fn ministack_elasticache_already_exists_falls_back_and_delete_is_idempotent() {
        let describe_calls = Arc::new(AtomicUsize::new(0));
        let describe_counter = describe_calls.clone();
        let (port, requests) = spawn_server(move |request, _| {
            if request.body.contains("Action=DescribeCacheClusters") {
                let count = describe_counter.fetch_add(1, Ordering::SeqCst);
                if count == 0 {
                    return (400, cache_error_xml("CacheClusterNotFound", "not found"));
                }
                return (
                    200,
                    describe_cache_clusters_response(&cache_cluster_xml(
                        "ether-sbx-1-redis",
                        "redis",
                        "available",
                        Some(("cache-internal", 6379)),
                        1,
                    )),
                );
            }
            if request.body.contains("Action=CreateCacheCluster") {
                return (
                    400,
                    cache_error_xml("CacheClusterAlreadyExists", "already exists"),
                );
            }
            (404, "unhandled".to_string())
        });
        let endpoint = format!("http://localhost:{port}");
        let client = HttpMinistackClient::new();
        let request = standalone_cache_request(CacheEngine::Redis, "ether-sbx-1-redis", 6379);
        let instance = client
            .ensure_cache_instance(&endpoint, &request)
            .expect("already exists falls back");
        assert_eq!(instance.status, "available");
        let recorded = requests.lock().expect("requests").clone();
        let actions: Vec<&str> = recorded
            .iter()
            .map(|request| {
                if request.body.contains("Action=CreateCacheCluster") {
                    "create"
                } else {
                    "describe"
                }
            })
            .collect();
        assert_eq!(actions, vec!["describe", "create", "describe"]);

        let group_describes = Arc::new(AtomicUsize::new(0));
        let group_counter = group_describes.clone();
        let (group_port, _) = spawn_server(move |request, _| {
            if request.body.contains("Action=DescribeReplicationGroups") {
                let count = group_counter.fetch_add(1, Ordering::SeqCst);
                if count == 0 {
                    return (
                        400,
                        cache_error_xml("ReplicationGroupNotFoundFault", "not found"),
                    );
                }
                return (
                    200,
                    describe_replication_groups_response(&replication_group_xml(
                        "ether-sbx-1-rg",
                        "redis",
                        "available",
                    )),
                );
            }
            if request.body.contains("Action=CreateReplicationGroup") {
                return (
                    400,
                    cache_error_xml("ReplicationGroupAlreadyExists", "exists"),
                );
            }
            (404, "unhandled".to_string())
        });
        let mut cluster_request =
            standalone_cache_request(CacheEngine::Redis, "ether-sbx-1-rg", 6379);
        cluster_request.cluster_mode = true;
        cluster_request.num_node_groups = 3;
        let group = client
            .ensure_cache_instance(&format!("http://localhost:{group_port}"), &cluster_request)
            .expect("replication group fallback");
        assert_eq!(group.status, "available");

        let (delete_port, delete_requests) = spawn_server(move |request, _| {
            if request.body.contains("Action=DeleteCacheCluster") {
                if request.body.contains("CacheClusterId=cluster-ok") {
                    return (200, "<DeleteCacheClusterResponse/>".to_string());
                }
                return (400, cache_error_xml("CacheClusterNotFound", "not found"));
            }
            if request.body.contains("Action=DeleteReplicationGroup") {
                if request.body.contains("ReplicationGroupId=rg-delete") {
                    return (200, "<DeleteReplicationGroupResponse/>".to_string());
                }
                return (
                    400,
                    cache_error_xml("ReplicationGroupNotFoundFault", "not found"),
                );
            }
            (404, "unhandled".to_string())
        });
        let delete_endpoint = format!("http://localhost:{delete_port}");
        assert!(client
            .delete_cache_instance(&delete_endpoint, "cluster-ok")
            .expect("cluster delete"));
        assert!(client
            .delete_cache_instance(&delete_endpoint, "rg-delete")
            .expect("replication group delete"));
        assert!(!client
            .delete_cache_instance(&delete_endpoint, "both-missing")
            .expect("absent delete"));
        let recorded = delete_requests.lock().expect("requests").clone();
        assert!(recorded
            .iter()
            .any(|request| request.body.contains("CacheClusterId=cluster-ok")));
        assert!(recorded
            .iter()
            .any(|request| request.body.contains("ReplicationGroupId=rg-delete")));
    }

    #[test]
    fn ministack_elasticache_errors_do_not_echo_auth_token() {
        let token = "super-secret-token";
        let (port, _) = spawn_server(move |request, _| {
            if request.body.contains("Action=DescribeCacheClusters") {
                if request.body.contains("CacheClusterId=describe-error") {
                    return (500, cache_error_xml("InternalFailure", "describe failed"));
                }
                return (400, cache_error_xml("CacheClusterNotFound", "not found"));
            }
            if request.body.contains("Action=DescribeReplicationGroups") {
                return (
                    400,
                    cache_error_xml("ReplicationGroupNotFoundFault", "not found"),
                );
            }
            if request.body.contains("Action=CreateCacheCluster") {
                return (
                    400,
                    cache_error_xml(
                        "InternalFailure",
                        "echo AuthToken=super-secret-token and super-secret-token",
                    ),
                );
            }
            if request.body.contains("Action=CreateReplicationGroup") {
                return (
                    400,
                    cache_error_xml(
                        "InternalFailure",
                        "echo AuthToken=super-secret-token and super-secret-token",
                    ),
                );
            }
            if request.body.contains("Action=DeleteCacheCluster") {
                return (500, cache_error_xml("InternalFailure", "delete failed"));
            }
            (404, "unhandled".to_string())
        });
        let endpoint = format!("http://localhost:{port}");
        let client = HttpMinistackClient::new();
        let mut request = standalone_cache_request(CacheEngine::Redis, "ether-sbx-1-redis", 6379);
        request.transit_encryption_enabled = true;
        request.auth_token = Some(token.to_string());
        request.local_dummy_credentials = false;
        let error = client
            .ensure_cache_instance(&endpoint, &request)
            .expect_err("create fails");
        let message = error.to_string();
        assert!(matches!(error, EtherError::Runtime(_)));
        assert!(message.contains("CreateCacheCluster"), "{message}");
        assert!(message.contains("400"), "{message}");
        assert!(message.contains("InternalFailure"), "{message}");
        assert!(!message.contains(token), "{message}");
        assert!(message.contains("<redacted>"), "{message}");

        let mut cluster_request = request.clone();
        cluster_request.instance_identifier = "ether-sbx-1-rg".to_string();
        cluster_request.cluster_mode = true;
        cluster_request.num_node_groups = 3;
        let error = client
            .ensure_cache_instance(&endpoint, &cluster_request)
            .expect_err("cluster create fails");
        let message = error.to_string();
        assert!(matches!(error, EtherError::Runtime(_)));
        assert!(message.contains("CreateReplicationGroup"), "{message}");
        assert!(message.contains("400"), "{message}");
        assert!(message.contains("InternalFailure"), "{message}");
        assert!(!message.contains(token), "{message}");
        assert!(message.contains("<redacted>"), "{message}");

        let error = client
            .describe_cache_instance(&endpoint, "describe-error")
            .expect_err("describe fails");
        let message = error.to_string();
        assert!(message.contains("DescribeCacheClusters"), "{message}");
        assert!(message.contains("500"), "{message}");
        assert!(message.contains("InternalFailure"), "{message}");

        let error = client
            .delete_cache_instance(&endpoint, "delete-error")
            .expect_err("delete fails");
        let message = error.to_string();
        assert!(message.contains("DeleteCacheCluster"), "{message}");
        assert!(message.contains("500"), "{message}");
        assert!(message.contains("InternalFailure"), "{message}");
    }
}
