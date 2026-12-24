use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::domain::{EtherError, LifecycleEvent};
use crate::infrastructure::state_paths::sandbox_events_path;
use crate::ports::EventSink;

#[derive(Debug, Serialize)]
struct EventLine<'a> {
    schema_version: u32,
    sandbox_id: &'a str,
    kind: &'a str,
    timestamp: &'a str,
    duration_ms: Option<u64>,
    detail: Option<&'a str>,
}

fn append_event(path: &Path, event: &LifecycleEvent) -> Result<(), EtherError> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .map_err(|error| EtherError::Event(format!("{}: {error}", parent.display())))?;
        }
    }
    let line = EventLine {
        schema_version: 1,
        sandbox_id: event.sandbox_id.as_str(),
        kind: event.kind.as_str(),
        timestamp: &event.timestamp,
        duration_ms: event.duration_ms,
        detail: event.detail.as_deref(),
    };
    let serialized =
        serde_json::to_string(&line).map_err(|error| EtherError::Event(error.to_string()))?;

    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|error| EtherError::Event(format!("{}: {error}", path.display())))?;

    file.write_all(serialized.as_bytes())
        .and_then(|_| file.write_all(b"\n"))
        .map_err(|error| EtherError::Event(error.to_string()))
}

pub struct JsonlEventSink {
    path: PathBuf,
}

impl JsonlEventSink {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }
}

impl EventSink for JsonlEventSink {
    fn emit(&mut self, event: &LifecycleEvent) -> Result<(), EtherError> {
        append_event(&self.path, event)
    }
}

pub struct JsonlSandboxEventSink {
    root: PathBuf,
}

impl JsonlSandboxEventSink {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }
}

impl EventSink for JsonlSandboxEventSink {
    fn emit(&mut self, event: &LifecycleEvent) -> Result<(), EtherError> {
        let path = sandbox_events_path(&self.root, &event.sandbox_id);
        append_event(&path, event)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{LifecycleEventKind, SandboxId};

    #[test]
    fn event_sink_routes_append_only_jsonl_by_sandbox_with_timestamps_and_durations() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut sink = JsonlSandboxEventSink::new(dir.path());
        let sbx_1 = SandboxId::new("sbx-1").expect("valid sandbox id");
        let sbx_2 = SandboxId::new("sbx-2").expect("valid sandbox id");

        let initialized = LifecycleEvent::new(
            sbx_1.clone(),
            LifecycleEventKind::SandboxInitialized,
            "2023-11-14T22:13:20.123Z",
        )
        .with_duration_ms(0);
        sink.emit(&initialized).expect("emit initialized");

        let first_path = dir.path().join(".ether/sandboxes/sbx-1.events.jsonl");
        let first_contents = fs::read_to_string(&first_path).expect("read events file");
        assert_eq!(
            first_contents,
            "{\"schema_version\":1,\"sandbox_id\":\"sbx-1\",\"kind\":\"SANDBOX_INITIALIZED\",\"timestamp\":\"2023-11-14T22:13:20.123Z\",\"duration_ms\":0,\"detail\":null}\n"
        );

        let stopped = LifecycleEvent::new(
            sbx_1.clone(),
            LifecycleEventKind::SandboxStopped,
            "2023-11-14T22:13:20.165Z",
        )
        .with_duration_ms(42)
        .with_detail("down requested");
        sink.emit(&stopped).expect("emit stopped");

        let second_path = dir.path().join(".ether/sandboxes/sbx-2.events.jsonl");
        sink.emit(&LifecycleEvent::new(
            sbx_2.clone(),
            LifecycleEventKind::SandboxPruned,
            "2023-11-14T22:13:20.200Z",
        ))
        .expect("emit pruned");

        let updated_contents = fs::read_to_string(&first_path).expect("read events file");
        assert!(updated_contents.starts_with(&first_contents));
        assert_eq!(
            updated_contents,
            format!(
                "{first_contents}{}\n",
                "{\"schema_version\":1,\"sandbox_id\":\"sbx-1\",\"kind\":\"SANDBOX_STOPPED\",\"timestamp\":\"2023-11-14T22:13:20.165Z\",\"duration_ms\":42,\"detail\":\"down requested\"}"
            )
        );

        let sbx_2_contents = fs::read_to_string(&second_path).expect("read sbx-2 events");
        assert_eq!(
            sbx_2_contents,
            "{\"schema_version\":1,\"sandbox_id\":\"sbx-2\",\"kind\":\"SANDBOX_PRUNED\",\"timestamp\":\"2023-11-14T22:13:20.200Z\",\"duration_ms\":null,\"detail\":null}\n"
        );
    }
}
