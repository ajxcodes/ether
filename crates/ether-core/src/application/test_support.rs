use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crate::domain::{
    ContainerInstance, ContainerSpec, ContainerStatus, EtherError, ImageInfo, LifecycleEvent,
    LifecycleEventKind, Manifest, NetworkId, PruneReport, RuntimeCapabilities, RuntimeHealthReport,
    RuntimeStatus, SandboxId, SandboxRecord, SandboxState,
};
use crate::ports::{ContainerRuntime, EventSink, SandboxStateRepository, WorkspaceFiles};

#[derive(Debug, Clone, Default)]
pub struct CallLog {
    calls: Arc<Mutex<Vec<String>>>,
}

impl CallLog {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&self, call: impl Into<String>) {
        self.calls
            .lock()
            .expect("call log mutex poisoned")
            .push(call.into());
    }

    pub fn snapshot(&self) -> Vec<String> {
        self.calls.lock().expect("call log mutex poisoned").clone()
    }
}

pub struct RecordingRuntime {
    calls: CallLog,
    capabilities: RuntimeCapabilities,
    up_record: SandboxRecord,
    down_record: SandboxRecord,
    prune_report: PruneReport,
    health: RuntimeHealthReport,
}

impl RecordingRuntime {
    pub fn new(calls: CallLog) -> Self {
        let id = SandboxId::new("sbx-1").expect("valid default sandbox id");
        let health = RuntimeHealthReport::new(
            RuntimeStatus::Ok,
            "fake-runtime",
            Some("1.2.3".to_string()),
            Some("/tmp/fake-runtime.sock".to_string()),
            true,
            "x86_64",
            "linux",
            Vec::new(),
        )
        .expect("valid default runtime health");
        Self {
            calls,
            capabilities: RuntimeCapabilities::new("fake-runtime", Some("1.2.3".to_string()), true)
                .expect("valid default capabilities"),
            up_record: SandboxRecord::new(id.clone(), SandboxState::Running),
            down_record: SandboxRecord::new(id.clone(), SandboxState::Stopped),
            prune_report: PruneReport::new(vec![id]),
            health,
        }
    }
}

#[async_trait::async_trait]
impl ContainerRuntime for RecordingRuntime {
    fn capabilities(&self) -> Result<RuntimeCapabilities, EtherError> {
        Ok(self.capabilities.clone())
    }

    fn up(&mut self, manifest: &Manifest) -> Result<SandboxRecord, EtherError> {
        self.calls.push("runtime.up");
        if self.up_record.id.as_str() != manifest.name() {
            let id = SandboxId::new(manifest.name())?;
            return Ok(SandboxRecord::new(id, self.up_record.state));
        }
        Ok(self.up_record.clone())
    }

    fn down(&mut self, _id: &SandboxId) -> Result<SandboxRecord, EtherError> {
        self.calls.push("runtime.down");
        Ok(self.down_record.clone())
    }

    fn list(&self) -> Result<Vec<SandboxRecord>, EtherError> {
        Ok(vec![self.up_record.clone()])
    }

    fn prune(&mut self) -> Result<PruneReport, EtherError> {
        self.calls.push("runtime.prune");
        Ok(self.prune_report.clone())
    }

    async fn probe_health(&self) -> Result<RuntimeHealthReport, EtherError> {
        self.calls.push("runtime.probe_health");
        Ok(self.health.clone())
    }

    async fn ensure_image(&self, image: &str) -> Result<ImageInfo, EtherError> {
        self.calls.push("runtime.ensure_image");
        Ok(ImageInfo::new(image, Some("fake-image-id".to_string())))
    }

    async fn ensure_network(
        &self,
        _name: &str,
        _labels: &std::collections::BTreeMap<String, String>,
    ) -> Result<NetworkId, EtherError> {
        self.calls.push("runtime.ensure_network");
        NetworkId::new("fake-network-id")
    }

    async fn start_container(&self, spec: &ContainerSpec) -> Result<ContainerInstance, EtherError> {
        self.calls.push("runtime.start_container");
        Ok(ContainerInstance::new(
            "fake-container-id",
            spec.name.clone(),
            spec.image.clone(),
        ))
    }

    async fn inspect_container(
        &self,
        name_or_id: &str,
    ) -> Result<Option<ContainerStatus>, EtherError> {
        self.calls.push("runtime.inspect_container");
        Ok(Some(ContainerStatus::new(
            "fake-container-id",
            name_or_id,
            true,
            "running",
            None,
        )))
    }

    async fn stop_and_remove_container(&self, _name_or_id: &str) -> Result<(), EtherError> {
        self.calls.push("runtime.stop_and_remove_container");
        Ok(())
    }

    async fn prune_by_label(&self, _label_filter: &str) -> Result<PruneReport, EtherError> {
        self.calls.push("runtime.prune_by_label");
        Ok(self.prune_report.clone())
    }
}

pub struct RecordingRepository {
    calls: CallLog,
    records: Vec<SandboxRecord>,
}

impl RecordingRepository {
    pub fn new(calls: CallLog) -> Self {
        Self {
            calls,
            records: Vec::new(),
        }
    }

    pub fn with_records(mut self, records: Vec<SandboxRecord>) -> Self {
        self.records = records;
        self
    }
}

impl SandboxStateRepository for RecordingRepository {
    fn load(&self, id: &SandboxId) -> Result<Option<SandboxRecord>, EtherError> {
        Ok(self.records.iter().find(|record| &record.id == id).cloned())
    }

    fn save(&mut self, record: &SandboxRecord) -> Result<(), EtherError> {
        self.calls.push("repo.save");
        self.records.retain(|existing| existing.id != record.id);
        self.records.push(record.clone());
        Ok(())
    }

    fn remove(&mut self, id: &SandboxId) -> Result<(), EtherError> {
        self.calls.push(format!("repo.remove:{}", id.as_str()));
        self.records.retain(|record| &record.id != id);
        Ok(())
    }

    fn list(&self) -> Result<Vec<SandboxRecord>, EtherError> {
        Ok(self.records.clone())
    }
}

pub struct RecordingEventSink {
    calls: CallLog,
}

impl RecordingEventSink {
    pub fn new(calls: CallLog) -> Self {
        Self { calls }
    }
}

impl EventSink for RecordingEventSink {
    fn emit(&mut self, event: &LifecycleEvent) -> Result<(), EtherError> {
        let call = if event.kind == LifecycleEventKind::Pruned {
            format!("events.emit:pruned:{}", event.sandbox_id.as_str())
        } else {
            format!("events.emit:{}", event.kind.as_str())
        };
        self.calls.push(call);
        Ok(())
    }
}

#[derive(Debug, Default, Clone)]
pub struct InMemoryWorkspaceFiles {
    files: BTreeMap<PathBuf, String>,
}

impl InMemoryWorkspaceFiles {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert_text(&mut self, path: PathBuf, contents: &str) {
        self.files.insert(path, contents.to_string());
    }

    pub fn text(&self, path: &Path) -> Option<String> {
        self.files.get(path).cloned()
    }
}

impl WorkspaceFiles for InMemoryWorkspaceFiles {
    fn read_file(&self, path: &Path) -> Result<Option<String>, EtherError> {
        Ok(self.files.get(path).cloned())
    }

    fn write_file(&mut self, path: &Path, content: &str) -> Result<(), EtherError> {
        self.files.insert(path.to_path_buf(), content.to_string());
        Ok(())
    }
}
