use crate::domain::EtherError;

pub trait CloudProvisioner: Send + Sync {
    fn probe_health(&self, endpoint_url: &str) -> Result<bool, EtherError>;

    fn wait_until_ready(&self, endpoint_url: &str, timeout_ms: u64) -> Result<(), EtherError>;

    fn ensure_bucket(&self, endpoint_url: &str, bucket: &str) -> Result<(), EtherError>;

    fn ensure_table(&self, endpoint_url: &str, table: &str) -> Result<(), EtherError>;
}
