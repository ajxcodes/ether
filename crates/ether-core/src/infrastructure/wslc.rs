use std::fmt;
use std::sync::Arc;

use crate::domain::{
    sandbox_id_from_container_name, ContainerInstance, ContainerSpec, ContainerStatus, EtherError,
    ImageInfo, NestedContainerSupport, NetworkId, PortBinding, PruneReport, RuntimeCapabilities,
    RuntimeHealthReport, RuntimeStatus, SandboxId, VolumeMount,
};
use crate::infrastructure::json::string_field;
use crate::infrastructure::runtime_client::{CommandOutput, CommandRunner};
use crate::ports::ContainerRuntime;

const WSL_ENGINE: &str = "wslc";
const WSL_VERSION_PROBE_FAILED: &str = "wslc version probe failed";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WslcVersion {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
    pub build: u32,
}

impl WslcVersion {
    pub const fn new(major: u32, minor: u32, patch: u32, build: u32) -> Self {
        Self {
            major,
            minor,
            patch,
            build,
        }
    }

    pub fn parse_cli_output(output: &str) -> Option<Self> {
        for token in output.split_whitespace() {
            let candidate = token.trim_matches(|ch: char| !ch.is_ascii_digit() && ch != '.');
            if candidate.is_empty() || !candidate.contains('.') {
                continue;
            }
            let parts: Vec<&str> = candidate.split('.').collect();
            if !(2..=4).contains(&parts.len()) {
                continue;
            }
            if parts.iter().any(|part| part.is_empty()) {
                continue;
            }
            let numbers: Option<Vec<u32>> =
                parts.iter().map(|part| part.parse::<u32>().ok()).collect();
            let Some(numbers) = numbers else {
                continue;
            };
            let major = numbers[0];
            let minor = numbers[1];
            let patch = numbers.get(2).copied().unwrap_or(0);
            let build = numbers.get(3).copied().unwrap_or(0);
            return Some(Self {
                major,
                minor,
                patch,
                build,
            });
        }
        None
    }

    pub const fn is_at_least_3_0(&self) -> bool {
        self.major >= 3
    }
}

impl fmt::Display for WslcVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.build > 0 {
            write!(
                f,
                "{}.{}.{}.{}",
                self.major, self.minor, self.patch, self.build
            )
        } else {
            write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandSpec {
    pub program: String,
    pub args: Vec<String>,
}

pub struct WslcRuntime {
    runner: Arc<dyn CommandRunner + Send + Sync>,
    executable: String,
    arch: String,
    os: String,
}

impl WslcRuntime {
    pub fn new(runner: Arc<dyn CommandRunner + Send + Sync>) -> Self {
        Self::with_executable(runner, "wslc.exe")
    }

    pub fn with_executable(
        runner: Arc<dyn CommandRunner + Send + Sync>,
        executable: impl Into<String>,
    ) -> Self {
        Self {
            runner,
            executable: executable.into(),
            arch: std::env::consts::ARCH.to_string(),
            os: std::env::consts::OS.to_string(),
        }
    }

    pub fn command(&self, args: Vec<String>) -> CommandSpec {
        CommandSpec {
            program: self.executable.clone(),
            args,
        }
    }

    fn execute(&self, args: Vec<String>) -> Result<CommandOutput, EtherError> {
        self.runner.run(&self.executable, &args)
    }

    fn run_checked(&self, args: Vec<String>, failure: &str) -> Result<CommandOutput, EtherError> {
        let output = self.execute(args)?;
        if output.status_code == 0 {
            Ok(output)
        } else {
            Err(EtherError::Runtime(failure.to_string()))
        }
    }
}

fn is_missing_container_error(output: &CommandOutput) -> bool {
    let combined = format!(
        "{} {}",
        output.stdout.to_ascii_lowercase(),
        output.stderr.to_ascii_lowercase()
    );
    [
        "no such container",
        "no such object",
        "no container with name or id",
        "not found",
        "does not exist",
    ]
    .iter()
    .any(|needle| combined.contains(needle))
}

fn extract_version(output: &str) -> Option<String> {
    let trimmed = output.trim();
    if let Ok(value) = serde_json::from_str::<serde_json::Value>(trimmed) {
        if let Some(version) = string_field(&value, &["Version", "version", "ServerVersion"]) {
            return Some(version.to_string());
        }
    }
    WslcVersion::parse_cli_output(trimmed).map(|version| version.to_string())
}

fn format_mount(mount: &VolumeMount) -> String {
    let mut formatted = format!(
        "type=virtiofs,source={},target={}{}",
        mount.source,
        mount.target,
        if mount.readonly { ",readonly" } else { "" }
    );
    for option in &mount.options {
        if option == "z" {
            formatted.push_str(",relabel=private");
        }
    }
    formatted
}

fn parse_removed_names(output: &str) -> Vec<SandboxId> {
    let trimmed = output.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }

    let mut candidates: Vec<String> = Vec::new();
    if let Ok(value) = serde_json::from_str::<serde_json::Value>(trimmed) {
        match value {
            serde_json::Value::Array(items) => {
                for item in items {
                    if let Some(name) = item.as_str() {
                        candidates.push(name.to_string());
                    }
                }
            }
            serde_json::Value::Object(object) => {
                if let Some(items) = object
                    .get("ContainersDeleted")
                    .and_then(serde_json::Value::as_array)
                {
                    for item in items {
                        if let Some(name) = item.as_str() {
                            candidates.push(name.to_string());
                        }
                    }
                }
            }
            _ => {}
        }
    }
    if candidates.is_empty() {
        candidates.extend(trimmed.lines().map(str::to_string));
    }

    let mut removed = Vec::new();
    for candidate in candidates {
        let normalized = candidate.trim().trim_start_matches('/');
        if normalized.is_empty() {
            continue;
        }
        if let Some(id) = sandbox_id_from_container_name(normalized) {
            removed.push(id);
        }
    }
    removed
}

fn parse_removed_network_names(output: &str) -> Vec<NetworkId> {
    let trimmed = output.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let mut candidates: Vec<String> = Vec::new();
    if let Ok(value) = serde_json::from_str::<serde_json::Value>(trimmed) {
        match value {
            serde_json::Value::Array(items) => {
                for item in items {
                    if let Some(name) = item.as_str() {
                        candidates.push(name.to_string());
                    } else if let Some(name) = item
                        .get("Name")
                        .or_else(|| item.get("name"))
                        .and_then(serde_json::Value::as_str)
                    {
                        candidates.push(name.to_string());
                    }
                }
            }
            serde_json::Value::Object(object) => {
                if let Some(items) = object
                    .get("NetworksDeleted")
                    .and_then(serde_json::Value::as_array)
                {
                    for item in items {
                        if let Some(name) = item.as_str() {
                            candidates.push(name.to_string());
                        }
                    }
                }
            }
            _ => {}
        }
    }
    if candidates.is_empty() {
        candidates.extend(trimmed.lines().map(str::to_string));
    }
    let mut removed = Vec::new();
    for candidate in candidates {
        let normalized = candidate.trim();
        if normalized.is_empty() {
            continue;
        }
        if let Ok(id) = NetworkId::new(normalized) {
            removed.push(id);
        }
    }
    removed
}

fn parse_ports(value: &serde_json::Value) -> Vec<PortBinding> {
    let mut ports = Vec::new();
    let Some(ports_object) = value
        .get("NetworkSettings")
        .and_then(|settings| settings.get("Ports"))
        .and_then(serde_json::Value::as_object)
    else {
        return ports;
    };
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
                .and_then(serde_json::Value::as_str)
                .and_then(|port| port.parse::<u16>().ok())
            else {
                continue;
            };
            ports.push(PortBinding::new(container_port, host_port));
        }
    }
    ports
}

#[async_trait::async_trait]
impl ContainerRuntime for WslcRuntime {
    fn capabilities(&self) -> Result<RuntimeCapabilities, EtherError> {
        RuntimeCapabilities::new(WSL_ENGINE, None, false)
    }

    async fn probe_health(&self) -> Result<RuntimeHealthReport, EtherError> {
        let args = vec!["version".to_string(), "--json".to_string()];
        match self.execute(args) {
            Ok(output) if output.status_code == 0 => {
                let version = extract_version(&output.stdout);
                RuntimeHealthReport::new(
                    RuntimeStatus::Ok,
                    WSL_ENGINE,
                    version,
                    None,
                    false,
                    &self.arch,
                    &self.os,
                    Vec::new(),
                )
            }
            Ok(_) | Err(_) => RuntimeHealthReport::new(
                RuntimeStatus::Unavailable,
                WSL_ENGINE,
                None,
                None,
                false,
                &self.arch,
                &self.os,
                vec![WSL_VERSION_PROBE_FAILED.to_string()],
            ),
        }
    }

    fn nested_container_support(&self) -> Result<NestedContainerSupport, EtherError> {
        Ok(NestedContainerSupport::unsupported(
            "nested containers are not supported on WSLc; MiniStack will start without nested container support",
        ))
    }

    async fn ensure_image(&self, image: &str) -> Result<ImageInfo, EtherError> {
        self.run_checked(
            vec!["image".to_string(), "pull".to_string(), image.to_string()],
            "wslc image pull failed",
        )?;
        Ok(ImageInfo::new(image, None))
    }

    async fn ensure_network(
        &self,
        name: &str,
        labels: &std::collections::BTreeMap<String, String>,
    ) -> Result<NetworkId, EtherError> {
        let mut args = vec![
            "network".to_string(),
            "ensure".to_string(),
            "--name".to_string(),
            name.to_string(),
        ];
        for (key, value) in labels {
            args.push("--label".to_string());
            args.push(format!("{key}={value}"));
        }
        self.run_checked(args, "wslc network ensure failed")?;
        NetworkId::new(name.to_string())
    }

    async fn remove_network(&self, name: &str) -> Result<(), EtherError> {
        self.run_checked(
            vec![
                "network".to_string(),
                "rm".to_string(),
                "--force".to_string(),
                name.to_string(),
            ],
            "wslc network rm failed",
        )?;
        Ok(())
    }

    async fn start_container(&self, spec: &ContainerSpec) -> Result<ContainerInstance, EtherError> {
        let mut args = vec![
            "run".to_string(),
            "--name".to_string(),
            spec.name.clone(),
            "--image".to_string(),
            spec.image.clone(),
        ];
        for (key, value) in &spec.labels {
            args.push("--label".to_string());
            args.push(format!("{key}={value}"));
        }
        for (key, value) in &spec.env {
            args.push("--env".to_string());
            args.push(format!("{key}={value}"));
        }
        for mount in &spec.mounts {
            args.push("--mount".to_string());
            args.push(format_mount(mount));
        }
        for port in &spec.ports {
            args.push("--publish".to_string());
            args.push(format!("{}:{}", port.host_port, port.container_port));
        }
        args.push("--network".to_string());
        args.push("consomme".to_string());
        if let Some(network) = &spec.network {
            args.push("--network".to_string());
            args.push(network.clone());
        }

        let output = self.run_checked(args, "wslc run failed")?;
        let id = output.stdout.trim();
        let id = if id.is_empty() {
            spec.name.clone()
        } else {
            id.to_string()
        };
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
        let output = self.execute(vec![
            "inspect".to_string(),
            name_or_id.to_string(),
            "--format".to_string(),
            "json".to_string(),
        ])?;
        if output.status_code != 0 {
            return Ok(None);
        }
        let trimmed = output.stdout.trim();
        if trimmed.is_empty() {
            return Ok(None);
        }
        let value: serde_json::Value = serde_json::from_str(trimmed)
            .map_err(|_| EtherError::Runtime("invalid wslc inspect output".to_string()))?;
        let id = string_field(&value, &["Id", "id"])
            .unwrap_or(name_or_id)
            .to_string();
        let raw_name = string_field(&value, &["Name", "name"]).unwrap_or(name_or_id);
        let name = raw_name.trim_start_matches('/').to_string();
        let state_object = value.get("State");
        let running = value
            .get("Running")
            .and_then(serde_json::Value::as_bool)
            .or_else(|| {
                state_object
                    .and_then(|state| state.get("Running"))
                    .and_then(serde_json::Value::as_bool)
            })
            .unwrap_or(false);
        let state = state_object
            .and_then(|state| {
                state.as_str().map(str::to_string).or_else(|| {
                    state
                        .get("Status")
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_string)
                })
            })
            .or_else(|| {
                value
                    .get("Status")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_string)
            })
            .unwrap_or_else(|| {
                if running {
                    "running".to_string()
                } else {
                    "unknown".to_string()
                }
            });
        let exit_code = value
            .get("ExitCode")
            .or_else(|| state_object.and_then(|state| state.get("ExitCode")))
            .and_then(serde_json::Value::as_i64)
            .and_then(|code| i32::try_from(code).ok());
        let started_at = state_object
            .and_then(|state| state.get("StartedAt"))
            .or_else(|| value.get("StartedAt"))
            .and_then(serde_json::Value::as_str)
            .map(str::to_string);
        let ports = parse_ports(&value);

        Ok(Some(
            ContainerStatus::new(id, name, running, state, exit_code)
                .with_details(started_at, ports),
        ))
    }

    async fn list_containers(&self) -> Result<Vec<ContainerStatus>, EtherError> {
        let output = self.run_checked(
            vec![
                "ps".to_string(),
                "--all".to_string(),
                "--format".to_string(),
                "json".to_string(),
            ],
            "wslc ps failed",
        )?;
        let trimmed = output.stdout.trim();
        if trimmed.is_empty() {
            return Ok(Vec::new());
        }
        let value: serde_json::Value = serde_json::from_str(trimmed)
            .map_err(|_| EtherError::Runtime("invalid wslc ps output".to_string()))?;
        let items = value
            .as_array()
            .ok_or_else(|| EtherError::Runtime("wslc ps output is not an array".to_string()))?;
        let mut containers = Vec::with_capacity(items.len());
        for item in items {
            let id = string_field(item, &["Id", "id"])
                .ok_or_else(|| EtherError::Runtime("wslc ps entry missing Id".to_string()))?;
            let raw_name = item
                .get("Names")
                .and_then(serde_json::Value::as_array)
                .and_then(|names| names.first())
                .and_then(serde_json::Value::as_str)
                .or_else(|| string_field(item, &["Name", "name"]))
                .unwrap_or(id);
            let name = raw_name.trim_start_matches('/').to_string();
            let state = string_field(item, &["State"])
                .or_else(|| string_field(item, &["Status"]))
                .unwrap_or("unknown")
                .to_string();
            let running = state.eq_ignore_ascii_case("running")
                || state.to_ascii_lowercase().starts_with("up");
            containers.push(ContainerStatus::new(id, name, running, state, None));
        }
        Ok(containers)
    }

    async fn stop_and_remove_container(&self, name_or_id: &str) -> Result<(), EtherError> {
        let output = self.execute(vec![
            "rm".to_string(),
            "--force".to_string(),
            name_or_id.to_string(),
        ])?;
        if output.status_code == 0 || is_missing_container_error(&output) {
            Ok(())
        } else {
            Err(EtherError::Runtime("wslc remove failed".to_string()))
        }
    }

    async fn prune_by_label(&self, label_filter: &str) -> Result<PruneReport, EtherError> {
        let output = self.run_checked(
            vec![
                "prune".to_string(),
                "--label".to_string(),
                label_filter.to_string(),
            ],
            "wslc prune failed",
        )?;
        Ok(PruneReport::new(parse_removed_names(&output.stdout)))
    }

    async fn prune_networks_by_label(
        &self,
        label_filter: &str,
    ) -> Result<Vec<NetworkId>, EtherError> {
        let output = self.run_checked(
            vec![
                "network".to_string(),
                "prune".to_string(),
                "--label".to_string(),
                label_filter.to_string(),
            ],
            "wslc network prune failed",
        )?;
        Ok(parse_removed_network_names(&output.stdout))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::infrastructure::runtime_client::RecordingCommandRunner;
    use crate::infrastructure::socket_detection::{FixtureEnvironment, SocketDetector};

    fn run_async<F: std::future::Future>(future: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("current-thread runtime")
            .block_on(future)
    }

    fn ok(stdout: &str) -> CommandOutput {
        CommandOutput {
            status_code: 0,
            stdout: stdout.to_string(),
            stderr: String::new(),
        }
    }

    #[test]
    fn wslc_version_parsing_and_threshold() {
        let parsed = WslcVersion::parse_cli_output("WSL version: 3.0.0.0").expect("parse wsl");
        assert_eq!(
            (parsed.major, parsed.minor, parsed.patch, parsed.build),
            (3, 0, 0, 0)
        );
        assert!(parsed.is_at_least_3_0());

        let parsed = WslcVersion::parse_cli_output("wslc version 3.1.2").expect("parse wslc");
        assert_eq!((parsed.major, parsed.minor, parsed.patch), (3, 1, 2));
        assert!(parsed.is_at_least_3_0());

        let parsed = WslcVersion::parse_cli_output("3.0.0").expect("parse plain");
        assert!(parsed.is_at_least_3_0());

        let parsed = WslcVersion::parse_cli_output("2.9.9").expect("parse old");
        assert!(!parsed.is_at_least_3_0());

        assert!(WslcVersion::parse_cli_output("no version here").is_none());

        let env = FixtureEnvironment::windows().with_wslc_version(WslcVersion::new(2, 9, 9, 0));
        let outcome = SocketDetector::new().discover(&env, None);
        assert!(outcome.selected.is_none());
        assert!(outcome
            .warnings
            .iter()
            .any(|warning| warning == "WSL version below 3.0; WSLc native containers unavailable"));
        assert_eq!(
            outcome.warnings.last().map(String::as_str),
            Some("no supported container runtime endpoint detected")
        );
    }

    #[test]
    fn wslc_stop_and_remove_container_tolerates_missing_container() {
        let runner = RecordingCommandRunner::new();
        runner.push_output(CommandOutput {
            status_code: 1,
            stdout: String::new(),
            stderr: "container sbx-missing not found".to_string(),
        });
        let runtime = WslcRuntime::new(Arc::new(runner.clone()));

        run_async(runtime.stop_and_remove_container("sbx-missing"))
            .expect("missing container removal succeeds");

        let calls = runner.calls();
        assert_eq!(calls.len(), 1);
        assert_eq!(
            calls[0].args,
            vec![
                "rm".to_string(),
                "--force".to_string(),
                "sbx-missing".to_string()
            ]
        );

        let failing_runner = RecordingCommandRunner::new();
        failing_runner.push_output(CommandOutput {
            status_code: 1,
            stdout: String::new(),
            stderr: "permission denied".to_string(),
        });
        let failing_runtime = WslcRuntime::new(Arc::new(failing_runner));
        assert!(run_async(failing_runtime.stop_and_remove_container("sbx-1")).is_err());
    }

    #[test]
    fn wslc_nested_container_support_reports_explicit_warning() {
        let runner = RecordingCommandRunner::new();
        let runtime = WslcRuntime::new(Arc::new(runner.clone()));
        let support = runtime
            .nested_container_support()
            .expect("wslc nested support result");
        let NestedContainerSupport::Unsupported { warning } = support else {
            panic!("expected unsupported nested container support on WSLc");
        };
        assert!(warning.contains("WSLc"), "{warning}");
        assert!(
            warning.contains("nested containers are not supported"),
            "{warning}"
        );
        assert!(runner.calls().is_empty());
    }

    #[test]
    fn wslc_runtime_builds_virtiofs_and_consomme_commands() {
        let runner = RecordingCommandRunner::new();
        runner.push_output(ok("wslc-image-id"));
        runner.push_output(ok(""));
        runner.push_output(ok("wslc-container-id"));
        runner.push_output(ok(
            r#"{"Id":"wslc-container-id","Name":"/sbx-1","Running":true,"State":"running","ExitCode":0}"#,
        ));
        runner.push_output(ok(""));
        runner.push_output(ok(r#"["/sbx-1","sbx-2"]"#));

        let runtime = WslcRuntime::new(Arc::new(runner.clone()));

        let image = run_async(runtime.ensure_image("ghcr.io/example/demo:1")).expect("image");
        assert_eq!(image.image, "ghcr.io/example/demo:1");

        let mut labels = BTreeMap::new();
        labels.insert("ether.sandbox".to_string(), "sbx-1".to_string());
        let network = run_async(runtime.ensure_network("ether-net", &labels)).expect("network");
        assert_eq!(network.as_str(), "ether-net");

        let mut spec_labels = BTreeMap::new();
        spec_labels.insert("ether.sandbox".to_string(), "sbx-1".to_string());
        let mut env = BTreeMap::new();
        env.insert("KEY".to_string(), "VALUE".to_string());
        let spec = ContainerSpec::new(
            "sbx-1",
            "ghcr.io/example/demo:1",
            spec_labels,
            env,
            vec![
                VolumeMount::new("/tmp/src", "/workspace", false),
                VolumeMount::new("/tmp/cache", "/cache", true),
            ],
            Some("ether-net".to_string()),
        )
        .expect("spec");
        let instance = run_async(runtime.start_container(&spec)).expect("start");
        assert_eq!(instance.id, "wslc-container-id");
        assert_eq!(instance.name, "sbx-1");
        assert_eq!(instance.image, "ghcr.io/example/demo:1");

        let status = run_async(runtime.inspect_container("sbx-1"))
            .expect("inspect")
            .expect("some status");
        assert_eq!(status.id, "wslc-container-id");
        assert_eq!(status.name, "sbx-1");
        assert!(status.running);
        assert_eq!(status.state, "running");
        assert_eq!(status.exit_code, Some(0));

        run_async(runtime.stop_and_remove_container("sbx-1")).expect("remove");

        let report = run_async(runtime.prune_by_label("ether.sandbox=1")).expect("prune");
        assert_eq!(
            report
                .removed
                .iter()
                .map(SandboxId::as_str)
                .collect::<Vec<_>>(),
            vec!["sbx-1", "sbx-2"]
        );

        let calls = runner.calls();
        assert_eq!(calls.len(), 6);
        assert_eq!(
            calls[0],
            crate::infrastructure::runtime_client::RecordedCommand {
                program: "wslc.exe".to_string(),
                args: vec![
                    "image".to_string(),
                    "pull".to_string(),
                    "ghcr.io/example/demo:1".to_string(),
                ],
            }
        );
        assert_eq!(
            calls[1].args,
            vec![
                "network".to_string(),
                "ensure".to_string(),
                "--name".to_string(),
                "ether-net".to_string(),
                "--label".to_string(),
                "ether.sandbox=sbx-1".to_string(),
            ]
        );
        let run_args = &calls[2].args;
        assert!(run_args.starts_with(&[
            "run".to_string(),
            "--name".to_string(),
            "sbx-1".to_string(),
            "--image".to_string(),
            "ghcr.io/example/demo:1".to_string(),
        ]));
        assert!(run_args.contains(&"type=virtiofs,source=/tmp/src,target=/workspace".to_string()));
        assert!(run_args
            .contains(&"type=virtiofs,source=/tmp/cache,target=/cache,readonly".to_string()));
        assert_eq!(
            run_args
                .windows(2)
                .filter(|pair| pair[0] == "--network")
                .map(|pair| pair[1].as_str())
                .collect::<Vec<_>>(),
            vec!["consomme", "ether-net"]
        );
        assert_eq!(
            calls[3].args,
            vec![
                "inspect".to_string(),
                "sbx-1".to_string(),
                "--format".to_string(),
                "json".to_string(),
            ]
        );
        assert_eq!(
            calls[4].args,
            vec!["rm".to_string(), "--force".to_string(), "sbx-1".to_string(),]
        );
        assert_eq!(
            calls[5].args,
            vec![
                "prune".to_string(),
                "--label".to_string(),
                "ether.sandbox=1".to_string(),
            ]
        );
    }
}
