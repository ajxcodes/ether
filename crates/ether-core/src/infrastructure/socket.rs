use crate::domain::EtherError;

pub trait SocketTransport {
    fn exchange(
        &self,
        request: http::Request<Vec<u8>>,
    ) -> Result<http::Response<Vec<u8>>, EtherError>;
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

pub(crate) fn decode_response(raw: &[u8]) -> Result<http::Response<Vec<u8>>, EtherError> {
    use http::header::{HeaderName, HeaderValue, CONTENT_LENGTH};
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
        let header_name = HeaderName::from_bytes(name.as_bytes())
            .map_err(|error| EtherError::Socket(error.to_string()))?;
        let header_value = HeaderValue::from_bytes(value.as_bytes())
            .map_err(|error| EtherError::Socket(error.to_string()))?;
        builder = builder.header(header_name, header_value);
    }

    let raw_body = &raw[header_end + 4..];
    let body = match content_length {
        Some(length) if raw_body.len() >= length => raw_body[..length].to_vec(),
        Some(_) => {
            return Err(EtherError::Socket(
                "malformed HTTP response: truncated body".to_string(),
            ))
        }
        None => raw_body.to_vec(),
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

    use super::{decode_response, encode_request, SocketTransport};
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
                .map_err(|error| EtherError::Socket(error.to_string()))?;

            let encoded = encode_request(&request);
            stream
                .write_all(&encoded)
                .map_err(|error| EtherError::Socket(error.to_string()))?;
            stream
                .flush()
                .map_err(|error| EtherError::Socket(error.to_string()))?;
            stream
                .shutdown(std::net::Shutdown::Write)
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

    use http::Response;

    use super::{decode_response, encode_request, SocketTransport};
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
            let mut file = OpenOptions::new()
                .read(true)
                .write(true)
                .open(self.device_path())
                .map_err(|error| EtherError::Socket(error.to_string()))?;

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
    use std::io::{Read, Write};
    use std::os::unix::net::UnixListener;
    use std::thread;

    use super::*;

    #[test]
    fn unix_socket_http_round_trip() {
        let dir = tempfile::tempdir().expect("temp dir");
        let socket_path = dir.path().join("runtime.sock");
        let listener = UnixListener::bind(&socket_path).expect("bind unix listener");

        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept connection");
            let mut request = Vec::new();
            stream.read_to_end(&mut request).expect("read request");
            let request_text = String::from_utf8(request).expect("utf8 request");
            assert!(
                request_text.starts_with("GET /version HTTP/1.1\r\n"),
                "unexpected request: {request_text:?}"
            );
            stream
                .write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 4\r\n\r\npong",
                )
                .expect("write response");
            stream.flush().expect("flush response");
        });

        let transport = UnixSocketTransport::new(&socket_path);
        let request = http::Request::builder()
            .method("GET")
            .uri("http://localhost/version")
            .body(Vec::new())
            .expect("build request");
        let response = transport.exchange(request).expect("round trip");
        server.join().expect("server thread");

        assert_eq!(response.status(), http::StatusCode::OK);
        assert_eq!(response.body(), b"pong");
    }
}
