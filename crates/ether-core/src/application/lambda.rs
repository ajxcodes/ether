use crate::domain::{
    EtherError, LambdaConfig, LambdaFunctionRecord, LambdaRecord, SandboxId,
    MINISTACK_CONTAINER_PORT, MINISTACK_INSTANCE_LABEL_KEY,
};
use crate::ports::{CloudProvisioner, ContainerRuntime};

const MINISTACK_LABEL_KEY: &str = "ministack";
const MINISTACK_LAMBDA_LABEL_VALUE: &str = "lambda";

pub(crate) fn provision_lambda(
    cloud: &dyn CloudProvisioner,
    endpoint: &str,
    config: &LambdaConfig,
    timeout_ms: u64,
    record: &mut LambdaRecord,
) -> Result<(), EtherError> {
    record.functions.clear();
    for function in config.functions() {
        let request = function.to_request()?;
        let ensured = cloud.ensure_lambda_function(endpoint, &request)?;
        let provisional = LambdaFunctionRecord::from_instance(&request, &ensured);
        upsert_function(record, provisional);
        let active = cloud.wait_until_lambda_active(endpoint, function.name(), timeout_ms)?;
        let final_record = LambdaFunctionRecord::from_instance(&request, &active);
        upsert_function(record, final_record);
        if function.warm() {
            let env_values: Vec<&str> = function.env().values().map(String::as_str).collect();
            let result = cloud
                .invoke_lambda_function(endpoint, function.name(), "{}")
                .map_err(|error| redact_error(error, &env_values))?;
            if result.status_code < 200 || result.status_code >= 300 {
                return Err(EtherError::Runtime(redact_text(
                    &format!(
                        "ministack Lambda invoke {} failed: HTTP {}",
                        function.name(),
                        result.status_code
                    ),
                    &env_values,
                )));
            }
            if let Some(function_error) = &result.function_error {
                return Err(EtherError::Runtime(redact_text(
                    &format!(
                        "ministack Lambda invoke {} returned function error: {function_error}",
                        function.name()
                    ),
                    &env_values,
                )));
            }
        }
    }
    record.sort_canonical();
    Ok(())
}

fn upsert_function(record: &mut LambdaRecord, function: LambdaFunctionRecord) {
    record
        .functions
        .retain(|existing| existing.name != function.name);
    record.functions.push(function);
}

pub(crate) fn cleanup_lambda(
    cloud: &dyn CloudProvisioner,
    endpoint: &str,
    record: &mut LambdaRecord,
    continue_on_error: bool,
) -> Result<(), EtherError> {
    let mut first_error: Option<EtherError> = None;
    for function in record.functions.iter_mut().rev() {
        if function.status == "deleted" {
            continue;
        }
        match cloud.delete_lambda_function(endpoint, &function.name) {
            Ok(_) => function.mark_deleted(),
            Err(error) => {
                if continue_on_error {
                    if first_error.is_none() {
                        first_error = Some(error);
                    }
                } else {
                    return Err(error);
                }
            }
        }
    }
    match first_error {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

pub(crate) async fn sweep_lambda_containers(
    runtime: &dyn ContainerRuntime,
    sandbox_id: &SandboxId,
) -> Result<Vec<String>, EtherError> {
    let statuses = runtime.list_containers().await?;
    let expected_instance = format!("{}:{}", sandbox_id.as_str(), MINISTACK_CONTAINER_PORT);
    let mut removed = Vec::new();
    for status in statuses {
        let is_lambda = status.labels.get(MINISTACK_LABEL_KEY).map(String::as_str)
            == Some(MINISTACK_LAMBDA_LABEL_VALUE);
        let is_instance = status
            .labels
            .get(MINISTACK_INSTANCE_LABEL_KEY)
            .map(String::as_str)
            == Some(expected_instance.as_str());
        if is_lambda && is_instance {
            let name = status.name.trim_start_matches('/').to_string();
            runtime.stop_and_remove_container(&name).await?;
            removed.push(name);
        }
    }
    Ok(removed)
}

fn redact_text(text: &str, secrets: &[&str]) -> String {
    let mut redacted = text.to_string();
    for secret in secrets {
        if secret.is_empty() {
            continue;
        }
        redacted = redacted.replace(secret, "<redacted>");
    }
    redacted
}

fn redact_error(error: EtherError, secrets: &[&str]) -> EtherError {
    let text = redact_text(&error.to_string(), secrets);
    match error {
        EtherError::InvalidSandboxId(_) => EtherError::InvalidSandboxId(text),
        EtherError::InvalidManifest(_) => EtherError::InvalidManifest(text),
        EtherError::ManifestRead(_) => EtherError::ManifestRead(text),
        EtherError::ManifestParse(_) => EtherError::ManifestParse(text),
        EtherError::Runtime(_) => EtherError::Runtime(text),
        EtherError::State(_) => EtherError::State(text),
        EtherError::Event(_) => EtherError::Event(text),
        EtherError::Socket(_) => EtherError::Socket(text),
        EtherError::PortConflict(_) => EtherError::PortConflict(text),
        EtherError::SocketPermissionDenied(_) => EtherError::SocketPermissionDenied(text),
        EtherError::NotImplemented(_) => EtherError::NotImplemented(text),
        EtherError::Workspace(_) => EtherError::Workspace(text),
    }
}
