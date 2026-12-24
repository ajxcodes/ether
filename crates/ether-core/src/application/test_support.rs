use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crate::domain::{
    ContainerInstance, ContainerSpec, ContainerStatus, EtherError, ImageInfo, LifecycleEvent,
    LifecycleEventKind, NestedContainerSupport, NetworkId, PruneReport, RuntimeCapabilities,
    RuntimeHealthReport, RuntimeSocketMount, RuntimeStatus, SandboxId, SandboxRecord,
    MINISTACK_SOCKET_TARGET,
};
use crate::ports::{
    Clock, CloudProvisioner, ContainerRuntime, EventSink, SandboxStateRepository, WorkspaceFiles,
};

pub fn block_on<F: std::future::Future>(future: F) -> F::Output {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .expect("current-thread runtime")
        .block_on(future)
}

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

#[derive(Debug, Clone)]
enum NestedSupportFixture {
    Supported(RuntimeSocketMount),
    Unsupported(String),
    SocketPermissionDenied(String),
    Runtime(String),
}

pub struct RecordingRuntime {
    calls: CallLog,
    capabilities: RuntimeCapabilities,
    health: RuntimeHealthReport,
    network_id: NetworkId,
    inspect_status: Option<ContainerStatus>,
    list_statuses: Vec<ContainerStatus>,
    prune_report: PruneReport,
    prune_network_ids: Vec<NetworkId>,
    nested_support: NestedSupportFixture,
    captured_spec: Arc<Mutex<Option<ContainerSpec>>>,
    captured_network_labels: Arc<Mutex<Option<BTreeMap<String, String>>>>,
}

impl RecordingRuntime {
    pub fn new(calls: CallLog) -> Self {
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
            health,
            network_id: NetworkId::new("fake-network-id").expect("valid network id"),
            inspect_status: None,
            list_statuses: Vec::new(),
            prune_report: PruneReport::new(Vec::new()),
            prune_network_ids: Vec::new(),
            nested_support: NestedSupportFixture::Supported(
                RuntimeSocketMount::new("/tmp/fake-runtime.sock", MINISTACK_SOCKET_TARGET, false)
                    .expect("valid default nested socket mount"),
            ),
            captured_spec: Arc::new(Mutex::new(None)),
            captured_network_labels: Arc::new(Mutex::new(None)),
        }
    }

    pub fn with_nested_mount(mut self, mount: RuntimeSocketMount) -> Self {
        self.nested_support = NestedSupportFixture::Supported(mount);
        self
    }

    pub fn with_unsupported_nested(mut self, warning: impl Into<String>) -> Self {
        self.nested_support = NestedSupportFixture::Unsupported(warning.into());
        self
    }

    pub fn with_nested_error(mut self, error: EtherError) -> Self {
        self.nested_support = match error {
            EtherError::SocketPermissionDenied(detail) => {
                NestedSupportFixture::SocketPermissionDenied(detail)
            }
            other => NestedSupportFixture::Runtime(other.to_string()),
        };
        self
    }

    pub fn with_inspect(mut self, status: Option<ContainerStatus>) -> Self {
        self.inspect_status = status;
        self
    }

    pub fn with_list_containers(mut self, statuses: Vec<ContainerStatus>) -> Self {
        self.list_statuses = statuses;
        self
    }

    pub fn with_prune_report(mut self, report: PruneReport) -> Self {
        self.prune_report = report;
        self
    }

    pub fn with_prune_networks(mut self, networks: Vec<NetworkId>) -> Self {
        self.prune_network_ids = networks;
        self
    }

    pub fn captured_spec(&self) -> Option<ContainerSpec> {
        self.captured_spec
            .lock()
            .expect("spec mutex poisoned")
            .clone()
    }

    pub fn captured_network_labels(&self) -> Option<BTreeMap<String, String>> {
        self.captured_network_labels
            .lock()
            .expect("network labels mutex poisoned")
            .clone()
    }
}

#[async_trait::async_trait]
impl ContainerRuntime for RecordingRuntime {
    fn capabilities(&self) -> Result<RuntimeCapabilities, EtherError> {
        Ok(self.capabilities.clone())
    }

    async fn probe_health(&self) -> Result<RuntimeHealthReport, EtherError> {
        self.calls.push("runtime.probe_health");
        Ok(self.health.clone())
    }

    fn nested_container_support(&self) -> Result<NestedContainerSupport, EtherError> {
        match &self.nested_support {
            NestedSupportFixture::Supported(mount) => {
                Ok(NestedContainerSupport::Supported(mount.clone()))
            }
            NestedSupportFixture::Unsupported(warning) => {
                Ok(NestedContainerSupport::unsupported(warning.clone()))
            }
            NestedSupportFixture::SocketPermissionDenied(detail) => {
                Err(EtherError::SocketPermissionDenied(detail.clone()))
            }
            NestedSupportFixture::Runtime(detail) => Err(EtherError::Runtime(detail.clone())),
        }
    }

    async fn ensure_image(&self, image: &str) -> Result<ImageInfo, EtherError> {
        self.calls.push(format!("runtime.ensure_image:{image}"));
        Ok(ImageInfo::new(image, Some("fake-image-id".to_string())))
    }

    async fn ensure_network(
        &self,
        name: &str,
        labels: &BTreeMap<String, String>,
    ) -> Result<NetworkId, EtherError> {
        self.calls.push(format!("runtime.ensure_network:{name}"));
        *self
            .captured_network_labels
            .lock()
            .expect("network labels mutex poisoned") = Some(labels.clone());
        Ok(self.network_id.clone())
    }

    async fn remove_network(&self, name: &str) -> Result<(), EtherError> {
        self.calls.push(format!("runtime.remove_network:{name}"));
        Ok(())
    }

    async fn start_container(&self, spec: &ContainerSpec) -> Result<ContainerInstance, EtherError> {
        self.calls
            .push(format!("runtime.start_container:{}", spec.name));
        *self.captured_spec.lock().expect("spec mutex poisoned") = Some(spec.clone());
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
        self.calls
            .push(format!("runtime.inspect_container:{name_or_id}"));
        Ok(self.inspect_status.clone())
    }

    async fn list_containers(&self) -> Result<Vec<ContainerStatus>, EtherError> {
        self.calls.push("runtime.list_containers");
        Ok(self.list_statuses.clone())
    }

    async fn stop_and_remove_container(&self, name_or_id: &str) -> Result<(), EtherError> {
        self.calls
            .push(format!("runtime.stop_and_remove_container:{name_or_id}"));
        Ok(())
    }

    async fn prune_by_label(&self, label_filter: &str) -> Result<PruneReport, EtherError> {
        self.calls
            .push(format!("runtime.prune_by_label:{label_filter}"));
        Ok(self.prune_report.clone())
    }

    async fn prune_networks_by_label(
        &self,
        label_filter: &str,
    ) -> Result<Vec<NetworkId>, EtherError> {
        self.calls
            .push(format!("runtime.prune_networks_by_label:{label_filter}"));
        Ok(self.prune_network_ids.clone())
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
    events: Arc<Mutex<Vec<LifecycleEvent>>>,
}

impl RecordingEventSink {
    pub fn new(calls: CallLog) -> Self {
        Self {
            calls,
            events: Arc::new(Mutex::new(Vec::new())),
        }
    }

    pub fn events(&self) -> Vec<LifecycleEvent> {
        self.events.lock().expect("events mutex poisoned").clone()
    }
}

impl EventSink for RecordingEventSink {
    fn emit(&mut self, event: &LifecycleEvent) -> Result<(), EtherError> {
        self.events
            .lock()
            .expect("events mutex poisoned")
            .push(event.clone());
        let call = if event.kind == LifecycleEventKind::SandboxPruned {
            format!("events.emit:SANDBOX_PRUNED:{}", event.sandbox_id.as_str())
        } else {
            format!("events.emit:{}", event.kind.as_str())
        };
        self.calls.push(call);
        Ok(())
    }
}

pub struct RecordingCloudProvisioner {
    calls: CallLog,
    healthy: bool,
    ready_error: Option<String>,
    failing_bucket: Option<String>,
    failing_table: Option<String>,
}

impl RecordingCloudProvisioner {
    pub fn new(calls: CallLog) -> Self {
        Self {
            calls,
            healthy: true,
            ready_error: None,
            failing_bucket: None,
            failing_table: None,
        }
    }

    pub fn with_healthy(mut self, healthy: bool) -> Self {
        self.healthy = healthy;
        self
    }

    pub fn with_ready_error(mut self, error: impl Into<String>) -> Self {
        self.ready_error = Some(error.into());
        self
    }

    pub fn with_failing_bucket(mut self, bucket: impl Into<String>) -> Self {
        self.failing_bucket = Some(bucket.into());
        self
    }

    pub fn with_failing_table(mut self, table: impl Into<String>) -> Self {
        self.failing_table = Some(table.into());
        self
    }
}

impl CloudProvisioner for RecordingCloudProvisioner {
    fn probe_health(&self, endpoint_url: &str) -> Result<bool, EtherError> {
        self.calls
            .push(format!("cloud.probe_health:{endpoint_url}"));
        Ok(self.healthy)
    }

    fn wait_until_ready(&self, endpoint_url: &str, _timeout_ms: u64) -> Result<(), EtherError> {
        self.calls
            .push(format!("cloud.wait_until_ready:{endpoint_url}"));
        match &self.ready_error {
            Some(error) => Err(EtherError::Runtime(error.clone())),
            None => Ok(()),
        }
    }

    fn ensure_bucket(&self, endpoint_url: &str, bucket: &str) -> Result<(), EtherError> {
        self.calls.push(format!("cloud.ensure_bucket:{bucket}"));
        let _ = endpoint_url;
        if self.failing_bucket.as_deref() == Some(bucket) {
            return Err(EtherError::Runtime(format!(
                "bucket seeding failed: {bucket}"
            )));
        }
        Ok(())
    }

    fn ensure_table(&self, endpoint_url: &str, table: &str) -> Result<(), EtherError> {
        self.calls.push(format!("cloud.ensure_table:{table}"));
        let _ = endpoint_url;
        if self.failing_table.as_deref() == Some(table) {
            return Err(EtherError::Runtime(format!(
                "table seeding failed: {table}"
            )));
        }
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct FixedClock {
    millis: Arc<Mutex<u64>>,
}

impl FixedClock {
    pub fn new(unix_millis: u64) -> Self {
        Self {
            millis: Arc::new(Mutex::new(unix_millis)),
        }
    }

    pub fn advance_millis(&self, delta: u64) {
        let mut guard = self.millis.lock().expect("clock mutex poisoned");
        *guard += delta;
    }

    pub fn advance_secs(&self, delta: u64) {
        self.advance_millis(delta * 1000);
    }
}

impl Clock for FixedClock {
    fn now_unix_millis(&self) -> u64 {
        *self.millis.lock().expect("clock mutex poisoned")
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
