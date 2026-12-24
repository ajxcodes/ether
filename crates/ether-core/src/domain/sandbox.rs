use std::fmt;

use super::EtherError;

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SandboxId(String);

impl SandboxId {
    pub fn new(value: impl Into<String>) -> Result<Self, EtherError> {
        let value = value.into();
        if value.is_empty()
            || !value
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')
        {
            return Err(EtherError::InvalidSandboxId(value));
        }
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SandboxId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SandboxState {
    Defined,
    Running,
    Stopped,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxRecord {
    pub id: SandboxId,
    pub state: SandboxState,
}

impl SandboxRecord {
    pub fn new(id: SandboxId, state: SandboxState) -> Self {
        Self { id, state }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sandbox_id_rejects_empty_and_whitespace() {
        assert!(SandboxId::new("").is_err());
        assert!(SandboxId::new("   ").is_err());
        assert!(SandboxId::new("sbx 1").is_err());

        let id = SandboxId::new("sbx-1_ok").expect("valid sandbox id");
        assert_eq!(id.as_str(), "sbx-1_ok");
        assert_eq!(id.to_string(), "sbx-1_ok");
    }
}
