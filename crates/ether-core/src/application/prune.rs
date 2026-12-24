use std::collections::BTreeSet;

use crate::domain::{
    format_iso8601_utc, is_sandbox_container_name, ministack_container_name,
    sandbox_id_from_container_name, sandbox_label_filter, sandbox_network_name, EtherError,
    LifecycleEvent, LifecycleEventKind, NetworkId, PruneReport, SandboxId, MANAGED_LABEL,
};
use crate::ports::{Clock, ContainerRuntime, EventSink, SandboxStateRepository};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PruneScope {
    All,
    Sandbox(SandboxId),
}

pub struct PruneUseCase<'a> {
    runtime: Option<&'a dyn ContainerRuntime>,
    repository: &'a mut dyn SandboxStateRepository,
    events: &'a mut dyn EventSink,
    clock: &'a dyn Clock,
}

impl<'a> PruneUseCase<'a> {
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

    pub async fn execute(&mut self, scope: PruneScope) -> Result<PruneReport, EtherError> {
        let start_ms = self.clock.now_unix_millis();
        let mut ids: BTreeSet<SandboxId> = BTreeSet::new();
        let mut networks: BTreeSet<String> = BTreeSet::new();

        match scope {
            PruneScope::All => {
                if let Some(runtime) = self.runtime {
                    let report = runtime.prune_by_label(MANAGED_LABEL).await?;
                    for id in report.removed {
                        ids.insert(id);
                    }

                    for status in runtime.list_containers().await? {
                        let trimmed = status.name.trim().trim_start_matches('/');
                        if is_sandbox_container_name(trimmed) {
                            if let Some(id) = sandbox_id_from_container_name(trimmed) {
                                if let Err(error) = runtime.stop_and_remove_container(trimmed).await
                                {
                                    self.emit_error(&id, start_ms, &error)?;
                                    return Err(error);
                                }
                                ids.insert(id);
                            }
                        }
                    }

                    for network in runtime.prune_networks_by_label(MANAGED_LABEL).await? {
                        networks.insert(network.as_str().to_string());
                    }

                    let discovered: Vec<SandboxId> = ids.iter().cloned().collect();
                    for id in discovered {
                        let network_name = sandbox_network_name(&id);
                        if runtime.remove_network(&network_name).await.is_ok() {
                            networks.insert(network_name);
                        }
                    }
                }

                for record in self.repository.list()? {
                    ids.insert(record.id);
                }
            }
            PruneScope::Sandbox(id) => {
                if let Some(runtime) = self.runtime {
                    let filter = sandbox_label_filter(&id);
                    if let Err(error) = runtime.prune_by_label(&filter).await {
                        self.emit_error(&id, start_ms, &error)?;
                        return Err(error);
                    }

                    let container_name = ministack_container_name(&id);
                    if let Err(error) = runtime.stop_and_remove_container(&container_name).await {
                        self.emit_error(&id, start_ms, &error)?;
                        return Err(error);
                    }

                    let network_name = sandbox_network_name(&id);
                    if let Err(error) = runtime.remove_network(&network_name).await {
                        self.emit_error(&id, start_ms, &error)?;
                        return Err(error);
                    }
                    networks.insert(network_name);
                }
                ids.insert(id);
            }
        }

        let removed: Vec<SandboxId> = ids.into_iter().collect();
        for id in &removed {
            self.repository.remove(id)?;
            let now_ms = self.clock.now_unix_millis();
            let event = LifecycleEvent::new(
                id.clone(),
                LifecycleEventKind::SandboxPruned,
                format_iso8601_utc(now_ms),
            )
            .with_duration_ms(now_ms.saturating_sub(start_ms));
            self.events.emit(&event)?;
        }

        let mut removed_networks = Vec::with_capacity(networks.len());
        for name in networks {
            removed_networks.push(NetworkId::new(name)?);
        }
        Ok(PruneReport::from_parts(removed, removed_networks))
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
    use crate::domain::{
        ContainerStatus, SandboxRecord, SandboxState, LEGACY_CONTAINER_PREFIX, MANAGED_LABEL,
    };

    fn run_async<F: std::future::Future>(future: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("current-thread runtime")
            .block_on(future)
    }

    #[test]
    fn prune_all_removes_labeled_containers_networks_orphans_and_emits_pruned_events() {
        let calls = CallLog::new();
        let sbx_1 = SandboxId::new("sbx-1").expect("valid sandbox id");
        let sbx_2 = SandboxId::new("sbx-2").expect("valid sandbox id");
        let legacy_container = format!("{LEGACY_CONTAINER_PREFIX}sbx-2");
        let runtime = RecordingRuntime::new(calls.clone())
            .with_prune_report(PruneReport::new(vec![sbx_1.clone()]))
            .with_list_containers(vec![ContainerStatus::new(
                "ctr-2",
                &legacy_container,
                true,
                "running",
                None,
            )])
            .with_prune_networks(vec![
                NetworkId::new("ether-net-sbx-1").expect("network id"),
                NetworkId::new("ether-net-sbx-2").expect("network id"),
            ]);
        let mut repository = RecordingRepository::new(calls.clone()).with_records(vec![
            SandboxRecord::new(sbx_1.clone(), SandboxState::Stopped),
            SandboxRecord::new(sbx_2.clone(), SandboxState::Stopped),
        ]);
        let mut events = RecordingEventSink::new(calls.clone());
        let clock = FixedClock::new(1_700_000_000_123);

        let report = run_async(
            PruneUseCase::new(Some(&runtime), &mut repository, &mut events, &clock)
                .execute(PruneScope::All),
        )
        .expect("prune succeeds");

        assert_eq!(
            report
                .removed
                .iter()
                .map(SandboxId::as_str)
                .collect::<Vec<_>>(),
            vec!["sbx-1", "sbx-2"]
        );
        assert_eq!(
            report
                .removed_networks
                .iter()
                .map(NetworkId::as_str)
                .collect::<Vec<_>>(),
            vec!["ether-net-sbx-1", "ether-net-sbx-2"]
        );
        assert!(repository.list().expect("list").is_empty());

        let recorded_events = events.events();
        assert_eq!(recorded_events.len(), 2);
        assert!(recorded_events
            .iter()
            .all(|event| event.kind == LifecycleEventKind::SandboxPruned));
        assert_eq!(
            recorded_events
                .iter()
                .map(|event| event.sandbox_id.as_str())
                .collect::<Vec<_>>(),
            vec!["sbx-1", "sbx-2"]
        );

        let recorded_calls = calls.snapshot();
        assert!(recorded_calls.contains(&format!("runtime.prune_by_label:{MANAGED_LABEL}")));
        assert!(
            recorded_calls.contains(&format!("runtime.prune_networks_by_label:{MANAGED_LABEL}"))
        );
        assert!(recorded_calls.contains(&format!(
            "runtime.stop_and_remove_container:{legacy_container}"
        )));
    }

    #[test]
    fn prune_sandbox_scope_removes_only_target_resources() {
        let calls = CallLog::new();
        let sbx_1 = SandboxId::new("sbx-1").expect("valid sandbox id");
        let sbx_2 = SandboxId::new("sbx-2").expect("valid sandbox id");
        let runtime = RecordingRuntime::new(calls.clone());
        let mut repository = RecordingRepository::new(calls.clone()).with_records(vec![
            SandboxRecord::new(sbx_1.clone(), SandboxState::Running),
            SandboxRecord::new(sbx_2.clone(), SandboxState::Stopped),
        ]);
        let mut events = RecordingEventSink::new(calls.clone());
        let clock = FixedClock::new(1_700_000_000_123);

        let report = run_async(
            PruneUseCase::new(Some(&runtime), &mut repository, &mut events, &clock)
                .execute(PruneScope::Sandbox(sbx_2.clone())),
        )
        .expect("prune succeeds");

        assert_eq!(
            report
                .removed
                .iter()
                .map(SandboxId::as_str)
                .collect::<Vec<_>>(),
            vec!["sbx-2"]
        );
        assert_eq!(
            report
                .removed_networks
                .iter()
                .map(NetworkId::as_str)
                .collect::<Vec<_>>(),
            vec!["ether-net-sbx-2"]
        );

        let remaining = repository.list().expect("list");
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].id, sbx_1);

        let recorded_events = events.events();
        assert_eq!(recorded_events.len(), 1);
        assert_eq!(recorded_events[0].sandbox_id, sbx_2);
        assert_eq!(recorded_events[0].kind, LifecycleEventKind::SandboxPruned);

        let recorded_calls = calls.snapshot();
        assert!(recorded_calls.contains(&format!(
            "runtime.prune_by_label:{}",
            sandbox_label_filter(&sbx_2)
        )));
        assert!(recorded_calls.contains(&format!(
            "runtime.stop_and_remove_container:{}",
            ministack_container_name(&sbx_2)
        )));
        assert!(recorded_calls.contains(&format!(
            "runtime.remove_network:{}",
            sandbox_network_name(&sbx_2)
        )));
        assert!(!recorded_calls.iter().any(|call| call.contains("sbx-1")));
    }
}
