use crate::domain::{
    CacheInstance, CacheProvisionRequest, EcsClusterInstance, EcsLaunchRequest, EcsServiceInstance,
    EcsTaskDefinitionInstance, EcsTaskDefinitionRequest, EcsTaskInstance, EtherError,
    EventBusInstance, EventBusRequest, EventRuleInstance, EventRuleRequest, EventTargetInstance,
    EventTargetRequest, ExecuteSqlRequest, QueueInstance, QueueRequest, RdsInstance,
    RdsProvisionRequest, SecretInstance, SecretRequest, SubscriptionInstance, SubscriptionRequest,
    TopicInstance, TopicRequest,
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

    fn ensure_secret(
        &self,
        endpoint_url: &str,
        request: &SecretRequest,
    ) -> Result<SecretInstance, EtherError> {
        let _ = (endpoint_url, request);
        Err(EtherError::NotImplemented("ensure_secret".to_string()))
    }

    fn delete_secret(&self, endpoint_url: &str, name: &str) -> Result<bool, EtherError> {
        let _ = (endpoint_url, name);
        Err(EtherError::NotImplemented("delete_secret".to_string()))
    }

    fn ensure_queue(
        &self,
        endpoint_url: &str,
        request: &QueueRequest,
    ) -> Result<QueueInstance, EtherError> {
        let _ = (endpoint_url, request);
        Err(EtherError::NotImplemented("ensure_queue".to_string()))
    }

    fn delete_queue(&self, endpoint_url: &str, queue_url: &str) -> Result<bool, EtherError> {
        let _ = (endpoint_url, queue_url);
        Err(EtherError::NotImplemented("delete_queue".to_string()))
    }

    fn ensure_topic(
        &self,
        endpoint_url: &str,
        request: &TopicRequest,
    ) -> Result<TopicInstance, EtherError> {
        let _ = (endpoint_url, request);
        Err(EtherError::NotImplemented("ensure_topic".to_string()))
    }

    fn delete_topic(&self, endpoint_url: &str, topic_arn: &str) -> Result<bool, EtherError> {
        let _ = (endpoint_url, topic_arn);
        Err(EtherError::NotImplemented("delete_topic".to_string()))
    }

    fn ensure_subscription(
        &self,
        endpoint_url: &str,
        request: &SubscriptionRequest,
    ) -> Result<SubscriptionInstance, EtherError> {
        let _ = (endpoint_url, request);
        Err(EtherError::NotImplemented(
            "ensure_subscription".to_string(),
        ))
    }

    fn delete_subscription(
        &self,
        endpoint_url: &str,
        subscription_arn: &str,
    ) -> Result<bool, EtherError> {
        let _ = (endpoint_url, subscription_arn);
        Err(EtherError::NotImplemented(
            "delete_subscription".to_string(),
        ))
    }

    fn ensure_event_bus(
        &self,
        endpoint_url: &str,
        request: &EventBusRequest,
    ) -> Result<EventBusInstance, EtherError> {
        let _ = (endpoint_url, request);
        Err(EtherError::NotImplemented("ensure_event_bus".to_string()))
    }

    fn delete_event_bus(&self, endpoint_url: &str, name: &str) -> Result<bool, EtherError> {
        let _ = (endpoint_url, name);
        Err(EtherError::NotImplemented("delete_event_bus".to_string()))
    }

    fn ensure_event_rule(
        &self,
        endpoint_url: &str,
        request: &EventRuleRequest,
    ) -> Result<EventRuleInstance, EtherError> {
        let _ = (endpoint_url, request);
        Err(EtherError::NotImplemented("ensure_event_rule".to_string()))
    }

    fn delete_event_rule(
        &self,
        endpoint_url: &str,
        bus: &str,
        name: &str,
    ) -> Result<bool, EtherError> {
        let _ = (endpoint_url, bus, name);
        Err(EtherError::NotImplemented("delete_event_rule".to_string()))
    }

    fn ensure_event_target(
        &self,
        endpoint_url: &str,
        request: &EventTargetRequest,
    ) -> Result<EventTargetInstance, EtherError> {
        let _ = (endpoint_url, request);
        Err(EtherError::NotImplemented(
            "ensure_event_target".to_string(),
        ))
    }

    fn delete_event_target(
        &self,
        endpoint_url: &str,
        bus: &str,
        rule: &str,
        id: &str,
    ) -> Result<bool, EtherError> {
        let _ = (endpoint_url, bus, rule, id);
        Err(EtherError::NotImplemented(
            "delete_event_target".to_string(),
        ))
    }

    fn ensure_ecs_cluster(
        &self,
        endpoint_url: &str,
        cluster_name: &str,
    ) -> Result<EcsClusterInstance, EtherError> {
        let _ = (endpoint_url, cluster_name);
        Err(EtherError::NotImplemented("ensure_ecs_cluster".to_string()))
    }

    fn delete_ecs_cluster(
        &self,
        endpoint_url: &str,
        cluster_name: &str,
    ) -> Result<bool, EtherError> {
        let _ = (endpoint_url, cluster_name);
        Err(EtherError::NotImplemented("delete_ecs_cluster".to_string()))
    }

    fn ensure_ecs_task_definition(
        &self,
        endpoint_url: &str,
        request: &EcsTaskDefinitionRequest,
    ) -> Result<EcsTaskDefinitionInstance, EtherError> {
        let _ = (endpoint_url, request);
        Err(EtherError::NotImplemented(
            "ensure_ecs_task_definition".to_string(),
        ))
    }

    fn deregister_ecs_task_definition(
        &self,
        endpoint_url: &str,
        task_definition_arn: &str,
    ) -> Result<bool, EtherError> {
        let _ = (endpoint_url, task_definition_arn);
        Err(EtherError::NotImplemented(
            "deregister_ecs_task_definition".to_string(),
        ))
    }

    fn run_ecs_tasks(
        &self,
        endpoint_url: &str,
        request: &EcsLaunchRequest,
    ) -> Result<Vec<EcsTaskInstance>, EtherError> {
        let _ = (endpoint_url, request);
        Err(EtherError::NotImplemented("run_ecs_tasks".to_string()))
    }

    fn wait_until_ecs_tasks_running(
        &self,
        endpoint_url: &str,
        cluster: &str,
        task_arns: &[String],
        timeout_ms: u64,
    ) -> Result<Vec<EcsTaskInstance>, EtherError> {
        let _ = (endpoint_url, cluster, task_arns, timeout_ms);
        Err(EtherError::NotImplemented(
            "wait_until_ecs_tasks_running".to_string(),
        ))
    }

    fn ensure_ecs_service(
        &self,
        endpoint_url: &str,
        request: &EcsLaunchRequest,
    ) -> Result<EcsServiceInstance, EtherError> {
        let _ = (endpoint_url, request);
        Err(EtherError::NotImplemented("ensure_ecs_service".to_string()))
    }

    fn wait_until_ecs_service_ready(
        &self,
        endpoint_url: &str,
        cluster: &str,
        service_name: &str,
        task_definition_arn: &str,
        desired_count: u16,
        timeout_ms: u64,
    ) -> Result<(EcsServiceInstance, Vec<EcsTaskInstance>), EtherError> {
        let _ = (
            endpoint_url,
            cluster,
            service_name,
            task_definition_arn,
            desired_count,
            timeout_ms,
        );
        Err(EtherError::NotImplemented(
            "wait_until_ecs_service_ready".to_string(),
        ))
    }

    fn stop_ecs_task(
        &self,
        endpoint_url: &str,
        cluster: &str,
        task_arn: &str,
    ) -> Result<bool, EtherError> {
        let _ = (endpoint_url, cluster, task_arn);
        Err(EtherError::NotImplemented("stop_ecs_task".to_string()))
    }

    fn delete_ecs_service(
        &self,
        endpoint_url: &str,
        cluster: &str,
        service_name: &str,
    ) -> Result<bool, EtherError> {
        let _ = (endpoint_url, cluster, service_name);
        Err(EtherError::NotImplemented("delete_ecs_service".to_string()))
    }
}
