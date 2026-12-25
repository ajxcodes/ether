use super::SandboxId;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LifecycleEventKind {
    SandboxInitialized,
    ImageVerified,
    ContainerStarted,
    HealthcheckPassed,
    SeedCompleted,
    ResourcesProvisioned,
    EcsProvisioned,
    OpensearchProvisioned,
    LambdaProvisioned,
    ApiGatewayProvisioned,
    ResourcesCleaned,
    EcsCleaned,
    ApiGatewayCleaned,
    LambdaCleaned,
    OpensearchCleaned,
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
            Self::SeedCompleted => "SEED_COMPLETED",
            Self::ResourcesProvisioned => "RESOURCES_PROVISIONED",
            Self::EcsProvisioned => "ECS_PROVISIONED",
            Self::OpensearchProvisioned => "OPENSEARCH_PROVISIONED",
            Self::LambdaProvisioned => "LAMBDA_PROVISIONED",
            Self::ApiGatewayProvisioned => "API_GATEWAY_PROVISIONED",
            Self::ResourcesCleaned => "RESOURCES_CLEANED",
            Self::EcsCleaned => "ECS_CLEANED",
            Self::ApiGatewayCleaned => "API_GATEWAY_CLEANED",
            Self::LambdaCleaned => "LAMBDA_CLEANED",
            Self::OpensearchCleaned => "OPENSEARCH_CLEANED",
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

    #[test]
    fn lifecycle_event_kinds_match_supervision_contract() {
        let kinds = [
            LifecycleEventKind::SandboxInitialized,
            LifecycleEventKind::ImageVerified,
            LifecycleEventKind::ContainerStarted,
            LifecycleEventKind::HealthcheckPassed,
            LifecycleEventKind::SeedCompleted,
            LifecycleEventKind::ResourcesProvisioned,
            LifecycleEventKind::EcsProvisioned,
            LifecycleEventKind::OpensearchProvisioned,
            LifecycleEventKind::LambdaProvisioned,
            LifecycleEventKind::ApiGatewayProvisioned,
            LifecycleEventKind::ResourcesCleaned,
            LifecycleEventKind::EcsCleaned,
            LifecycleEventKind::ApiGatewayCleaned,
            LifecycleEventKind::LambdaCleaned,
            LifecycleEventKind::OpensearchCleaned,
            LifecycleEventKind::SandboxStopped,
            LifecycleEventKind::SandboxPruned,
            LifecycleEventKind::SandboxError,
        ];
        assert_eq!(
            kinds.map(LifecycleEventKind::as_str),
            [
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
            ]
        );
    }

    #[test]
    fn lifecycle_event_kinds_include_ecs_provisioned_and_cleaned() {
        assert_eq!(
            LifecycleEventKind::EcsProvisioned.as_str(),
            "ECS_PROVISIONED"
        );
        assert_eq!(LifecycleEventKind::EcsCleaned.as_str(), "ECS_CLEANED");
        let kinds = [
            LifecycleEventKind::SandboxInitialized,
            LifecycleEventKind::ImageVerified,
            LifecycleEventKind::ContainerStarted,
            LifecycleEventKind::HealthcheckPassed,
            LifecycleEventKind::SeedCompleted,
            LifecycleEventKind::ResourcesProvisioned,
            LifecycleEventKind::EcsProvisioned,
            LifecycleEventKind::OpensearchProvisioned,
            LifecycleEventKind::LambdaProvisioned,
            LifecycleEventKind::ApiGatewayProvisioned,
            LifecycleEventKind::ResourcesCleaned,
            LifecycleEventKind::EcsCleaned,
            LifecycleEventKind::ApiGatewayCleaned,
            LifecycleEventKind::LambdaCleaned,
            LifecycleEventKind::OpensearchCleaned,
            LifecycleEventKind::SandboxStopped,
            LifecycleEventKind::SandboxPruned,
            LifecycleEventKind::SandboxError,
        ];
        assert_eq!(
            kinds.map(LifecycleEventKind::as_str),
            [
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
            ]
        );
    }
}
