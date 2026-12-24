use crate::domain::{EtherError, LifecycleEvent, LifecycleEventKind, PruneReport};
use crate::ports::{ContainerRuntime, EventSink, SandboxStateRepository};

pub struct PruneUseCase<'a, R, S, E> {
    runtime: &'a mut R,
    repository: &'a mut S,
    events: &'a mut E,
}

impl<'a, R, S, E> PruneUseCase<'a, R, S, E>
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

    pub fn execute(&mut self) -> Result<PruneReport, EtherError> {
        let report = self.runtime.prune()?;
        for id in &report.removed {
            self.repository.remove(id)?;
            self.events
                .emit(&LifecycleEvent::new(id.clone(), LifecycleEventKind::Pruned))?;
        }
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::test_support::{
        CallLog, RecordingEventSink, RecordingRepository, RecordingRuntime,
    };

    #[test]
    fn prune_removes_sandboxes_and_emits_events() {
        let calls = CallLog::new();
        let mut runtime = RecordingRuntime::new(calls.clone());
        let mut repository = RecordingRepository::new(calls.clone());
        let mut events = RecordingEventSink::new(calls.clone());

        let report = PruneUseCase::new(&mut runtime, &mut repository, &mut events)
            .execute()
            .expect("prune succeeds");

        assert_eq!(report.removed.len(), 1);
        assert_eq!(
            calls.snapshot(),
            vec![
                "runtime.prune",
                "repo.remove:sbx-1",
                "events.emit:pruned:sbx-1",
            ]
        );
    }
}
