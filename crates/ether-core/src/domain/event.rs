use super::SandboxId;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LifecycleEventKind {
    UpRequested,
    UpCompleted,
    DownCompleted,
    Pruned,
}

impl LifecycleEventKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::UpRequested => "up_requested",
            Self::UpCompleted => "up_completed",
            Self::DownCompleted => "down_completed",
            Self::Pruned => "pruned",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LifecycleEvent {
    pub sandbox_id: SandboxId,
    pub kind: LifecycleEventKind,
}

impl LifecycleEvent {
    pub fn new(sandbox_id: SandboxId, kind: LifecycleEventKind) -> Self {
        Self { sandbox_id, kind }
    }
}
