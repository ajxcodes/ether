use crate::domain::{
    format_iso8601_utc, ministack_container_name, sandbox_network_name, EtherError, LifecycleEvent,
    LifecycleEventKind, SandboxId, SandboxRecord, SandboxState,
};
use crate::ports::{Clock, ContainerRuntime, EventSink, SandboxStateRepository};

pub struct DownUseCase<'a> {
    runtime: Option<&'a dyn ContainerRuntime>,
    repository: &'a mut dyn SandboxStateRepository,
    events: &'a mut dyn EventSink,
    clock: &'a dyn Clock,
}

impl<'a> DownUseCase<'a> {
    pub fn new(
        runtime: Option<&'a dyn ContainerRuntime>,
        repository: &'a mut dyn SandboxStateRepository,
        events: &'a mut dyn EventSink,
        clock: &'a dyn Clock,
    ) -> Self {
        Self {
            runtime,
            repository,
            events,
            clock,
        }
    }

    pub async fn execute(&mut self, id: &SandboxId) -> Result<SandboxRecord, EtherError> {
        let start_ms = self.clock.now_unix_millis();
        let existing = self.repository.load(id)?;
        let container_name = existing
            .as_ref()
            .and_then(|record| record.container_name.clone())
            .unwrap_or_else(|| ministack_container_name(id));
        let network_name = existing
            .as_ref()
            .and_then(|record| record.network_name.clone())
            .unwrap_or_else(|| sandbox_network_name(id));

        if let Some(runtime) = self.runtime {
            if let Err(error) = runtime.stop_and_remove_container(&container_name).await {
                self.emit_error(id, start_ms, &error)?;
                return Err(error);
            }
            if let Err(error) = runtime.remove_network(&network_name).await {
                self.emit_error(id, start_ms, &error)?;
                return Err(error);
            }
        }

        let now_secs = self.clock.now_unix_secs();
        let mut record =
            existing.unwrap_or_else(|| SandboxRecord::new(id.clone(), SandboxState::Stopped));
        record.state = SandboxState::Stopped;
        record.started_at_unix_secs = None;
        record.updated_at_unix_secs = Some(now_secs);
        if record.container_name.is_none() {
            record.container_name = Some(container_name);
        }
        if record.network_name.is_none() {
            record.network_name = Some(network_name);
        }
        self.repository.save(&record)?;

        let now_ms = self.clock.now_unix_millis();
        let event = LifecycleEvent::new(
            record.id.clone(),
            LifecycleEventKind::SandboxStopped,
            format_iso8601_utc(now_ms),
        )
        .with_duration_ms(now_ms.saturating_sub(start_ms));
        self.events.emit(&event)?;

        Ok(record)
    }

    fn emit_error(
        &mut self,
        id: &SandboxId,
        start_ms: u64,
        error: &EtherError,
    ) -> Result<(), EtherError> {
        let now_ms = self.clock.now_unix_millis();
        let event = LifecycleEvent::new(
            id.clone(),
            LifecycleEventKind::SandboxError,
            format_iso8601_utc(now_ms),
        )
        .with_duration_ms(now_ms.saturating_sub(start_ms))
        .with_detail(error.to_string());
        self.events.emit(&event)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::test_support::{
        CallLog, FixedClock, RecordingEventSink, RecordingRepository, RecordingRuntime,
    };

    fn run_async<F: std::future::Future>(future: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("current-thread runtime")
            .block_on(future)
    }

    #[test]
    fn down_stops_removes_container_network_saves_stopped_and_emits_event() {
        let calls = CallLog::new();
        let runtime = RecordingRuntime::new(calls.clone());
        let mut repository = RecordingRepository::new(calls.clone());
        let mut events = RecordingEventSink::new(calls.clone());
        let clock = FixedClock::new(1_700_000_000_123);
        let id = SandboxId::new("sbx-1").expect("valid sandbox id");

        let record = run_async(
            DownUseCase::new(Some(&runtime), &mut repository, &mut events, &clock).execute(&id),
        )
        .expect("down succeeds");

        assert_eq!(
            calls.snapshot(),
            vec![
                "runtime.stop_and_remove_container:ether-sandbox-sbx-1-ministack".to_string(),
                "runtime.remove_network:ether-net-sbx-1".to_string(),
                "repo.save".to_string(),
                "events.emit:SANDBOX_STOPPED".to_string(),
            ]
        );
        assert_eq!(record.state, SandboxState::Stopped);
        let recorded_events = events.events();
        assert_eq!(recorded_events.len(), 1);
        assert_eq!(recorded_events[0].kind, LifecycleEventKind::SandboxStopped);
        assert!(recorded_events[0].duration_ms.is_some());
    }
}
