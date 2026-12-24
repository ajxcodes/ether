use std::path::Path;

use crate::domain::EtherError;

pub trait SocketTransport {
    fn exchange(
        &self,
        request: http::Request<Vec<u8>>,
    ) -> Result<http::Response<Vec<u8>>, EtherError>;
}

fn map_connect_error(path: &Path, error: std::io::Error) -> EtherError {
    if error.kind() == std::io::ErrorKind::PermissionDenied {
        EtherError::SocketPermissionDenied(format!("{}: {error}", path.display()))
    } else {
        EtherError::Socket(error.to_string())
    }
}

pub(crate) fn encode_request(request: &http::Request<Vec<u8>>) -> Vec<u8> {
    use http::header::{CONTENT_LENGTH, HOST};

    let target = request
        .uri()
        .path_and_query()
        .map(|value| value.as_str())
        .unwrap_or("/");
    let method = request.method().as_str();
    let body = request.body();

    let mut encoded = Vec::new();
    encoded.extend_from_slice(format!("{method} {target} HTTP/1.1\r\n").as_bytes());

    let mut has_host = false;
    let mut has_content_length = false;
    for (name, value) in request.headers() {
        if name == HOST {
            has_host = true;
        }
        if name == CONTENT_LENGTH {
            has_content_length = true;
        }
        encoded.extend_from_slice(name.as_str().as_bytes());
        encoded.extend_from_slice(b": ");
        encoded.extend_from_slice(value.as_bytes());
        encoded.extend_from_slice(b"\r\n");
    }
    if !has_host {
        let host = request.uri().host().unwrap_or("localhost");
        encoded.extend_from_slice(format!("Host: {host}\r\n").as_bytes());
    }
    if !has_content_length {
        encoded.extend_from_slice(format!("Content-Length: {}\r\n", body.len()).as_bytes());
    }
    encoded.extend_from_slice(b"\r\n");
    encoded.extend_from_slice(body);
    encoded
}

pub(crate) fn decode_chunked_body(raw_body: &[u8]) -> Result<Vec<u8>, EtherError> {
    let mut decoded = Vec::new();
    let mut cursor = 0usize;

    loop {
        let line_end = find_crlf(raw_body, cursor).ok_or_else(|| {
            EtherError::Socket(
                "malformed HTTP response: missing chunk size line terminator".to_string(),
            )
        })?;
        let size_line = std::str::from_utf8(&raw_body[cursor..line_end]).map_err(|error| {
            EtherError::Socket(format!("malformed HTTP response chunk size: {error}"))
        })?;
        let size_token = size_line.split(';').next().unwrap_or_default().trim();
        if size_token.is_empty() {
            return Err(EtherError::Socket(
                "malformed HTTP response: empty chunk size".to_string(),
            ));
        }
        let chunk_size = usize::from_str_radix(size_token, 16).map_err(|_| {
            EtherError::Socket(format!(
                "malformed HTTP response chunk size: {size_token:?}"
            ))
        })?;
        cursor = line_end + 2;

        if chunk_size == 0 {
            loop {
                let trailer_end = find_crlf(raw_body, cursor).ok_or_else(|| {
                    EtherError::Socket(
                        "malformed HTTP response: unterminated chunked trailers".to_string(),
                    )
                })?;
                if trailer_end == cursor {
                    break;
                }
                let trailer =
                    std::str::from_utf8(&raw_body[cursor..trailer_end]).map_err(|error| {
                        EtherError::Socket(format!("malformed HTTP response trailer: {error}"))
                    })?;
                if trailer.split_once(':').is_none() {
                    return Err(EtherError::Socket(
                        "malformed HTTP response trailer".to_string(),
                    ));
                }
                cursor = trailer_end + 2;
            }
            break;
        }

        let chunk_end = cursor.checked_add(chunk_size).ok_or_else(|| {
            EtherError::Socket("malformed HTTP response: chunk size overflow".to_string())
        })?;
        if chunk_end > raw_body.len() {
            return Err(EtherError::Socket(
                "malformed HTTP response: truncated chunked body".to_string(),
            ));
        }
        decoded.extend_from_slice(&raw_body[cursor..chunk_end]);
        if !matches!(raw_body.get(chunk_end..), Some(rest) if rest.starts_with(b"\r\n")) {
            return Err(EtherError::Socket(
                "malformed HTTP response: missing CRLF after chunk data".to_string(),
            ));
        }
        cursor = chunk_end + 2;
    }

    Ok(decoded)
}

fn find_crlf(bytes: &[u8], start: usize) -> Option<usize> {
    bytes
        .get(start..)?
        .windows(2)
        .position(|window| window == b"\r\n")
        .map(|offset| start + offset)
}

pub(crate) fn decode_response(raw: &[u8]) -> Result<http::Response<Vec<u8>>, EtherError> {
    use http::header::{HeaderName, HeaderValue, CONTENT_LENGTH, TRANSFER_ENCODING};
    use http::{Response, StatusCode};

    let header_end = raw
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .ok_or_else(|| EtherError::Socket("malformed HTTP response: missing header end".into()))?;

    let head = std::str::from_utf8(&raw[..header_end])
        .map_err(|error| EtherError::Socket(error.to_string()))?;
    let mut lines = head.split("\r\n");
    let status_line = lines
        .next()
        .ok_or_else(|| EtherError::Socket("malformed HTTP response: missing status line".into()))?;
    let mut status_parts = status_line.split_whitespace();
    let _version = status_parts
        .next()
        .ok_or_else(|| EtherError::Socket("malformed HTTP response: missing version".into()))?;
    let status_code = status_parts
        .next()
        .ok_or_else(|| EtherError::Socket("malformed HTTP response: missing status code".into()))?
        .parse::<u16>()
        .map_err(|error| EtherError::Socket(error.to_string()))?;
    let status =
        StatusCode::from_u16(status_code).map_err(|error| EtherError::Socket(error.to_string()))?;

    let mut builder = Response::builder().status(status);
    let mut content_length: Option<usize> = None;
    let mut chunked = false;
    for line in lines {
        let (name, value) = line
            .split_once(':')
            .ok_or_else(|| EtherError::Socket("malformed HTTP response header".to_string()))?;
        let name = name.trim();
        let value = value.trim();
        if name.eq_ignore_ascii_case(CONTENT_LENGTH.as_str()) {
            content_length = Some(
                value
                    .parse::<usize>()
                    .map_err(|error| EtherError::Socket(error.to_string()))?,
            );
        }
        if name.eq_ignore_ascii_case(TRANSFER_ENCODING.as_str())
            && value
                .split(',')
                .any(|token| token.trim().eq_ignore_ascii_case("chunked"))
        {
            chunked = true;
        }
        let header_name = HeaderName::from_bytes(name.as_bytes())
            .map_err(|error| EtherError::Socket(error.to_string()))?;
        let header_value = HeaderValue::from_bytes(value.as_bytes())
            .map_err(|error| EtherError::Socket(error.to_string()))?;
        builder = builder.header(header_name, header_value);
    }

    let raw_body = &raw[header_end + 4..];
    let body = if chunked {
        decode_chunked_body(raw_body)?
    } else {
        match content_length {
            Some(length) if raw_body.len() >= length => raw_body[..length].to_vec(),
            Some(_) => {
                return Err(EtherError::Socket(
                    "malformed HTTP response: truncated body".to_string(),
                ))
            }
            None => raw_body.to_vec(),
        }
    };

    builder
        .body(body)
        .map_err(|error| EtherError::Socket(error.to_string()))
}

#[cfg(unix)]
mod unix {
    use std::io::{Read, Write};
    use std::os::unix::net::UnixStream;
    use std::path::{Path, PathBuf};

    use http::Response;

    use super::{decode_response, encode_request, map_connect_error, SocketTransport};
    use crate::domain::EtherError;

    pub struct UnixSocketTransport {
        path: PathBuf,
    }

    impl UnixSocketTransport {
        pub fn new(path: impl Into<PathBuf>) -> Self {
            Self { path: path.into() }
        }

        fn socket_path(&self) -> &Path {
            &self.path
        }
    }

    impl SocketTransport for UnixSocketTransport {
        fn exchange(
            &self,
            request: http::Request<Vec<u8>>,
        ) -> Result<Response<Vec<u8>>, EtherError> {
            let mut stream = UnixStream::connect(self.socket_path())
                .map_err(|error| map_connect_error(self.socket_path(), error))?;

            let encoded = encode_request(&request);
            stream
                .write_all(&encoded)
                .map_err(|error| EtherError::Socket(error.to_string()))?;
            stream
                .flush()
                .map_err(|error| EtherError::Socket(error.to_string()))?;

            let mut raw_response = Vec::new();
            stream
                .read_to_end(&mut raw_response)
                .map_err(|error| EtherError::Socket(error.to_string()))?;

            decode_response(&raw_response)
        }
    }
}

#[cfg(unix)]
pub use unix::UnixSocketTransport;

#[cfg(windows)]
mod windows_pipe {
    use std::fs::OpenOptions;
    use std::io::{Read, Write};
    use std::path::Path;

    use http::Response;

    use super::{decode_response, encode_request, map_connect_error, SocketTransport};
    use crate::domain::EtherError;

    pub struct WindowsPipeTransport {
        pipe: String,
    }

    impl WindowsPipeTransport {
        pub fn new(pipe: impl Into<String>) -> Self {
            Self { pipe: pipe.into() }
        }

        fn device_path(&self) -> String {
            let name = self
                .pipe
                .trim_start_matches("//./pipe/")
                .trim_start_matches("\\.\\pipe\\");
            format!(r"\\.\pipe\{name}")
        }
    }

    impl SocketTransport for WindowsPipeTransport {
        fn exchange(
            &self,
            request: http::Request<Vec<u8>>,
        ) -> Result<Response<Vec<u8>>, EtherError> {
            let device_path = self.device_path();
            let mut file = OpenOptions::new()
                .read(true)
                .write(true)
                .open(&device_path)
                .map_err(|error| map_connect_error(Path::new(&device_path), error))?;

            let encoded = encode_request(&request);
            file.write_all(&encoded)
                .map_err(|error| EtherError::Socket(error.to_string()))?;
            file.flush()
                .map_err(|error| EtherError::Socket(error.to_string()))?;

            let mut raw_response = Vec::new();
            file.read_to_end(&mut raw_response)
                .map_err(|error| EtherError::Socket(error.to_string()))?;

            decode_response(&raw_response)
        }
    }
}

#[cfg(windows)]
pub use windows_pipe::WindowsPipeTransport;

#[cfg(unix)]
#[cfg(test)]
mod tests {
    use std::io::{ErrorKind, Read, Write};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::thread;
    use std::time::Duration;

    use super::*;

    fn read_http_request(stream: &mut UnixStream) -> Vec<u8> {
        let mut request = Vec::new();
        let mut buffer = [0u8; 1024];

        let header_end = loop {
            if let Some(position) = request.windows(4).position(|window| window == b"\r\n\r\n") {
                break position;
            }
            let read = stream.read(&mut buffer).expect("read request headers");
            assert!(
                read > 0,
                "connection closed before request headers completed"
            );
            request.extend_from_slice(&buffer[..read]);
        };

        let header_text = String::from_utf8_lossy(&request[..header_end]).into_owned();
        let content_length = header_text
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.trim()
                    .eq_ignore_ascii_case("content-length")
                    .then(|| value.trim().parse::<usize>().expect("content length"))
            })
            .unwrap_or(0);
        let total_length = header_end + 4 + content_length;
        while request.len() < total_length {
            let read = stream.read(&mut buffer).expect("read request body");
            assert!(read > 0, "connection closed before request body completed");
            request.extend_from_slice(&buffer[..read]);
        }
        request.truncate(total_length);
        request
    }

    fn serve_single_exchange(
        socket_path: &std::path::Path,
        delay: Duration,
        respond: impl FnOnce(&[u8]) -> &'static [u8] + Send + 'static,
    ) -> thread::JoinHandle<()> {
        let listener = UnixListener::bind(socket_path).expect("bind unix listener");
        thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept connection");
            let request = read_http_request(&mut stream);
            if !delay.is_zero() {
                thread::sleep(delay);
            }
            let response = respond(&request);
            stream.write_all(response).expect("write response");
            stream.flush().expect("flush response");
        })
    }

    #[test]
    fn unix_socket_http_round_trip() {
        let dir = tempfile::tempdir().expect("temp dir");
        let socket_path = dir.path().join("runtime.sock");
        let server = serve_single_exchange(&socket_path, Duration::ZERO, |request| {
            let request_text = String::from_utf8_lossy(request);
            assert!(
                request_text.starts_with("GET /version HTTP/1.1\r\n"),
                "unexpected request: {request_text:?}"
            );
            b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 4\r\n\r\npong"
        });

        let transport = UnixSocketTransport::new(&socket_path);
        let request = http::Request::builder()
            .method("GET")
            .uri("http://localhost/version")
            .header("Connection", "close")
            .body(Vec::new())
            .expect("build request");
        let response = transport.exchange(request).expect("round trip");
        server.join().expect("server thread");

        assert_eq!(response.status(), http::StatusCode::OK);
        assert_eq!(response.body(), b"pong");
    }

    #[test]
    fn unix_socket_round_trip_survives_delayed_response_without_half_close() {
        let dir = tempfile::tempdir().expect("temp dir");
        let socket_path = dir.path().join("delayed.sock");
        let listener = UnixListener::bind(&socket_path).expect("bind unix listener");

        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept connection");
            let request = read_http_request(&mut stream);
            let request_text = String::from_utf8_lossy(&request);
            assert!(
                request_text.starts_with("GET /containers/json HTTP/1.1\r\n"),
                "unexpected request: {request_text:?}"
            );

            stream
                .set_read_timeout(Some(Duration::from_millis(100)))
                .expect("set read timeout");
            let mut extra = [0u8; 1];
            match stream.read(&mut extra) {
                Ok(0) => panic!("client half-closed the request stream"),
                Ok(_) => panic!("client sent unexpected trailing request bytes"),
                Err(error)
                    if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
                Err(error) => panic!("unexpected read error: {error}"),
            }

            thread::sleep(Duration::from_millis(150));
            stream
                .write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\n\r\n[]",
                )
                .expect("write delayed response");
            stream.flush().expect("flush delayed response");
        });

        let transport = UnixSocketTransport::new(&socket_path);
        let request = http::Request::builder()
            .method("GET")
            .uri("http://localhost/containers/json")
            .header("Connection", "close")
            .body(Vec::new())
            .expect("build request");
        let response = transport.exchange(request).expect("delayed round trip");
        server.join().expect("server thread");

        assert_eq!(response.status(), http::StatusCode::OK);
        assert_eq!(response.body(), b"[]");
    }

    #[test]
    fn unix_socket_post_with_empty_body_round_trip() {
        let dir = tempfile::tempdir().expect("temp dir");
        let socket_path = dir.path().join("empty-post.sock");
        let server = serve_single_exchange(&socket_path, Duration::ZERO, |request| {
            let request_text = String::from_utf8_lossy(request);
            assert!(
                request_text.starts_with("POST /networks/create HTTP/1.1\r\n"),
                "unexpected request: {request_text:?}"
            );
            assert!(
                request_text
                    .to_ascii_lowercase()
                    .contains("content-length: 0\r\n"),
                "expected Content-Length: 0, got {request_text:?}"
            );
            b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\n\r\n{}"
        });

        let transport = UnixSocketTransport::new(&socket_path);
        let request = http::Request::builder()
            .method("POST")
            .uri("http://localhost/networks/create")
            .header("Connection", "close")
            .body(Vec::new())
            .expect("build request");
        let response = transport.exchange(request).expect("round trip");
        server.join().expect("server thread");

        assert_eq!(response.status(), http::StatusCode::OK);
        assert_eq!(response.body(), b"{}");
    }
}

#[cfg(test)]
mod connect_error_tests {
    use std::path::Path;

    use super::map_connect_error;
    use crate::domain::EtherError;

    #[test]
    fn socket_connect_permission_denied_maps_to_socket_permission_denied() {
        let error = map_connect_error(
            Path::new("/tmp/denied.sock"),
            std::io::Error::new(std::io::ErrorKind::PermissionDenied, "permission denied"),
        );
        assert!(
            matches!(error, EtherError::SocketPermissionDenied(_)),
            "{error:?}"
        );
        assert!(error.to_string().contains("denied.sock"), "{error}");
    }
}

#[cfg(test)]
mod response_decoding_tests {
    use super::decode_response;

    #[test]
    fn decodes_chunked_response_with_multiple_chunks() {
        let raw = b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\ntRaNsFeR-eNcOdInG: Chunked\r\n\r\n4\r\nWiki\r\n5\r\npedia\r\n0\r\n\r\n";
        let response = decode_response(raw).expect("decode chunked response");
        assert_eq!(response.status(), http::StatusCode::OK);
        assert_eq!(response.body(), b"Wikipedia");
    }

    #[test]
    fn decodes_chunked_response_with_extensions_and_trailers() {
        let raw = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5;foo=bar\r\nhello\r\n6;ext=\"quoted;value\"\r\n world\r\n0\r\nX-Trailer: yes\r\nX-Other: 1\r\n\r\n";
        let response = decode_response(raw).expect("decode chunked response");
        assert_eq!(response.body(), b"hello world");
    }

    #[test]
    fn rejects_malformed_chunked_framing() {
        let invalid_size =
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\nbad\r\n0\r\n\r\n";
        let error = decode_response(invalid_size).expect_err("invalid chunk size must fail");
        assert!(error.to_string().contains("chunk size"), "{error}");

        let truncated = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nabc";
        let error = decode_response(truncated).expect_err("truncated chunk must fail");
        assert!(error.to_string().contains("truncated"), "{error}");

        let missing_crlf =
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabcX\r\n0\r\n\r\n";
        let error = decode_response(missing_crlf).expect_err("missing CRLF must fail");
        assert!(error.to_string().contains("CRLF"), "{error}");
    }
}
