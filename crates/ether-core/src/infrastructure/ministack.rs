use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::thread;
use std::time::{Duration, Instant};

use crate::domain::{
    CacheEndpoint, CacheEngine, CacheInstance, CacheProvisionRequest, DatabaseEngine, EtherError,
    EventBusInstance, EventBusRequest, EventRuleInstance, EventRuleRequest, EventTargetInstance,
    EventTargetRequest, ExecuteSqlRequest, QueueInstance, QueueRequest, RdsInstance,
    RdsProvisionRequest, SecretInstance, SecretRequest, SubscriptionInstance, SubscriptionRequest,
    TopicInstance, TopicRequest, DEFAULT_QUEUE_MAX_RECEIVE_COUNT,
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
const SQS_API_VERSION: &str = "2012-11-05";
const SNS_API_VERSION: &str = "2010-03-31";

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
        let json_escaped = json_escape_content(secret);
        if json_escaped != *secret {
            redacted = redacted.replace(&json_escaped, "<redacted>");
        }
    }
    redacted
}

fn json_escape_content(value: &str) -> String {
    let mut out = String::new();
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ch if (ch as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", ch as u32)),
            ch => out.push(ch),
        }
    }
    out
}

fn json_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    out.push_str(&json_escape_content(value));
    out.push('"');
    out
}

fn json_object(fields: &[(&str, String)]) -> String {
    let mut out = String::from("{");
    for (index, (key, value)) in fields.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push_str(&json_string(key));
        out.push(':');
        out.push_str(value);
    }
    out.push('}');
    out
}

fn json_call(
    endpoint_url: &str,
    service: &str,
    action: &str,
    body: &str,
    secrets: &[&str],
) -> Result<HttpResponse, EtherError> {
    let target = format!("{service}.{action}");
    exchange_with_timeout(
        endpoint_url,
        "POST",
        "/",
        &[
            ("Content-Type", "application/x-amz-json-1.1"),
            ("X-Amz-Target", target.as_str()),
        ],
        body.as_bytes(),
        RDS_REQUEST_TIMEOUT,
    )
    .map_err(|error| {
        EtherError::Runtime(redact_many(
            &format!("ministack {service} {action} request failed: {error}"),
            secrets,
        ))
    })
}

fn query_call(
    endpoint_url: &str,
    service: &str,
    version: &str,
    action: &str,
    params: &[(&str, &str)],
    secrets: &[&str],
) -> Result<HttpResponse, EtherError> {
    let mut all_params: Vec<(&str, &str)> = Vec::with_capacity(params.len() + 2);
    all_params.push(("Action", action));
    all_params.push(("Version", version));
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
        EtherError::Runtime(redact_many(
            &format!("ministack {service} {action} request failed: {error}"),
            secrets,
        ))
    })
}

fn json_error_code(body: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(body).ok()?;
    let raw = value
        .get("__type")
        .and_then(|value| value.as_str())
        .or_else(|| value.get("code").and_then(|value| value.as_str()))
        .or_else(|| value.get("error").and_then(|value| value.as_str()))?;
    let trimmed = raw.split('#').next_back().unwrap_or(raw);
    let trimmed = trimmed.split(':').next_back().unwrap_or(trimmed);
    Some(trimmed.to_string())
}

fn json_error_message(body: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(body).ok()?;
    value
        .get("message")
        .and_then(|value| value.as_str())
        .or_else(|| value.get("Message").and_then(|value| value.as_str()))
        .map(str::to_string)
}

fn json_failure(
    service: &str,
    action: &str,
    status: u16,
    body: &str,
    secrets: &[&str],
) -> EtherError {
    let code = json_error_code(body).unwrap_or_default();
    let message = json_error_message(body).unwrap_or_default();
    let detail = match (code.is_empty(), message.is_empty()) {
        (true, true) => format!("HTTP {status}"),
        (false, true) => format!("HTTP {status} ({code})"),
        (true, false) => format!("HTTP {status}: {message}"),
        (false, false) => format!("HTTP {status} ({code}): {message}"),
    };
    EtherError::Runtime(redact_many(
        &format!("ministack {service} {action} failed: {detail}"),
        secrets,
    ))
}

fn query_error_details(body: &str) -> Option<(String, String)> {
    if let Some(details) = parse_rds_error(body) {
        return Some(details);
    }
    if let Some(code) = json_error_code(body) {
        return Some((code, json_error_message(body).unwrap_or_default()));
    }
    None
}

fn query_failure(
    service: &str,
    action: &str,
    status: u16,
    body: &str,
    secrets: &[&str],
) -> EtherError {
    let (code, message) = query_error_details(body).unwrap_or_default();
    let detail = match (code.is_empty(), message.is_empty()) {
        (true, true) => format!("HTTP {status}"),
        (false, true) => format!("HTTP {status} ({code})"),
        (true, false) => format!("HTTP {status}: {message}"),
        (false, false) => format!("HTTP {status} ({code}): {message}"),
    };
    EtherError::Runtime(redact_many(
        &format!("ministack {service} {action} failed: {detail}"),
        secrets,
    ))
}

fn is_not_found_code(code: Option<&str>, candidates: &[&str]) -> bool {
    code.is_some_and(|code| candidates.contains(&code))
}

fn is_sqs_queue_not_found(body: &str) -> bool {
    let code = query_error_details(body).map(|(code, _)| code);
    is_not_found_code(
        code.as_deref(),
        &[
            "AWS.SimpleQueueService.NonExistentQueue",
            "QueueDoesNotExist",
            "NonExistentQueue",
        ],
    )
}

fn is_sqs_queue_already_exists(body: &str) -> bool {
    let code = query_error_details(body).map(|(code, _)| code);
    is_not_found_code(
        code.as_deref(),
        &[
            "QueueAlreadyExists",
            "AWS.SimpleQueueService.QueueNameExists",
            "QueueNameExists",
        ],
    )
}

fn parse_sqs_queue_arn(body: &str) -> Option<String> {
    if let Some(arn) = extract_tag(body, "QueueArn").filter(|value| !value.trim().is_empty()) {
        return Some(arn);
    }
    for block in extract_tag_blocks(body, "Attribute") {
        let name = extract_tag(&block, "Name").unwrap_or_default();
        if name.trim() == "QueueArn" {
            if let Some(value) = extract_tag(&block, "Value") {
                let trimmed = value.trim().to_string();
                if !trimmed.is_empty() {
                    return Some(trimmed);
                }
            }
        }
    }
    None
}

fn parse_sns_subscription_arn(body: &str, queue_arn: &str) -> Option<String> {
    for tag in ["Subscription", "member"] {
        for block in extract_tag_blocks(body, tag) {
            let protocol = extract_tag(&block, "Protocol").unwrap_or_default();
            let endpoint = extract_tag(&block, "Endpoint").unwrap_or_default();
            if protocol.trim() == "sqs" && endpoint.trim() == queue_arn {
                if let Some(arn) = extract_tag(&block, "SubscriptionArn") {
                    let trimmed = arn.trim().to_string();
                    if !trimmed.is_empty() && trimmed != "PendingConfirmation" {
                        return Some(trimmed);
                    }
                }
            }
        }
    }
    None
}

fn parse_sns_subscription_arn_from_subscribe(body: &str) -> Option<String> {
    extract_tag(body, "SubscriptionArn").and_then(|arn| {
        let trimmed = arn.trim().to_string();
        if trimmed.is_empty() || trimmed == "PendingConfirmation" {
            None
        } else {
            Some(trimmed)
        }
    })
}

fn parse_non_negative_i64(value: &serde_json::Value, key: &str) -> i64 {
    value
        .get(key)
        .and_then(|value| {
            value.as_i64().or_else(|| {
                value
                    .as_str()
                    .and_then(|text| text.trim().parse::<i64>().ok())
            })
        })
        .unwrap_or(0)
}

fn eventbridge_failure_entries(service_action: &str, body: &str) -> Result<(), EtherError> {
    let value: serde_json::Value = serde_json::from_str(body).map_err(|_| {
        EtherError::Runtime(format!(
            "ministack EventBridge {service_action} response was not valid JSON"
        ))
    })?;
    let failed_count = parse_non_negative_i64(&value, "FailedEntryCount");
    let failed_entries = value
        .get("FailedEntries")
        .and_then(|entries| entries.as_array())
        .cloned()
        .unwrap_or_default();
    if failed_count <= 0 && failed_entries.is_empty() {
        return Ok(());
    }
    let mut parts = Vec::new();
    for entry in failed_entries {
        let target = entry
            .get("TargetId")
            .and_then(|value| value.as_str())
            .unwrap_or("<unknown>");
        let code = entry
            .get("ErrorCode")
            .and_then(|value| value.as_str())
            .unwrap_or("UnknownError");
        let message = entry
            .get("ErrorMessage")
            .and_then(|value| value.as_str())
            .unwrap_or_default();
        parts.push(format!("target {target}: {code}: {message}"));
    }
    let detail = if parts.is_empty() {
        format!("{failed_count} failed entries")
    } else {
        parts.join("; ")
    };
    Err(EtherError::Runtime(format!(
        "ministack EventBridge {service_action} failed: {detail}"
    )))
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

    fn ensure_secret(
        &self,
        endpoint_url: &str,
        request: &SecretRequest,
    ) -> Result<SecretInstance, EtherError> {
        let secrets = [request.value.as_str()];
        if let Some((arn, described_description)) =
            describe_secret(endpoint_url, &request.name, &secrets)?
        {
            put_secret_value(endpoint_url, &request.name, &request.value, &secrets)?;
            return Ok(SecretInstance {
                name: request.name.clone(),
                arn,
                description: described_description.or_else(|| request.description.clone()),
                local_dummy_credentials: request.local_dummy_credentials,
                status: "available".to_string(),
            });
        }
        let mut fields = vec![
            ("Name", json_string(&request.name)),
            ("SecretString", json_string(&request.value)),
        ];
        if let Some(description) = &request.description {
            fields.insert(1, ("Description", json_string(description)));
        }
        let body = json_object(&fields);
        let response = json_call(
            endpoint_url,
            "secretsmanager",
            "CreateSecret",
            &body,
            &secrets,
        )?;
        if (200..300).contains(&response.status) {
            let arn = parse_secret_arn(&response.body, &request.name)?;
            return Ok(SecretInstance {
                name: request.name.clone(),
                arn,
                description: request.description.clone(),
                local_dummy_credentials: request.local_dummy_credentials,
                status: "available".to_string(),
            });
        }
        let code = json_error_code(&response.body);
        if code.as_deref() == Some("ResourceExistsException") {
            let (arn, described_description) =
                describe_secret(endpoint_url, &request.name, &secrets)?.ok_or_else(|| {
                    EtherError::Runtime(format!(
                        "ministack SecretsManager CreateSecret reported existing secret {} but DescribeSecret did not find it",
                        request.name
                    ))
                })?;
            put_secret_value(endpoint_url, &request.name, &request.value, &secrets)?;
            return Ok(SecretInstance {
                name: request.name.clone(),
                arn,
                description: described_description.or_else(|| request.description.clone()),
                local_dummy_credentials: request.local_dummy_credentials,
                status: "available".to_string(),
            });
        }
        Err(json_failure(
            "secretsmanager",
            "CreateSecret",
            response.status,
            &response.body,
            &secrets,
        ))
    }

    fn delete_secret(&self, endpoint_url: &str, name: &str) -> Result<bool, EtherError> {
        let body = json_object(&[
            ("SecretId", json_string(name)),
            ("ForceDeleteWithoutRecovery", "true".to_string()),
        ]);
        let response = json_call(endpoint_url, "secretsmanager", "DeleteSecret", &body, &[])?;
        if (200..300).contains(&response.status) {
            return Ok(true);
        }
        if json_error_code(&response.body).as_deref() == Some("ResourceNotFoundException") {
            return Ok(false);
        }
        Err(json_failure(
            "secretsmanager",
            "DeleteSecret",
            response.status,
            &response.body,
            &[],
        ))
    }

    fn ensure_queue(
        &self,
        endpoint_url: &str,
        request: &QueueRequest,
    ) -> Result<QueueInstance, EtherError> {
        let queue_url = match sqs_lookup_queue_url(endpoint_url, &request.name)? {
            Some(url) => url,
            None => {
                let mut attributes: Vec<(String, String)> = vec![
                    (
                        "VisibilityTimeout".to_string(),
                        request.visibility_timeout_seconds.to_string(),
                    ),
                    (
                        "MessageRetentionPeriod".to_string(),
                        request.message_retention_seconds.to_string(),
                    ),
                    (
                        "DelaySeconds".to_string(),
                        request.delay_seconds.to_string(),
                    ),
                    (
                        "ReceiveMessageWaitTimeSeconds".to_string(),
                        request.receive_wait_time_seconds.to_string(),
                    ),
                ];
                if request.fifo {
                    attributes.push(("FifoQueue".to_string(), "true".to_string()));
                }
                if request.content_based_deduplication {
                    attributes.push(("ContentBasedDeduplication".to_string(), "true".to_string()));
                }
                if let Some(dead_letter_queue_arn) = &request.dead_letter_queue_arn {
                    let max_receive_count = request
                        .max_receive_count
                        .unwrap_or(DEFAULT_QUEUE_MAX_RECEIVE_COUNT);
                    let policy = format!(
                        "{{\"deadLetterTargetArn\":{},\"maxReceiveCount\":{}}}",
                        json_string(dead_letter_queue_arn),
                        json_string(&max_receive_count.to_string())
                    );
                    attributes.push(("RedrivePolicy".to_string(), policy));
                }
                let mut owned_params: Vec<(String, String)> =
                    vec![("QueueName".to_string(), request.name.clone())];
                for (index, (name, value)) in attributes.iter().enumerate() {
                    let position = index + 1;
                    owned_params.push((format!("Attribute.{position}.Name"), name.clone()));
                    owned_params.push((format!("Attribute.{position}.Value"), value.clone()));
                }
                let params: Vec<(&str, &str)> = owned_params
                    .iter()
                    .map(|(key, value)| (key.as_str(), value.as_str()))
                    .collect();
                let response = query_call(
                    endpoint_url,
                    "SQS",
                    SQS_API_VERSION,
                    "CreateQueue",
                    &params,
                    &[],
                )?;
                if (200..300).contains(&response.status)
                    && parse_rds_error(&response.body).is_none()
                {
                    match extract_tag(&response.body, "QueueUrl")
                        .filter(|value| !value.trim().is_empty())
                    {
                        Some(url) => url.trim().to_string(),
                        None => sqs_lookup_queue_url(endpoint_url, &request.name)?.ok_or_else(
                            || {
                                EtherError::Runtime(format!(
                                    "ministack SQS CreateQueue response for {} did not include QueueUrl",
                                    request.name
                                ))
                            },
                        )?,
                    }
                } else if is_sqs_queue_already_exists(&response.body) {
                    sqs_lookup_queue_url(endpoint_url, &request.name)?.ok_or_else(|| {
                        EtherError::Runtime(format!(
                            "ministack SQS queue {} already exists but GetQueueUrl did not find it",
                            request.name
                        ))
                    })?
                } else {
                    return Err(query_failure(
                        "SQS",
                        "CreateQueue",
                        response.status,
                        &response.body,
                        &[],
                    ));
                }
            }
        };
        let queue_arn = sqs_get_queue_arn(endpoint_url, &queue_url)?;
        Ok(QueueInstance {
            name: request.name.clone(),
            queue_url,
            queue_arn,
            fifo: request.fifo,
            status: "available".to_string(),
        })
    }

    fn delete_queue(&self, endpoint_url: &str, queue_url: &str) -> Result<bool, EtherError> {
        let response = query_call(
            endpoint_url,
            "SQS",
            SQS_API_VERSION,
            "DeleteQueue",
            &[("QueueUrl", queue_url)],
            &[],
        )?;
        if (200..300).contains(&response.status) && parse_rds_error(&response.body).is_none() {
            return Ok(true);
        }
        if is_sqs_queue_not_found(&response.body) {
            return Ok(false);
        }
        Err(query_failure(
            "SQS",
            "DeleteQueue",
            response.status,
            &response.body,
            &[],
        ))
    }

    fn ensure_topic(
        &self,
        endpoint_url: &str,
        request: &TopicRequest,
    ) -> Result<TopicInstance, EtherError> {
        let response = query_call(
            endpoint_url,
            "SNS",
            SNS_API_VERSION,
            "CreateTopic",
            &[("Name", request.name.as_str())],
            &[],
        )?;
        if (200..300).contains(&response.status) && parse_rds_error(&response.body).is_none() {
            let topic_arn = extract_tag(&response.body, "TopicArn")
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
                .ok_or_else(|| {
                    EtherError::Runtime(format!(
                        "ministack SNS CreateTopic response for {} did not include TopicArn",
                        request.name
                    ))
                })?;
            return Ok(TopicInstance {
                name: request.name.clone(),
                topic_arn,
                status: "available".to_string(),
            });
        }
        Err(query_failure(
            "SNS",
            "CreateTopic",
            response.status,
            &response.body,
            &[],
        ))
    }

    fn delete_topic(&self, endpoint_url: &str, topic_arn: &str) -> Result<bool, EtherError> {
        let response = query_call(
            endpoint_url,
            "SNS",
            SNS_API_VERSION,
            "DeleteTopic",
            &[("TopicArn", topic_arn)],
            &[],
        )?;
        if (200..300).contains(&response.status) && parse_rds_error(&response.body).is_none() {
            return Ok(true);
        }
        let code = query_error_details(&response.body).map(|(code, _)| code);
        if is_not_found_code(
            code.as_deref(),
            &[
                "NotFound",
                "ResourceNotFoundException",
                "InvalidParameterValue",
            ],
        ) {
            return Ok(false);
        }
        Err(query_failure(
            "SNS",
            "DeleteTopic",
            response.status,
            &response.body,
            &[],
        ))
    }

    fn ensure_subscription(
        &self,
        endpoint_url: &str,
        request: &SubscriptionRequest,
    ) -> Result<SubscriptionInstance, EtherError> {
        let listed =
            sns_list_topic_subscription(endpoint_url, &request.topic_arn, &request.queue_arn)?;
        if let Some(subscription_arn) = listed {
            return Ok(SubscriptionInstance {
                topic: request.topic.clone(),
                queue: request.queue.clone(),
                subscription_arn,
                raw_message_delivery: request.raw_message_delivery,
                status: "available".to_string(),
            });
        }
        let mut params: Vec<(&str, &str)> = vec![
            ("TopicArn", request.topic_arn.as_str()),
            ("Protocol", "sqs"),
            ("Endpoint", request.queue_arn.as_str()),
        ];
        if request.raw_message_delivery {
            params.push(("Attributes.entry.1.key", "RawMessageDelivery"));
            params.push(("Attributes.entry.1.value", "true"));
        }
        let response = query_call(
            endpoint_url,
            "SNS",
            SNS_API_VERSION,
            "Subscribe",
            &params,
            &[],
        )?;
        if (200..300).contains(&response.status) && parse_rds_error(&response.body).is_none() {
            if let Some(subscription_arn) =
                parse_sns_subscription_arn_from_subscribe(&response.body)
            {
                return Ok(SubscriptionInstance {
                    topic: request.topic.clone(),
                    queue: request.queue.clone(),
                    subscription_arn,
                    raw_message_delivery: request.raw_message_delivery,
                    status: "available".to_string(),
                });
            }
            if let Some(subscription_arn) =
                sns_list_topic_subscription(endpoint_url, &request.topic_arn, &request.queue_arn)?
            {
                return Ok(SubscriptionInstance {
                    topic: request.topic.clone(),
                    queue: request.queue.clone(),
                    subscription_arn,
                    raw_message_delivery: request.raw_message_delivery,
                    status: "available".to_string(),
                });
            }
            return Err(EtherError::Runtime(format!(
                "ministack SNS Subscribe for topic {} and queue {} did not return a confirmed SubscriptionArn",
                request.topic, request.queue
            )));
        }
        Err(query_failure(
            "SNS",
            "Subscribe",
            response.status,
            &response.body,
            &[],
        ))
    }

    fn delete_subscription(
        &self,
        endpoint_url: &str,
        subscription_arn: &str,
    ) -> Result<bool, EtherError> {
        let response = query_call(
            endpoint_url,
            "SNS",
            SNS_API_VERSION,
            "Unsubscribe",
            &[("SubscriptionArn", subscription_arn)],
            &[],
        )?;
        if (200..300).contains(&response.status) && parse_rds_error(&response.body).is_none() {
            return Ok(true);
        }
        let code = query_error_details(&response.body).map(|(code, _)| code);
        if is_not_found_code(
            code.as_deref(),
            &[
                "NotFound",
                "InvalidParameterValue",
                "SubscriptionNotFound",
                "ResourceNotFoundException",
            ],
        ) {
            return Ok(false);
        }
        Err(query_failure(
            "SNS",
            "Unsubscribe",
            response.status,
            &response.body,
            &[],
        ))
    }

    fn ensure_event_bus(
        &self,
        endpoint_url: &str,
        request: &EventBusRequest,
    ) -> Result<EventBusInstance, EtherError> {
        let body = json_object(&[("Name", json_string(&request.name))]);
        let response = json_call(endpoint_url, "AWSEvents", "CreateEventBus", &body, &[])?;
        if (200..300).contains(&response.status) {
            return Ok(EventBusInstance {
                name: request.name.clone(),
                status: "available".to_string(),
            });
        }
        if json_error_code(&response.body).as_deref() == Some("ResourceAlreadyExistsException") {
            return Ok(EventBusInstance {
                name: request.name.clone(),
                status: "available".to_string(),
            });
        }
        Err(json_failure(
            "EventBridge",
            "CreateEventBus",
            response.status,
            &response.body,
            &[],
        ))
    }

    fn delete_event_bus(&self, endpoint_url: &str, name: &str) -> Result<bool, EtherError> {
        let body = json_object(&[("Name", json_string(name))]);
        let response = json_call(endpoint_url, "AWSEvents", "DeleteEventBus", &body, &[])?;
        if (200..300).contains(&response.status) {
            return Ok(true);
        }
        if json_error_code(&response.body).as_deref() == Some("ResourceNotFoundException") {
            return Ok(false);
        }
        Err(json_failure(
            "EventBridge",
            "DeleteEventBus",
            response.status,
            &response.body,
            &[],
        ))
    }

    fn ensure_event_rule(
        &self,
        endpoint_url: &str,
        request: &EventRuleRequest,
    ) -> Result<EventRuleInstance, EtherError> {
        let mut fields = vec![
            ("Name", json_string(&request.name)),
            ("EventBusName", json_string(&request.bus)),
            ("EventPattern", json_string(&request.event_pattern)),
            ("State", json_string(request.state.as_str())),
        ];
        if let Some(description) = &request.description {
            fields.push(("Description", json_string(description)));
        }
        let body = json_object(&fields);
        let response = json_call(endpoint_url, "AWSEvents", "PutRule", &body, &[])?;
        if (200..300).contains(&response.status) {
            return Ok(EventRuleInstance {
                bus: request.bus.clone(),
                name: request.name.clone(),
                state: request.state.as_str().to_string(),
                status: "available".to_string(),
            });
        }
        Err(json_failure(
            "EventBridge",
            "PutRule",
            response.status,
            &response.body,
            &[],
        ))
    }

    fn delete_event_rule(
        &self,
        endpoint_url: &str,
        bus: &str,
        name: &str,
    ) -> Result<bool, EtherError> {
        let body = json_object(&[
            ("Name", json_string(name)),
            ("EventBusName", json_string(bus)),
        ]);
        let response = json_call(endpoint_url, "AWSEvents", "DeleteRule", &body, &[])?;
        if (200..300).contains(&response.status) {
            return Ok(true);
        }
        if json_error_code(&response.body).as_deref() == Some("ResourceNotFoundException") {
            return Ok(false);
        }
        Err(json_failure(
            "EventBridge",
            "DeleteRule",
            response.status,
            &response.body,
            &[],
        ))
    }

    fn ensure_event_target(
        &self,
        endpoint_url: &str,
        request: &EventTargetRequest,
    ) -> Result<EventTargetInstance, EtherError> {
        let mut target_fields = vec![
            ("Id", json_string(&request.id)),
            ("Arn", json_string(&request.target_arn)),
        ];
        if let Some(input) = &request.input {
            target_fields.push(("Input", json_string(input)));
        }
        let targets = format!("[{}]", json_object(&target_fields));
        let body = json_object(&[
            ("Rule", json_string(&request.rule)),
            ("EventBusName", json_string(&request.bus)),
            ("Targets", targets),
        ]);
        let response = json_call(endpoint_url, "AWSEvents", "PutTargets", &body, &[])?;
        if (200..300).contains(&response.status) {
            eventbridge_failure_entries("PutTargets", &response.body)?;
            return Ok(EventTargetInstance {
                bus: request.bus.clone(),
                rule: request.rule.clone(),
                id: request.id.clone(),
                target_arn: request.target_arn.clone(),
                status: "available".to_string(),
            });
        }
        Err(json_failure(
            "EventBridge",
            "PutTargets",
            response.status,
            &response.body,
            &[],
        ))
    }

    fn delete_event_target(
        &self,
        endpoint_url: &str,
        bus: &str,
        rule: &str,
        id: &str,
    ) -> Result<bool, EtherError> {
        let body = json_object(&[
            ("Rule", json_string(rule)),
            ("EventBusName", json_string(bus)),
            ("Ids", format!("[{}]", json_string(id))),
        ]);
        let response = json_call(endpoint_url, "AWSEvents", "RemoveTargets", &body, &[])?;
        if (200..300).contains(&response.status) {
            eventbridge_failure_entries("RemoveTargets", &response.body)?;
            return Ok(true);
        }
        if json_error_code(&response.body).as_deref() == Some("ResourceNotFoundException") {
            return Ok(false);
        }
        Err(json_failure(
            "EventBridge",
            "RemoveTargets",
            response.status,
            &response.body,
            &[],
        ))
    }
}

fn parse_secret_arn(body: &str, name: &str) -> Result<String, EtherError> {
    let value: serde_json::Value = serde_json::from_str(body).map_err(|_| {
        EtherError::Runtime(format!(
            "ministack SecretsManager response for secret {name} was not valid JSON"
        ))
    })?;
    let arn = value
        .get("ARN")
        .and_then(|value| value.as_str())
        .map(str::trim)
        .unwrap_or_default();
    if arn.is_empty() {
        return Err(EtherError::Runtime(format!(
            "ministack SecretsManager response for secret {name} missing ARN"
        )));
    }
    Ok(arn.to_string())
}

fn describe_secret(
    endpoint_url: &str,
    name: &str,
    secrets: &[&str],
) -> Result<Option<(String, Option<String>)>, EtherError> {
    let body = json_object(&[("SecretId", json_string(name))]);
    let response = json_call(
        endpoint_url,
        "secretsmanager",
        "DescribeSecret",
        &body,
        secrets,
    )?;
    if (200..300).contains(&response.status) {
        let arn = parse_secret_arn(&response.body, name)?;
        let description = serde_json::from_str::<serde_json::Value>(&response.body)
            .ok()
            .and_then(|value| {
                value
                    .get("Description")
                    .and_then(|value| value.as_str())
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .map(str::to_string)
            });
        return Ok(Some((arn, description)));
    }
    if json_error_code(&response.body).as_deref() == Some("ResourceNotFoundException") {
        return Ok(None);
    }
    Err(json_failure(
        "secretsmanager",
        "DescribeSecret",
        response.status,
        &response.body,
        secrets,
    ))
}

fn put_secret_value(
    endpoint_url: &str,
    name: &str,
    value: &str,
    secrets: &[&str],
) -> Result<(), EtherError> {
    let body = json_object(&[
        ("SecretId", json_string(name)),
        ("SecretString", json_string(value)),
    ]);
    let response = json_call(
        endpoint_url,
        "secretsmanager",
        "PutSecretValue",
        &body,
        secrets,
    )?;
    if (200..300).contains(&response.status) {
        return Ok(());
    }
    Err(json_failure(
        "secretsmanager",
        "PutSecretValue",
        response.status,
        &response.body,
        secrets,
    ))
}

fn sqs_lookup_queue_url(endpoint_url: &str, name: &str) -> Result<Option<String>, EtherError> {
    let response = query_call(
        endpoint_url,
        "SQS",
        SQS_API_VERSION,
        "GetQueueUrl",
        &[("QueueName", name)],
        &[],
    )?;
    if (200..300).contains(&response.status) && parse_rds_error(&response.body).is_none() {
        let url = extract_tag(&response.body, "QueueUrl")
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .ok_or_else(|| {
                EtherError::Runtime(format!(
                    "ministack SQS GetQueueUrl response for {name} did not include QueueUrl"
                ))
            })?;
        return Ok(Some(url));
    }
    if is_sqs_queue_not_found(&response.body) {
        return Ok(None);
    }
    Err(query_failure(
        "SQS",
        "GetQueueUrl",
        response.status,
        &response.body,
        &[],
    ))
}

fn sqs_get_queue_arn(endpoint_url: &str, queue_url: &str) -> Result<String, EtherError> {
    let response = query_call(
        endpoint_url,
        "SQS",
        SQS_API_VERSION,
        "GetQueueAttributes",
        &[("QueueUrl", queue_url), ("AttributeName.1", "QueueArn")],
        &[],
    )?;
    if (200..300).contains(&response.status) && parse_rds_error(&response.body).is_none() {
        return parse_sqs_queue_arn(&response.body).ok_or_else(|| {
            EtherError::Runtime(format!(
                "ministack SQS GetQueueAttributes response for {queue_url} did not include QueueArn"
            ))
        });
    }
    Err(query_failure(
        "SQS",
        "GetQueueAttributes",
        response.status,
        &response.body,
        &[],
    ))
}

fn sns_list_topic_subscription(
    endpoint_url: &str,
    topic_arn: &str,
    queue_arn: &str,
) -> Result<Option<String>, EtherError> {
    let response = query_call(
        endpoint_url,
        "SNS",
        SNS_API_VERSION,
        "ListSubscriptionsByTopic",
        &[("TopicArn", topic_arn)],
        &[],
    )?;
    if (200..300).contains(&response.status) && parse_rds_error(&response.body).is_none() {
        return Ok(parse_sns_subscription_arn(&response.body, queue_arn));
    }
    Err(query_failure(
        "SNS",
        "ListSubscriptionsByTopic",
        response.status,
        &response.body,
        &[],
    ))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::domain::EventRuleState;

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

    fn secret_request(name: &str, value: &str) -> SecretRequest {
        SecretRequest {
            name: name.to_string(),
            description: Some("secret description".to_string()),
            value: value.to_string(),
            local_dummy_credentials: value == "ether-local",
        }
    }

    #[test]
    fn ministack_secrets_manager_creates_updates_and_redacts_secret_errors() {
        let secrets = Arc::new(Mutex::new(BTreeMap::<String, String>::new()));
        let server_secrets = secrets.clone();
        let (port, requests) = spawn_server(move |request, _| {
            let target = request
                .headers
                .get("x-amz-target")
                .map(String::as_str)
                .unwrap_or_default();
            let body: serde_json::Value =
                serde_json::from_str(&request.body).unwrap_or(serde_json::Value::Null);
            let name = body
                .get("SecretId")
                .or_else(|| body.get("Name"))
                .and_then(|value| value.as_str())
                .unwrap_or_default();
            match target {
                "secretsmanager.DescribeSecret" => {
                    let guard = server_secrets.lock().expect("secrets mutex");
                    if let Some(value) = guard.get(name) {
                        (
                            200,
                            serde_json::json!({
                                "ARN": format!("arn:aws:secretsmanager:us-east-1:0:secret:{name}"),
                                "Name": name,
                                "Description": "stored description",
                                "SecretString": value,
                            })
                            .to_string(),
                        )
                    } else {
                        (
                            400,
                            "{\"__type\":\"com.amazonaws.secretsmanager#ResourceNotFoundException\",\"message\":\"not found\"}".to_string(),
                        )
                    }
                }
                "secretsmanager.CreateSecret" => {
                    let value = body
                        .get("SecretString")
                        .and_then(|value| value.as_str())
                        .unwrap_or_default()
                        .to_string();
                    let mut guard = server_secrets.lock().expect("secrets mutex");
                    if guard.contains_key(name) {
                        (
                            400,
                            "{\"__type\":\"ResourceExistsException\",\"message\":\"exists\"}"
                                .to_string(),
                        )
                    } else {
                        guard.insert(name.to_string(), value);
                        (
                            200,
                            serde_json::json!({
                                "ARN": format!("arn:aws:secretsmanager:us-east-1:0:secret:{name}"),
                            })
                            .to_string(),
                        )
                    }
                }
                "secretsmanager.PutSecretValue" => {
                    let value = body
                        .get("SecretString")
                        .and_then(|value| value.as_str())
                        .unwrap_or_default()
                        .to_string();
                    let mut guard = server_secrets.lock().expect("secrets mutex");
                    if guard.contains_key(name) {
                        guard.insert(name.to_string(), value);
                        (200, "{\"VersionId\":\"v2\"}".to_string())
                    } else {
                        (
                            400,
                            "{\"__type\":\"ResourceNotFoundException\",\"message\":\"missing\"}"
                                .to_string(),
                        )
                    }
                }
                "secretsmanager.DeleteSecret" => {
                    let mut guard = server_secrets.lock().expect("secrets mutex");
                    if guard.remove(name).is_some() {
                        (200, "{}".to_string())
                    } else {
                        (
                            400,
                            "{\"__type\":\"ResourceNotFoundException\",\"message\":\"missing\"}"
                                .to_string(),
                        )
                    }
                }
                _ => (404, "{}".to_string()),
            }
        });
        let endpoint = format!("http://localhost:{port}");
        let client = HttpMinistackClient::new();

        let first = client
            .ensure_secret(&endpoint, &secret_request("app/secret", "first-value"))
            .expect("create secret");
        assert_eq!(
            first.arn,
            "arn:aws:secretsmanager:us-east-1:0:secret:app/secret"
        );
        assert_eq!(first.description.as_deref(), Some("secret description"));
        assert_eq!(first.status, "available");
        assert!(!first.local_dummy_credentials);

        let second = client
            .ensure_secret(&endpoint, &secret_request("app/secret", "second-value"))
            .expect("update secret");
        assert_eq!(second.description.as_deref(), Some("stored description"));

        let recorded = requests.lock().expect("requests").clone();
        let targets: Vec<&str> = recorded
            .iter()
            .map(|request| {
                request
                    .headers
                    .get("x-amz-target")
                    .map(String::as_str)
                    .unwrap_or_default()
            })
            .collect();
        assert_eq!(
            targets,
            vec![
                "secretsmanager.DescribeSecret",
                "secretsmanager.CreateSecret",
                "secretsmanager.DescribeSecret",
                "secretsmanager.PutSecretValue",
            ]
        );
        let create = &recorded[1];
        assert_eq!(
            create.headers.get("content-type").map(String::as_str),
            Some("application/x-amz-json-1.1")
        );
        for token in [
            "\"Name\":\"app/secret\"",
            "\"Description\":\"secret description\"",
            "\"SecretString\":\"first-value\"",
        ] {
            assert!(
                create.body.contains(token),
                "missing {token}: {}",
                create.body
            );
        }
        assert!(recorded[3]
            .body
            .contains("\"SecretString\":\"second-value\""));
        assert_eq!(
            secrets
                .lock()
                .expect("secrets mutex")
                .get("app/secret")
                .map(String::as_str),
            Some("second-value")
        );
        assert!(client
            .delete_secret(&endpoint, "app/secret")
            .expect("delete secret"));
        assert!(!client
            .delete_secret(&endpoint, "app/secret")
            .expect("already deleted"));
        let delete = requests
            .lock()
            .expect("requests")
            .iter()
            .find(|request| {
                request.headers.get("x-amz-target").map(String::as_str)
                    == Some("secretsmanager.DeleteSecret")
            })
            .cloned()
            .expect("delete request");
        assert!(delete.body.contains("\"ForceDeleteWithoutRecovery\":true"));

        let describe_calls = Arc::new(AtomicUsize::new(0));
        let describe_counter = describe_calls.clone();
        let (fallback_port, fallback_requests) = spawn_server(move |request, _| {
            let target = request
                .headers
                .get("x-amz-target")
                .map(String::as_str)
                .unwrap_or_default();
            match target {
                "secretsmanager.DescribeSecret" => {
                    let count = describe_counter.fetch_add(1, Ordering::SeqCst);
                    if count == 0 {
                        (
                            400,
                            "{\"__type\":\"ResourceNotFoundException\",\"message\":\"missing\"}"
                                .to_string(),
                        )
                    } else {
                        (
                            200,
                            "{\"ARN\":\"arn:aws:secretsmanager:us-east-1:0:secret:existing\"}"
                                .to_string(),
                        )
                    }
                }
                "secretsmanager.CreateSecret" => (
                    400,
                    "{\"__type\":\"ResourceExistsException\",\"message\":\"exists\"}".to_string(),
                ),
                "secretsmanager.PutSecretValue" => (200, "{}".to_string()),
                _ => (404, "{}".to_string()),
            }
        });
        let fallback = client
            .ensure_secret(
                &format!("http://localhost:{fallback_port}"),
                &secret_request("existing", "value"),
            )
            .expect("resource exists fallback");
        assert_eq!(
            fallback.arn,
            "arn:aws:secretsmanager:us-east-1:0:secret:existing"
        );
        let recorded = fallback_requests.lock().expect("requests").clone();
        let actions: Vec<&str> = recorded
            .iter()
            .map(|request| {
                request
                    .headers
                    .get("x-amz-target")
                    .map(String::as_str)
                    .unwrap_or_default()
            })
            .collect();
        assert_eq!(
            actions,
            vec![
                "secretsmanager.DescribeSecret",
                "secretsmanager.CreateSecret",
                "secretsmanager.DescribeSecret",
                "secretsmanager.PutSecretValue",
            ]
        );

        let leaked = "super-secret\nvalue";
        let (error_port, _) = spawn_server(move |request, _| {
            let target = request
                .headers
                .get("x-amz-target")
                .map(String::as_str)
                .unwrap_or_default();
            if target == "secretsmanager.DescribeSecret" {
                return (
                    400,
                    "{\"__type\":\"ResourceNotFoundException\",\"message\":\"missing\"}"
                        .to_string(),
                );
            }
            let message = format!(
                "echo {leaked} and {} and {}",
                leaked.replace('\n', "\\n"),
                form_encode_component(leaked)
            );
            (
                400,
                serde_json::json!({"__type": "InternalFailure", "message": message}).to_string(),
            )
        });
        let error = client
            .ensure_secret(
                &format!("http://localhost:{error_port}"),
                &secret_request("bad", leaked),
            )
            .expect_err("secret create fails");
        let message = error.to_string();
        assert!(matches!(error, EtherError::Runtime(_)));
        assert!(message.contains("CreateSecret"), "{message}");
        assert!(message.contains("400"), "{message}");
        assert!(message.contains("InternalFailure"), "{message}");
        assert!(message.contains("<redacted>"), "{message}");
        assert!(!message.contains("super-secret"), "{message}");
        assert!(!message.contains("super-secret%0Avalue"), "{message}");
    }

    fn queue_request() -> QueueRequest {
        QueueRequest {
            name: "orders.fifo".to_string(),
            fifo: true,
            content_based_deduplication: true,
            visibility_timeout_seconds: 45,
            message_retention_seconds: 600,
            delay_seconds: 5,
            receive_wait_time_seconds: 10,
            dead_letter_queue_arn: Some("arn:aws:sqs:us-east-1:0:orders-dlq".to_string()),
            max_receive_count: Some(3),
        }
    }

    #[test]
    fn ministack_sqs_queue_ensure_is_idempotent_and_parses_attributes() {
        let exists = Arc::new(Mutex::new(false));
        let server_exists = exists.clone();
        let create_calls = Arc::new(AtomicUsize::new(0));
        let create_counter = create_calls.clone();
        let (port, requests) = spawn_server(move |request, _| {
            if request.body.contains("Action=GetQueueUrl") {
                let guard = server_exists.lock().expect("exists mutex");
                if *guard {
                    return (
                        200,
                        "<GetQueueUrlResponse><GetQueueUrlResult><QueueUrl>http://localhost:4566/000000000000/orders.fifo</QueueUrl></GetQueueUrlResult></GetQueueUrlResponse>".to_string(),
                    );
                }
                return (
                    400,
                    cache_error_xml("AWS.SimpleQueueService.NonExistentQueue", "missing"),
                );
            }
            if request.body.contains("Action=CreateQueue") {
                create_counter.fetch_add(1, Ordering::SeqCst);
                *server_exists.lock().expect("exists mutex") = true;
                return (
                    200,
                    "<CreateQueueResponse><CreateQueueResult><QueueUrl>http://localhost:4566/000000000000/orders.fifo</QueueUrl></CreateQueueResult></CreateQueueResponse>".to_string(),
                );
            }
            if request.body.contains("Action=GetQueueAttributes") {
                return (
                    200,
                    "<GetQueueAttributesResponse><GetQueueAttributesResult><Attributes><Attribute><Name>QueueArn</Name><Value>arn:aws:sqs:us-east-1:0:orders.fifo</Value></Attribute></Attributes></GetQueueAttributesResult></GetQueueAttributesResponse>".to_string(),
                );
            }
            if request.body.contains("Action=DeleteQueue") {
                if request.body.contains("QueueUrl=missing") {
                    return (
                        400,
                        cache_error_xml("AWS.SimpleQueueService.NonExistentQueue", "missing"),
                    );
                }
                return (200, "<DeleteQueueResponse/>".to_string());
            }
            (404, "unhandled".to_string())
        });
        let endpoint = format!("http://localhost:{port}");
        let client = HttpMinistackClient::new();
        let request = queue_request();

        let created = client
            .ensure_queue(&endpoint, &request)
            .expect("create queue");
        assert_eq!(created.name, "orders.fifo");
        assert_eq!(
            created.queue_url,
            "http://localhost:4566/000000000000/orders.fifo"
        );
        assert_eq!(created.queue_arn, "arn:aws:sqs:us-east-1:0:orders.fifo");
        assert!(created.fifo);
        assert_eq!(
            client
                .ensure_queue(&endpoint, &request)
                .expect("existing queue")
                .queue_arn,
            "arn:aws:sqs:us-east-1:0:orders.fifo"
        );
        assert_eq!(create_calls.load(Ordering::SeqCst), 1);

        let recorded = requests.lock().expect("requests").clone();
        let create = recorded
            .iter()
            .find(|request| request.body.contains("Action=CreateQueue"))
            .expect("create queue request");
        assert_eq!(
            create.headers.get("content-type").map(String::as_str),
            Some("application/x-www-form-urlencoded")
        );
        for token in [
            "Action=CreateQueue",
            "Version=2012-11-05",
            "QueueName=orders.fifo",
            "Attribute.1.Name=VisibilityTimeout",
            "Attribute.1.Value=45",
            "Attribute.2.Name=MessageRetentionPeriod",
            "Attribute.2.Value=600",
            "Attribute.3.Name=DelaySeconds",
            "Attribute.3.Value=5",
            "Attribute.4.Name=ReceiveMessageWaitTimeSeconds",
            "Attribute.4.Value=10",
            "Attribute.5.Name=FifoQueue",
            "Attribute.5.Value=true",
            "Attribute.6.Name=ContentBasedDeduplication",
            "Attribute.6.Value=true",
            "Attribute.7.Name=RedrivePolicy",
        ] {
            assert!(
                create.body.contains(token),
                "missing {token}: {}",
                create.body
            );
        }
        let redrive_marker = "Attribute.7.Value=";
        let redrive = &create.body
            [create.body.find(redrive_marker).expect("redrive") + redrive_marker.len()..];
        let decoded_redrive = redrive
            .split('&')
            .next()
            .unwrap_or_default()
            .replace("%7B", "{")
            .replace("%7D", "}")
            .replace("%22", "\"")
            .replace("%3A", ":")
            .replace("%2C", ",");
        assert!(
            decoded_redrive
                .contains("\"deadLetterTargetArn\":\"arn:aws:sqs:us-east-1:0:orders-dlq\""),
            "{decoded_redrive}"
        );
        assert!(
            decoded_redrive.contains("\"maxReceiveCount\":\"3\""),
            "{decoded_redrive}"
        );

        assert!(client
            .delete_queue(&endpoint, "http://localhost:4566/000000000000/orders.fifo")
            .expect("delete queue"));
        assert!(!client
            .delete_queue(&endpoint, "missing")
            .expect("missing delete"));
        assert!(requests
            .lock()
            .expect("requests")
            .iter()
            .any(|request| request
                .body
                .contains("QueueUrl=http%3A%2F%2Flocalhost%3A4566%2F000000000000%2Forders.fifo")));

        let get_url_calls = Arc::new(AtomicUsize::new(0));
        let get_counter = get_url_calls.clone();
        let (fallback_port, fallback_requests) = spawn_server(move |request, _| {
            if request.body.contains("Action=GetQueueUrl") {
                let count = get_counter.fetch_add(1, Ordering::SeqCst);
                if count == 0 {
                    return (
                        400,
                        cache_error_xml("AWS.SimpleQueueService.NonExistentQueue", "missing"),
                    );
                }
                return (
                    200,
                    "<GetQueueUrlResponse><GetQueueUrlResult><QueueUrl>http://localhost:4566/q</QueueUrl></GetQueueUrlResult></GetQueueUrlResponse>".to_string(),
                );
            }
            if request.body.contains("Action=CreateQueue") {
                return (400, cache_error_xml("QueueAlreadyExists", "exists"));
            }
            if request.body.contains("Action=GetQueueAttributes") {
                return (
                    200,
                    "<GetQueueAttributesResponse><GetQueueAttributesResult><QueueArn>arn:aws:sqs:us-east-1:0:fallback</QueueArn></GetQueueAttributesResult></GetQueueAttributesResponse>".to_string(),
                );
            }
            (404, "unhandled".to_string())
        });
        let mut fallback_request = queue_request();
        fallback_request.name = "fallback".to_string();
        fallback_request.fifo = false;
        fallback_request.content_based_deduplication = false;
        fallback_request.dead_letter_queue_arn = None;
        fallback_request.max_receive_count = None;
        let fallback = client
            .ensure_queue(
                &format!("http://localhost:{fallback_port}"),
                &fallback_request,
            )
            .expect("already exists fallback");
        assert_eq!(fallback.queue_arn, "arn:aws:sqs:us-east-1:0:fallback");
        let recorded = fallback_requests.lock().expect("requests").clone();
        assert!(recorded
            .iter()
            .any(|request| request.body.contains("Action=CreateQueue")));
        assert!(
            recorded
                .iter()
                .filter(|request| request.body.contains("Action=GetQueueUrl"))
                .count()
                >= 2
        );
    }

    #[test]
    fn ministack_sns_topic_subscription_and_eventbridge_rule_target_idempotency() {
        let subscribe_calls = Arc::new(AtomicUsize::new(0));
        let subscribe_counter = subscribe_calls.clone();
        let (sns_port, sns_requests) = spawn_server(move |request, _| {
            if request.body.contains("Action=CreateTopic") {
                return (
                    200,
                    "<CreateTopicResponse><CreateTopicResult><TopicArn>arn:aws:sns:us-east-1:0:smoke</TopicArn></CreateTopicResult></CreateTopicResponse>".to_string(),
                );
            }
            if request.body.contains("Action=ListSubscriptionsByTopic") {
                if request
                    .body
                    .contains("TopicArn=arn%3Aaws%3Asns%3Aus-east-1%3A0%3Aexisting")
                {
                    return (
                        200,
                        "<ListSubscriptionsByTopicResponse><ListSubscriptionsByTopicResult><Subscriptions><Subscription><SubscriptionArn>arn:existing</SubscriptionArn><Protocol>sqs</Protocol><Endpoint>arn:aws:sqs:us-east-1:0:q</Endpoint></Subscription></Subscriptions></ListSubscriptionsByTopicResult></ListSubscriptionsByTopicResponse>".to_string(),
                    );
                }
                return (
                    200,
                    "<ListSubscriptionsByTopicResponse><ListSubscriptionsByTopicResult><Subscriptions></Subscriptions></ListSubscriptionsByTopicResult></ListSubscriptionsByTopicResponse>".to_string(),
                );
            }
            if request.body.contains("Action=Subscribe") {
                subscribe_counter.fetch_add(1, Ordering::SeqCst);
                return (
                    200,
                    "<SubscribeResponse><SubscribeResult><SubscriptionArn>arn:aws:sns:us-east-1:0:smoke:created</SubscriptionArn></SubscribeResult></SubscribeResponse>".to_string(),
                );
            }
            if request.body.contains("Action=Unsubscribe") {
                if request.body.contains("SubscriptionArn=missing") {
                    return (400, cache_error_xml("NotFound", "missing"));
                }
                return (200, "<UnsubscribeResponse/>".to_string());
            }
            if request.body.contains("Action=DeleteTopic") {
                if request.body.contains("missing") {
                    return (400, cache_error_xml("NotFound", "missing"));
                }
                return (200, "<DeleteTopicResponse/>".to_string());
            }
            (404, "unhandled".to_string())
        });
        let client = HttpMinistackClient::new();
        let sns_endpoint = format!("http://localhost:{sns_port}");
        let topic = client
            .ensure_topic(
                &sns_endpoint,
                &TopicRequest {
                    name: "smoke".to_string(),
                },
            )
            .expect("create topic");
        assert_eq!(topic.topic_arn, "arn:aws:sns:us-east-1:0:smoke");
        let request = SubscriptionRequest {
            topic: "smoke".to_string(),
            queue: "q".to_string(),
            topic_arn: "arn:aws:sns:us-east-1:0:smoke".to_string(),
            queue_arn: "arn:aws:sqs:us-east-1:0:q".to_string(),
            raw_message_delivery: true,
        };
        let sub = client
            .ensure_subscription(&sns_endpoint, &request)
            .expect("create subscription");
        assert_eq!(
            sub.subscription_arn,
            "arn:aws:sns:us-east-1:0:smoke:created"
        );
        assert!(sub.raw_message_delivery);
        let existing = client
            .ensure_subscription(
                &sns_endpoint,
                &SubscriptionRequest {
                    topic_arn: "arn:aws:sns:us-east-1:0:existing".to_string(),
                    ..request.clone()
                },
            )
            .expect("existing subscription");
        assert_eq!(existing.subscription_arn, "arn:existing");
        assert_eq!(subscribe_calls.load(Ordering::SeqCst), 1);
        let subscribe_request = sns_requests
            .lock()
            .expect("requests")
            .iter()
            .find(|request| request.body.contains("Action=Subscribe"))
            .cloned()
            .expect("subscribe request");
        for token in [
            "Version=2010-03-31",
            "Protocol=sqs",
            "Endpoint=arn%3Aaws%3Asqs%3Aus-east-1%3A0%3Aq",
            "Attributes.entry.1.key=RawMessageDelivery",
            "Attributes.entry.1.value=true",
        ] {
            assert!(
                subscribe_request.body.contains(token),
                "missing {token}: {}",
                subscribe_request.body
            );
        }
        assert!(client
            .delete_subscription(&sns_endpoint, "arn:created")
            .expect("delete subscription"));
        assert!(!client
            .delete_subscription(&sns_endpoint, "missing")
            .expect("missing subscription"));
        assert!(client
            .delete_topic(&sns_endpoint, "arn:aws:sns:us-east-1:0:t")
            .expect("delete topic"));
        assert!(!client
            .delete_topic(&sns_endpoint, "missing")
            .expect("missing topic"));

        let (events_port, event_requests) = spawn_server(move |request, _| {
            let target = request
                .headers
                .get("x-amz-target")
                .map(String::as_str)
                .unwrap_or_default();
            let body = &request.body;
            match target {
                "AWSEvents.CreateEventBus" => {
                    if body.contains("existing-bus") {
                        (
                            400,
                            "{\"__type\":\"ResourceAlreadyExistsException\",\"message\":\"exists\"}"
                                .to_string(),
                        )
                    } else {
                        (200, "{}".to_string())
                    }
                }
                "AWSEvents.PutRule" => (200, "{}".to_string()),
                "AWSEvents.PutTargets" => {
                    if body.contains("failing-target") {
                        (
                            200,
                            "{\"FailedEntryCount\":1,\"FailedEntries\":[{\"ErrorCode\":\"InvalidTarget\",\"ErrorMessage\":\"bad target\",\"TargetId\":\"failing-target\"}]}".to_string(),
                        )
                    } else {
                        (
                            200,
                            "{\"FailedEntryCount\":0,\"FailedEntries\":[]}".to_string(),
                        )
                    }
                }
                "AWSEvents.RemoveTargets" | "AWSEvents.DeleteRule" | "AWSEvents.DeleteEventBus" => {
                    if body.contains("missing") {
                        (
                            400,
                            "{\"__type\":\"ResourceNotFoundException\",\"message\":\"missing\"}"
                                .to_string(),
                        )
                    } else {
                        (200, "{}".to_string())
                    }
                }
                _ => (404, "{}".to_string()),
            }
        });
        let events_endpoint = format!("http://localhost:{events_port}");
        let bus = client
            .ensure_event_bus(
                &events_endpoint,
                &EventBusRequest {
                    name: "existing-bus".to_string(),
                },
            )
            .expect("already existing bus is idempotent");
        assert_eq!(bus.status, "available");
        let rule_request = EventRuleRequest {
            bus: "existing-bus".to_string(),
            name: "rule".to_string(),
            event_pattern: "{\"source\":[\"test\"]}".to_string(),
            state: EventRuleState::Disabled,
            description: Some("rule description".to_string()),
        };
        let rule = client
            .ensure_event_rule(&events_endpoint, &rule_request)
            .expect("put rule");
        assert_eq!(rule.status, "available");
        assert_eq!(rule.state, "DISABLED");
        let target_request = EventTargetRequest {
            bus: "existing-bus".to_string(),
            rule: "rule".to_string(),
            id: "target".to_string(),
            target_arn: "arn:aws:sqs:us-east-1:0:q".to_string(),
            input: Some("{\"constant\":true}".to_string()),
        };
        assert_eq!(
            client
                .ensure_event_target(&events_endpoint, &target_request)
                .expect("put target")
                .status,
            "available"
        );
        let failing = client
            .ensure_event_target(
                &events_endpoint,
                &EventTargetRequest {
                    id: "failing-target".to_string(),
                    ..target_request.clone()
                },
            )
            .expect_err("failed entry count");
        let message = failing.to_string();
        assert!(message.contains("InvalidTarget"), "{message}");
        assert!(message.contains("failing-target"), "{message}");
        assert!(message.contains("bad target"), "{message}");

        assert!(client
            .delete_event_target(&events_endpoint, "existing-bus", "rule", "target")
            .expect("remove target"));
        assert!(!client
            .delete_event_target(&events_endpoint, "existing-bus", "rule", "missing")
            .expect("missing target"));
        assert!(client
            .delete_event_rule(&events_endpoint, "existing-bus", "rule")
            .expect("delete rule"));
        assert!(!client
            .delete_event_rule(&events_endpoint, "existing-bus", "missing")
            .expect("missing rule"));
        assert!(client
            .delete_event_bus(&events_endpoint, "existing-bus")
            .expect("delete bus"));
        assert!(!client
            .delete_event_bus(&events_endpoint, "missing")
            .expect("missing bus"));

        let recorded = event_requests.lock().expect("requests").clone();
        let put_rule = recorded
            .iter()
            .find(|request| {
                request.headers.get("x-amz-target").map(String::as_str) == Some("AWSEvents.PutRule")
            })
            .expect("put rule request");
        for token in [
            "\"Name\":\"rule\"",
            "\"EventBusName\":\"existing-bus\"",
            "\"EventPattern\":\"{\\\"source\\\":[\\\"test\\\"]}\"",
            "\"State\":\"DISABLED\"",
            "\"Description\":\"rule description\"",
        ] {
            assert!(
                put_rule.body.contains(token),
                "missing {token}: {}",
                put_rule.body
            );
        }
        let put_targets = recorded
            .iter()
            .find(|request| {
                request.headers.get("x-amz-target").map(String::as_str)
                    == Some("AWSEvents.PutTargets")
            })
            .expect("put targets request");
        for token in [
            "\"Rule\":\"rule\"",
            "\"EventBusName\":\"existing-bus\"",
            "\"Id\":\"target\"",
            "\"Arn\":\"arn:aws:sqs:us-east-1:0:q\"",
            "\"Input\":\"{\\\"constant\\\":true}\"",
        ] {
            assert!(
                put_targets.body.contains(token),
                "missing {token}: {}",
                put_targets.body
            );
        }
        let remove_targets = recorded
            .iter()
            .find(|request| {
                request.headers.get("x-amz-target").map(String::as_str)
                    == Some("AWSEvents.RemoveTargets")
            })
            .expect("remove targets request");
        assert!(remove_targets.body.contains("\"Ids\":[\"target\"]"));
    }
}
