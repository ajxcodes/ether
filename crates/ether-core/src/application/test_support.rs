use std::cell::RefCell;
use std::rc::Rc;

use crate::domain::{
    EtherError, LifecycleEvent, LifecycleEventKind, Manifest, PruneReport, RuntimeCapabilities,
    SandboxId, SandboxRecord, SandboxState,
};
use crate::ports::{ContainerRuntime, EventSink, SandboxStateRepository};

#[derive(Debug, Clone, Default)]
pub struct CallLog {
    calls: Rc<RefCell<Vec<String>>>,
}

impl CallLog {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&self, call: impl Into<String>) {
        self.calls.borrow_mut().push(call.into());
    }

    pub fn snapshot(&self) -> Vec<String> {
        self.calls.borrow().clone()
    }
}

pub struct RecordingRuntime {
    calls: CallLog,
    capabilities: RuntimeCapabilities,
    up_record: SandboxRecord,
    down_record: SandboxRecord,
    prune_report: PruneReport,
}

impl RecordingRuntime {
    pub fn new(calls: CallLog) -> Self {
        let id = SandboxId::new("sbx-1").expect("valid default sandbox id");
        Self {
            calls,
            capabilities: RuntimeCapabilities::new("fake-runtime", Some("1.2.3".to_string()), true)
                .expect("valid default capabilities"),
            up_record: SandboxRecord::new(id.clone(), SandboxState::Running),
            down_record: SandboxRecord::new(id.clone(), SandboxState::Stopped),
            prune_report: PruneReport::new(vec![id]),
        }
    }
}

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
