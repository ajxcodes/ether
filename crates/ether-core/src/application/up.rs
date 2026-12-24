use crate::domain::{
    EtherError, LifecycleEvent, LifecycleEventKind, Manifest, SandboxId, SandboxRecord,
};
use crate::ports::{ContainerRuntime, EventSink, SandboxStateRepository};

pub struct UpUseCase<'a, R, S, E> {
    runtime: &'a mut R,
    repository: &'a mut S,
    events: &'a mut E,
}

impl<'a, R, S, E> UpUseCase<'a, R, S, E>
where
    R: ContainerRuntime,
    S: SandboxStateRepository,
    E: EventSink,
{
    pub fn new(runtime: &'a mut R, repository: &'a mut S, events: &'a mut E) -> Self {
        Self {
            runtime,
            repository,
            events,
        }
    }

    pub fn execute(&mut self, manifest: &Manifest) -> Result<SandboxRecord, EtherError> {
        let requested_id = SandboxId::new(manifest.name())?;
        self.events.emit(&LifecycleEvent::new(
            requested_id,
            LifecycleEventKind::UpRequested,
        ))?;

        let record = self.runtime.up(manifest)?;
        self.repository.save(&record)?;
        self.events.emit(&LifecycleEvent::new(
            record.id.clone(),
            LifecycleEventKind::UpCompleted,
        ))?;

        Ok(record)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::test_support::{
        CallLog, RecordingEventSink, RecordingRepository, RecordingRuntime,
    };

    #[test]
    fn up_orchestrates_request_runtime_persistence_completion_in_order() {
        let calls = CallLog::new();
        let mut runtime = RecordingRuntime::new(calls.clone());
        let mut repository = RecordingRepository::new(calls.clone());
        let mut events = RecordingEventSink::new(calls.clone());
        let manifest =
            Manifest::new("sbx-1", "ghcr.io/example/demo:1", None).expect("valid manifest");

        let record = UpUseCase::new(&mut runtime, &mut repository, &mut events)
            .execute(&manifest)
            .expect("up succeeds");

        assert_eq!(record.state, crate::domain::SandboxState::Running);
        assert_eq!(
            calls.snapshot(),
            vec![
                "events.emit:up_requested",
                "runtime.up",
                "repo.save",
                "events.emit:up_completed",
            ]
        );
    }
}
