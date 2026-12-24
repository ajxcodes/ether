use crate::domain::{EtherError, SandboxId, SandboxRecord};

pub trait SandboxStateRepository {
    fn load(&self, id: &SandboxId) -> Result<Option<SandboxRecord>, EtherError>;

    fn save(&mut self, record: &SandboxRecord) -> Result<(), EtherError>;

    fn remove(&mut self, id: &SandboxId) -> Result<(), EtherError>;

    fn list(&self) -> Result<Vec<SandboxRecord>, EtherError>;
}
