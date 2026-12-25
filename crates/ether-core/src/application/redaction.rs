use crate::domain::{EtherError, EtherManifest};

pub(crate) fn redact_text(text: &str, secrets: &[&str]) -> String {
    let mut redacted = text.to_string();
    for secret in secrets {
        if secret.is_empty() {
            continue;
        }
        redacted = redacted.replace(secret, "<redacted>");
        let json_escaped = json_escape_component(secret);
        if json_escaped != *secret {
            redacted = redacted.replace(&json_escaped, "<redacted>");
        }
        let encoded = form_encode_component(secret);
        if encoded != *secret {
            redacted = redacted.replace(&encoded, "<redacted>");
        }
    }
    redacted
}

pub(crate) fn redact_detail(detail: &str, secrets: &[&str]) -> String {
    redact_text(detail, secrets)
}

pub(crate) fn redact_error(error: &EtherError, secrets: &[&str]) -> EtherError {
    match error {
        EtherError::InvalidSandboxId(message) => {
            EtherError::InvalidSandboxId(redact_text(message, secrets))
        }
        EtherError::InvalidManifest(message) => {
            EtherError::InvalidManifest(redact_text(message, secrets))
        }
        EtherError::ManifestRead(message) => {
            EtherError::ManifestRead(redact_text(message, secrets))
        }
        EtherError::ManifestParse(message) => {
            EtherError::ManifestParse(redact_text(message, secrets))
        }
        EtherError::Runtime(message) => EtherError::Runtime(redact_text(message, secrets)),
        EtherError::State(message) => EtherError::State(redact_text(message, secrets)),
        EtherError::Event(message) => EtherError::Event(redact_text(message, secrets)),
        EtherError::Socket(message) => EtherError::Socket(redact_text(message, secrets)),
        EtherError::PortConflict(message) => {
            EtherError::PortConflict(redact_text(message, secrets))
        }
        EtherError::SocketPermissionDenied(message) => {
            EtherError::SocketPermissionDenied(redact_text(message, secrets))
        }
        EtherError::NotImplemented(message) => {
            EtherError::NotImplemented(redact_text(message, secrets))
        }
        EtherError::Workspace(message) => EtherError::Workspace(redact_text(message, secrets)),
    }
}

fn json_escape_component(value: &str) -> String {
    let mut out = String::new();
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ch if (ch as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", ch as u32)),
            ch => out.push(ch),
        }
    }
    out
}

fn form_encode_component(value: &str) -> String {
    let mut encoded = String::new();
    for byte in value.as_bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            encoded.push(char::from(*byte));
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

pub fn manifest_secret_values(manifest: &EtherManifest) -> Vec<String> {
    let mut secrets = Vec::new();
    if let Some(postgres) = manifest.services().postgres() {
        if postgres.enabled() && !postgres.local_dummy_credentials() {
            secrets.push(postgres.resolved_password().to_string());
        }
    }
    if let Some(redis) = manifest.services().redis() {
        if redis.enabled() && !redis.local_dummy_credentials() {
            if let Some(token) = redis.resolved_auth_token() {
                secrets.push(token.to_string());
            }
        }
    }
    for secret in manifest.resources().secrets() {
        secrets.push(secret.value().to_string());
    }
    if let Some(lambda) = manifest.services().lambda() {
        for function in lambda.functions() {
            for value in function.env().values() {
                secrets.push(value.clone());
            }
        }
    }
    if let Some(ecs) = manifest.services().ecs() {
        for task_definition in ecs.task_definitions() {
            for container in task_definition.containers() {
                for value in container.env().values() {
                    secrets.push(value.clone());
                }
            }
        }
    }
    secrets.retain(|value| !value.is_empty());
    secrets.sort();
    secrets.dedup();
    secrets
}
