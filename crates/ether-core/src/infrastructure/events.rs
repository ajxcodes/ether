use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;

use serde::Serialize;

use crate::domain::{EtherError, LifecycleEvent};
use crate::ports::EventSink;

#[derive(Debug, Serialize)]
struct EventLine<'a> {
    schema_version: u32,
    sandbox_id: &'a str,
    kind: &'a str,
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
        let line = EventLine {
            schema_version: 1,
            sandbox_id: event.sandbox_id.as_str(),
            kind: event.kind.as_str(),
        };
        let serialized =
            serde_json::to_string(&line).map_err(|error| EtherError::Event(error.to_string()))?;

        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
            .map_err(|error| EtherError::Event(format!("{}: {error}", self.path.display())))?;

        file.write_all(serialized.as_bytes())
            .and_then(|_| file.write_all(b"\n"))
            .map_err(|error| EtherError::Event(error.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{LifecycleEventKind, SandboxId};

    #[test]
    fn appends_one_json_object_per_event() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join(".events.jsonl");
        let mut sink = JsonlEventSink::new(&path);
        let id = SandboxId::new("sbx-1").expect("valid sandbox id");

        sink.emit(&LifecycleEvent::new(
            id.clone(),
            LifecycleEventKind::UpRequested,
        ))
        .expect("emit requested");
        sink.emit(&LifecycleEvent::new(id, LifecycleEventKind::UpCompleted))
            .expect("emit completed");

        let contents = std::fs::read_to_string(&path).expect("read events file");
        assert_eq!(
            contents,
            "{\"schema_version\":1,\"sandbox_id\":\"sbx-1\",\"kind\":\"up_requested\"}\n{\"schema_version\":1,\"sandbox_id\":\"sbx-1\",\"kind\":\"up_completed\"}\n"
        );
    }
}
