use crate::domain::{EtherError, RuntimeCapabilities};
use crate::features::{build_edition, BuildEdition};
use crate::ports::ContainerRuntime;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DoctorReport {
    pub capabilities: RuntimeCapabilities,
    pub edition: BuildEdition,
}

pub struct DoctorUseCase<'a, R: ContainerRuntime> {
    runtime: &'a R,
}

impl<'a, R: ContainerRuntime> DoctorUseCase<'a, R> {
    pub fn new(runtime: &'a R) -> Self {
        Self { runtime }
    }

    pub fn execute(&self) -> Result<DoctorReport, EtherError> {
        Ok(DoctorReport {
            capabilities: self.runtime.capabilities()?,
            edition: build_edition(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::test_support::{CallLog, RecordingRuntime};
    use crate::domain::RuntimeCapabilities;

    #[test]
    fn doctor_reports_runtime_capabilities_and_build_edition() {
        let calls = CallLog::new();
        let runtime = RecordingRuntime::new(calls);
        let report = DoctorUseCase::new(&runtime)
            .execute()
            .expect("doctor report");

        let expected_capabilities =
            RuntimeCapabilities::new("fake-runtime", Some("1.2.3".to_string()), true)
                .expect("capabilities");
        assert_eq!(report.capabilities, expected_capabilities);
        assert_eq!(report.edition, build_edition());
    }
}
