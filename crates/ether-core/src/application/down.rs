use crate::domain::{EtherError, LifecycleEvent, LifecycleEventKind, SandboxId, SandboxRecord};
use crate::ports::{ContainerRuntime, EventSink, SandboxStateRepository};

pub struct DownUseCase<'a, R, S, E> {
    runtime: &'a mut R,
    repository: &'a mut S,
    events: &'a mut E,
}

impl<'a, R, S, E> DownUseCase<'a, R, S, E>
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

    pub fn execute(&mut self, id: &SandboxId) -> Result<SandboxRecord, EtherError> {
        let record = self.runtime.down(id)?;
        self.repository.save(&record)?;
        self.events.emit(&LifecycleEvent::new(
            record.id.clone(),
            LifecycleEventKind::DownCompleted,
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
    fn down_persists_stopped_record_before_emitting_event() {
        let calls = CallLog::new();
        let mut runtime = RecordingRuntime::new(calls.clone());
        let mut repository = RecordingRepository::new(calls.clone());
        let mut events = RecordingEventSink::new(calls.clone());
        let id = SandboxId::new("sbx-1").expect("valid sandbox id");

        let record = DownUseCase::new(&mut runtime, &mut repository, &mut events)
            .execute(&id)
            .expect("down succeeds");

        assert_eq!(record.state, crate::domain::SandboxState::Stopped);
        assert_eq!(
            calls.snapshot(),
            vec!["runtime.down", "repo.save", "events.emit:down_completed",]
        );
    }
}
