use std::path::{Path, PathBuf};

use crate::domain::SandboxId;

pub fn sandbox_state_path(root: &Path, id: &SandboxId) -> PathBuf {
    root.join(".ether")
        .join("sandboxes")
        .join(format!("{}.json", id.as_str()))
}

pub fn sandbox_events_path(root: &Path, id: &SandboxId) -> PathBuf {
    root.join(".ether")
        .join("sandboxes")
        .join(format!("{}.events.jsonl", id.as_str()))
}
