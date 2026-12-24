use std::collections::BTreeMap;

use crate::domain::{
    format_iso8601_utc, managed_labels, ministack_container_name, ministack_endpoint_url,
    sandbox_network_name, ContainerSpec, EtherError, EtherManifest, LifecycleEvent,
    LifecycleEventKind, PortBinding, SandboxId, SandboxRecord, SandboxState,
    MINISTACK_CONTAINER_PORT, ROLE_MINISTACK, ROLE_NETWORK,
};
use crate::ports::{Clock, CloudProvisioner, ContainerRuntime, EventSink, SandboxStateRepository};

pub struct UpUseCase<'a> {
    runtime: &'a dyn ContainerRuntime,
    repository: &'a mut dyn SandboxStateRepository,
    events: &'a mut dyn EventSink,
    clock: &'a dyn Clock,
    cloud: &'a dyn CloudProvisioner,
}

impl<'a> UpUseCase<'a> {
    pub fn new(
        runtime: &'a dyn ContainerRuntime,
        repository: &'a mut dyn SandboxStateRepository,
        events: &'a mut dyn EventSink,
        clock: &'a dyn Clock,
        cloud: &'a dyn CloudProvisioner,
    ) -> Self {
        Self {
            runtime,
            repository,
            events,
            clock,
            cloud,
        }
    }

    pub async fn execute(&mut self, manifest: &EtherManifest) -> Result<SandboxRecord, EtherError> {
        if !manifest.ministack().enabled() {
            return Err(EtherError::InvalidManifest(
                "[cloud.ministack].enabled must be true for ether up".to_string(),
            ));
        }

        let id = SandboxId::new(manifest.sandbox().name())?;
        let start_ms = self.clock.now_unix_millis();
        let container_name = ministack_container_name(&id);
        let network_name = sandbox_network_name(&id);
        let port = manifest.ministack().port();
        let endpoint = ministack_endpoint_url(port);
        let image = manifest.ministack().image();

        self.emit_event(
            &id,
            LifecycleEventKind::SandboxInitialized,
            start_ms,
            Some(0),
            None,
        )?;

        if let Err(error) = self.runtime.ensure_image(image).await {
            return Err(self.fail_event(&id, start_ms, error));
        }
        self.emit_event(
            &id,
            LifecycleEventKind::ImageVerified,
            self.clock.now_unix_millis(),
            Some(elapsed_ms(self.clock, start_ms)),
            None,
        )?;

        let network_labels = managed_labels(&id, ROLE_NETWORK);
        let network_id = match self
            .runtime
            .ensure_network(&network_name, &network_labels)
            .await
        {
            Ok(network_id) => network_id,
            Err(error) => return Err(self.fail_event(&id, start_ms, error)),
        };

        let spec = match ContainerSpec::new(
            container_name.clone(),
            image.to_string(),
            managed_labels(&id, ROLE_MINISTACK),
            BTreeMap::new(),
            Vec::new(),
            Some(network_name.clone()),
        ) {
            Ok(spec) => spec.with_port_binding(PortBinding::new(MINISTACK_CONTAINER_PORT, port)),
            Err(error) => return Err(self.fail_event(&id, start_ms, error)),
        };

        let instance = match self.runtime.start_container(&spec).await {
            Ok(instance) => instance,
            Err(error) => {
                let _ = self
                    .runtime
                    .stop_and_remove_container(&container_name)
                    .await;
                let _ = self.runtime.remove_network(&network_name).await;
                return Err(self.fail_event(&id, start_ms, error));
            }
        };

        self.emit_event(
            &id,
            LifecycleEventKind::ContainerStarted,
            self.clock.now_unix_millis(),
            Some(elapsed_ms(self.clock, start_ms)),
            None,
        )?;

        let started_secs = self.clock.now_unix_secs();
        let record = SandboxRecord::new(id.clone(), SandboxState::Running)
            .with_container(instance.id, container_name.clone())
            .with_network(network_id.as_str().to_string(), network_name.clone())
            .with_endpoint(endpoint.clone(), port)
            .with_image(image.to_string())
            .with_timestamps(Some(started_secs), Some(started_secs));
        self.repository.save(&record)?;

        let mut phase_error: Option<EtherError> = None;

        if let Err(error) = self
            .cloud
            .wait_until_ready(&endpoint, manifest.sandbox().startup_timeout_ms())
        {
            phase_error = Some(error);
        }
        if phase_error.is_none() {
            if let Err(error) = self.emit_event(
                &id,
                LifecycleEventKind::HealthcheckPassed,
                self.clock.now_unix_millis(),
                Some(elapsed_ms(self.clock, start_ms)),
                None,
            ) {
                phase_error = Some(error);
            }
        }
        if phase_error.is_none() {
            for bucket in manifest.ministack().init_buckets() {
                if let Err(error) = self.cloud.ensure_bucket(&endpoint, bucket) {
                    phase_error = Some(error);
                    break;
                }
            }
        }
        if phase_error.is_none() {
            for table in manifest.ministack().init_tables() {
                if let Err(error) = self.cloud.ensure_table(&endpoint, table) {
                    phase_error = Some(error);
                    break;
                }
            }
        }
        if phase_error.is_none() {
            if let Err(error) = self.emit_event(
                &id,
                LifecycleEventKind::SeedCompleted,
                self.clock.now_unix_millis(),
                Some(elapsed_ms(self.clock, start_ms)),
                None,
            ) {
                phase_error = Some(error);
            }
        }

        if let Some(error) = phase_error {
            return Err(self
                .fail_and_cleanup(&id, &container_name, &network_name, record, start_ms, error)
                .await);
        }

        let now_secs = self.clock.now_unix_secs();
        let final_record = record
            .with_seeding(
                manifest.ministack().init_buckets().to_vec(),
                manifest.ministack().init_tables().to_vec(),
            )
            .with_timestamps(Some(started_secs), Some(now_secs));
        self.repository.save(&final_record)?;
        Ok(final_record)
    }

    fn emit_event(
        &mut self,
        id: &SandboxId,
        kind: LifecycleEventKind,
        timestamp_ms: u64,
        duration_ms: Option<u64>,
        detail: Option<String>,
    ) -> Result<(), EtherError> {
        let mut event = LifecycleEvent::new(id.clone(), kind, format_iso8601_utc(timestamp_ms));
        if let Some(duration_ms) = duration_ms {
            event = event.with_duration_ms(duration_ms);
        }
        if let Some(detail) = detail {
            event = event.with_detail(detail);
        }
        self.events.emit(&event)
    }

    fn fail_event(&mut self, id: &SandboxId, start_ms: u64, error: EtherError) -> EtherError {
        let now_ms = self.clock.now_unix_millis();
        let _ = self.emit_event(
            id,
            LifecycleEventKind::SandboxError,
            now_ms,
            Some(now_ms.saturating_sub(start_ms)),
            Some(error.to_string()),
        );
        error
    }

    async fn fail_and_cleanup(
        &mut self,
        id: &SandboxId,
        container_name: &str,
        network_name: &str,
        mut record: SandboxRecord,
        start_ms: u64,
        error: EtherError,
    ) -> EtherError {
        let failure = self.fail_event(id, start_ms, error);
        let _ = self.runtime.stop_and_remove_container(container_name).await;
        let _ = self.runtime.remove_network(network_name).await;
        record.state = SandboxState::Failed;
        record.updated_at_unix_secs = Some(self.clock.now_unix_secs());
        let _ = self.repository.save(&record);
        failure
    }
}

fn elapsed_ms(clock: &dyn Clock, start_ms: u64) -> u64 {
    clock.now_unix_millis().saturating_sub(start_ms)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::test_support::{
        CallLog, FixedClock, RecordingCloudProvisioner, RecordingEventSink, RecordingRepository,
        RecordingRuntime,
    };
    use crate::domain::{
        CloudConfig, MiniStackConfig, SandboxConfig, ServicesConfig, LABEL_MANAGED_KEY,
        LABEL_ROLE_KEY, LABEL_SANDBOX_KEY, MANAGED_LABEL_VALUE,
    };

    fn test_manifest(init_buckets: Vec<String>, init_tables: Vec<String>) -> EtherManifest {
        EtherManifest::new(
            SandboxConfig::new("sbx-1", false, 5000).expect("sandbox config"),
            CloudConfig::new(
                MiniStackConfig::new(
                    true,
                    "ministackorg/ministack:latest",
                    i64::from(MINISTACK_CONTAINER_PORT),
                    vec!["s3".to_string(), "dynamodb".to_string()],
                    init_buckets,
                    init_tables,
                )
                .expect("ministack config"),
            ),
            ServicesConfig::new(None, None),
            None,
        )
    }

    fn run_async<F: std::future::Future>(future: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("current-thread runtime")
            .block_on(future)
    }

    #[test]
    fn up_orchestrates_image_network_container_health_seed_and_events() {
        let calls = CallLog::new();
        let runtime = RecordingRuntime::new(calls.clone());
        let mut repository = RecordingRepository::new(calls.clone());
        let mut events = RecordingEventSink::new(calls.clone());
        let clock = FixedClock::new(1_700_000_000_123);
        let cloud = RecordingCloudProvisioner::new(calls.clone());
        let manifest = test_manifest(
            vec!["sbx-bucket".to_string()],
            vec!["sbx-table".to_string()],
        );
        let id = SandboxId::new("sbx-1").expect("sandbox id");
        let container_name = ministack_container_name(&id);
        let network_name = sandbox_network_name(&id);
        let endpoint = ministack_endpoint_url(MINISTACK_CONTAINER_PORT);

        let record = run_async(
            UpUseCase::new(&runtime, &mut repository, &mut events, &clock, &cloud)
                .execute(&manifest),
        )
        .expect("up succeeds");

        assert_eq!(
            calls.snapshot(),
            vec![
                "events.emit:SANDBOX_INITIALIZED".to_string(),
                "runtime.ensure_image:ministackorg/ministack:latest".to_string(),
                "events.emit:IMAGE_VERIFIED".to_string(),
                format!("runtime.ensure_network:{network_name}"),
                format!("runtime.start_container:{container_name}"),
                "events.emit:CONTAINER_STARTED".to_string(),
                "repo.save".to_string(),
                format!("cloud.wait_until_ready:{endpoint}"),
                "events.emit:HEALTHCHECK_PASSED".to_string(),
                "cloud.ensure_bucket:sbx-bucket".to_string(),
                "cloud.ensure_table:sbx-table".to_string(),
                "events.emit:SEED_COMPLETED".to_string(),
                "repo.save".to_string(),
            ]
        );

        let spec = runtime.captured_spec().expect("captured container spec");
        assert_eq!(spec.network.as_deref(), Some(network_name.as_str()));
        assert_eq!(
            spec.ports,
            vec![PortBinding::new(
                MINISTACK_CONTAINER_PORT,
                MINISTACK_CONTAINER_PORT
            )]
        );
        assert_eq!(
            spec.labels.get(LABEL_MANAGED_KEY).map(String::as_str),
            Some(MANAGED_LABEL_VALUE)
        );
        assert_eq!(
            spec.labels.get(LABEL_SANDBOX_KEY).map(String::as_str),
            Some(id.as_str())
        );
        assert_eq!(
            spec.labels.get(LABEL_ROLE_KEY).map(String::as_str),
            Some(ROLE_MINISTACK)
        );
        let network_labels = runtime
            .captured_network_labels()
            .expect("captured network labels");
        assert_eq!(
            network_labels.get(LABEL_ROLE_KEY).map(String::as_str),
            Some(ROLE_NETWORK)
        );

        assert_eq!(record.state, SandboxState::Running);
        assert_eq!(record.endpoint_url.as_deref(), Some(endpoint.as_str()));
        assert_eq!(record.seeded_buckets, vec!["sbx-bucket".to_string()]);
        assert_eq!(record.seeded_tables, vec!["sbx-table".to_string()]);
    }

    #[test]
    fn up_emits_error_event_and_cleans_up_resources_when_seed_fails() {
        let calls = CallLog::new();
        let runtime = RecordingRuntime::new(calls.clone());
        let mut repository = RecordingRepository::new(calls.clone());
        let mut events = RecordingEventSink::new(calls.clone());
        let clock = FixedClock::new(1_700_000_000_123);
        let cloud = RecordingCloudProvisioner::new(calls.clone()).with_failing_bucket("sbx-bucket");
        let manifest = test_manifest(vec!["sbx-bucket".to_string()], Vec::new());
        let id = SandboxId::new("sbx-1").expect("sandbox id");
        let container_name = ministack_container_name(&id);
        let network_name = sandbox_network_name(&id);

        let result = run_async(
            UpUseCase::new(&runtime, &mut repository, &mut events, &clock, &cloud)
                .execute(&manifest),
        );
        assert!(result.is_err());

        let recorded_events = events.events();
        let last = recorded_events.last().expect("last event");
        assert_eq!(last.kind, LifecycleEventKind::SandboxError);
        assert!(
            last.detail
                .as_deref()
                .is_some_and(|detail| !detail.is_empty()),
            "error event must carry detail"
        );
        let recorded_calls = calls.snapshot();
        assert!(
            recorded_calls
                .iter()
                .any(|call| call == "events.emit:SANDBOX_ERROR"),
            "{recorded_calls:?}"
        );
        assert!(
            recorded_calls
                .iter()
                .any(|call| call == &format!("runtime.stop_and_remove_container:{container_name}")),
            "{recorded_calls:?}"
        );
        assert!(
            recorded_calls
                .iter()
                .any(|call| call == &format!("runtime.remove_network:{network_name}")),
            "{recorded_calls:?}"
        );
    }
}
