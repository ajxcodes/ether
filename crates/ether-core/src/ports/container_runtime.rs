use std::collections::BTreeMap;

use crate::domain::{
    ContainerInstance, ContainerSpec, ContainerStatus, EtherError, ImageInfo, Manifest, NetworkId,
    PruneReport, RuntimeCapabilities, RuntimeHealthReport, SandboxId, SandboxRecord,
};

#[async_trait::async_trait]
pub trait ContainerRuntime: Send + Sync {
    fn capabilities(&self) -> Result<RuntimeCapabilities, EtherError>;

    fn up(&mut self, manifest: &Manifest) -> Result<SandboxRecord, EtherError>;

    fn down(&mut self, id: &SandboxId) -> Result<SandboxRecord, EtherError>;

    fn list(&self) -> Result<Vec<SandboxRecord>, EtherError>;

    fn prune(&mut self) -> Result<PruneReport, EtherError>;

    async fn probe_health(&self) -> Result<RuntimeHealthReport, EtherError>;

    async fn ensure_image(&self, image: &str) -> Result<ImageInfo, EtherError>;

    async fn ensure_network(
        &self,
        name: &str,
        labels: &BTreeMap<String, String>,
    ) -> Result<NetworkId, EtherError>;

    async fn start_container(&self, spec: &ContainerSpec) -> Result<ContainerInstance, EtherError>;

    async fn inspect_container(
        &self,
        name_or_id: &str,
    ) -> Result<Option<ContainerStatus>, EtherError>;

    async fn stop_and_remove_container(&self, name_or_id: &str) -> Result<(), EtherError>;

    async fn prune_by_label(&self, label_filter: &str) -> Result<PruneReport, EtherError>;
}
