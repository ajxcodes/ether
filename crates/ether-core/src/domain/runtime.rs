use super::{EtherError, SandboxId};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeCapabilities {
    backend: String,
    version: Option<String>,
    worktree_support: bool,
}

impl RuntimeCapabilities {
    pub fn new(
        backend: impl Into<String>,
        version: Option<String>,
        worktree_support: bool,
    ) -> Result<Self, EtherError> {
        let backend = backend.into().trim().to_string();
        if backend.is_empty() {
            return Err(EtherError::Runtime(
                "runtime backend name must not be empty".to_string(),
            ));
        }
        Ok(Self {
            backend,
            version,
            worktree_support,
        })
    }

    pub fn backend(&self) -> &str {
        &self.backend
    }

    pub fn version(&self) -> Option<&str> {
        self.version.as_deref()
    }

    pub fn worktree_support(&self) -> bool {
        self.worktree_support
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PruneReport {
    pub removed: Vec<SandboxId>,
}

impl PruneReport {
    pub fn new(removed: Vec<SandboxId>) -> Self {
        Self { removed }
    }
}
