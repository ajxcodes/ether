use std::fmt;

use serde::{Deserialize, Serialize};

use crate::domain::{ministack_endpoint_url, EtherError, SandboxId};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EtherCliResponse<T> {
    pub ok: bool,
    pub command: String,
    pub sandbox_id: Option<String>,
    pub timestamp: Option<String>,
    pub data: Option<T>,
    pub error: Option<EtherCliError>,
}

impl<T> EtherCliResponse<T> {
    pub fn success(command: impl Into<String>, sandbox_id: Option<String>, data: T) -> Self {
        Self {
            ok: true,
            command: command.into(),
            sandbox_id,
            timestamp: None,
            data: Some(data),
            error: None,
        }
    }

    pub fn failure(
        command: impl Into<String>,
        sandbox_id: Option<String>,
        error: EtherCliError,
    ) -> Self {
        Self {
            ok: false,
            command: command.into(),
            sandbox_id,
            timestamp: None,
            data: None,
            error: Some(error),
        }
    }

    pub fn to_json_line(&self) -> String
    where
        T: Serialize,
    {
        let mut rendered = serde_json::to_string(self).expect("JSON envelope serialization failed");
        rendered.push('\n');
        rendered
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EtherCliError {
    pub code: String,
    pub message: String,
}

impl EtherCliError {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }

    pub fn from_domain(error: &EtherError) -> Self {
        let code = match error {
            EtherError::InvalidSandboxId(_) => "invalid_sandbox_id",
            EtherError::InvalidManifest(_) => "invalid_manifest",
            EtherError::ManifestRead(_) => "manifest_read",
            EtherError::ManifestParse(_) => "manifest_parse",
            EtherError::Runtime(_) => "runtime",
            EtherError::State(_) => "state",
            EtherError::Event(_) => "event",
            EtherError::Socket(_) => "socket",
            EtherError::PortConflict(_) => "port_conflict",
            EtherError::SocketPermissionDenied(_) => "socket_permission_denied",
            EtherError::NotImplemented(_) => "not_implemented",
            EtherError::Workspace(_) => "workspace",
        };
        Self::new(code, error.to_string())
    }
}

impl fmt::Display for EtherCliError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SandboxEnvBindings {
    pub aws_endpoint_url: String,
    pub aws_default_region: String,
    pub aws_region: String,
    pub aws_access_key_id: String,
    pub aws_secret_access_key: String,
    pub ether_sandbox_id: String,
}

impl SandboxEnvBindings {
    pub fn for_ministack(sandbox_id: impl Into<String>, port: u16) -> Result<Self, EtherError> {
        let sandbox_id = SandboxId::new(sandbox_id.into())?;
        if port == 0 {
            return Err(EtherError::InvalidManifest(
                "ministack port must be in range 1..=65535 (got 0)".to_string(),
            ));
        }
        let endpoint = ministack_endpoint_url(port);
        Self::new(sandbox_id.as_str(), endpoint)
    }

    pub fn new(
        sandbox_id: impl Into<String>,
        endpoint_url: impl Into<String>,
    ) -> Result<Self, EtherError> {
        let sandbox_id = SandboxId::new(sandbox_id.into())?;
        let endpoint_url = endpoint_url.into();
        let endpoint_url = endpoint_url.trim();
        if endpoint_url.is_empty() {
            return Err(EtherError::InvalidManifest(
                "sandbox endpoint url must not be empty".to_string(),
            ));
        }
        Ok(Self {
            aws_endpoint_url: endpoint_url.to_string(),
            aws_default_region: "us-east-1".to_string(),
            aws_region: "us-east-1".to_string(),
            aws_access_key_id: "ether-local".to_string(),
            aws_secret_access_key: "ether-local".to_string(),
            ether_sandbox_id: sandbox_id.as_str().to_string(),
        })
    }

    pub fn env_pairs(&self) -> [(&'static str, &str); 6] {
        [
            ("AWS_ENDPOINT_URL", self.aws_endpoint_url.as_str()),
            ("AWS_DEFAULT_REGION", self.aws_default_region.as_str()),
            ("AWS_REGION", self.aws_region.as_str()),
            ("AWS_ACCESS_KEY_ID", self.aws_access_key_id.as_str()),
            ("AWS_SECRET_ACCESS_KEY", self.aws_secret_access_key.as_str()),
            ("ETHER_SANDBOX_ID", self.ether_sandbox_id.as_str()),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn cli_response_serializes_fixed_envelope_field_order() {
        let success = EtherCliResponse::success("status", None, json!({"status": "stub"}));
        assert_eq!(
            success.to_json_line(),
            "{\"ok\":true,\"command\":\"status\",\"sandbox_id\":null,\"timestamp\":null,\"data\":{\"status\":\"stub\"},\"error\":null}\n"
        );

        let failure = EtherCliResponse::<serde_json::Value>::failure(
            "up",
            None,
            EtherCliError::new("invalid_manifest", "bad manifest"),
        );
        assert_eq!(
            failure.to_json_line(),
            "{\"ok\":false,\"command\":\"up\",\"sandbox_id\":null,\"timestamp\":null,\"data\":null,\"error\":{\"code\":\"invalid_manifest\",\"message\":\"bad manifest\"}}\n"
        );
    }

    #[test]
    fn sandbox_env_bindings_emit_ether_local_dummy_credentials() {
        let bindings = SandboxEnvBindings::for_ministack("ether", 4566).expect("valid bindings");
        assert_eq!(
            bindings.env_pairs(),
            [
                ("AWS_ENDPOINT_URL", "http://localhost:4566"),
                ("AWS_DEFAULT_REGION", "us-east-1"),
                ("AWS_REGION", "us-east-1"),
                ("AWS_ACCESS_KEY_ID", "ether-local"),
                ("AWS_SECRET_ACCESS_KEY", "ether-local"),
                ("ETHER_SANDBOX_ID", "ether"),
            ]
        );

        assert!(SandboxEnvBindings::for_ministack("bad id", 4566).is_err());
        assert!(SandboxEnvBindings::for_ministack("ether", 0).is_err());
    }

    #[test]
    fn cli_error_maps_domain_errors_to_stable_codes() {
        assert_eq!(
            EtherCliError::from_domain(&EtherError::InvalidManifest("x".to_string())).code,
            "invalid_manifest"
        );
        assert_eq!(
            EtherCliError::from_domain(&EtherError::ManifestParse("x".to_string())).code,
            "manifest_parse"
        );
        assert_eq!(
            EtherCliError::from_domain(&EtherError::ManifestRead("x".to_string())).code,
            "manifest_read"
        );
        assert_eq!(
            EtherCliError::from_domain(&EtherError::Workspace("x".to_string())).code,
            "workspace"
        );
        assert_eq!(
            EtherCliError::from_domain(&EtherError::InvalidSandboxId("x".to_string())).code,
            "invalid_sandbox_id"
        );
    }

    #[test]
    fn cli_error_maps_port_conflict_and_socket_permission_denied_to_stable_codes() {
        assert_eq!(
            EtherCliError::from_domain(&EtherError::PortConflict("x".to_string())).code,
            "port_conflict"
        );
        assert_eq!(
            EtherCliError::from_domain(&EtherError::SocketPermissionDenied("x".to_string())).code,
            "socket_permission_denied"
        );
    }
}
