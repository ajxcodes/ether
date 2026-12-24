use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crate::infrastructure::wslc::WslcVersion;

const NO_RUNTIME_WARNING: &str = "no supported container runtime endpoint detected";
const WSL_OLD_WARNING: &str = "WSL version below 3.0; WSLc native containers unavailable";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SupportedOs {
    Linux,
    MacOs,
    Windows,
    Other(String),
}

impl SupportedOs {
    pub fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "linux" => Self::Linux,
            "macos" | "darwin" => Self::MacOs,
            "windows" => Self::Windows,
            other => Self::Other(other.to_string()),
        }
    }

    pub fn as_str(&self) -> &str {
        match self {
            Self::Linux => "linux",
            Self::MacOs => "macos",
            Self::Windows => "windows",
            Self::Other(value) => value.as_str(),
        }
    }

    pub fn is_windows(&self) -> bool {
        matches!(self, Self::Windows)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuntimeProvider {
    Override,
    PodmanRootless,
    PodmanMachine,
    DockerRootless,
    DockerDesktop,
    DockerSystem,
    OrbStack,
    Colima,
    WslcNative,
    WindowsNamedPipePodman,
    WindowsNamedPipeDocker,
    WslBridgePodman,
    WslBridgeDocker,
}

impl RuntimeProvider {
    pub const fn engine_name(self) -> &'static str {
        match self {
            Self::Override => "unknown",
            Self::PodmanRootless | Self::WslBridgePodman => "podman",
            Self::PodmanMachine | Self::WindowsNamedPipePodman => "podman-machine",
            Self::DockerRootless
            | Self::DockerDesktop
            | Self::DockerSystem
            | Self::WindowsNamedPipeDocker
            | Self::WslBridgeDocker => "docker",
            Self::OrbStack => "orbstack",
            Self::Colima => "colima",
            Self::WslcNative => "wslc",
        }
    }

    pub const fn rootless(self) -> bool {
        matches!(
            self,
            Self::PodmanRootless | Self::DockerRootless | Self::WslBridgePodman
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Endpoint {
    UnixSocket(PathBuf),
    NamedPipe(String),
    WslBridge {
        distro: Option<String>,
        path: String,
    },
    WslcNative {
        executable: PathBuf,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectedRuntime {
    pub provider: RuntimeProvider,
    pub endpoint: Endpoint,
    pub socket_path: Option<String>,
    pub rootless: bool,
    pub arch: String,
    pub os: String,
    pub warnings: Vec<String>,
}

impl DetectedRuntime {
    pub const fn engine(&self) -> &'static str {
        self.provider.engine_name()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectionOutcome {
    pub selected: Option<DetectedRuntime>,
    pub arch: String,
    pub os: String,
    pub warnings: Vec<String>,
}

pub trait SocketEnvironment {
    fn os(&self) -> String;
    fn arch(&self) -> String;
    fn env(&self, key: &str) -> Option<String>;
    fn home_dir(&self) -> Option<PathBuf>;
    fn uid(&self) -> Option<u32>;
    fn is_unix_socket(&self, path: &Path) -> bool;
    fn named_pipe_exists(&self, pipe: &str) -> bool;
    fn wslc_version(&self) -> Option<WslcVersion>;
    fn wsl_bridge_available(&self, distro: Option<&str>, path: &str) -> bool;
}

#[derive(Debug, Default, Clone, Copy)]
pub struct SystemEnvironment;

impl SystemEnvironment {
    pub const fn new() -> Self {
        Self
    }
}

impl SocketEnvironment for SystemEnvironment {
    fn os(&self) -> String {
        std::env::consts::OS.to_string()
    }

    fn arch(&self) -> String {
        std::env::consts::ARCH.to_string()
    }

    fn env(&self, key: &str) -> Option<String> {
        std::env::var(key).ok()
    }

    fn home_dir(&self) -> Option<PathBuf> {
        std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(PathBuf::from)
    }

    fn uid(&self) -> Option<u32> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;

            if let Some(home) = self.home_dir() {
                if let Ok(metadata) = std::fs::symlink_metadata(&home) {
                    return Some(metadata.uid());
                }
            }
            self.env("UID")
                .and_then(|value| value.trim().parse::<u32>().ok())
        }
        #[cfg(not(unix))]
        {
            None
        }
    }

    fn is_unix_socket(&self, path: &Path) -> bool {
        #[cfg(unix)]
        {
            use std::os::unix::fs::FileTypeExt;

            std::fs::symlink_metadata(path)
                .map(|metadata| metadata.file_type().is_socket())
                .unwrap_or(false)
        }
        #[cfg(not(unix))]
        {
            let _ = path;
            false
        }
    }

    fn named_pipe_exists(&self, pipe: &str) -> bool {
        #[cfg(windows)]
        {
            Path::new(pipe).exists()
        }
        #[cfg(not(windows))]
        {
            let _ = pipe;
            false
        }
    }

    fn wslc_version(&self) -> Option<WslcVersion> {
        #[cfg(windows)]
        {
            for (program, args) in [
                ("wslc.exe", vec!["version", "--json"]),
                ("container.exe", vec!["version", "--json"]),
                ("wsl.exe", vec!["--version"]),
            ] {
                if let Ok(output) = std::process::Command::new(program).args(&args).output() {
                    let stdout = String::from_utf8_lossy(&output.stdout);
                    if let Some(version) = WslcVersion::parse_cli_output(&stdout) {
                        return Some(version);
                    }
                }
            }
            None
        }
        #[cfg(not(windows))]
        {
            None
        }
    }

    fn wsl_bridge_available(&self, distro: Option<&str>, path: &str) -> bool {
        #[cfg(windows)]
        {
            let mut command = std::process::Command::new("wsl.exe");
            if let Some(distro) = distro {
                command.arg("-d").arg(distro);
            }
            command
                .arg("--")
                .arg("test")
                .arg("-S")
                .arg(path)
                .status()
                .map(|status| status.success())
                .unwrap_or(false)
        }
        #[cfg(not(windows))]
        {
            let _ = (distro, path);
            false
        }
    }
}

#[cfg(test)]
#[derive(Debug, Clone)]
pub(crate) struct FixtureEnvironment {
    os: String,
    arch: String,
    env: std::collections::BTreeMap<String, String>,
    home_dir: Option<PathBuf>,
    uid: Option<u32>,
    unix_sockets: BTreeSet<PathBuf>,
    named_pipes: BTreeSet<String>,
    wslc: Option<WslcVersion>,
    wsl_bridges: BTreeSet<(Option<String>, String)>,
}

#[cfg(test)]
impl FixtureEnvironment {
    pub fn new(os: &str, arch: &str) -> Self {
        Self {
            os: os.to_string(),
            arch: arch.to_string(),
            env: std::collections::BTreeMap::new(),
            home_dir: None,
            uid: None,
            unix_sockets: BTreeSet::new(),
            named_pipes: BTreeSet::new(),
            wslc: None,
            wsl_bridges: BTreeSet::new(),
        }
    }

    pub fn linux() -> Self {
        Self::new("linux", "x86_64")
    }

    pub fn macos() -> Self {
        Self::new("macos", "aarch64")
    }

    pub fn windows() -> Self {
        Self::new("windows", "x86_64")
    }

    pub fn with_env(mut self, key: &str, value: &str) -> Self {
        self.env.insert(key.to_string(), value.to_string());
        self
    }

    pub fn with_home_dir(mut self, path: impl Into<PathBuf>) -> Self {
        self.home_dir = Some(path.into());
        self
    }

    pub fn with_uid(mut self, uid: u32) -> Self {
        self.uid = Some(uid);
        self
    }

    pub fn with_unix_socket(mut self, path: impl Into<PathBuf>) -> Self {
        self.unix_sockets.insert(path.into());
        self
    }

    pub fn with_named_pipe(mut self, pipe: &str) -> Self {
        self.named_pipes.insert(pipe.to_string());
        self
    }

    pub fn with_wslc_version(mut self, version: WslcVersion) -> Self {
        self.wslc = Some(version);
        self
    }

    pub fn with_wsl_bridge(mut self, distro: Option<&str>, path: &str) -> Self {
        self.wsl_bridges
            .insert((distro.map(str::to_string), path.to_string()));
        self
    }

    fn without_unix_socket(&self, path: &Path) -> Self {
        let mut clone = self.clone();
        clone.unix_sockets.remove(path);
        clone
    }

    fn without_named_pipe(&self, pipe: &str) -> Self {
        let mut clone = self.clone();
        clone.named_pipes.remove(pipe);
        clone
    }
}

#[cfg(test)]
impl SocketEnvironment for FixtureEnvironment {
    fn os(&self) -> String {
        self.os.clone()
    }

    fn arch(&self) -> String {
        self.arch.clone()
    }

    fn env(&self, key: &str) -> Option<String> {
        self.env.get(key).cloned()
    }

    fn home_dir(&self) -> Option<PathBuf> {
        self.home_dir.clone()
    }

    fn uid(&self) -> Option<u32> {
        self.uid
    }

    fn is_unix_socket(&self, path: &Path) -> bool {
        self.unix_sockets.contains(path)
    }

    fn named_pipe_exists(&self, pipe: &str) -> bool {
        self.named_pipes.contains(pipe)
    }

    fn wslc_version(&self) -> Option<WslcVersion> {
        self.wslc.clone()
    }

    fn wsl_bridge_available(&self, distro: Option<&str>, path: &str) -> bool {
        self.wsl_bridges
            .contains(&(distro.map(str::to_string), path.to_string()))
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct SocketDetector;

struct Candidate {
    provider: RuntimeProvider,
    endpoint: Endpoint,
}

fn normalize_override(raw: &str) -> Option<Endpoint> {
    if let Some(rest) = raw.strip_prefix("unix://") {
        if rest.trim().is_empty() {
            return None;
        }
        return Some(Endpoint::UnixSocket(PathBuf::from(rest)));
    }
    if let Some(rest) = raw.strip_prefix("npipe://") {
        if rest.trim().is_empty() {
            return None;
        }
        return Some(Endpoint::NamedPipe(rest.to_string()));
    }
    if raw.starts_with("//./pipe/") {
        return Some(Endpoint::NamedPipe(raw.to_string()));
    }
    if raw.contains("://") {
        return None;
    }
    if raw.is_empty() {
        return None;
    }
    Some(Endpoint::UnixSocket(PathBuf::from(raw)))
}

fn infer_override_provider(endpoint: &Endpoint) -> RuntimeProvider {
    let identity = match endpoint {
        Endpoint::UnixSocket(path) => path.to_string_lossy().to_ascii_lowercase(),
        Endpoint::NamedPipe(pipe) => pipe.to_ascii_lowercase(),
        Endpoint::WslBridge { path, .. } => path.to_ascii_lowercase(),
        Endpoint::WslcNative { executable } => executable.to_string_lossy().to_ascii_lowercase(),
    };
    if identity.contains("podman") {
        RuntimeProvider::PodmanRootless
    } else if identity.contains("docker") {
        if identity.contains("/run/user/") {
            RuntimeProvider::DockerRootless
        } else {
            RuntimeProvider::DockerSystem
        }
    } else {
        RuntimeProvider::Override
    }
}

fn endpoint_socket_path(endpoint: &Endpoint) -> Option<String> {
    match endpoint {
        Endpoint::UnixSocket(path) => Some(path.to_string_lossy().into_owned()),
        Endpoint::NamedPipe(pipe) => Some(pipe.clone()),
        Endpoint::WslBridge { path, .. } => Some(path.clone()),
        Endpoint::WslcNative { .. } => None,
    }
}

fn push_unix_candidate(
    candidates: &mut Vec<Candidate>,
    seen: &mut BTreeSet<String>,
    path: PathBuf,
    provider: RuntimeProvider,
) {
    let key = format!("unix:{}", path.to_string_lossy());
    if seen.insert(key) {
        candidates.push(Candidate {
            provider,
            endpoint: Endpoint::UnixSocket(path),
        });
    }
}

impl SocketDetector {
    pub const fn new() -> Self {
        Self
    }

    pub fn discover(
        &self,
        env: &dyn SocketEnvironment,
        wslc: Option<WslcVersion>,
    ) -> DetectionOutcome {
        let raw_os = env.os().trim().to_ascii_lowercase();
        let os = if raw_os == "darwin" {
            "macos".to_string()
        } else if raw_os.is_empty() {
            "unknown".to_string()
        } else {
            raw_os
        };
        let raw_arch = env.arch().trim().to_string();
        let arch = if raw_arch.is_empty() {
            "unknown".to_string()
        } else {
            raw_arch
        };

        if let Some(raw) = env
            .env("ETHER_CONTAINER_SOCKET")
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
        {
            return self.resolve_override(&raw, env, &os, &arch, Vec::new());
        }
        if let Some(raw) = env
            .env("DOCKER_HOST")
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
        {
            return self.resolve_override(&raw, env, &os, &arch, Vec::new());
        }

        let supported_os = SupportedOs::parse(&os);
        let mut warnings: Vec<String> = Vec::new();
        let mut seen = BTreeSet::new();
        let xdg_runtime_dir = env
            .env("XDG_RUNTIME_DIR")
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty());
        let home_dir = env.home_dir();
        let uid = env.uid();
        let mut candidates: Vec<Candidate> = Vec::new();

        if let Some(xdg) = &xdg_runtime_dir {
            push_unix_candidate(
                &mut candidates,
                &mut seen,
                PathBuf::from(xdg).join("podman/podman.sock"),
                RuntimeProvider::PodmanRootless,
            );
        }
        if let Some(uid) = uid {
            push_unix_candidate(
                &mut candidates,
                &mut seen,
                PathBuf::from(format!("/run/user/{uid}/podman/podman.sock")),
                RuntimeProvider::PodmanRootless,
            );
        }
        if let Some(xdg) = &xdg_runtime_dir {
            push_unix_candidate(
                &mut candidates,
                &mut seen,
                PathBuf::from(xdg).join("docker.sock"),
                RuntimeProvider::DockerRootless,
            );
        }
        if let Some(home) = &home_dir {
            push_unix_candidate(
                &mut candidates,
                &mut seen,
                home.join(".docker/run/docker.sock"),
                RuntimeProvider::DockerDesktop,
            );
        }
        push_unix_candidate(
            &mut candidates,
            &mut seen,
            PathBuf::from("/var/run/docker.sock"),
            RuntimeProvider::DockerSystem,
        );
        if let Some(home) = &home_dir {
            push_unix_candidate(
                &mut candidates,
                &mut seen,
                home.join(".orbstack/run/docker.sock"),
                RuntimeProvider::OrbStack,
            );
            push_unix_candidate(
                &mut candidates,
                &mut seen,
                home.join(".colima/default/docker.sock"),
                RuntimeProvider::Colima,
            );
            push_unix_candidate(
                &mut candidates,
                &mut seen,
                home.join(".local/share/containers/podman/machine/podman.sock"),
                RuntimeProvider::PodmanMachine,
            );
        }

        let mut selected: Option<DetectedRuntime> = None;
        for candidate in candidates {
            let usable = match &candidate.endpoint {
                Endpoint::UnixSocket(path) => env.is_unix_socket(path),
                Endpoint::NamedPipe(pipe) => env.named_pipe_exists(pipe),
                Endpoint::WslBridge { .. } | Endpoint::WslcNative { .. } => false,
            };
            if usable {
                let socket_path = endpoint_socket_path(&candidate.endpoint);
                selected = Some(DetectedRuntime {
                    provider: candidate.provider,
                    endpoint: candidate.endpoint,
                    socket_path,
                    rootless: candidate.provider.rootless(),
                    arch: arch.clone(),
                    os: os.clone(),
                    warnings: warnings.clone(),
                });
                break;
            }
        }

        if selected.is_none() && supported_os.is_windows() {
            let version = wslc.or_else(|| env.wslc_version());
            if let Some(version) = version {
                if version.is_at_least_3_0() {
                    selected = Some(DetectedRuntime {
                        provider: RuntimeProvider::WslcNative,
                        endpoint: Endpoint::WslcNative {
                            executable: PathBuf::from("wslc.exe"),
                        },
                        socket_path: None,
                        rootless: false,
                        arch: arch.clone(),
                        os: os.clone(),
                        warnings: warnings.clone(),
                    });
                } else {
                    warnings.push(WSL_OLD_WARNING.to_string());
                }
            }

            if selected.is_none() {
                for (pipe, provider) in [
                    (
                        "//./pipe/podman-machine-default",
                        RuntimeProvider::WindowsNamedPipePodman,
                    ),
                    (
                        "//./pipe/docker_engine",
                        RuntimeProvider::WindowsNamedPipeDocker,
                    ),
                ] {
                    if env.named_pipe_exists(pipe) {
                        selected = Some(DetectedRuntime {
                            provider,
                            endpoint: Endpoint::NamedPipe(pipe.to_string()),
                            socket_path: Some(pipe.to_string()),
                            rootless: provider.rootless(),
                            arch: arch.clone(),
                            os: os.clone(),
                            warnings: warnings.clone(),
                        });
                        break;
                    }
                }
            }

            if selected.is_none() {
                let distro = env
                    .env("WSL_DISTRO_NAME")
                    .map(|value| value.trim().to_string())
                    .filter(|value| !value.is_empty());
                let mut bridge_candidates: Vec<(RuntimeProvider, String)> = Vec::new();
                if let Some(uid) = uid {
                    bridge_candidates.push((
                        RuntimeProvider::WslBridgePodman,
                        format!("/run/user/{uid}/podman/podman.sock"),
                    ));
                }
                bridge_candidates.push((
                    RuntimeProvider::WslBridgeDocker,
                    "/var/run/docker.sock".to_string(),
                ));
                for (provider, path) in bridge_candidates {
                    if env.wsl_bridge_available(distro.as_deref(), &path) {
                        selected = Some(DetectedRuntime {
                            provider,
                            endpoint: Endpoint::WslBridge {
                                distro: distro.clone(),
                                path: path.clone(),
                            },
                            socket_path: Some(path),
                            rootless: provider.rootless(),
                            arch: arch.clone(),
                            os: os.clone(),
                            warnings: warnings.clone(),
                        });
                        break;
                    }
                }
            }
        }

        if selected.is_none() {
            warnings.push(NO_RUNTIME_WARNING.to_string());
        }

        DetectionOutcome {
            selected,
            arch,
            os,
            warnings,
        }
    }

    fn resolve_override(
        &self,
        raw: &str,
        env: &dyn SocketEnvironment,
        os: &str,
        arch: &str,
        mut warnings: Vec<String>,
    ) -> DetectionOutcome {
        let endpoint = normalize_override(raw);
        let usable = match &endpoint {
            Some(Endpoint::UnixSocket(path)) => env.is_unix_socket(path),
            Some(Endpoint::NamedPipe(pipe)) => env.named_pipe_exists(pipe),
            _ => false,
        };
        let Some(endpoint) = endpoint.filter(|_| usable) else {
            warnings.push(format!(
                "explicit container socket override is not a usable socket: {raw}"
            ));
            warnings.push(NO_RUNTIME_WARNING.to_string());
            return DetectionOutcome {
                selected: None,
                arch: arch.to_string(),
                os: os.to_string(),
                warnings,
            };
        };
        let provider = infer_override_provider(&endpoint);
        let socket_path = endpoint_socket_path(&endpoint);
        let runtime = DetectedRuntime {
            provider,
            rootless: provider.rootless(),
            endpoint,
            socket_path,
            arch: arch.to_string(),
            os: os.to_string(),
            warnings: warnings.clone(),
        };
        DetectionOutcome {
            selected: Some(runtime),
            arch: arch.to_string(),
            os: os.to_string(),
            warnings,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn socket_path_string(path: &Path) -> String {
        path.to_string_lossy().into_owned()
    }

    #[test]
    fn override_takes_precedence_over_discovery_cascade() {
        let xdg = PathBuf::from("/run/user/1000");
        let home = PathBuf::from("/home/tester");
        let override_path = PathBuf::from("/override/run/podman.sock");
        let env = FixtureEnvironment::linux()
            .with_env("XDG_RUNTIME_DIR", "/run/user/1000")
            .with_env("ETHER_CONTAINER_SOCKET", "/override/run/podman.sock")
            .with_home_dir(home.clone())
            .with_uid(1000)
            .with_unix_socket(override_path.clone())
            .with_unix_socket(xdg.join("podman/podman.sock"))
            .with_unix_socket(xdg.join("docker.sock"))
            .with_unix_socket(home.join(".docker/run/docker.sock"))
            .with_unix_socket("/var/run/docker.sock")
            .with_unix_socket(home.join(".orbstack/run/docker.sock"))
            .with_unix_socket(home.join(".colima/default/docker.sock"))
            .with_unix_socket(home.join(".local/share/containers/podman/machine/podman.sock"));

        let outcome = SocketDetector::new().discover(&env, None);
        let selected = outcome.selected.expect("override selection");
        assert_eq!(selected.provider, RuntimeProvider::PodmanRootless);
        assert_eq!(selected.engine(), "podman");
        assert_eq!(selected.endpoint, Endpoint::UnixSocket(override_path));
        assert_eq!(
            selected.socket_path.as_deref(),
            Some("/override/run/podman.sock")
        );
        assert!(selected.rootless);
        assert!(selected.warnings.is_empty());
        assert!(outcome.warnings.is_empty());

        let generic = FixtureEnvironment::linux()
            .with_env("ETHER_CONTAINER_SOCKET", "/override/run/engine.sock")
            .with_unix_socket("/override/run/engine.sock");
        let generic_outcome = SocketDetector::new().discover(&generic, None);
        let generic_selected = generic_outcome.selected.expect("generic override");
        assert_eq!(generic_selected.provider, RuntimeProvider::Override);
        assert_eq!(generic_selected.engine(), "unknown");
    }

    #[test]
    fn docker_host_override_normalizes_unix_and_npipe_endpoints() {
        let env = FixtureEnvironment::linux()
            .with_env("DOCKER_HOST", "unix:///path/docker.sock")
            .with_unix_socket("/path/docker.sock")
            .with_unix_socket("/run/user/1000/podman/podman.sock");
        let outcome = SocketDetector::new().discover(&env, None);
        let selected = outcome.selected.expect("docker host unix");
        assert_eq!(selected.provider, RuntimeProvider::DockerSystem);
        assert_eq!(selected.engine(), "docker");
        assert_eq!(
            selected.endpoint,
            Endpoint::UnixSocket(PathBuf::from("/path/docker.sock"))
        );
        assert_eq!(selected.socket_path.as_deref(), Some("/path/docker.sock"));

        let both = FixtureEnvironment::linux()
            .with_env("DOCKER_HOST", "unix:///path/docker.sock")
            .with_env("ETHER_CONTAINER_SOCKET", "unix:///override/podman.sock")
            .with_unix_socket("/path/docker.sock")
            .with_unix_socket("/override/podman.sock");
        let selected = SocketDetector::new()
            .discover(&both, None)
            .selected
            .expect("ether override wins");
        assert_eq!(
            selected.socket_path.as_deref(),
            Some("/override/podman.sock")
        );
        assert_eq!(selected.provider, RuntimeProvider::PodmanRootless);

        let pipe_env = FixtureEnvironment::windows()
            .with_env("DOCKER_HOST", "npipe:////./pipe/docker_engine")
            .with_named_pipe("//./pipe/docker_engine");
        let selected = SocketDetector::new()
            .discover(&pipe_env, None)
            .selected
            .expect("npipe docker host");
        assert_eq!(
            selected.endpoint,
            Endpoint::NamedPipe("//./pipe/docker_engine".to_string())
        );
        assert_eq!(
            selected.socket_path.as_deref(),
            Some("//./pipe/docker_engine")
        );
        assert_eq!(selected.engine(), "docker");
    }

    #[test]
    fn unusable_explicit_override_returns_unavailable_without_fallback() {
        let env = FixtureEnvironment::linux()
            .with_env("XDG_RUNTIME_DIR", "/run/user/1000")
            .with_env("ETHER_CONTAINER_SOCKET", "/missing/podman.sock")
            .with_unix_socket("/run/user/1000/podman/podman.sock")
            .with_unix_socket("/run/user/1000/docker.sock")
            .with_unix_socket("/var/run/docker.sock");

        let outcome = SocketDetector::new().discover(&env, None);
        assert!(outcome.selected.is_none());
        assert!(outcome.warnings.iter().any(|warning| warning
            == "explicit container socket override is not a usable socket: /missing/podman.sock"));
        assert_eq!(
            outcome.warnings.last().map(String::as_str),
            Some(NO_RUNTIME_WARNING)
        );
    }

    #[test]
    fn rootless_podman_precedes_docker_sockets() {
        let xdg = PathBuf::from("/run/user/1000");
        let env = FixtureEnvironment::linux()
            .with_env("XDG_RUNTIME_DIR", "/run/user/1000")
            .with_unix_socket(xdg.join("podman/podman.sock"))
            .with_unix_socket(xdg.join("docker.sock"));

        let outcome = SocketDetector::new().discover(&env, None);
        let selected = outcome.selected.expect("podman selected");
        assert_eq!(selected.provider, RuntimeProvider::PodmanRootless);
        assert_eq!(selected.engine(), "podman");
        assert!(selected.rootless);
        assert_eq!(
            selected.socket_path.as_deref(),
            Some("/run/user/1000/podman/podman.sock")
        );
        assert!(outcome.warnings.is_empty());
    }

    #[test]
    fn rootless_podman_falls_back_to_run_user_uid_socket() {
        let env = FixtureEnvironment::linux()
            .with_uid(1000)
            .with_unix_socket("/run/user/1000/podman/podman.sock");
        let outcome = SocketDetector::new().discover(&env, None);
        let selected = outcome.selected.expect("uid podman socket");
        assert_eq!(selected.provider, RuntimeProvider::PodmanRootless);
        assert_eq!(
            selected.socket_path.as_deref(),
            Some("/run/user/1000/podman/podman.sock")
        );
        assert!(selected.rootless);

        let missing = FixtureEnvironment::linux().with_uid(1000);
        let outcome = SocketDetector::new().discover(&missing, None);
        assert!(outcome.selected.is_none());
    }

    #[test]
    fn docker_cascade_prefers_rootless_then_user_then_system_socket() {
        let xdg_socket = PathBuf::from("/run/user/1000/docker.sock");
        let user_socket = PathBuf::from("/home/tester/.docker/run/docker.sock");
        let system_socket = PathBuf::from("/var/run/docker.sock");
        let base = FixtureEnvironment::linux()
            .with_env("XDG_RUNTIME_DIR", "/run/user/1000")
            .with_home_dir("/home/tester")
            .with_unix_socket(xdg_socket.clone())
            .with_unix_socket(user_socket.clone())
            .with_unix_socket(system_socket.clone());

        let outcome = SocketDetector::new().discover(&base, None);
        let selected = outcome.selected.expect("rootless docker");
        assert_eq!(selected.provider, RuntimeProvider::DockerRootless);
        assert!(selected.rootless);
        assert_eq!(
            selected.socket_path.as_deref(),
            Some("/run/user/1000/docker.sock")
        );

        let without_rootless = base.without_unix_socket(&xdg_socket);
        let outcome = SocketDetector::new().discover(&without_rootless, None);
        let selected = outcome.selected.expect("user docker");
        assert_eq!(selected.provider, RuntimeProvider::DockerDesktop);
        assert!(!selected.rootless);
        assert_eq!(
            selected.socket_path.as_deref(),
            Some("/home/tester/.docker/run/docker.sock")
        );

        let without_user = without_rootless.without_unix_socket(&user_socket);
        let outcome = SocketDetector::new().discover(&without_user, None);
        let selected = outcome.selected.expect("system docker");
        assert_eq!(selected.provider, RuntimeProvider::DockerSystem);
        assert!(!selected.rootless);
        assert_eq!(
            selected.socket_path.as_deref(),
            Some("/var/run/docker.sock")
        );
        assert_eq!(selected.engine(), "docker");
    }

    #[test]
    fn macos_providers_ordered_orbstack_colima_podman_machine() {
        let home = PathBuf::from("/Users/tester");
        let orbstack = home.join(".orbstack/run/docker.sock");
        let colima = home.join(".colima/default/docker.sock");
        let podman_machine = home.join(".local/share/containers/podman/machine/podman.sock");
        let base = FixtureEnvironment::macos()
            .with_home_dir(home)
            .with_unix_socket(orbstack.clone())
            .with_unix_socket(colima.clone())
            .with_unix_socket(podman_machine.clone());

        let selected = SocketDetector::new()
            .discover(&base, None)
            .selected
            .expect("orbstack");
        assert_eq!(selected.provider, RuntimeProvider::OrbStack);
        assert_eq!(selected.engine(), "orbstack");
        assert!(!selected.rootless);
        assert_eq!(selected.endpoint, Endpoint::UnixSocket(orbstack.clone()));

        let without_orbstack = base.without_unix_socket(&orbstack);
        let selected = SocketDetector::new()
            .discover(&without_orbstack, None)
            .selected
            .expect("colima");
        assert_eq!(selected.provider, RuntimeProvider::Colima);
        assert_eq!(selected.engine(), "colima");

        let without_colima = without_orbstack.without_unix_socket(&colima);
        let selected = SocketDetector::new()
            .discover(&without_colima, None)
            .selected
            .expect("podman machine");
        assert_eq!(selected.provider, RuntimeProvider::PodmanMachine);
        assert_eq!(selected.engine(), "podman-machine");
        assert_eq!(selected.endpoint, Endpoint::UnixSocket(podman_machine));
    }

    #[test]
    fn windows_wslc_selected_for_version_three_or_newer_only() {
        let modern = FixtureEnvironment::windows().with_wslc_version(WslcVersion::new(3, 0, 0, 0));
        let outcome = SocketDetector::new().discover(&modern, None);
        let selected = outcome.selected.expect("wslc selected");
        assert_eq!(selected.provider, RuntimeProvider::WslcNative);
        assert_eq!(selected.engine(), "wslc");
        assert_eq!(
            selected.endpoint,
            Endpoint::WslcNative {
                executable: PathBuf::from("wslc.exe"),
            }
        );
        assert!(!selected.rootless);
        assert!(outcome.warnings.is_empty());

        let old = FixtureEnvironment::windows()
            .with_wslc_version(WslcVersion::new(2, 3, 0, 0))
            .with_named_pipe("//./pipe/docker_engine");
        let outcome = SocketDetector::new().discover(&old, None);
        let selected = outcome.selected.expect("named pipe fallback after old wsl");
        assert_eq!(selected.provider, RuntimeProvider::WindowsNamedPipeDocker);
        assert!(outcome
            .warnings
            .iter()
            .any(|warning| warning == WSL_OLD_WARNING));
        assert!(selected
            .warnings
            .iter()
            .any(|warning| warning == WSL_OLD_WARNING));

        let old_only =
            FixtureEnvironment::windows().with_wslc_version(WslcVersion::new(2, 3, 0, 0));
        let outcome = SocketDetector::new().discover(&old_only, None);
        assert!(outcome.selected.is_none());
        assert!(outcome
            .warnings
            .iter()
            .any(|warning| warning == WSL_OLD_WARNING));
        assert_eq!(
            outcome.warnings.last().map(String::as_str),
            Some(NO_RUNTIME_WARNING)
        );
    }

    #[test]
    fn windows_named_pipes_precede_wsl2_bridge_fallback() {
        let both_pipes = FixtureEnvironment::windows()
            .with_named_pipe("//./pipe/podman-machine-default")
            .with_named_pipe("//./pipe/docker_engine")
            .with_uid(1000)
            .with_wsl_bridge(None, "/run/user/1000/podman/podman.sock")
            .with_wsl_bridge(None, "/var/run/docker.sock");
        let selected = SocketDetector::new()
            .discover(&both_pipes, None)
            .selected
            .expect("podman pipe wins");
        assert_eq!(selected.provider, RuntimeProvider::WindowsNamedPipePodman);
        assert_eq!(selected.engine(), "podman-machine");
        assert_eq!(
            selected.endpoint,
            Endpoint::NamedPipe("//./pipe/podman-machine-default".to_string())
        );
        assert_eq!(
            selected.socket_path.as_deref(),
            Some("//./pipe/podman-machine-default")
        );

        let docker_only = both_pipes.without_named_pipe("//./pipe/podman-machine-default");
        let selected = SocketDetector::new()
            .discover(&docker_only, None)
            .selected
            .expect("docker pipe");
        assert_eq!(selected.provider, RuntimeProvider::WindowsNamedPipeDocker);
        assert_eq!(
            selected.endpoint,
            Endpoint::NamedPipe("//./pipe/docker_engine".to_string())
        );

        let bridges_only = both_pipes
            .without_named_pipe("//./pipe/podman-machine-default")
            .without_named_pipe("//./pipe/docker_engine");
        let selected = SocketDetector::new()
            .discover(&bridges_only, None)
            .selected
            .expect("wsl bridge podman");
        assert_eq!(selected.provider, RuntimeProvider::WslBridgePodman);
        assert_eq!(selected.engine(), "podman");
        assert!(selected.rootless);
        assert_eq!(
            selected.endpoint,
            Endpoint::WslBridge {
                distro: None,
                path: "/run/user/1000/podman/podman.sock".to_string(),
            }
        );
        assert_eq!(
            selected.socket_path.as_deref(),
            Some("/run/user/1000/podman/podman.sock")
        );
    }

    #[cfg(unix)]
    #[test]
    fn unix_socket_fixture_requires_socket_not_regular_file() {
        use std::os::unix::net::UnixListener;

        struct RealPathEnv {
            runtime_dir: PathBuf,
            socket_path: PathBuf,
        }

        impl SocketEnvironment for RealPathEnv {
            fn os(&self) -> String {
                "linux".to_string()
            }

            fn arch(&self) -> String {
                "x86_64".to_string()
            }

            fn env(&self, key: &str) -> Option<String> {
                if key == "XDG_RUNTIME_DIR" {
                    Some(self.runtime_dir.to_string_lossy().into_owned())
                } else {
                    None
                }
            }

            fn home_dir(&self) -> Option<PathBuf> {
                None
            }

            fn uid(&self) -> Option<u32> {
                None
            }

            fn is_unix_socket(&self, path: &Path) -> bool {
                if path == self.socket_path {
                    SystemEnvironment::new().is_unix_socket(path)
                } else {
                    false
                }
            }

            fn named_pipe_exists(&self, _pipe: &str) -> bool {
                false
            }

            fn wslc_version(&self) -> Option<WslcVersion> {
                None
            }

            fn wsl_bridge_available(&self, _distro: Option<&str>, _path: &str) -> bool {
                false
            }
        }

        let dir = tempfile::tempdir().expect("temp dir");
        let runtime_dir = dir.path().join("run");
        std::fs::create_dir_all(runtime_dir.join("podman")).expect("create runtime dir");
        let socket_path = runtime_dir.join("podman").join("podman.sock");
        std::fs::write(&socket_path, b"regular file").expect("write regular file");
        let env = RealPathEnv {
            runtime_dir,
            socket_path: socket_path.clone(),
        };

        let outcome = SocketDetector::new().discover(&env, None);
        assert!(
            outcome.selected.is_none(),
            "regular file must not be selected as a socket"
        );

        std::fs::remove_file(&socket_path).expect("remove regular file");
        let listener = UnixListener::bind(&socket_path).expect("bind unix listener");
        let outcome = SocketDetector::new().discover(&env, None);
        let selected = outcome.selected.expect("bound unix socket selected");
        assert_eq!(selected.provider, RuntimeProvider::PodmanRootless);
        assert_eq!(selected.socket_path, Some(socket_path_string(&socket_path)));
        drop(listener);
    }
}
