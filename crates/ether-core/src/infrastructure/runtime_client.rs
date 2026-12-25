use std::collections::BTreeMap;
use std::sync::Arc;

use serde_json::Value;

use crate::domain::{
    sandbox_id_from_container_name, ContainerInstance, ContainerSpec, ContainerStatus, EtherError,
    ImageInfo, NestedContainerSupport, NetworkId, NetworkStatus, PortBinding, PruneReport,
    RuntimeCapabilities, RuntimeHealthReport, RuntimeSocketMount, RuntimeStatus, VolumeStatus,
    MINISTACK_SOCKET_TARGET,
};
use crate::infrastructure::json::{bool_field, string_field};
use crate::infrastructure::remediation::append_remediation_hints;
use crate::infrastructure::socket::SocketTransport;
use crate::infrastructure::socket_detection::{DetectedRuntime, Endpoint, RuntimeProvider};
use crate::ports::ContainerRuntime;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandOutput {
    pub status_code: i32,
    pub stdout: String,
    pub stderr: String,
}

pub trait CommandRunner: Send + Sync {
    fn run(&self, program: &str, args: &[String]) -> Result<CommandOutput, EtherError>;
}

#[derive(Debug, Default, Clone, Copy)]
pub struct SystemCommandRunner;

impl SystemCommandRunner {
    pub const fn new() -> Self {
        Self
    }
}

impl CommandRunner for SystemCommandRunner {
    fn run(&self, program: &str, args: &[String]) -> Result<CommandOutput, EtherError> {
        let output = std::process::Command::new(program)
            .args(args)
            .output()
            .map_err(|error| EtherError::Runtime(format!("failed to launch {program}: {error}")))?;
        Ok(CommandOutput {
            status_code: output.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        })
    }
}

fn percent_encode(input: &str) -> String {
    let mut encoded = String::new();
    for byte in input.as_bytes() {
        let ch = *byte;
        if ch.is_ascii_alphanumeric() || matches!(ch, b'-' | b'_' | b'.' | b'~') {
            encoded.push(ch as char);
        } else {
            encoded.push_str(&format!("%{ch:02X}"));
        }
    }
    encoded
}

fn http_request(method: &str, uri: &str, body: Vec<u8>) -> http::Request<Vec<u8>> {
    let mut builder = http::Request::builder()
        .method(method)
        .uri(uri)
        .header("Connection", "close");
    if !body.is_empty() {
        builder = builder.header("Content-Type", "application/json");
    }
    builder
        .body(body)
        .expect("container engine request must be valid")
}

fn fallback_program_name(provider: RuntimeProvider) -> Option<&'static str> {
    match provider {
        RuntimeProvider::PodmanRootless
        | RuntimeProvider::PodmanMachine
        | RuntimeProvider::WslBridgePodman
        | RuntimeProvider::WindowsNamedPipePodman => Some("podman"),
        RuntimeProvider::DockerRootless
        | RuntimeProvider::DockerDesktop
        | RuntimeProvider::DockerSystem
        | RuntimeProvider::OrbStack
        | RuntimeProvider::Colima
        | RuntimeProvider::WindowsNamedPipeDocker
        | RuntimeProvider::WslBridgeDocker => Some("docker"),
        RuntimeProvider::Override | RuntimeProvider::WslcNative => None,
    }
}

fn transport_error(context: &'static str, error: EtherError) -> EtherError {
    match error {
        EtherError::SocketPermissionDenied(detail) => {
            EtherError::SocketPermissionDenied(format!("{context}: {detail}"))
        }
        _ => EtherError::Runtime(context.to_string()),
    }
}

fn port_conflict_response(body: &[u8]) -> bool {
    let text = String::from_utf8_lossy(body).to_ascii_lowercase();
    [
        "port is already allocated",
        "address already in use",
        "port already in use",
        "ports are not available",
    ]
    .iter()
    .any(|needle| text.contains(needle))
}

fn port_conflict_error(port: u16) -> EtherError {
    EtherError::PortConflict(format!(
        "host port {port} is already in use; set [cloud.ministack].port in .ether.toml to a free port, or stop the process listening on port {port}"
    ))
}

fn socket_mount_permission_error(spec: &ContainerSpec, body: &[u8]) -> Option<EtherError> {
    let text = String::from_utf8_lossy(body).to_ascii_lowercase();
    if !text.contains("permission denied") && !text.contains("operation not permitted") {
        return None;
    }
    let has_socket_mount = spec
        .mounts
        .iter()
        .any(|mount| mount.target == MINISTACK_SOCKET_TARGET);
    if !has_socket_mount {
        return None;
    }
    let detail = String::from_utf8_lossy(body).trim().to_string();
    Some(EtherError::SocketPermissionDenied(format!(
        "nested container socket mount failed: {detail}; grant container runtime socket access or set [cloud.ministack].nested_containers = false"
    )))
}

fn parse_health_fields(value: &Value) -> Option<(Option<String>, Option<bool>)> {
    let version = string_field(value, &["Version", "ServerVersion"]).map(str::to_string);
    let rootless = bool_field(value, &["Rootless", "rootless"]);
    if version.is_some() || rootless.is_some() {
        Some((version, rootless))
    } else {
        None
    }
}

fn parse_image_id(body: &[u8]) -> Option<String> {
    if let Ok(value) = serde_json::from_slice::<Value>(body) {
        if let Some(id) = string_field(&value, &["Id", "id"]) {
            return Some(id.to_string());
        }
    }
    let text = std::str::from_utf8(body).ok()?;
    let mut found = None;
    for line in text.lines() {
        if let Ok(value) = serde_json::from_str::<Value>(line) {
            if let Some(id) = string_field(&value, &["Id", "id"]) {
                found = Some(id.to_string());
            }
        }
    }
    found
}

fn parse_container_status(
    value: &Value,
    fallback_name: &str,
) -> Result<ContainerStatus, EtherError> {
    let id = string_field(value, &["Id", "id"])
        .ok_or_else(|| EtherError::Runtime("inspect response missing Id".to_string()))?;
    let raw_name = string_field(value, &["Name", "name"]).unwrap_or(fallback_name);
    let name = raw_name.trim_start_matches('/').to_string();
    let state_object = value.get("State");
    let running = state_object
        .and_then(|state| bool_field(state, &["Running"]))
        .or_else(|| bool_field(value, &["Running"]))
        .unwrap_or(false);
    let state = state_object
        .and_then(|state| string_field(state, &["Status"]))
        .or_else(|| string_field(value, &["Status"]))
        .or_else(|| state_object.and_then(Value::as_str))
        .unwrap_or("unknown")
        .to_string();
    let exit_code = state_object
        .and_then(|state| state.get("ExitCode"))
        .and_then(Value::as_i64)
        .and_then(|code| i32::try_from(code).ok());
    let started_at = state_object
        .and_then(|state| string_field(state, &["StartedAt"]))
        .or_else(|| string_field(value, &["StartedAt"]))
        .map(str::to_string);
    let mut ports = Vec::new();
    if let Some(ports_object) = value
        .get("NetworkSettings")
        .and_then(|settings| settings.get("Ports"))
        .and_then(Value::as_object)
    {
        for (key, bindings) in ports_object {
            let Some(container_port) = key
                .split('/')
                .next()
                .and_then(|port| port.parse::<u16>().ok())
            else {
                continue;
            };
            let Some(items) = bindings.as_array() else {
                continue;
            };
            for binding in items {
                let Some(host_port) = binding
                    .get("HostPort")
                    .and_then(Value::as_str)
                    .and_then(|port| port.parse::<u16>().ok())
                else {
                    continue;
                };
                ports.push(PortBinding::new(container_port, host_port));
            }
        }
    }
    let labels = parse_labels(value);
    Ok(ContainerStatus::new(id, name, running, state, exit_code)
        .with_details(started_at, ports)
        .with_labels(labels))
}

fn parse_labels(value: &Value) -> BTreeMap<String, String> {
    let mut labels = BTreeMap::new();
    let object = value
        .get("Config")
        .and_then(|config| config.get("Labels"))
        .and_then(Value::as_object)
        .or_else(|| value.get("Labels").and_then(Value::as_object));
    if let Some(object) = object {
        for (key, value) in object {
            if let Some(text) = value.as_str() {
                labels.insert(key.clone(), text.to_string());
            }
        }
    }
    labels
}

pub struct SocketContainerRuntime {
    runtime: DetectedRuntime,
    transport: Arc<dyn SocketTransport + Send + Sync>,
    runner: Arc<dyn CommandRunner + Send + Sync>,
}

impl SocketContainerRuntime {
    pub fn new(
        runtime: DetectedRuntime,
        transport: Arc<dyn SocketTransport + Send + Sync>,
        runner: Arc<dyn CommandRunner + Send + Sync>,
    ) -> Self {
        Self {
            runtime,
            transport,
            runner,
        }
    }

    pub fn from_detected(
        runtime: DetectedRuntime,
        runner: Arc<dyn CommandRunner + Send + Sync>,
    ) -> Result<Self, EtherError> {
        let transport: Arc<dyn SocketTransport + Send + Sync> = match &runtime.endpoint {
            Endpoint::UnixSocket(path) => {
                #[cfg(unix)]
                {
                    Arc::new(crate::infrastructure::socket::UnixSocketTransport::new(
                        path,
                    ))
                }
                #[cfg(not(unix))]
                {
                    let _ = path;
                    return Err(EtherError::Runtime(
                        "unix socket transport is unavailable on this platform".to_string(),
                    ));
                }
            }
            Endpoint::NamedPipe(pipe) => {
                #[cfg(windows)]
                {
                    Arc::new(crate::infrastructure::socket::WindowsPipeTransport::new(
                        pipe.clone(),
                    ))
                }
                #[cfg(not(windows))]
                {
                    let _ = pipe;
                    return Err(EtherError::Runtime(
                        "named pipe transport is unavailable on this platform".to_string(),
                    ));
                }
            }
            Endpoint::WslBridge { .. } => {
                return Err(EtherError::Runtime(
                    "WSL bridge transport is not supported".to_string(),
                ))
            }
            Endpoint::WslcNative { .. } => {
                return Err(EtherError::Runtime(
                    "WslcRuntime must be used for WSLc endpoints".to_string(),
                ))
            }
        };
        Ok(Self {
            runtime,
            transport,
            runner,
        })
    }

    pub fn runtime(&self) -> &DetectedRuntime {
        &self.runtime
    }

    fn probe_socket_version(&self) -> Result<Option<(String, Option<bool>)>, EtherError> {
        let ping =
            self.transport
                .exchange(http_request("GET", "http://localhost/_ping", Vec::new()))?;
        if !ping.status().is_success() {
            return Ok(None);
        }
        let version_response =
            self.transport
                .exchange(http_request("GET", "http://localhost/version", Vec::new()))?;
        if !version_response.status().is_success() {
            return Ok(None);
        }
        let Ok(value) = serde_json::from_slice::<Value>(version_response.body()) else {
            return Ok(None);
        };
        let Some(version) = string_field(&value, &["Version"]) else {
            return Ok(None);
        };
        let rootless = bool_field(&value, &["Rootless", "rootless"]);
        Ok(Some((version.to_string(), rootless)))
    }

    fn unavailable_report(&self, warnings: Vec<String>) -> Result<RuntimeHealthReport, EtherError> {
        RuntimeHealthReport::new(
            RuntimeStatus::Unavailable,
            self.runtime.provider.engine_name(),
            None,
            self.runtime.socket_path.clone(),
            self.runtime.rootless,
            self.runtime.arch.clone(),
            self.runtime.os.clone(),
            warnings,
        )
    }

    fn lookup_network(&self, name: &str) -> Result<NetworkId, EtherError> {
        let uri = format!("http://localhost/networks/{}", percent_encode(name));
        let response = self
            .transport
            .exchange(http_request("GET", &uri, Vec::new()))
            .map_err(|error| transport_error("network lookup request failed", error))?;
        if !response.status().is_success() {
            return Err(EtherError::Runtime("network lookup failed".to_string()));
        }
        let value: Value = serde_json::from_slice(response.body())
            .map_err(|_| EtherError::Runtime("invalid network lookup response".to_string()))?;
        let id = string_field(&value, &["Id", "id"])
            .ok_or_else(|| EtherError::Runtime("network lookup response missing Id".to_string()))?;
        NetworkId::new(id)
    }

    fn ensure_image_fallback(&self, image: &str) -> Result<ImageInfo, EtherError> {
        let program = fallback_program_name(self.runtime.provider)
            .ok_or_else(|| EtherError::Runtime("image pull request failed".to_string()))?;
        let args = vec!["pull".to_string(), image.to_string()];
        let output = self
            .runner
            .run(program, &args)
            .map_err(|_| EtherError::Runtime("image pull command failed".to_string()))?;
        if output.status_code == 0 {
            Ok(ImageInfo::new(image, None))
        } else {
            Err(EtherError::Runtime("image pull command failed".to_string()))
        }
    }
}

#[async_trait::async_trait]
impl ContainerRuntime for SocketContainerRuntime {
    fn capabilities(&self) -> Result<RuntimeCapabilities, EtherError> {
        RuntimeCapabilities::new(self.runtime.provider.engine_name(), None, false)
    }

    async fn probe_health(&self) -> Result<RuntimeHealthReport, EtherError> {
        let mut warnings = self.runtime.warnings.clone();
        match self.probe_socket_version() {
            Ok(Some((version, rootless))) => {
                let rootless = rootless.unwrap_or(self.runtime.rootless);
                return RuntimeHealthReport::new(
                    RuntimeStatus::Ok,
                    self.runtime.provider.engine_name(),
                    Some(version),
                    self.runtime.socket_path.clone(),
                    rootless,
                    self.runtime.arch.clone(),
                    self.runtime.os.clone(),
                    warnings,
                );
            }
            Ok(None) => {}
            Err(EtherError::SocketPermissionDenied(detail)) => {
                warnings.push(format!("container socket permission denied: {detail}"));
                append_remediation_hints(&mut warnings, Some(self.runtime.provider.engine_name()));
                return self.unavailable_report(warnings);
            }
            Err(_) => {}
        }

        let Some(program) = fallback_program_name(self.runtime.provider) else {
            warnings.push("container engine probe failed: socket probe failed".to_string());
            return self.unavailable_report(warnings);
        };

        let args = vec![
            "info".to_string(),
            "--format".to_string(),
            "json".to_string(),
        ];
        match self.runner.run(program, &args) {
            Ok(output) if output.status_code == 0 => {
                if let Ok(value) = serde_json::from_str::<Value>(&output.stdout) {
                    if let Some((version, rootless)) = parse_health_fields(&value) {
                        warnings.push(format!("socket probe failed; used {program} info fallback"));
                        let rootless = rootless.unwrap_or(self.runtime.rootless);
                        return RuntimeHealthReport::new(
                            RuntimeStatus::Degraded,
                            self.runtime.provider.engine_name(),
                            version,
                            self.runtime.socket_path.clone(),
                            rootless,
                            self.runtime.arch.clone(),
                            self.runtime.os.clone(),
                            warnings,
                        );
                    }
                }
                warnings.push("container engine probe failed: info output was invalid".to_string());
                self.unavailable_report(warnings)
            }
            Ok(_) | Err(_) => {
                warnings.push("container engine probe failed: info command failed".to_string());
                self.unavailable_report(warnings)
            }
        }
    }

    fn nested_container_support(&self) -> Result<NestedContainerSupport, EtherError> {
        match &self.runtime.endpoint {
            Endpoint::UnixSocket(path) => {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::FileTypeExt;
                    use std::os::unix::net::UnixStream;

                    let display = path.display();
                    let metadata = match std::fs::symlink_metadata(path) {
                        Ok(metadata) => metadata,
                        Err(error)
                            if error.kind() == std::io::ErrorKind::PermissionDenied =>
                        {
                            return Err(EtherError::SocketPermissionDenied(format!(
                                "nested containers cannot inspect container runtime socket {display}: {error}; grant socket access or set [cloud.ministack].nested_containers = false"
                            )));
                        }
                        Err(error) => {
                            return Err(EtherError::Runtime(format!(
                                "nested containers require a usable container runtime socket at {display}: {error}; start Docker/Podman or set [cloud.ministack].nested_containers = false"
                            )));
                        }
                    };
                    if !metadata.file_type().is_socket() {
                        return Err(EtherError::Runtime(format!(
                            "nested containers require a Unix socket at {display} (not a socket); start Docker/Podman or set [cloud.ministack].nested_containers = false"
                        )));
                    }
                    if let Err(error) = UnixStream::connect(path) {
                        if error.kind() == std::io::ErrorKind::PermissionDenied {
                            return Err(EtherError::SocketPermissionDenied(format!(
                                "nested containers cannot access container runtime socket {display}: {error}; grant socket access or set [cloud.ministack].nested_containers = false"
                            )));
                        }
                        return Err(EtherError::Runtime(format!(
                            "nested containers could not connect to container runtime socket {display}: {error}; start Docker/Podman or set [cloud.ministack].nested_containers = false"
                        )));
                    }
                    let host_path = path.to_string_lossy().into_owned();
                    let relabel_private = matches!(
                        self.runtime.provider,
                        RuntimeProvider::PodmanRootless | RuntimeProvider::DockerRootless
                    );
                    Ok(NestedContainerSupport::Supported(RuntimeSocketMount::new(
                        host_path,
                        MINISTACK_SOCKET_TARGET,
                        relabel_private,
                    )?))
                }
                #[cfg(not(unix))]
                {
                    let _ = path;
                    Ok(NestedContainerSupport::unsupported(
                        "nested containers require a Unix socket runtime; starting MiniStack without a mounted runtime socket",
                    ))
                }
            }
            Endpoint::NamedPipe(_) | Endpoint::WslBridge { .. } | Endpoint::WslcNative { .. } => {
                Ok(NestedContainerSupport::unsupported(format!(
                    "nested containers are not supported with {:?} (Windows named pipe/named-pipe WSL bridge); starting MiniStack without a mounted runtime socket",
                    self.runtime.provider
                )))
            }
        }
    }

    async fn ensure_image(&self, image: &str) -> Result<ImageInfo, EtherError> {
        let uri = format!(
            "http://localhost/images/create?fromImage={}",
            percent_encode(image)
        );
        let response = self
            .transport
            .exchange(http_request("POST", &uri, Vec::new()));
        match response {
            Ok(response) if response.status().is_success() => {
                let id = parse_image_id(response.body());
                Ok(ImageInfo::new(image, id))
            }
            Err(error @ EtherError::SocketPermissionDenied(_)) => Err(error),
            _ => self.ensure_image_fallback(image),
        }
    }

    async fn prepare_database_image(
        &self,
        engine: &str,
        engine_version: &str,
        extensions: &[String],
    ) -> Result<(), EtherError> {
        if !extensions.iter().any(|extension| extension == "vector") {
            return Ok(());
        }
        if !matches!(engine, "postgres" | "aurora-postgresql") {
            return Ok(());
        }
        let major = engine_version
            .split('.')
            .next()
            .filter(|value| !value.is_empty())
            .unwrap_or("16");
        let source_image = format!("pgvector/pgvector:pg{major}");
        <Self as ContainerRuntime>::ensure_image(self, &source_image).await?;
        let target_tag = format!("{major}-alpine");
        let uri = format!(
            "http://localhost/images/{}/tag?repo={}&tag={}",
            percent_encode(&source_image),
            percent_encode("postgres"),
            percent_encode(&target_tag)
        );
        let response = self
            .transport
            .exchange(http_request("POST", &uri, Vec::new()))
            .map_err(|error| transport_error("image tag request failed", error))?;
        if response.status().is_success() {
            Ok(())
        } else {
            Err(EtherError::Runtime(format!(
                "failed to prepare pgvector postgres image tag: HTTP {}",
                response.status().as_u16()
            )))
        }
    }

    async fn ensure_network(
        &self,
        name: &str,
        labels: &std::collections::BTreeMap<String, String>,
    ) -> Result<NetworkId, EtherError> {
        let body = serde_json::json!({
            "Name": name,
            "Labels": labels,
        });
        let body = serde_json::to_vec(&body)
            .map_err(|_| EtherError::Runtime("network create serialization failed".to_string()))?;
        let response = self
            .transport
            .exchange(http_request(
                "POST",
                "http://localhost/networks/create",
                body,
            ))
            .map_err(|error| transport_error("network create request failed", error))?;
        if response.status().is_success() {
            let value: Value = serde_json::from_slice(response.body())
                .map_err(|_| EtherError::Runtime("invalid network create response".to_string()))?;
            let id = string_field(&value, &["Id", "id"]).ok_or_else(|| {
                EtherError::Runtime("network create response missing Id".to_string())
            })?;
            return NetworkId::new(id);
        }
        let body_text = String::from_utf8_lossy(response.body()).to_lowercase();
        if response.status().as_u16() == 409 || body_text.contains("already exists") {
            return self.lookup_network(name);
        }
        Err(EtherError::Runtime("network create failed".to_string()))
    }

    async fn remove_network(&self, name: &str) -> Result<(), EtherError> {
        let uri = format!("http://localhost/networks/{}", percent_encode(name));
        let response = self
            .transport
            .exchange(http_request("DELETE", &uri, Vec::new()))
            .map_err(|error| transport_error("remove network request failed", error))?;
        if response.status().is_success() || response.status().as_u16() == 404 {
            Ok(())
        } else {
            Err(EtherError::Runtime("remove network failed".to_string()))
        }
    }

    async fn start_container(&self, spec: &ContainerSpec) -> Result<ContainerInstance, EtherError> {
        let env: Vec<Value> = spec
            .env
            .iter()
            .map(|(key, value)| Value::String(format!("{key}={value}")))
            .collect();
        let mut mounts: Vec<Value> = Vec::new();
        let mut binds: Vec<Value> = Vec::new();
        for mount in &spec.mounts {
            if mount.options.is_empty() {
                mounts.push(serde_json::json!({
                    "Type": "bind",
                    "Source": mount.source,
                    "Target": mount.target,
                    "ReadOnly": mount.readonly,
                }));
            } else {
                let mut mode = Vec::new();
                if mount.readonly {
                    mode.push("ro".to_string());
                }
                mode.extend(mount.options.iter().cloned());
                let bind = if mode.is_empty() {
                    format!("{}:{}", mount.source, mount.target)
                } else {
                    format!("{}:{}:{}", mount.source, mount.target, mode.join(","))
                };
                binds.push(Value::String(bind));
            }
        }
        let mut exposed_ports = serde_json::Map::new();
        let mut port_bindings = serde_json::Map::new();
        for binding in &spec.ports {
            let key = format!("{}/tcp", binding.container_port);
            exposed_ports.insert(key.clone(), Value::Object(serde_json::Map::new()));
            port_bindings.insert(
                key,
                Value::Array(vec![serde_json::json!({
                    "HostIp": "127.0.0.1",
                    "HostPort": binding.host_port.to_string(),
                })]),
            );
        }
        let mut host_config = serde_json::Map::new();
        host_config.insert("Mounts".to_string(), Value::Array(mounts));
        if !binds.is_empty() {
            host_config.insert("Binds".to_string(), Value::Array(binds));
        }
        if !port_bindings.is_empty() {
            host_config.insert("PortBindings".to_string(), Value::Object(port_bindings));
        }
        if let Some(network) = &spec.network {
            host_config.insert("NetworkMode".to_string(), Value::String(network.clone()));
        }
        let mut body = serde_json::Map::new();
        body.insert("Image".to_string(), Value::String(spec.image.clone()));
        body.insert(
            "Labels".to_string(),
            serde_json::to_value(&spec.labels).map_err(|_| {
                EtherError::Runtime("container create serialization failed".to_string())
            })?,
        );
        if !env.is_empty() {
            body.insert("Env".to_string(), Value::Array(env));
        }
        if !exposed_ports.is_empty() {
            body.insert("ExposedPorts".to_string(), Value::Object(exposed_ports));
        }
        body.insert("HostConfig".to_string(), Value::Object(host_config));
        if let Some(network) = &spec.network {
            let mut endpoints = serde_json::Map::new();
            endpoints.insert(network.clone(), Value::Object(serde_json::Map::new()));
            let mut networking = serde_json::Map::new();
            networking.insert("EndpointsConfig".to_string(), Value::Object(endpoints));
            body.insert("NetworkingConfig".to_string(), Value::Object(networking));
        }
        let body = serde_json::to_vec(&Value::Object(body)).map_err(|_| {
            EtherError::Runtime("container create serialization failed".to_string())
        })?;

        let port = spec
            .ports
            .first()
            .map(|binding| binding.host_port)
            .unwrap_or(0);

        let create_uri = format!(
            "http://localhost/containers/create?name={}",
            percent_encode(&spec.name)
        );
        let create_response = self
            .transport
            .exchange(http_request("POST", &create_uri, body))
            .map_err(|error| transport_error("container create request failed", error))?;
        if !create_response.status().is_success() {
            if let Some(error) = socket_mount_permission_error(spec, create_response.body()) {
                return Err(error);
            }
            if port_conflict_response(create_response.body()) {
                return Err(port_conflict_error(port));
            }
            let body_text = String::from_utf8_lossy(create_response.body()).to_lowercase();
            let container_exists = create_response.status().as_u16() == 409
                || body_text.contains("already exists")
                || body_text.contains("already in use")
                || body_text.contains("conflict");
            if container_exists {
                if let Some(existing) = self.inspect_container(&spec.name).await? {
                    if !existing.running {
                        let start_uri = format!(
                            "http://localhost/containers/{}/start",
                            percent_encode(&existing.id)
                        );
                        let start_response = self
                            .transport
                            .exchange(http_request("POST", &start_uri, Vec::new()))
                            .map_err(|error| {
                                transport_error("container start request failed", error)
                            })?;
                        if !start_response.status().is_success() {
                            if let Some(error) =
                                socket_mount_permission_error(spec, start_response.body())
                            {
                                return Err(error);
                            }
                            if port_conflict_response(start_response.body()) {
                                return Err(port_conflict_error(port));
                            }
                            return Err(EtherError::Runtime("container start failed".to_string()));
                        }
                    }
                    return Ok(ContainerInstance::new(
                        existing.id,
                        spec.name.clone(),
                        spec.image.clone(),
                    ));
                }
            }
            return Err(EtherError::Runtime("container create failed".to_string()));
        }
        let create_value: Value = serde_json::from_slice(create_response.body())
            .map_err(|_| EtherError::Runtime("invalid container create response".to_string()))?;
        let id = string_field(&create_value, &["Id", "id"])
            .ok_or_else(|| EtherError::Runtime("container create response missing Id".to_string()))?
            .to_string();

        let start_uri = format!("http://localhost/containers/{}/start", percent_encode(&id));
        let start_response = self
            .transport
            .exchange(http_request("POST", &start_uri, Vec::new()))
            .map_err(|error| transport_error("container start request failed", error))?;
        if !start_response.status().is_success() {
            if let Some(error) = socket_mount_permission_error(spec, start_response.body()) {
                return Err(error);
            }
            if port_conflict_response(start_response.body()) {
                return Err(port_conflict_error(port));
            }
            return Err(EtherError::Runtime("container start failed".to_string()));
        }

        Ok(ContainerInstance::new(
            id,
            spec.name.clone(),
            spec.image.clone(),
        ))
    }

    async fn inspect_container(
        &self,
        name_or_id: &str,
    ) -> Result<Option<ContainerStatus>, EtherError> {
        let uri = format!(
            "http://localhost/containers/{}/json",
            percent_encode(name_or_id)
        );
        let response = self
            .transport
            .exchange(http_request("GET", &uri, Vec::new()))
            .map_err(|error| transport_error("inspect container request failed", error))?;
        if response.status().as_u16() == 404 {
            return Ok(None);
        }
        if !response.status().is_success() {
            return Err(EtherError::Runtime("inspect container failed".to_string()));
        }
        let value: Value = serde_json::from_slice(response.body())
            .map_err(|_| EtherError::Runtime("invalid inspect response".to_string()))?;
        parse_container_status(&value, name_or_id).map(Some)
    }

    async fn list_containers(&self) -> Result<Vec<ContainerStatus>, EtherError> {
        let response = self
            .transport
            .exchange(http_request(
                "GET",
                "http://localhost/containers/json?all=1",
                Vec::new(),
            ))
            .map_err(|error| transport_error("list containers request failed", error))?;
        if !response.status().is_success() {
            return Err(EtherError::Runtime("list containers failed".to_string()));
        }
        let value: Value = serde_json::from_slice(response.body())
            .map_err(|_| EtherError::Runtime("invalid list containers response".to_string()))?;
        let items = value.as_array().ok_or_else(|| {
            EtherError::Runtime("list containers response is not an array".to_string())
        })?;
        let mut containers = Vec::with_capacity(items.len());
        for item in items {
            let id = string_field(item, &["Id", "id"]).ok_or_else(|| {
                EtherError::Runtime("container list entry missing Id".to_string())
            })?;
            let raw_name = item
                .get("Names")
                .and_then(Value::as_array)
                .and_then(|names| names.first())
                .and_then(Value::as_str)
                .or_else(|| string_field(item, &["Name", "name"]))
                .unwrap_or(id);
            let name = raw_name.trim_start_matches('/').to_string();
            let state = string_field(item, &["State"])
                .or_else(|| string_field(item, &["Status"]))
                .unwrap_or("unknown")
                .to_string();
            let running = state.eq_ignore_ascii_case("running")
                || state.to_ascii_lowercase().starts_with("up");
            let labels = parse_labels(item);
            containers
                .push(ContainerStatus::new(id, name, running, state, None).with_labels(labels));
        }
        Ok(containers)
    }

    async fn stop_and_remove_container(&self, name_or_id: &str) -> Result<(), EtherError> {
        let encoded = percent_encode(name_or_id);
        let stop_uri = format!("http://localhost/containers/{encoded}/stop");
        let stop_response = self
            .transport
            .exchange(http_request("POST", &stop_uri, Vec::new()))
            .map_err(|error| transport_error("stop container request failed", error))?;
        let stop_status = stop_response.status().as_u16();
        if !(stop_response.status().is_success() || matches!(stop_status, 304 | 404)) {
            return Err(EtherError::Runtime("stop container failed".to_string()));
        }

        let delete_uri = format!("http://localhost/containers/{encoded}?v=1");
        let delete_response = self
            .transport
            .exchange(http_request("DELETE", &delete_uri, Vec::new()))
            .map_err(|error| transport_error("remove container request failed", error))?;
        if delete_response.status().is_success() || delete_response.status().as_u16() == 404 {
            Ok(())
        } else {
            Err(EtherError::Runtime("remove container failed".to_string()))
        }
    }

    async fn prune_by_label(&self, label_filter: &str) -> Result<PruneReport, EtherError> {
        let filters = serde_json::json!({ "label": [label_filter] }).to_string();
        let uri = format!(
            "http://localhost/containers/prune?filters={}",
            percent_encode(&filters)
        );
        let response = self
            .transport
            .exchange(http_request("POST", &uri, Vec::new()))
            .map_err(|error| transport_error("prune containers request failed", error))?;
        if !response.status().is_success() {
            return Err(EtherError::Runtime("prune containers failed".to_string()));
        }
        let value: Value = serde_json::from_slice(response.body())
            .map_err(|_| EtherError::Runtime("invalid prune response".to_string()))?;
        let mut removed = Vec::new();
        if let Some(items) = value.get("ContainersDeleted").and_then(Value::as_array) {
            for item in items {
                if let Some(name) = item.as_str() {
                    let normalized = name.trim().trim_start_matches('/');
                    if normalized.is_empty() {
                        continue;
                    }
                    if let Some(id) = sandbox_id_from_container_name(normalized) {
                        removed.push(id);
                    }
                }
            }
        }
        Ok(PruneReport::new(removed))
    }

    async fn prune_networks_by_label(
        &self,
        label_filter: &str,
    ) -> Result<Vec<NetworkId>, EtherError> {
        let filters = serde_json::json!({ "label": [label_filter] }).to_string();
        let uri = format!(
            "http://localhost/networks?filters={}",
            percent_encode(&filters)
        );
        let response = self
            .transport
            .exchange(http_request("GET", &uri, Vec::new()))
            .map_err(|error| transport_error("list networks request failed", error))?;
        if !response.status().is_success() {
            return Err(EtherError::Runtime("list networks failed".to_string()));
        }
        let value: Value = serde_json::from_slice(response.body())
            .map_err(|_| EtherError::Runtime("invalid list networks response".to_string()))?;
        let items = value.as_array().ok_or_else(|| {
            EtherError::Runtime("list networks response is not an array".to_string())
        })?;
        let mut removed = Vec::with_capacity(items.len());
        for item in items {
            let id = string_field(item, &["Id", "id"])
                .ok_or_else(|| EtherError::Runtime("network entry missing Id".to_string()))?;
            let delete_uri = format!("http://localhost/networks/{}", percent_encode(id));
            let delete_response = self
                .transport
                .exchange(http_request("DELETE", &delete_uri, Vec::new()))
                .map_err(|error| transport_error("remove network request failed", error))?;
            if !(delete_response.status().is_success() || delete_response.status().as_u16() == 404)
            {
                return Err(EtherError::Runtime("prune networks failed".to_string()));
            }
            let name = string_field(item, &["Name", "name"]).unwrap_or(id);
            removed.push(NetworkId::new(name)?);
        }
        Ok(removed)
    }

    async fn list_networks(&self) -> Result<Vec<NetworkStatus>, EtherError> {
        let response = self
            .transport
            .exchange(http_request("GET", "http://localhost/networks", Vec::new()))
            .map_err(|error| transport_error("list networks request failed", error))?;
        if !response.status().is_success() {
            return Err(EtherError::Runtime("list networks failed".to_string()));
        }
        let value: Value = serde_json::from_slice(response.body())
            .map_err(|_| EtherError::Runtime("invalid list networks response".to_string()))?;
        let items = value.as_array().ok_or_else(|| {
            EtherError::Runtime("list networks response is not an array".to_string())
        })?;
        let mut networks = Vec::with_capacity(items.len());
        for item in items {
            let id = string_field(item, &["Id", "id"])
                .unwrap_or_default()
                .to_string();
            let name = string_field(item, &["Name", "name"])
                .ok_or_else(|| EtherError::Runtime("network entry missing Name".to_string()))?
                .to_string();
            let labels = parse_labels(item);
            networks.push(NetworkStatus::new(id, name).with_labels(labels));
        }
        Ok(networks)
    }

    async fn list_volumes(&self) -> Result<Vec<VolumeStatus>, EtherError> {
        let response = self
            .transport
            .exchange(http_request("GET", "http://localhost/volumes", Vec::new()))
            .map_err(|error| transport_error("list volumes request failed", error))?;
        if !response.status().is_success() {
            return Err(EtherError::Runtime("list volumes failed".to_string()));
        }
        let value: Value = serde_json::from_slice(response.body())
            .map_err(|_| EtherError::Runtime("invalid list volumes response".to_string()))?;
        let items = match &value {
            Value::Array(items) => items,
            Value::Object(map) => {
                map.get("Volumes")
                    .and_then(Value::as_array)
                    .ok_or_else(|| {
                        EtherError::Runtime("list volumes response missing Volumes".to_string())
                    })?
            }
            _ => {
                return Err(EtherError::Runtime(
                    "list volumes response is not an array".to_string(),
                ))
            }
        };
        let mut volumes = Vec::with_capacity(items.len());
        for item in items {
            let name = string_field(item, &["Name", "name"])
                .ok_or_else(|| EtherError::Runtime("volume entry missing Name".to_string()))?
                .to_string();
            let labels = parse_labels(item);
            volumes.push(VolumeStatus::new(name).with_labels(labels));
        }
        Ok(volumes)
    }

    async fn remove_volume(&self, name: &str) -> Result<(), EtherError> {
        let uri = format!("http://localhost/volumes/{}", percent_encode(name));
        let response = self
            .transport
            .exchange(http_request("DELETE", &uri, Vec::new()))
            .map_err(|error| transport_error("remove volume request failed", error))?;
        if response.status().is_success() || response.status().as_u16() == 404 {
            Ok(())
        } else {
            Err(EtherError::Runtime("remove volume failed".to_string()))
        }
    }
}

#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RecordedCommand {
    pub program: String,
    pub args: Vec<String>,
}

#[cfg(test)]
#[derive(Clone)]
pub(crate) struct RecordingCommandRunner {
    calls: std::sync::Arc<std::sync::Mutex<Vec<RecordedCommand>>>,
    outputs: std::sync::Arc<
        std::sync::Mutex<std::collections::VecDeque<Result<CommandOutput, EtherError>>>,
    >,
}

#[cfg(test)]
impl Default for RecordingCommandRunner {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
impl RecordingCommandRunner {
    pub fn new() -> Self {
        Self {
            calls: std::sync::Arc::new(std::sync::Mutex::new(Vec::new())),
            outputs: std::sync::Arc::new(std::sync::Mutex::new(std::collections::VecDeque::new())),
        }
    }

    pub fn push_output(&self, output: CommandOutput) {
        self.outputs
            .lock()
            .expect("runner outputs mutex poisoned")
            .push_back(Ok(output));
    }

    pub fn calls(&self) -> Vec<RecordedCommand> {
        self.calls
            .lock()
            .expect("runner calls mutex poisoned")
            .clone()
    }
}

#[cfg(test)]
impl CommandRunner for RecordingCommandRunner {
    fn run(&self, program: &str, args: &[String]) -> Result<CommandOutput, EtherError> {
        self.calls
            .lock()
            .expect("runner calls mutex poisoned")
            .push(RecordedCommand {
                program: program.to_string(),
                args: args.to_vec(),
            });
        self.outputs
            .lock()
            .expect("runner outputs mutex poisoned")
            .pop_front()
            .unwrap_or_else(|| {
                Err(EtherError::Runtime(
                    "no scripted command output".to_string(),
                ))
            })
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, VecDeque};
    use std::path::PathBuf;
    use std::sync::Mutex;

    use super::*;
    use crate::application::test_support::block_on;
    use crate::domain::{SandboxId, VolumeMount};
    use crate::infrastructure::socket::decode_response;

    #[derive(Debug, Clone, PartialEq, Eq)]
    struct RecordedRequest {
        method: String,
        path: String,
        body: Vec<u8>,
    }

    struct MockTransport {
        requests: Arc<Mutex<Vec<RecordedRequest>>>,
        responses: Mutex<VecDeque<Result<http::Response<Vec<u8>>, EtherError>>>,
    }

    impl MockTransport {
        fn new(responses: Vec<Result<http::Response<Vec<u8>>, EtherError>>) -> Self {
            Self {
                requests: Arc::new(Mutex::new(Vec::new())),
                responses: Mutex::new(responses.into()),
            }
        }

        fn requests_handle(&self) -> Arc<Mutex<Vec<RecordedRequest>>> {
            self.requests.clone()
        }
    }

    impl SocketTransport for MockTransport {
        fn exchange(
            &self,
            request: http::Request<Vec<u8>>,
        ) -> Result<http::Response<Vec<u8>>, EtherError> {
            self.requests
                .lock()
                .expect("requests mutex poisoned")
                .push(RecordedRequest {
                    method: request.method().to_string(),
                    path: request
                        .uri()
                        .path_and_query()
                        .map(|value| value.as_str().to_string())
                        .unwrap_or_default(),
                    body: request.body().clone(),
                });
            self.responses
                .lock()
                .expect("responses mutex poisoned")
                .pop_front()
                .unwrap_or_else(|| Err(EtherError::Socket("no scripted response".to_string())))
        }
    }

    struct RawTransport {
        responses: Mutex<VecDeque<Vec<u8>>>,
    }

    impl RawTransport {
        fn new(responses: Vec<Vec<u8>>) -> Self {
            Self {
                responses: Mutex::new(responses.into()),
            }
        }
    }

    impl SocketTransport for RawTransport {
        fn exchange(
            &self,
            _request: http::Request<Vec<u8>>,
        ) -> Result<http::Response<Vec<u8>>, EtherError> {
            let raw = self
                .responses
                .lock()
                .expect("responses mutex poisoned")
                .pop_front()
                .ok_or_else(|| EtherError::Socket("no scripted raw response".to_string()))?;
            decode_response(&raw)
        }
    }

    fn response(status: u16, body: &[u8]) -> http::Response<Vec<u8>> {
        http::Response::builder()
            .status(status)
            .body(body.to_vec())
            .expect("valid http response")
    }

    fn json_response(status: u16, value: Value) -> http::Response<Vec<u8>> {
        response(status, &serde_json::to_vec(&value).expect("json body"))
    }

    fn detected(
        provider: RuntimeProvider,
        endpoint: Endpoint,
        socket_path: Option<&str>,
        rootless: bool,
        warnings: Vec<String>,
    ) -> DetectedRuntime {
        DetectedRuntime {
            provider,
            endpoint,
            socket_path: socket_path.map(str::to_string),
            rootless,
            arch: "x86_64".to_string(),
            os: "linux".to_string(),
            warnings,
        }
    }

    fn podman_detected(socket_path: &str) -> DetectedRuntime {
        detected(
            RuntimeProvider::PodmanRootless,
            Endpoint::UnixSocket(PathBuf::from(socket_path)),
            Some(socket_path),
            true,
            Vec::new(),
        )
    }

    #[test]
    fn probe_health_queries_ping_and_version_over_socket() {
        let transport = MockTransport::new(vec![
            Ok(response(200, b"OK")),
            Ok(json_response(
                200,
                serde_json::json!({
                    "Version": "5.2.1",
                    "ApiVersion": "5.2.1",
                    "Rootless": true,
                    "Components": [{"Name": "Engine"}],
                }),
            )),
        ]);
        let requests = transport.requests_handle();
        let runner = RecordingCommandRunner::new();
        let runtime_detected = detected(
            RuntimeProvider::PodmanRootless,
            Endpoint::UnixSocket(PathBuf::from("/run/user/1000/podman/podman.sock")),
            Some("/run/user/1000/podman/podman.sock"),
            false,
            vec!["detector warning".to_string()],
        );
        let runtime = SocketContainerRuntime::new(
            runtime_detected,
            Arc::new(transport),
            Arc::new(runner.clone()),
        );

        let report = block_on(runtime.probe_health()).expect("health report");
        assert_eq!(report.status, RuntimeStatus::Ok);
        assert_eq!(report.engine, "podman");
        assert_eq!(report.version.as_deref(), Some("5.2.1"));
        assert_eq!(
            report.socket_path.as_deref(),
            Some("/run/user/1000/podman/podman.sock")
        );
        assert!(report.rootless);
        assert_eq!(report.arch, "x86_64");
        assert_eq!(report.os, "linux");
        assert_eq!(report.warnings, vec!["detector warning".to_string()]);
        assert!(runner.calls().is_empty());

        let recorded = requests.lock().expect("requests mutex").clone();
        assert_eq!(
            recorded,
            vec![
                RecordedRequest {
                    method: "GET".to_string(),
                    path: "/_ping".to_string(),
                    body: Vec::new(),
                },
                RecordedRequest {
                    method: "GET".to_string(),
                    path: "/version".to_string(),
                    body: Vec::new(),
                },
            ]
        );
    }

    #[test]
    fn probe_health_falls_back_to_podman_and_docker_info_commands() {
        let podman_transport =
            MockTransport::new(vec![Err(EtherError::Socket("unavailable".to_string()))]);
        let podman_runner = RecordingCommandRunner::new();
        podman_runner.push_output(CommandOutput {
            status_code: 0,
            stdout: r#"{"Version":"5.3.0","Rootless":true}"#.to_string(),
            stderr: String::new(),
        });
        let podman = SocketContainerRuntime::new(
            podman_detected("/run/user/1000/podman/podman.sock"),
            Arc::new(podman_transport),
            Arc::new(podman_runner.clone()),
        );
        let report = block_on(podman.probe_health()).expect("podman fallback");
        assert_eq!(report.status, RuntimeStatus::Degraded);
        assert_eq!(report.engine, "podman");
        assert_eq!(report.version.as_deref(), Some("5.3.0"));
        assert!(report.rootless);
        assert_eq!(
            report.warnings,
            vec!["socket probe failed; used podman info fallback".to_string()]
        );
        assert_eq!(
            podman_runner.calls(),
            vec![RecordedCommand {
                program: "podman".to_string(),
                args: vec![
                    "info".to_string(),
                    "--format".to_string(),
                    "json".to_string(),
                ],
            }]
        );

        let docker_transport =
            MockTransport::new(vec![Ok(response(200, b"OK")), Ok(response(500, b"boom"))]);
        let docker_runner = RecordingCommandRunner::new();
        docker_runner.push_output(CommandOutput {
            status_code: 0,
            stdout: r#"{"ServerVersion":"27.0.1","rootless":false}"#.to_string(),
            stderr: String::new(),
        });
        let docker = SocketContainerRuntime::new(
            detected(
                RuntimeProvider::DockerSystem,
                Endpoint::UnixSocket(PathBuf::from("/var/run/docker.sock")),
                Some("/var/run/docker.sock"),
                false,
                Vec::new(),
            ),
            Arc::new(docker_transport),
            Arc::new(docker_runner.clone()),
        );
        let report = block_on(docker.probe_health()).expect("docker fallback");
        assert_eq!(report.status, RuntimeStatus::Degraded);
        assert_eq!(report.engine, "docker");
        assert_eq!(report.version.as_deref(), Some("27.0.1"));
        assert!(!report.rootless);
        assert_eq!(
            report.warnings,
            vec!["socket probe failed; used docker info fallback".to_string()]
        );
        assert_eq!(
            docker_runner.calls(),
            vec![RecordedCommand {
                program: "docker".to_string(),
                args: vec![
                    "info".to_string(),
                    "--format".to_string(),
                    "json".to_string(),
                ],
            }]
        );

        let failing_transport =
            MockTransport::new(vec![Err(EtherError::Socket("unavailable".to_string()))]);
        let failing_runner = RecordingCommandRunner::new();
        failing_runner.push_output(CommandOutput {
            status_code: 1,
            stdout: String::new(),
            stderr: "daemon error".to_string(),
        });
        let failing = SocketContainerRuntime::new(
            podman_detected("/run/user/1000/podman/podman.sock"),
            Arc::new(failing_transport),
            Arc::new(failing_runner),
        );
        let report = block_on(failing.probe_health()).expect("unavailable report");
        assert_eq!(report.status, RuntimeStatus::Unavailable);
        assert_eq!(report.engine, "podman");
        assert_eq!(report.version, None);
        assert_eq!(
            report.socket_path.as_deref(),
            Some("/run/user/1000/podman/podman.sock")
        );
        assert!(report.rootless);
        assert_eq!(report.arch, "x86_64");
        assert_eq!(report.os, "linux");
        assert_eq!(
            report.warnings,
            vec!["container engine probe failed: info command failed".to_string()]
        );
    }

    #[test]
    fn container_runtime_requests_pin_docker_compatible_api_paths() {
        let transport = MockTransport::new(vec![
            Ok(json_response(
                200,
                serde_json::json!({"Id": "sha256:image", "status": "Downloaded"}),
            )),
            Ok(json_response(200, serde_json::json!({"Id": "net-123"}))),
            Ok(json_response(200, serde_json::json!({"Id": "ctr-123"}))),
            Ok(response(204, b"")),
            Ok(json_response(
                200,
                serde_json::json!({
                    "Id": "ctr-123",
                    "Name": "/sbx-1",
                    "State": {"Running": true, "Status": "running", "ExitCode": 0},
                }),
            )),
            Ok(json_response(
                404,
                serde_json::json!({"message": "No such container"}),
            )),
            Ok(response(204, b"")),
            Ok(response(204, b"")),
        ]);
        let requests = transport.requests_handle();
        let runner = RecordingCommandRunner::new();
        let runtime = SocketContainerRuntime::new(
            podman_detected("/run/user/1000/podman/podman.sock"),
            Arc::new(transport),
            Arc::new(runner),
        );

        let image = block_on(runtime.ensure_image("ghcr.io/example/demo:1")).expect("image");
        assert_eq!(
            image,
            ImageInfo::new("ghcr.io/example/demo:1", Some("sha256:image".to_string()))
        );

        let mut labels = BTreeMap::new();
        labels.insert("ether.sandbox".to_string(), "sbx-1".to_string());
        let network = block_on(runtime.ensure_network("ether-net", &labels)).expect("network");
        assert_eq!(network.as_str(), "net-123");

        let mut spec_labels = BTreeMap::new();
        spec_labels.insert("ether.sandbox".to_string(), "sbx-1".to_string());
        let mut env = BTreeMap::new();
        env.insert("KEY".to_string(), "VALUE".to_string());
        let spec = ContainerSpec::new(
            "sbx-1",
            "ghcr.io/example/demo:1",
            spec_labels,
            env,
            vec![VolumeMount::new("/tmp/src", "/workspace", true)],
            Some("ether-net".to_string()),
        )
        .expect("spec");
        let instance = block_on(runtime.start_container(&spec)).expect("start");
        assert_eq!(
            instance,
            ContainerInstance::new("ctr-123", "sbx-1", "ghcr.io/example/demo:1")
        );

        let status = block_on(runtime.inspect_container("sbx-1"))
            .expect("inspect")
            .expect("container status");
        assert_eq!(status.id, "ctr-123");
        assert_eq!(status.name, "sbx-1");
        assert!(status.running);
        assert_eq!(status.state, "running");
        assert_eq!(status.exit_code, Some(0));

        assert_eq!(
            block_on(runtime.inspect_container("missing")).expect("inspect missing"),
            None
        );

        block_on(runtime.stop_and_remove_container("ctr-123")).expect("stop and remove");

        let recorded = requests.lock().expect("requests mutex").clone();
        assert_eq!(recorded.len(), 8);
        assert_eq!(
            (recorded[0].method.as_str(), recorded[0].path.as_str()),
            (
                "POST",
                "/images/create?fromImage=ghcr.io%2Fexample%2Fdemo%3A1"
            )
        );
        assert_eq!(
            (recorded[1].method.as_str(), recorded[1].path.as_str()),
            ("POST", "/networks/create")
        );
        let network_body: Value =
            serde_json::from_slice(&recorded[1].body).expect("network body json");
        assert_eq!(network_body["Name"], "ether-net");
        assert_eq!(network_body["Labels"]["ether.sandbox"], "sbx-1");

        assert_eq!(
            (recorded[2].method.as_str(), recorded[2].path.as_str()),
            ("POST", "/containers/create?name=sbx-1")
        );
        let create_body: Value =
            serde_json::from_slice(&recorded[2].body).expect("create body json");
        assert_eq!(create_body["Image"], "ghcr.io/example/demo:1");
        assert_eq!(create_body["Labels"]["ether.sandbox"], "sbx-1");
        assert_eq!(create_body["Env"], serde_json::json!(["KEY=VALUE"]));
        assert_eq!(create_body["HostConfig"]["Mounts"][0]["Source"], "/tmp/src");
        assert_eq!(
            create_body["HostConfig"]["Mounts"][0]["Target"],
            "/workspace"
        );
        assert_eq!(create_body["HostConfig"]["Mounts"][0]["ReadOnly"], true);
        assert_eq!(create_body["HostConfig"]["NetworkMode"], "ether-net");
        assert!(create_body["NetworkingConfig"]["EndpointsConfig"]
            .get("ether-net")
            .is_some());

        assert_eq!(
            (recorded[3].method.as_str(), recorded[3].path.as_str()),
            ("POST", "/containers/ctr-123/start")
        );
        assert_eq!(
            (recorded[4].method.as_str(), recorded[4].path.as_str()),
            ("GET", "/containers/sbx-1/json")
        );
        assert_eq!(
            (recorded[5].method.as_str(), recorded[5].path.as_str()),
            ("GET", "/containers/missing/json")
        );
        assert_eq!(
            (recorded[6].method.as_str(), recorded[6].path.as_str()),
            ("POST", "/containers/ctr-123/stop")
        );
        assert_eq!(
            (recorded[7].method.as_str(), recorded[7].path.as_str()),
            ("DELETE", "/containers/ctr-123?v=1")
        );
    }

    #[test]
    fn prune_by_label_encodes_filter_and_maps_sandbox_names() {
        let transport = MockTransport::new(vec![Ok(json_response(
            200,
            serde_json::json!({
                "ContainersDeleted": ["/sbx-1", "bad name", "sbx-2"],
                "SpaceReclaimed": 42,
            }),
        ))]);
        let requests = transport.requests_handle();
        let runtime = SocketContainerRuntime::new(
            podman_detected("/run/user/1000/podman/podman.sock"),
            Arc::new(transport),
            Arc::new(RecordingCommandRunner::new()),
        );

        let report = block_on(runtime.prune_by_label("ether.sandbox=1")).expect("prune");
        assert_eq!(
            report
                .removed
                .iter()
                .map(SandboxId::as_str)
                .collect::<Vec<_>>(),
            vec!["sbx-1", "sbx-2"]
        );
        let recorded = requests.lock().expect("requests mutex").clone();
        assert_eq!(recorded.len(), 1);
        assert_eq!(recorded[0].method, "POST");
        assert_eq!(
            recorded[0].path,
            "/containers/prune?filters=%7B%22label%22%3A%5B%22ether.sandbox%3D1%22%5D%7D"
        );
    }

    #[test]
    fn stop_and_remove_container_treats_stop_304_as_success_and_deletes() {
        let transport = MockTransport::new(vec![Ok(response(304, b"")), Ok(response(204, b""))]);
        let requests = transport.requests_handle();
        let runtime = SocketContainerRuntime::new(
            podman_detected("/run/user/1000/podman/podman.sock"),
            Arc::new(transport),
            Arc::new(RecordingCommandRunner::new()),
        );

        block_on(runtime.stop_and_remove_container("ether-sandbox-sbx-1-ministack"))
            .expect("already-stopped container removal succeeds");

        let recorded = requests.lock().expect("requests mutex").clone();
        assert_eq!(
            recorded
                .iter()
                .map(|request| (request.method.as_str(), request.path.as_str()))
                .collect::<Vec<_>>(),
            vec![
                ("POST", "/containers/ether-sandbox-sbx-1-ministack/stop"),
                ("DELETE", "/containers/ether-sandbox-sbx-1-ministack?v=1"),
            ]
        );
    }

    #[test]
    fn stopped_container_down_and_cleanup_removal_paths_succeed() {
        let transport = MockTransport::new(vec![
            Ok(response(304, b"")),
            Ok(response(204, b"")),
            Ok(response(204, b"")),
            Ok(response(304, b"")),
            Ok(response(204, b"")),
            Ok(response(204, b"")),
        ]);
        let requests = transport.requests_handle();
        let runtime = SocketContainerRuntime::new(
            podman_detected("/run/user/1000/podman/podman.sock"),
            Arc::new(transport),
            Arc::new(RecordingCommandRunner::new()),
        );

        // `ether down` removal of a stopped container and its network.
        block_on(runtime.stop_and_remove_container("ether-sandbox-sbx-down-ministack"))
            .expect("down removes stopped container");
        block_on(runtime.remove_network("ether-net-sbx-down")).expect("down removes network");

        // `ether up` failure cleanup after a container was created but never started.
        block_on(runtime.stop_and_remove_container("ether-sandbox-sbx-cleanup-ministack"))
            .expect("cleanup removes created container");
        block_on(runtime.remove_network("ether-net-sbx-cleanup")).expect("cleanup removes network");

        let recorded = requests.lock().expect("requests mutex").clone();
        assert_eq!(
            recorded
                .iter()
                .map(|request| (request.method.as_str(), request.path.as_str()))
                .collect::<Vec<_>>(),
            vec![
                ("POST", "/containers/ether-sandbox-sbx-down-ministack/stop"),
                ("DELETE", "/containers/ether-sandbox-sbx-down-ministack?v=1"),
                ("DELETE", "/networks/ether-net-sbx-down"),
                (
                    "POST",
                    "/containers/ether-sandbox-sbx-cleanup-ministack/stop"
                ),
                (
                    "DELETE",
                    "/containers/ether-sandbox-sbx-cleanup-ministack?v=1"
                ),
                ("DELETE", "/networks/ether-net-sbx-cleanup"),
            ]
        );
    }

    #[test]
    fn ensure_network_recovers_from_already_exists_and_stop_404_is_idempotent() {
        let transport = MockTransport::new(vec![
            Ok(json_response(
                409,
                serde_json::json!({"message": "network with name ether-net already exists"}),
            )),
            Ok(json_response(
                200,
                serde_json::json!({"Id": "net-existing"}),
            )),
            Ok(response(404, b"")),
            Ok(response(404, b"")),
        ]);
        let requests = transport.requests_handle();
        let runtime = SocketContainerRuntime::new(
            podman_detected("/run/user/1000/podman/podman.sock"),
            Arc::new(transport),
            Arc::new(RecordingCommandRunner::new()),
        );

        let mut labels = BTreeMap::new();
        labels.insert("ether".to_string(), "true".to_string());
        let network = block_on(runtime.ensure_network("ether-net", &labels)).expect("network");
        assert_eq!(network.as_str(), "net-existing");

        block_on(runtime.stop_and_remove_container("ctr-gone")).expect("idempotent remove");

        let recorded = requests.lock().expect("requests mutex").clone();
        assert_eq!(
            recorded
                .iter()
                .map(|request| (request.method.as_str(), request.path.as_str()))
                .collect::<Vec<_>>(),
            vec![
                ("POST", "/networks/create"),
                ("GET", "/networks/ether-net"),
                ("POST", "/containers/ctr-gone/stop"),
                ("DELETE", "/containers/ctr-gone?v=1"),
            ]
        );
    }

    #[test]
    fn container_runtime_binds_ministack_port_and_parses_inspect_details() {
        let transport = MockTransport::new(vec![
            Ok(json_response(200, serde_json::json!({"Id": "ctr-123"}))),
            Ok(response(204, b"")),
            Ok(json_response(
                200,
                serde_json::json!({
                    "Id": "ctr-123",
                    "Name": "/ether-sandbox-sbx-1-ministack",
                    "State": {
                        "Running": true,
                        "Status": "running",
                        "ExitCode": 0,
                        "StartedAt": "2026-12-24T00:00:00Z",
                    },
                    "NetworkSettings": {
                        "Ports": {
                            "4566/tcp": [{"HostIp": "127.0.0.1", "HostPort": "4566"}]
                        }
                    },
                }),
            )),
        ]);
        let requests = transport.requests_handle();
        let runtime = SocketContainerRuntime::new(
            podman_detected("/run/user/1000/podman/podman.sock"),
            Arc::new(transport),
            Arc::new(RecordingCommandRunner::new()),
        );

        let spec = ContainerSpec::new(
            "ether-sandbox-sbx-1-ministack",
            "ministackorg/ministack:latest",
            BTreeMap::new(),
            BTreeMap::new(),
            Vec::new(),
            Some("ether-net-sbx-1".to_string()),
        )
        .expect("spec")
        .with_port_binding(PortBinding::new(4566, 4566));
        let instance = block_on(runtime.start_container(&spec)).expect("start");
        assert_eq!(instance.id, "ctr-123");

        let status = block_on(runtime.inspect_container("ether-sandbox-sbx-1-ministack"))
            .expect("inspect")
            .expect("container status");
        assert_eq!(status.started_at.as_deref(), Some("2026-12-24T00:00:00Z"));
        assert_eq!(status.ports, vec![PortBinding::new(4566, 4566)]);

        let recorded = requests.lock().expect("requests mutex").clone();
        assert_eq!(
            (recorded[0].method.as_str(), recorded[0].path.as_str()),
            (
                "POST",
                "/containers/create?name=ether-sandbox-sbx-1-ministack"
            )
        );
        let create_body: Value =
            serde_json::from_slice(&recorded[0].body).expect("create body json");
        assert!(create_body["ExposedPorts"]
            .get("4566/tcp")
            .is_some_and(Value::is_object));
        assert_eq!(
            create_body["HostConfig"]["PortBindings"]["4566/tcp"][0],
            serde_json::json!({"HostIp": "127.0.0.1", "HostPort": "4566"})
        );
    }

    #[test]
    fn container_runtime_lists_containers_and_removes_or_prunes_networks() {
        let transport = MockTransport::new(vec![
            Ok(json_response(
                200,
                serde_json::json!([{
                    "Id": "ctr-1",
                    "Names": ["/ether-sandbox-sbx-1-ministack"],
                    "State": "running",
                    "Status": "Up 2 minutes",
                }]),
            )),
            Ok(response(204, b"")),
            Ok(json_response(
                200,
                serde_json::json!([
                    {"Id": "net-1", "Name": "ether-net-sbx-1"},
                    {"Id": "net-2", "Name": "ether-net-sbx-2"},
                ]),
            )),
            Ok(response(204, b"")),
            Ok(response(204, b"")),
        ]);
        let requests = transport.requests_handle();
        let runtime = SocketContainerRuntime::new(
            podman_detected("/run/user/1000/podman/podman.sock"),
            Arc::new(transport),
            Arc::new(RecordingCommandRunner::new()),
        );

        let containers = block_on(runtime.list_containers()).expect("list containers");
        assert_eq!(containers.len(), 1);
        assert_eq!(containers[0].id, "ctr-1");
        assert_eq!(containers[0].name, "ether-sandbox-sbx-1-ministack");
        assert!(containers[0].running);

        block_on(runtime.remove_network("ether-net-sbx-1")).expect("remove network");
        let networks = block_on(runtime.prune_networks_by_label("ether.managed=true"))
            .expect("prune networks");
        assert_eq!(
            networks.iter().map(NetworkId::as_str).collect::<Vec<_>>(),
            vec!["ether-net-sbx-1", "ether-net-sbx-2"]
        );

        let recorded = requests.lock().expect("requests mutex").clone();
        assert_eq!(
            recorded
                .iter()
                .map(|request| (request.method.as_str(), request.path.as_str()))
                .collect::<Vec<_>>(),
            vec![
                ("GET", "/containers/json?all=1"),
                ("DELETE", "/networks/ether-net-sbx-1"),
                (
                    "GET",
                    "/networks?filters=%7B%22label%22%3A%5B%22ether.managed%3Dtrue%22%5D%7D"
                ),
                ("DELETE", "/networks/net-1"),
                ("DELETE", "/networks/net-2"),
            ]
        );
    }

    #[test]
    fn container_runtime_parses_chunked_json_list_containers_response() {
        let payload = serde_json::to_vec(&serde_json::json!([{
            "Id": "ctr-chunked",
            "Names": ["/ether-sandbox-sbx-chunked-ministack"],
            "State": "running",
            "Status": "Up 1 minute",
        }]))
        .expect("json payload");
        let split = payload.len() / 2;
        let mut raw = Vec::new();
        raw.extend_from_slice(
            b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\n\r\n",
        );
        raw.extend_from_slice(format!("{:x};part=one\r\n", split).as_bytes());
        raw.extend_from_slice(&payload[..split]);
        raw.extend_from_slice(b"\r\n");
        raw.extend_from_slice(format!("{:x};part=two\r\n", payload.len() - split).as_bytes());
        raw.extend_from_slice(&payload[split..]);
        raw.extend_from_slice(b"\r\n0\r\nX-Trailer: done\r\n\r\n");

        let runtime = SocketContainerRuntime::new(
            podman_detected("/run/user/1000/podman/podman.sock"),
            Arc::new(RawTransport::new(vec![raw])),
            Arc::new(RecordingCommandRunner::new()),
        );

        let containers = block_on(runtime.list_containers()).expect("list containers");
        assert_eq!(containers.len(), 1);
        assert_eq!(containers[0].id, "ctr-chunked");
        assert_eq!(containers[0].name, "ether-sandbox-sbx-chunked-ministack");
        assert!(containers[0].running);
    }

    #[test]
    fn start_container_maps_port_conflict_response_to_port_conflict() {
        let transport = MockTransport::new(vec![
            Ok(json_response(200, serde_json::json!({"Id": "ctr-123"}))),
            Ok(json_response(
                500,
                serde_json::json!({
                    "message": "Bind for 127.0.0.1:4566 failed: port is already allocated"
                }),
            )),
        ]);
        let runtime = SocketContainerRuntime::new(
            podman_detected("/run/user/1000/podman/podman.sock"),
            Arc::new(transport),
            Arc::new(RecordingCommandRunner::new()),
        );
        let spec = ContainerSpec::new(
            "ether-sandbox-sbx-1-ministack",
            "ministackorg/ministack:latest",
            BTreeMap::new(),
            BTreeMap::new(),
            Vec::new(),
            None,
        )
        .expect("spec")
        .with_port_binding(PortBinding::new(4566, 4566));

        let error = block_on(runtime.start_container(&spec)).expect_err("port conflict");
        assert!(matches!(error, EtherError::PortConflict(_)), "{error:?}");
        let message = error.to_string();
        assert!(message.contains("4566"), "{message}");
        assert!(message.contains("[cloud.ministack].port"), "{message}");

        let create_transport = MockTransport::new(vec![Ok(json_response(
            500,
            serde_json::json!({"message": "ports are not available"}),
        ))]);
        let create_runtime = SocketContainerRuntime::new(
            podman_detected("/run/user/1000/podman/podman.sock"),
            Arc::new(create_transport),
            Arc::new(RecordingCommandRunner::new()),
        );
        let error = block_on(create_runtime.start_container(&spec)).expect_err("create conflict");
        assert!(matches!(error, EtherError::PortConflict(_)), "{error:?}");
        assert!(error.to_string().contains("4566"), "{error}");
    }

    #[test]
    fn probe_health_reports_permission_denied_with_remediation_hint() {
        let transport = MockTransport::new(vec![Err(EtherError::SocketPermissionDenied(
            "/var/run/docker.sock: permission denied".to_string(),
        ))]);
        let runner = RecordingCommandRunner::new();
        let runtime = SocketContainerRuntime::new(
            detected(
                RuntimeProvider::DockerSystem,
                Endpoint::UnixSocket(PathBuf::from("/var/run/docker.sock")),
                Some("/var/run/docker.sock"),
                false,
                Vec::new(),
            ),
            Arc::new(transport),
            Arc::new(runner.clone()),
        );

        let report = block_on(runtime.probe_health()).expect("unavailable report");
        assert_eq!(report.status, RuntimeStatus::Unavailable);
        assert!(report
            .warnings
            .iter()
            .any(|warning| warning.contains("container socket permission denied")));
        assert!(report.warnings.iter().any(|warning| {
            warning.contains("sudo usermod -aG docker \"$USER\" && newgrp docker")
        }));
        assert!(runner.calls().is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn nested_container_support_maps_unix_sockets_and_unsupported_endpoints() {
        use std::os::unix::fs::PermissionsExt;
        use std::os::unix::net::{UnixListener, UnixStream};

        let dir = tempfile::tempdir().expect("tempdir");
        let socket_path = dir.path().join("docker.sock");
        let _listener = UnixListener::bind(&socket_path).expect("bind unix listener");
        let socket_string = socket_path.to_string_lossy().into_owned();

        let docker = SocketContainerRuntime::new(
            detected(
                RuntimeProvider::DockerSystem,
                Endpoint::UnixSocket(socket_path.clone()),
                Some(&socket_string),
                false,
                Vec::new(),
            ),
            Arc::new(MockTransport::new(Vec::new())),
            Arc::new(RecordingCommandRunner::new()),
        );
        match docker.nested_container_support().expect("docker support") {
            NestedContainerSupport::Supported(mount) => {
                assert_eq!(mount.host_path, socket_string);
                assert_eq!(mount.container_path, "/var/run/docker.sock");
                assert!(!mount.relabel_private);
            }
            other => panic!("expected supported mount, got {other:?}"),
        }

        let podman = SocketContainerRuntime::new(
            detected(
                RuntimeProvider::PodmanRootless,
                Endpoint::UnixSocket(socket_path.clone()),
                Some(&socket_string),
                true,
                Vec::new(),
            ),
            Arc::new(MockTransport::new(Vec::new())),
            Arc::new(RecordingCommandRunner::new()),
        );
        match podman.nested_container_support().expect("podman support") {
            NestedContainerSupport::Supported(mount) => {
                assert_eq!(mount.host_path, socket_string);
                assert_eq!(mount.container_path, "/var/run/docker.sock");
                assert!(mount.relabel_private);
            }
            other => panic!("expected supported mount, got {other:?}"),
        }

        let named_pipe = SocketContainerRuntime::new(
            detected(
                RuntimeProvider::WindowsNamedPipeDocker,
                Endpoint::NamedPipe("//./pipe/docker_engine".to_string()),
                None,
                false,
                Vec::new(),
            ),
            Arc::new(MockTransport::new(Vec::new())),
            Arc::new(RecordingCommandRunner::new()),
        );
        match named_pipe
            .nested_container_support()
            .expect("named pipe support")
        {
            NestedContainerSupport::Unsupported { warning } => {
                assert!(
                    warning.contains("nested containers are not supported"),
                    "{warning}"
                );
                assert!(warning.contains("named pipe"), "{warning}");
            }
            other => panic!("expected unsupported warning, got {other:?}"),
        }

        let missing_path = dir.path().join("missing.sock");
        let missing = SocketContainerRuntime::new(
            detected(
                RuntimeProvider::DockerSystem,
                Endpoint::UnixSocket(missing_path),
                None,
                false,
                Vec::new(),
            ),
            Arc::new(MockTransport::new(Vec::new())),
            Arc::new(RecordingCommandRunner::new()),
        );
        let error = missing
            .nested_container_support()
            .expect_err("missing socket must fail");
        assert!(matches!(error, EtherError::Runtime(_)), "{error:?}");
        assert!(error.to_string().contains("nested containers"), "{error}");

        let denied_path = dir.path().join("denied.sock");
        let _denied_listener = UnixListener::bind(&denied_path).expect("bind denied listener");
        std::fs::set_permissions(&denied_path, std::fs::Permissions::from_mode(0o000))
            .expect("chmod denied socket");
        if UnixStream::connect(&denied_path).is_err() {
            let denied = SocketContainerRuntime::new(
                detected(
                    RuntimeProvider::DockerSystem,
                    Endpoint::UnixSocket(denied_path),
                    None,
                    false,
                    Vec::new(),
                ),
                Arc::new(MockTransport::new(Vec::new())),
                Arc::new(RecordingCommandRunner::new()),
            );
            let error = denied
                .nested_container_support()
                .expect_err("permission denied socket must fail");
            assert!(
                matches!(error, EtherError::SocketPermissionDenied(_)),
                "{error:?}"
            );
        }
    }

    #[test]
    fn container_runtime_serializes_socket_mounts_for_docker_and_rootless_podman() {
        let docker_transport = MockTransport::new(vec![
            Ok(json_response(200, serde_json::json!({"Id": "ctr-docker"}))),
            Ok(response(204, b"")),
        ]);
        let docker_requests = docker_transport.requests_handle();
        let docker = SocketContainerRuntime::new(
            detected(
                RuntimeProvider::DockerSystem,
                Endpoint::UnixSocket(PathBuf::from("/var/run/docker.sock")),
                Some("/var/run/docker.sock"),
                false,
                Vec::new(),
            ),
            Arc::new(docker_transport),
            Arc::new(RecordingCommandRunner::new()),
        );
        let docker_spec = ContainerSpec::new(
            "ether-sandbox-sbx-1-ministack",
            "ministackorg/ministack:latest",
            BTreeMap::new(),
            BTreeMap::new(),
            vec![VolumeMount::new(
                "/var/run/docker.sock",
                "/var/run/docker.sock",
                false,
            )],
            Some("ether-net-sbx-1".to_string()),
        )
        .expect("docker spec");
        block_on(docker.start_container(&docker_spec)).expect("docker start");

        let podman_transport = MockTransport::new(vec![
            Ok(json_response(200, serde_json::json!({"Id": "ctr-podman"}))),
            Ok(response(204, b"")),
        ]);
        let podman_requests = podman_transport.requests_handle();
        let podman = SocketContainerRuntime::new(
            podman_detected("/run/user/1000/podman/podman.sock"),
            Arc::new(podman_transport),
            Arc::new(RecordingCommandRunner::new()),
        );
        let podman_spec = ContainerSpec::new(
            "ether-sandbox-sbx-1-ministack",
            "ministackorg/ministack:latest",
            BTreeMap::new(),
            BTreeMap::new(),
            vec![VolumeMount::new(
                "/run/user/1000/podman/podman.sock",
                "/var/run/docker.sock",
                false,
            )
            .with_option("z")],
            Some("ether-net-sbx-1".to_string()),
        )
        .expect("podman spec");
        block_on(podman.start_container(&podman_spec)).expect("podman start");

        let docker_recorded = docker_requests.lock().expect("docker requests").clone();
        let docker_body: Value =
            serde_json::from_slice(&docker_recorded[0].body).expect("docker create json");
        assert_eq!(
            docker_body["HostConfig"]["Mounts"][0],
            serde_json::json!({
                "Type": "bind",
                "Source": "/var/run/docker.sock",
                "Target": "/var/run/docker.sock",
                "ReadOnly": false,
            })
        );
        assert!(
            docker_body["HostConfig"].get("Binds").is_none(),
            "{docker_body}"
        );

        let podman_recorded = podman_requests.lock().expect("podman requests").clone();
        let podman_body: Value =
            serde_json::from_slice(&podman_recorded[0].body).expect("podman create json");
        assert_eq!(
            podman_body["HostConfig"]["Binds"],
            serde_json::json!(["/run/user/1000/podman/podman.sock:/var/run/docker.sock:z"])
        );
        assert_eq!(podman_body["HostConfig"]["Mounts"], serde_json::json!([]));
    }

    #[test]
    fn container_create_socket_permission_denied_maps_to_socket_permission_denied() {
        let transport = MockTransport::new(vec![Ok(json_response(
            500,
            serde_json::json!({"message": "permission denied while mounting container socket"}),
        ))]);
        let runtime = SocketContainerRuntime::new(
            detected(
                RuntimeProvider::DockerSystem,
                Endpoint::UnixSocket(PathBuf::from("/var/run/docker.sock")),
                Some("/var/run/docker.sock"),
                false,
                Vec::new(),
            ),
            Arc::new(transport),
            Arc::new(RecordingCommandRunner::new()),
        );
        let spec = ContainerSpec::new(
            "ether-sandbox-sbx-1-ministack",
            "ministackorg/ministack:latest",
            BTreeMap::new(),
            BTreeMap::new(),
            vec![VolumeMount::new(
                "/var/run/docker.sock",
                "/var/run/docker.sock",
                false,
            )],
            Some("ether-net-sbx-1".to_string()),
        )
        .expect("spec");

        let error = block_on(runtime.start_container(&spec)).expect_err("permission denied");
        assert!(
            matches!(error, EtherError::SocketPermissionDenied(_)),
            "{error:?}"
        );
        let message = error.to_string();
        assert!(
            message.contains("nested container socket mount failed"),
            "{message}"
        );
        assert!(
            message.contains("[cloud.ministack].nested_containers"),
            "{message}"
        );
    }

    #[test]
    fn ensure_image_propagates_socket_permission_denied() {
        let transport = MockTransport::new(vec![Err(EtherError::SocketPermissionDenied(
            "/run/user/1000/podman/podman.sock: permission denied".to_string(),
        ))]);
        let runner = RecordingCommandRunner::new();
        let runtime = SocketContainerRuntime::new(
            podman_detected("/run/user/1000/podman/podman.sock"),
            Arc::new(transport),
            Arc::new(runner.clone()),
        );

        let error = block_on(runtime.ensure_image("ministackorg/ministack:latest"))
            .expect_err("permission denied");
        assert!(
            matches!(error, EtherError::SocketPermissionDenied(_)),
            "{error:?}"
        );
        assert!(runner.calls().is_empty());
    }

    #[test]
    fn start_container_reuses_existing_running_or_stopped_container_by_name() {
        let spec = ContainerSpec::new(
            "ether-sandbox-sbx-1-ministack",
            "ministackorg/ministack:latest",
            BTreeMap::new(),
            BTreeMap::new(),
            Vec::new(),
            None,
        )
        .expect("spec")
        .with_port_binding(PortBinding::new(4566, 4566));
        let conflict = || {
            Ok(json_response(
                409,
                serde_json::json!({
                    "message": "Conflict. The container name \"/ether-sandbox-sbx-1-ministack\" is already in use by container \"ctr-existing\"."
                }),
            ))
        };
        let existing_status = |running: bool| {
            Ok(json_response(
                200,
                serde_json::json!({
                    "Id": "ctr-existing",
                    "Name": "/ether-sandbox-sbx-1-ministack",
                    "State": {"Running": running, "Status": "running", "ExitCode": 0},
                }),
            ))
        };

        let transport = MockTransport::new(vec![conflict(), existing_status(true)]);
        let requests = transport.requests_handle();
        let runtime = SocketContainerRuntime::new(
            podman_detected("/run/user/1000/podman/podman.sock"),
            Arc::new(transport),
            Arc::new(RecordingCommandRunner::new()),
        );
        let instance = block_on(runtime.start_container(&spec)).expect("reuse running");
        assert_eq!(instance.id, "ctr-existing");
        assert_eq!(instance.name, "ether-sandbox-sbx-1-ministack");
        let recorded = requests.lock().expect("requests mutex").clone();
        assert_eq!(recorded.len(), 2);
        assert!(recorded[0]
            .path
            .starts_with("/containers/create?name=ether-sandbox-sbx-1-ministack"));
        assert_eq!(
            recorded[1].path,
            "/containers/ether-sandbox-sbx-1-ministack/json"
        );

        let transport = MockTransport::new(vec![
            conflict(),
            existing_status(false),
            Ok(response(204, b"")),
        ]);
        let requests = transport.requests_handle();
        let runtime = SocketContainerRuntime::new(
            podman_detected("/run/user/1000/podman/podman.sock"),
            Arc::new(transport),
            Arc::new(RecordingCommandRunner::new()),
        );
        let instance = block_on(runtime.start_container(&spec)).expect("start stopped");
        assert_eq!(instance.id, "ctr-existing");
        let recorded = requests.lock().expect("requests mutex").clone();
        assert_eq!(recorded[2].path, "/containers/ctr-existing/start");
    }

    #[test]
    fn container_runtime_parses_container_labels_for_ecs_cleanup() {
        let inspect = serde_json::json!({
            "Id": "ctr-1",
            "Name": "/ministack-ecs-abcdef12-web",
            "State": {"Running": true, "Status": "running", "ExitCode": 0},
            "Config": {"Labels": {"ministack": "ecs", "ministack.instance": "sbx-1:4566", "bad": 5}},
            "NetworkSettings": {"Ports": {"4566/tcp": [{"HostIp": "127.0.0.1", "HostPort": "4566"}]}},
        });
        let status = parse_container_status(&inspect, "fallback").expect("inspect");
        assert_eq!(
            status.labels.get("ministack").map(String::as_str),
            Some("ecs")
        );
        assert_eq!(
            status.labels.get("ministack.instance").map(String::as_str),
            Some("sbx-1:4566")
        );
        assert!(!status.labels.contains_key("bad"));
        assert_eq!(status.ports, vec![PortBinding::new(4566, 4566)]);
        let top_level = serde_json::json!({
            "Id": "ctr-2",
            "Name": "/other",
            "State": {"Running": false, "Status": "exited", "ExitCode": 7},
            "Labels": {"a": "b"},
        });
        let status = parse_container_status(&top_level, "other").expect("top labels");
        assert_eq!(status.labels.get("a").map(String::as_str), Some("b"));
        assert_eq!(status.exit_code, Some(7));
        let no_labels = serde_json::json!({"Id": "ctr-3", "Name": "/third"});
        let status = parse_container_status(&no_labels, "third").expect("no labels");
        assert!(status.labels.is_empty());

        let listed = serde_json::json!([
            {"Id": "list-1", "Names": ["/ministack-ecs-abcdef12-web"], "State": "running", "Labels": {"com.amazonaws.ecs.task-arn": "arn:1", "ignored": 1}},
            {"Id": "list-2", "Names": ["/plain"], "State": "exited"},
            {"Id": "list-3", "Names": ["/bad"], "State": "running", "Labels": "nope"},
        ]);
        let transport = MockTransport::new(vec![Ok(json_response(200, listed))]);
        let runtime = SocketContainerRuntime::new(
            podman_detected("/run/user/1000/podman/podman.sock"),
            Arc::new(transport),
            Arc::new(RecordingCommandRunner::new()),
        );
        let statuses = block_on(runtime.list_containers()).expect("list");
        assert_eq!(statuses.len(), 3);
        assert_eq!(
            statuses[0]
                .labels
                .get("com.amazonaws.ecs.task-arn")
                .map(String::as_str),
            Some("arn:1")
        );
        assert_eq!(statuses[0].labels.len(), 1);
        assert!(statuses[1].labels.is_empty());
        assert!(statuses[2].labels.is_empty());

        let default = ContainerStatus::new("id", "name", true, "running", None);
        assert!(default.labels.is_empty());
        let labels = BTreeMap::from([("k".to_string(), "v".to_string())]);
        assert_eq!(default.clone().with_labels(labels.clone()).labels, labels);
    }

    #[test]
    fn runtime_client_lists_and_removes_sandbox_volumes_and_networks() {
        let transport = MockTransport::new(vec![
            Ok(json_response(
                200,
                serde_json::json!([
                    {
                        "Id": "net-1",
                        "Name": "ether-net-sbx-1",
                        "Labels": {"ether.sandbox": "sbx-1"},
                    },
                    {"Id": "bridge", "Name": "bridge", "Labels": null},
                ]),
            )),
            Ok(json_response(
                200,
                serde_json::json!({
                    "Volumes": [
                        {
                            "Name": "ministack-elasticache-sbx-1-redis",
                            "Labels": {"ministack.instance": "sbx-1:4566"},
                        },
                        {"Name": "sandbox volume", "Labels": {}},
                    ],
                    "Warnings": null,
                }),
            )),
            Ok(response(204, b"")),
            Ok(response(404, b"")),
        ]);
        let requests = transport.requests_handle();
        let runtime = SocketContainerRuntime::new(
            podman_detected("/run/user/1000/podman/podman.sock"),
            Arc::new(transport),
            Arc::new(RecordingCommandRunner::new()),
        );

        let networks = block_on(runtime.list_networks()).expect("list networks");
        assert_eq!(networks.len(), 2);
        assert_eq!(networks[0].id, "net-1");
        assert_eq!(networks[0].name, "ether-net-sbx-1");
        assert_eq!(networks[0].label("ether.sandbox"), Some("sbx-1"));
        assert!(networks[1].labels.is_empty());

        let volumes = block_on(runtime.list_volumes()).expect("list volumes");
        assert_eq!(volumes.len(), 2);
        assert_eq!(volumes[0].name, "ministack-elasticache-sbx-1-redis");
        assert_eq!(volumes[0].label("ministack.instance"), Some("sbx-1:4566"));
        assert!(volumes[1].labels.is_empty());

        block_on(runtime.remove_volume("sandbox volume")).expect("percent-encoded remove");
        block_on(runtime.remove_volume("missing-volume")).expect("404 remove is success");

        let recorded = requests.lock().expect("requests mutex").clone();
        assert_eq!(
            recorded
                .iter()
                .map(|request| (request.method.as_str(), request.path.as_str()))
                .collect::<Vec<_>>(),
            vec![
                ("GET", "/networks"),
                ("GET", "/volumes"),
                ("DELETE", "/volumes/sandbox%20volume"),
                ("DELETE", "/volumes/missing-volume"),
            ]
        );
    }
}
