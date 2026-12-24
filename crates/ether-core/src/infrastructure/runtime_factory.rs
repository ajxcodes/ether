use std::sync::Arc;

use crate::domain::EtherError;
use crate::infrastructure::runtime_client::{SocketContainerRuntime, SystemCommandRunner};
use crate::infrastructure::socket_detection::{
    DetectedRuntime, Endpoint, SocketDetector, SystemEnvironment,
};
use crate::infrastructure::wslc::WslcRuntime;
use crate::ports::ContainerRuntime;

pub fn runtime_from_detected(
    detected: DetectedRuntime,
) -> Result<Box<dyn ContainerRuntime>, EtherError> {
    match &detected.endpoint {
        Endpoint::WslcNative { executable } => Ok(Box::new(WslcRuntime::with_executable(
            Arc::new(SystemCommandRunner::new()),
            executable.to_string_lossy().into_owned(),
        ))),
        Endpoint::UnixSocket(_) | Endpoint::NamedPipe(_) => {
            let runtime = SocketContainerRuntime::from_detected(
                detected.clone(),
                Arc::new(SystemCommandRunner::new()),
            )?;
            Ok(Box::new(runtime))
        }
        Endpoint::WslBridge { .. } => Err(EtherError::Runtime(
            "WSL bridge transport is not supported".to_string(),
        )),
    }
}

pub fn detect_container_runtime() -> Result<Option<Box<dyn ContainerRuntime>>, EtherError> {
    let detector = SocketDetector::new();
    let environment = SystemEnvironment::new();
    let outcome = detector.discover(&environment, None);
    match outcome.selected {
        Some(detected) => Ok(Some(runtime_from_detected(detected)?)),
        None => Ok(None),
    }
}
