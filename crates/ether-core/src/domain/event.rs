use super::SandboxId;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LifecycleEventKind {
    SandboxInitialized,
    ImageVerified,
    ContainerStarted,
    HealthcheckPassed,
    DatabaseProvisioned,
    CacheProvisioned,
    SeedCompleted,
    ResourcesProvisioned,
    EcsProvisioned,
    OpensearchProvisioned,
    LambdaProvisioned,
    ApiGatewayProvisioned,
    ApiGatewayCleaned,
    LambdaCleaned,
    OpensearchCleaned,
    EcsCleaned,
    ResourcesCleaned,
    CacheCleaned,
    DatabaseCleaned,
    NestedCleanupVerified,
    SandboxStopped,
    SandboxPruned,
    SandboxError,
}

impl LifecycleEventKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SandboxInitialized => "SANDBOX_INITIALIZED",
            Self::ImageVerified => "IMAGE_VERIFIED",
            Self::ContainerStarted => "CONTAINER_STARTED",
            Self::HealthcheckPassed => "HEALTHCHECK_PASSED",
            Self::DatabaseProvisioned => "DATABASE_PROVISIONED",
            Self::CacheProvisioned => "CACHE_PROVISIONED",
            Self::SeedCompleted => "SEED_COMPLETED",
            Self::ResourcesProvisioned => "RESOURCES_PROVISIONED",
            Self::EcsProvisioned => "ECS_PROVISIONED",
            Self::OpensearchProvisioned => "OPENSEARCH_PROVISIONED",
            Self::LambdaProvisioned => "LAMBDA_PROVISIONED",
            Self::ApiGatewayProvisioned => "API_GATEWAY_PROVISIONED",
            Self::ApiGatewayCleaned => "API_GATEWAY_CLEANED",
            Self::LambdaCleaned => "LAMBDA_CLEANED",
            Self::OpensearchCleaned => "OPENSEARCH_CLEANED",
            Self::EcsCleaned => "ECS_CLEANED",
            Self::ResourcesCleaned => "RESOURCES_CLEANED",
            Self::CacheCleaned => "CACHE_CLEANED",
            Self::DatabaseCleaned => "DATABASE_CLEANED",
            Self::NestedCleanupVerified => "NESTED_CLEANUP_VERIFIED",
            Self::SandboxStopped => "SANDBOX_STOPPED",
            Self::SandboxPruned => "SANDBOX_PRUNED",
            Self::SandboxError => "SANDBOX_ERROR",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LifecycleEvent {
    pub sandbox_id: SandboxId,
    pub kind: LifecycleEventKind,
    pub timestamp: String,
    pub duration_ms: Option<u64>,
    pub detail: Option<String>,
}

impl LifecycleEvent {
    pub fn new(
        sandbox_id: SandboxId,
        kind: LifecycleEventKind,
        timestamp: impl Into<String>,
    ) -> Self {
        Self {
            sandbox_id,
            kind,
            timestamp: timestamp.into(),
            duration_ms: None,
            detail: None,
        }
    }

    pub fn with_duration_ms(mut self, duration_ms: u64) -> Self {
        self.duration_ms = Some(duration_ms);
        self
    }

    pub fn with_detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL_KINDS: [LifecycleEventKind; 23] = [
        LifecycleEventKind::SandboxInitialized,
        LifecycleEventKind::ImageVerified,
        LifecycleEventKind::ContainerStarted,
        LifecycleEventKind::HealthcheckPassed,
        LifecycleEventKind::DatabaseProvisioned,
        LifecycleEventKind::CacheProvisioned,
        LifecycleEventKind::SeedCompleted,
        LifecycleEventKind::ResourcesProvisioned,
        LifecycleEventKind::EcsProvisioned,
        LifecycleEventKind::OpensearchProvisioned,
        LifecycleEventKind::LambdaProvisioned,
        LifecycleEventKind::ApiGatewayProvisioned,
        LifecycleEventKind::ApiGatewayCleaned,
        LifecycleEventKind::LambdaCleaned,
        LifecycleEventKind::OpensearchCleaned,
        LifecycleEventKind::EcsCleaned,
        LifecycleEventKind::ResourcesCleaned,
        LifecycleEventKind::CacheCleaned,
        LifecycleEventKind::DatabaseCleaned,
        LifecycleEventKind::NestedCleanupVerified,
        LifecycleEventKind::SandboxStopped,
        LifecycleEventKind::SandboxPruned,
        LifecycleEventKind::SandboxError,
    ];

    const ALL_STRINGS: [&str; 23] = [
        "SANDBOX_INITIALIZED",
        "IMAGE_VERIFIED",
        "CONTAINER_STARTED",
        "HEALTHCHECK_PASSED",
        "DATABASE_PROVISIONED",
        "CACHE_PROVISIONED",
        "SEED_COMPLETED",
        "RESOURCES_PROVISIONED",
        "ECS_PROVISIONED",
        "OPENSEARCH_PROVISIONED",
        "LAMBDA_PROVISIONED",
        "API_GATEWAY_PROVISIONED",
        "API_GATEWAY_CLEANED",
        "LAMBDA_CLEANED",
        "OPENSEARCH_CLEANED",
        "ECS_CLEANED",
        "RESOURCES_CLEANED",
        "CACHE_CLEANED",
        "DATABASE_CLEANED",
        "NESTED_CLEANUP_VERIFIED",
        "SANDBOX_STOPPED",
        "SANDBOX_PRUNED",
        "SANDBOX_ERROR",
    ];

    #[test]
    fn lifecycle_event_kinds_match_supervision_contract() {
        assert_eq!(ALL_KINDS.map(LifecycleEventKind::as_str), ALL_STRINGS);
    }

    #[test]
    fn lifecycle_event_kinds_include_ecs_provisioned_and_cleaned() {
        assert_eq!(
            LifecycleEventKind::EcsProvisioned.as_str(),
            "ECS_PROVISIONED"
        );
        assert_eq!(LifecycleEventKind::EcsCleaned.as_str(), "ECS_CLEANED");
        assert_eq!(ALL_KINDS.map(LifecycleEventKind::as_str), ALL_STRINGS);
    }

    #[test]
    fn lifecycle_event_kinds_include_database_cache_and_nested_cleanup_events() {
        assert_eq!(
            LifecycleEventKind::DatabaseProvisioned.as_str(),
            "DATABASE_PROVISIONED"
        );
        assert_eq!(
            LifecycleEventKind::DatabaseCleaned.as_str(),
            "DATABASE_CLEANED"
        );
        assert_eq!(
            LifecycleEventKind::CacheProvisioned.as_str(),
            "CACHE_PROVISIONED"
        );
        assert_eq!(LifecycleEventKind::CacheCleaned.as_str(), "CACHE_CLEANED");
        assert_eq!(
            LifecycleEventKind::NestedCleanupVerified.as_str(),
            "NESTED_CLEANUP_VERIFIED"
        );
        for (kind, expected) in ALL_KINDS.iter().zip(ALL_STRINGS) {
            assert_eq!(kind.as_str(), expected);
        }
        for preserved in [
            "SANDBOX_INITIALIZED",
            "IMAGE_VERIFIED",
            "CONTAINER_STARTED",
            "HEALTHCHECK_PASSED",
            "SEED_COMPLETED",
            "RESOURCES_PROVISIONED",
            "ECS_PROVISIONED",
            "OPENSEARCH_PROVISIONED",
            "LAMBDA_PROVISIONED",
            "API_GATEWAY_PROVISIONED",
            "RESOURCES_CLEANED",
            "ECS_CLEANED",
            "API_GATEWAY_CLEANED",
            "LAMBDA_CLEANED",
            "OPENSEARCH_CLEANED",
            "SANDBOX_STOPPED",
            "SANDBOX_PRUNED",
            "SANDBOX_ERROR",
        ] {
            assert!(ALL_STRINGS.contains(&preserved));
        }
    }
}
