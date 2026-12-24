use crate::domain::{build_edition, BuildEdition, EtherError, RuntimeHealthReport};
use crate::ports::ContainerRuntime;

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
    use crate::application::test_support::{block_on, CallLog, RecordingRuntime};
    use crate::domain::RuntimeStatus;

    #[test]
    fn doctor_diagnose_probes_health_and_attaches_edition() {
        let calls = CallLog::new();
        let runtime = RecordingRuntime::new(calls.clone());
        let diagnosis =
            block_on(DoctorUseCase::new(&runtime).diagnose()).expect("doctor diagnosis");

        assert_eq!(diagnosis.health.status, RuntimeStatus::Ok);
        assert_eq!(diagnosis.health.engine, "fake-runtime");
        assert_eq!(diagnosis.edition, build_edition());
        assert_eq!(calls.snapshot(), vec!["runtime.probe_health"]);
    }
}
