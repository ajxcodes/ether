use std::sync::Arc;

use crate::domain::{EtherError, RuntimeHealthReport, RuntimeStatus};
use crate::infrastructure::remediation::append_remediation_hints;
use crate::infrastructure::runtime_client::{SocketContainerRuntime, SystemCommandRunner};
use crate::infrastructure::socket_detection::{
    DetectedRuntime, Endpoint, SocketDetector, SystemEnvironment,
};
use crate::infrastructure::wslc::WslcRuntime;
use crate::ports::ContainerRuntime;

fn unavailable_from_detected(
    runtime: &DetectedRuntime,
    warning: &str,
) -> Result<RuntimeHealthReport, EtherError> {
    let mut warnings = runtime.warnings.clone();
    warnings.push(warning.to_string());
    RuntimeHealthReport::new(
        RuntimeStatus::Unavailable,
        runtime.provider.engine_name(),
        None,
        runtime.socket_path.clone(),
        runtime.rootless,
        runtime.arch.clone(),
        runtime.os.clone(),
        warnings,
    )
}

pub async fn diagnose_runtime() -> Result<RuntimeHealthReport, EtherError> {
    let detector = SocketDetector::new();
    let environment = SystemEnvironment::new();
    let outcome = detector.discover(&environment, None);

    let Some(detected) = outcome.selected else {
        let mut warnings = outcome.warnings;
        append_remediation_hints(&mut warnings, None);
        return RuntimeHealthReport::new(
            RuntimeStatus::Unavailable,
            "none",
            None,
            None,
            false,
            outcome.arch,
            outcome.os,
            warnings,
        );
    };

    match &detected.endpoint {
        Endpoint::WslcNative { executable } => {
            let runtime = WslcRuntime::with_executable(
                Arc::new(SystemCommandRunner::new()),
                executable.to_string_lossy().into_owned(),
            );
            runtime.probe_health().await
        }
        Endpoint::UnixSocket(_) | Endpoint::NamedPipe(_) => {
            match SocketContainerRuntime::from_detected(
                detected.clone(),
                Arc::new(SystemCommandRunner::new()),
            ) {
                Ok(runtime) => runtime.probe_health().await,
                Err(_) => unavailable_from_detected(
                    &detected,
                    "container socket transport is unavailable on this platform",
                ),
            }
        }
        Endpoint::WslBridge { .. } => {
            unavailable_from_detected(&detected, "WSL bridge transport is not supported")
        }
    }
}
