use crate::domain::{
    CacheInstance, CacheProvisionRequest, EtherError, ExecuteSqlRequest, RdsInstance,
    RdsProvisionRequest,
};

pub trait CloudProvisioner: Send + Sync {
    fn probe_health(&self, endpoint_url: &str) -> Result<bool, EtherError>;

    fn wait_until_ready(&self, endpoint_url: &str, timeout_ms: u64) -> Result<(), EtherError>;

    fn ensure_bucket(&self, endpoint_url: &str, bucket: &str) -> Result<(), EtherError>;

    fn ensure_table(&self, endpoint_url: &str, table: &str) -> Result<(), EtherError>;

    fn ensure_db_instance(
        &self,
        endpoint_url: &str,
        request: &RdsProvisionRequest,
    ) -> Result<RdsInstance, EtherError> {
        let _ = (endpoint_url, request);
        Err(EtherError::NotImplemented("ensure_db_instance".to_string()))
    }

    fn wait_until_db_available(
        &self,
        endpoint_url: &str,
        request: &RdsProvisionRequest,
    ) -> Result<RdsInstance, EtherError> {
        let _ = (endpoint_url, request);
        Err(EtherError::NotImplemented(
            "wait_until_db_available".to_string(),
        ))
    }

    fn describe_db_instance(
        &self,
        endpoint_url: &str,
        identifier: &str,
    ) -> Result<Option<RdsInstance>, EtherError> {
        let _ = (endpoint_url, identifier);
        Err(EtherError::NotImplemented(
            "describe_db_instance".to_string(),
        ))
    }

    fn delete_db_instance(&self, endpoint_url: &str, identifier: &str) -> Result<bool, EtherError> {
        let _ = (endpoint_url, identifier);
        Err(EtherError::NotImplemented("delete_db_instance".to_string()))
    }

    fn execute_db_sql(
        &self,
        endpoint_url: &str,
        request: &ExecuteSqlRequest,
    ) -> Result<(), EtherError> {
        let _ = (endpoint_url, request);
        Err(EtherError::NotImplemented("execute_db_sql".to_string()))
    }

    fn execute_db_sql_with_credentials(
        &self,
        endpoint_url: &str,
        request: &ExecuteSqlRequest,
        _username: &str,
        _password: &str,
    ) -> Result<(), EtherError> {
        self.execute_db_sql(endpoint_url, request)
    }

    fn ensure_cache_instance(
        &self,
        endpoint_url: &str,
        request: &CacheProvisionRequest,
    ) -> Result<CacheInstance, EtherError> {
        let _ = (endpoint_url, request);
        Err(EtherError::NotImplemented(
            "ensure_cache_instance".to_string(),
        ))
    }

    fn wait_until_cache_available(
        &self,
        endpoint_url: &str,
        request: &CacheProvisionRequest,
    ) -> Result<CacheInstance, EtherError> {
        let _ = (endpoint_url, request);
        Err(EtherError::NotImplemented(
            "wait_until_cache_available".to_string(),
        ))
    }

    fn describe_cache_instance(
        &self,
        endpoint_url: &str,
        identifier: &str,
    ) -> Result<Option<CacheInstance>, EtherError> {
        let _ = (endpoint_url, identifier);
        Err(EtherError::NotImplemented(
            "describe_cache_instance".to_string(),
        ))
    }

    fn delete_cache_instance(
        &self,
        endpoint_url: &str,
        identifier: &str,
    ) -> Result<bool, EtherError> {
        let _ = (endpoint_url, identifier);
        Err(EtherError::NotImplemented(
            "delete_cache_instance".to_string(),
        ))
    }
}
