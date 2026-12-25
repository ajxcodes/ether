use std::collections::BTreeMap;

use crate::domain::{
    ContainerInstance, ContainerSpec, ContainerStatus, EtherError, ImageInfo,
    NestedContainerSupport, NetworkId, NetworkStatus, PruneReport, RuntimeCapabilities,
    RuntimeHealthReport, VolumeStatus,
};

#[async_trait::async_trait]
pub trait ContainerRuntime: Send + Sync {
    fn capabilities(&self) -> Result<RuntimeCapabilities, EtherError>;

    async fn probe_health(&self) -> Result<RuntimeHealthReport, EtherError>;

    fn nested_container_support(&self) -> Result<NestedContainerSupport, EtherError> {
        Ok(NestedContainerSupport::unsupported(
            "runtime does not support nested containers; starting MiniStack without a mounted runtime socket",
        ))
    }

    async fn ensure_image(&self, image: &str) -> Result<ImageInfo, EtherError>;

    async fn prepare_database_image(
        &self,
        _engine: &str,
        _engine_version: &str,
        _extensions: &[String],
    ) -> Result<(), EtherError> {
        Ok(())
    }

    async fn ensure_network(
        &self,
        name: &str,
        labels: &BTreeMap<String, String>,
    ) -> Result<NetworkId, EtherError>;

    async fn remove_network(&self, name: &str) -> Result<(), EtherError>;

    async fn start_container(&self, spec: &ContainerSpec) -> Result<ContainerInstance, EtherError>;

    async fn inspect_container(
        &self,
        name_or_id: &str,
    ) -> Result<Option<ContainerStatus>, EtherError>;

    async fn list_containers(&self) -> Result<Vec<ContainerStatus>, EtherError>;

    async fn stop_and_remove_container(&self, name_or_id: &str) -> Result<(), EtherError>;

    async fn prune_by_label(&self, label_filter: &str) -> Result<PruneReport, EtherError>;

    async fn prune_networks_by_label(
        &self,
        label_filter: &str,
    ) -> Result<Vec<NetworkId>, EtherError>;

    async fn list_networks(&self) -> Result<Vec<NetworkStatus>, EtherError> {
        Ok(Vec::new())
    }

    async fn list_volumes(&self) -> Result<Vec<VolumeStatus>, EtherError> {
        Ok(Vec::new())
    }

    async fn remove_volume(&self, _name: &str) -> Result<(), EtherError> {
        Ok(())
    }
}
