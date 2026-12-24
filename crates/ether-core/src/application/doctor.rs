use crate::domain::{EtherError, RuntimeCapabilities, RuntimeHealthReport};
use crate::features::{build_edition, BuildEdition};
use crate::ports::ContainerRuntime;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DoctorReport {
    pub capabilities: RuntimeCapabilities,
    pub edition: BuildEdition,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DoctorDiagnosis {
    pub health: RuntimeHealthReport,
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

    pub async fn diagnose(&self) -> Result<DoctorDiagnosis, EtherError> {
        let health = self.runtime.probe_health().await?;
        Ok(DoctorDiagnosis {
            health,
            edition: build_edition(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::test_support::{CallLog, RecordingRuntime};
    use crate::domain::{RuntimeCapabilities, RuntimeStatus};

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

    #[test]
    fn doctor_diagnose_probes_health_and_attaches_edition() {
        let calls = CallLog::new();
        let runtime = RecordingRuntime::new(calls.clone());
        let diagnosis = futures_lite_block_on(DoctorUseCase::new(&runtime).diagnose())
            .expect("doctor diagnosis");

        assert_eq!(diagnosis.health.status, RuntimeStatus::Ok);
        assert_eq!(diagnosis.health.engine, "fake-runtime");
        assert_eq!(diagnosis.edition, build_edition());
        assert_eq!(calls.snapshot(), vec!["runtime.probe_health"]);
    }

    fn futures_lite_block_on<F: std::future::Future>(future: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("current-thread runtime")
            .block_on(future)
    }
}
