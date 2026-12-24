use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::thread;
use std::time::{Duration, Instant};

use crate::domain::EtherError;
use crate::infrastructure::socket::decode_chunked_body;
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

fn exchange(
    endpoint_url: &str,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &[u8],
) -> Result<HttpResponse, EtherError> {
    let addr = parse_endpoint(endpoint_url)?;
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_millis(500))
        .map_err(|error| EtherError::Runtime(format!("ministack request failed: {error}")))?;
    let _ = stream.set_read_timeout(Some(Duration::from_millis(1000)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(1000)));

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

    let text = String::from_utf8_lossy(&raw);
    let status_line = text.lines().next().unwrap_or_default();
    let status = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|value| value.parse::<u16>().ok())
        .ok_or_else(|| EtherError::Runtime("invalid ministack HTTP status line".to_string()))?;
    let header_end = raw
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .ok_or_else(|| {
            EtherError::Runtime(
                "invalid ministack HTTP response: missing header terminator".to_string(),
            )
        })?;
    let head = String::from_utf8_lossy(&raw[..header_end]);
    let chunked = head.lines().skip(1).any(|line| {
        line.split_once(':').is_some_and(|(name, value)| {
            name.trim().eq_ignore_ascii_case("transfer-encoding")
                && value
                    .split(',')
                    .any(|token| token.trim().eq_ignore_ascii_case("chunked"))
        })
    });
    let raw_body = &raw[header_end + 4..];
    let decoded_body = if chunked {
        decode_chunked_body(raw_body).map_err(|error| {
            EtherError::Runtime(format!("invalid ministack HTTP response: {error}"))
        })?
    } else {
        raw_body.to_vec()
    };
    let body = String::from_utf8_lossy(&decoded_body).into_owned();
    Ok(HttpResponse { status, body })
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
        let mut body_len = raw.len().saturating_sub(header_end + 4);
        while body_len < content_length {
            let read = stream.read(&mut buffer).ok()?;
            if read == 0 {
                break;
            }
            raw.extend_from_slice(&buffer[..read]);
            body_len += read;
        }
        Some(RecordedHttpRequest {
            method,
            path,
            headers,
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
}
