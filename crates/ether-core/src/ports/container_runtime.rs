use crate::domain::{
    EtherError, Manifest, PruneReport, RuntimeCapabilities, SandboxId, SandboxRecord,
};

pub trait ContainerRuntime {
    fn capabilities(&self) -> Result<RuntimeCapabilities, EtherError>;

    fn up(&mut self, manifest: &Manifest) -> Result<SandboxRecord, EtherError>;

    fn down(&mut self, id: &SandboxId) -> Result<SandboxRecord, EtherError>;

    fn list(&self) -> Result<Vec<SandboxRecord>, EtherError>;

    fn prune(&mut self) -> Result<PruneReport, EtherError>;
}
