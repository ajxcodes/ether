use std::collections::BTreeMap;

use super::EtherError;

pub const DEFAULT_LAMBDA_RUNTIME: &str = "python3.12";
pub const DEFAULT_LAMBDA_HANDLER: &str = "index.handler";
pub const DEFAULT_LAMBDA_MEMORY_MB: u16 = 128;
pub const DEFAULT_LAMBDA_TIMEOUT_SECONDS: u16 = 3;
pub const DEFAULT_LAMBDA_ROLE_ARN: &str = "arn:aws:iam::000000000000:role/ether-lambda";
pub const MAX_LAMBDA_NAME_LEN: usize = 64;
pub const MIN_LAMBDA_MEMORY_MB: i64 = 128;
pub const MAX_LAMBDA_MEMORY_MB: i64 = 10240;
pub const MIN_LAMBDA_TIMEOUT_SECONDS: i64 = 1;
pub const MAX_LAMBDA_TIMEOUT_SECONDS: i64 = 900;
pub const SUPPORTED_LAMBDA_RUNTIMES: [&str; 8] = [
    "python3.10",
    "python3.11",
    "python3.12",
    "python3.13",
    "python3.14",
    "nodejs18.x",
    "nodejs20.x",
    "nodejs22.x",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LambdaFunctionConfig {
    name: String,
    runtime: Option<String>,
    handler: Option<String>,
    inline_code: Option<String>,
    zip_bytes: Option<Vec<u8>>,
    image_uri: Option<String>,
    memory_mb: u16,
    timeout_seconds: u16,
    env: BTreeMap<String, String>,
    role_arn: String,
    warm: bool,
}

impl LambdaFunctionConfig {
    #[allow(clippy::too_many_arguments)]
    pub fn from_parts(
        name: impl Into<String>,
        runtime: Option<String>,
        handler: Option<String>,
        inline_code: Option<String>,
        zip_bytes: Option<Vec<u8>>,
        image_uri: Option<String>,
        memory_mb: Option<i64>,
        timeout_seconds: Option<i64>,
        env: BTreeMap<String, String>,
        role_arn: Option<String>,
        warm: bool,
    ) -> Result<Self, EtherError> {
        let name = name.into().trim().to_string();
        validate_function_name(&name)?;
        let memory_mb = validate_memory(memory_mb.unwrap_or(i64::from(DEFAULT_LAMBDA_MEMORY_MB)))?;
        let timeout_seconds =
            validate_timeout(timeout_seconds.unwrap_or(i64::from(DEFAULT_LAMBDA_TIMEOUT_SECONDS)))?;
        for (key, value) in &env {
            validate_env_key(&name, key)?;
            if value.len() > 4096 {
                return Err(EtherError::InvalidManifest(format!(
                    "[services.lambda].functions[{name}].env value for {key:?} must be at most 4096 characters"
                )));
            }
        }
        let role_arn = match role_arn {
            Some(raw) => {
                let trimmed = raw.trim().to_string();
                if trimmed.is_empty() {
                    return Err(EtherError::InvalidManifest(format!(
                        "[services.lambda].functions[{name}].role_arn must not be empty when provided"
                    )));
                }
                trimmed
            }
            None => DEFAULT_LAMBDA_ROLE_ARN.to_string(),
        };
        let runtime = runtime.map(|value| value.trim().to_string());
        let handler = handler.map(|value| value.trim().to_string());

        if let Some(raw_image) = image_uri {
            if inline_code.is_some() || zip_bytes.is_some() {
                return Err(EtherError::InvalidManifest(format!(
                    "[services.lambda].functions[{name}] must set exactly one of inline_code, zip_path, or image_uri"
                )));
            }
            if runtime.is_some() || handler.is_some() {
                return Err(EtherError::InvalidManifest(format!(
                    "[services.lambda].functions[{name}] image functions must not set runtime or handler"
                )));
            }
            let image = raw_image.trim().to_string();
            if image.is_empty()
                || image.len() > 512
                || image
                    .chars()
                    .any(|ch| ch.is_whitespace() || ch.is_control())
            {
                return Err(EtherError::InvalidManifest(format!(
                    "[services.lambda].functions[{name}].image_uri must be 1..=512 non-whitespace characters"
                )));
            }
            return Ok(Self {
                name,
                runtime: None,
                handler: None,
                inline_code: None,
                zip_bytes: None,
                image_uri: Some(image),
                memory_mb,
                timeout_seconds,
                env,
                role_arn,
                warm,
            });
        }

        match (&inline_code, &zip_bytes) {
            (Some(_), Some(_)) | (None, None) => {
                return Err(EtherError::InvalidManifest(format!(
                    "[services.lambda].functions[{name}] must set exactly one of inline_code, zip_path, or image_uri"
                )))
            }
            (Some(code), None) if code.is_empty() => {
                return Err(EtherError::InvalidManifest(format!(
                    "[services.lambda].functions[{name}].inline_code must not be empty"
                )))
            }
            (None, Some(bytes)) if bytes.is_empty() => {
                return Err(EtherError::InvalidManifest(format!(
                    "[services.lambda].functions[{name}] code ZIP must not be empty"
                )))
            }
            _ => {}
        }

        let runtime = runtime.unwrap_or_else(|| DEFAULT_LAMBDA_RUNTIME.to_string());
        if !is_supported_runtime(&runtime) {
            return Err(EtherError::InvalidManifest(format!(
                "[services.lambda].functions[{name}].runtime {runtime:?} is not supported (supported: {})",
                SUPPORTED_LAMBDA_RUNTIMES.join(", ")
            )));
        }
        let handler = handler.unwrap_or_else(|| DEFAULT_LAMBDA_HANDLER.to_string());
        validate_handler(&name, &handler)?;

        Ok(Self {
            name,
            runtime: Some(runtime),
            handler: Some(handler),
            inline_code,
            zip_bytes,
            image_uri: None,
            memory_mb,
            timeout_seconds,
            env,
            role_arn,
            warm,
        })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn runtime(&self) -> Option<&str> {
        self.runtime.as_deref()
    }

    pub fn handler(&self) -> Option<&str> {
        self.handler.as_deref()
    }

    pub fn inline_code(&self) -> Option<&str> {
        self.inline_code.as_deref()
    }

    pub fn zip_bytes(&self) -> Option<&[u8]> {
        self.zip_bytes.as_deref()
    }

    pub fn image_uri(&self) -> Option<&str> {
        self.image_uri.as_deref()
    }

    pub fn memory_mb(&self) -> u16 {
        self.memory_mb
    }

    pub fn timeout_seconds(&self) -> u16 {
        self.timeout_seconds
    }

    pub fn env(&self) -> &BTreeMap<String, String> {
        &self.env
    }

    pub fn role_arn(&self) -> &str {
        &self.role_arn
    }

    pub fn warm(&self) -> bool {
        self.warm
    }

    pub fn package_type(&self) -> &'static str {
        if self.image_uri.is_some() {
            "Image"
        } else {
            "Zip"
        }
    }

    pub fn is_image(&self) -> bool {
        self.image_uri.is_some()
    }

    pub fn code_zip(&self) -> Result<Vec<u8>, EtherError> {
        if let Some(bytes) = &self.zip_bytes {
            return Ok(bytes.clone());
        }
        let Some(code) = &self.inline_code else {
            return Err(EtherError::Runtime(format!(
                "Lambda function {:?} has no ZIP code source",
                self.name
            )));
        };
        let runtime = self.runtime.as_deref().unwrap_or(DEFAULT_LAMBDA_RUNTIME);
        let filename = if runtime.starts_with("python") {
            "index.py"
        } else {
            "index.js"
        };
        Ok(build_stored_zip(filename, code.as_bytes()))
    }

    pub fn to_request(&self) -> Result<LambdaFunctionRequest, EtherError> {
        let zip_bytes = if self.is_image() {
            None
        } else {
            Some(self.code_zip()?)
        };
        Ok(LambdaFunctionRequest {
            name: self.name.clone(),
            runtime: self.runtime.clone(),
            handler: self.handler.clone(),
            role_arn: self.role_arn.clone(),
            package_type: self.package_type().to_string(),
            memory_mb: self.memory_mb,
            timeout_seconds: self.timeout_seconds,
            env: self
                .env
                .iter()
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect(),
            zip_bytes,
            image_uri: self.image_uri.clone(),
        })
    }
}

fn validate_function_name(name: &str) -> Result<(), EtherError> {
    let valid_len = !name.is_empty() && name.len() <= MAX_LAMBDA_NAME_LEN;
    let valid_chars = name
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-');
    if !valid_len || !valid_chars {
        return Err(EtherError::InvalidManifest(format!(
            "[services.lambda].functions[].name must match ^[A-Za-z0-9_-]{{1,{MAX_LAMBDA_NAME_LEN}}}$ (got {name:?})"
        )));
    }
    Ok(())
}

fn validate_memory(value: i64) -> Result<u16, EtherError> {
    if !(MIN_LAMBDA_MEMORY_MB..=MAX_LAMBDA_MEMORY_MB).contains(&value) {
        return Err(EtherError::InvalidManifest(format!(
            "[services.lambda].functions[].memory_mb must be in range {MIN_LAMBDA_MEMORY_MB}..={MAX_LAMBDA_MEMORY_MB} (got {value})"
        )));
    }
    Ok(value as u16)
}

fn validate_timeout(value: i64) -> Result<u16, EtherError> {
    if !(MIN_LAMBDA_TIMEOUT_SECONDS..=MAX_LAMBDA_TIMEOUT_SECONDS).contains(&value) {
        return Err(EtherError::InvalidManifest(format!(
            "[services.lambda].functions[].timeout_seconds must be in range {MIN_LAMBDA_TIMEOUT_SECONDS}..={MAX_LAMBDA_TIMEOUT_SECONDS} (got {value})"
        )));
    }
    Ok(value as u16)
}

fn validate_env_key(function: &str, key: &str) -> Result<(), EtherError> {
    let bytes = key.as_bytes();
    let Some(first) = bytes.first() else {
        return Err(EtherError::InvalidManifest(format!(
            "[services.lambda].functions[{function}].env key must match ^[A-Za-z_][A-Za-z0-9_]*$ (got {key:?})"
        )));
    };
    if !(first.is_ascii_alphabetic() || *first == b'_')
        || !bytes[1..]
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
    {
        return Err(EtherError::InvalidManifest(format!(
            "[services.lambda].functions[{function}].env key must match ^[A-Za-z_][A-Za-z0-9_]*$ (got {key:?})"
        )));
    }
    Ok(())
}

fn validate_handler(function: &str, handler: &str) -> Result<(), EtherError> {
    if handler.is_empty()
        || handler.len() > 128
        || handler
            .chars()
            .any(|ch| ch.is_whitespace() || ch.is_control())
    {
        return Err(EtherError::InvalidManifest(format!(
            "[services.lambda].functions[{function}].handler must be 1..=128 non-whitespace characters"
        )));
    }
    Ok(())
}

fn is_supported_runtime(runtime: &str) -> bool {
    SUPPORTED_LAMBDA_RUNTIMES.contains(&runtime)
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc: u32 = 0xffff_ffff;
    for byte in data {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xedb8_8320 & mask);
        }
    }
    !crc
}

fn push_u16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn push_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

const DOS_TIME_ZERO: u16 = 0;
const DOS_DATE_1980_01_01: u16 = 0x0021;

pub fn build_stored_zip(filename: &str, data: &[u8]) -> Vec<u8> {
    let checksum = crc32(data);
    let name = filename.as_bytes();
    let name_len = name.len() as u16;
    let size = data.len() as u32;
    let mut out = Vec::new();

    // Local file header.
    push_u32(&mut out, 0x0403_4b50);
    push_u16(&mut out, 20);
    push_u16(&mut out, 0);
    push_u16(&mut out, 0);
    push_u16(&mut out, DOS_TIME_ZERO);
    push_u16(&mut out, DOS_DATE_1980_01_01);
    push_u32(&mut out, checksum);
    push_u32(&mut out, size);
    push_u32(&mut out, size);
    push_u16(&mut out, name_len);
    push_u16(&mut out, 0);
    out.extend_from_slice(name);
    out.extend_from_slice(data);

    let central_directory_offset = out.len() as u32;
    let central_size = (46 + name.len()) as u32;

    // Central directory file header.
    push_u32(&mut out, 0x0201_4b50);
    push_u16(&mut out, 20);
    push_u16(&mut out, 20);
    push_u16(&mut out, 0);
    push_u16(&mut out, 0);
    push_u16(&mut out, DOS_TIME_ZERO);
    push_u16(&mut out, DOS_DATE_1980_01_01);
    push_u32(&mut out, checksum);
    push_u32(&mut out, size);
    push_u32(&mut out, size);
    push_u16(&mut out, name_len);
    push_u16(&mut out, 0);
    push_u16(&mut out, 0);
    push_u16(&mut out, 0);
    push_u16(&mut out, 0);
    push_u32(&mut out, 0);
    push_u32(&mut out, 0);
    out.extend_from_slice(name);

    // End of central directory record.
    push_u32(&mut out, 0x0605_4b50);
    push_u16(&mut out, 0);
    push_u16(&mut out, 0);
    push_u16(&mut out, 1);
    push_u16(&mut out, 1);
    push_u32(&mut out, central_size);
    push_u32(&mut out, central_directory_offset);
    push_u16(&mut out, 0);
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LambdaConfig {
    enabled: bool,
    strict: bool,
    functions: Vec<LambdaFunctionConfig>,
}

impl LambdaConfig {
    pub fn new(
        enabled: bool,
        strict: bool,
        mut functions: Vec<LambdaFunctionConfig>,
    ) -> Result<Self, EtherError> {
        let mut seen = std::collections::BTreeSet::new();
        for function in &functions {
            if !seen.insert(function.name().to_string()) {
                return Err(EtherError::InvalidManifest(format!(
                    "[services.lambda].functions contains duplicate function {:?}",
                    function.name()
                )));
            }
        }
        functions.sort_by(|left, right| left.name().cmp(right.name()));
        Ok(Self {
            enabled,
            strict,
            functions,
        })
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    pub fn strict(&self) -> bool {
        self.strict
    }

    pub fn functions(&self) -> &[LambdaFunctionConfig] {
        &self.functions
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LambdaFunctionRequest {
    pub name: String,
    pub runtime: Option<String>,
    pub handler: Option<String>,
    pub role_arn: String,
    pub package_type: String,
    pub memory_mb: u16,
    pub timeout_seconds: u16,
    pub env: Vec<(String, String)>,
    pub zip_bytes: Option<Vec<u8>>,
    pub image_uri: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LambdaFunctionInstance {
    pub name: String,
    pub arn: String,
    pub package_type: String,
    pub runtime: Option<String>,
    pub handler: Option<String>,
    pub memory_mb: u16,
    pub timeout_seconds: u16,
    pub role_arn: Option<String>,
    pub state: String,
    pub last_update_status: Option<String>,
    pub status: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LambdaFunctionRecord {
    pub name: String,
    pub arn: String,
    pub package_type: String,
    pub runtime: Option<String>,
    pub handler: Option<String>,
    pub memory_mb: u16,
    pub timeout_seconds: u16,
    pub role_arn: String,
    pub status: String,
}

impl LambdaFunctionRecord {
    pub fn from_instance(
        request: &LambdaFunctionRequest,
        instance: &LambdaFunctionInstance,
    ) -> Self {
        let status = if instance.status.is_empty() {
            "available".to_string()
        } else {
            instance.status.clone()
        };
        Self {
            name: if instance.name.is_empty() {
                request.name.clone()
            } else {
                instance.name.clone()
            },
            arn: if instance.arn.is_empty() {
                format!(
                    "arn:aws:lambda:us-east-1:000000000000:function:{}",
                    request.name
                )
            } else {
                instance.arn.clone()
            },
            package_type: if instance.package_type.is_empty() {
                request.package_type.clone()
            } else {
                instance.package_type.clone()
            },
            runtime: instance.runtime.clone().or_else(|| request.runtime.clone()),
            handler: instance.handler.clone().or_else(|| request.handler.clone()),
            memory_mb: if instance.memory_mb == 0 {
                request.memory_mb
            } else {
                instance.memory_mb
            },
            timeout_seconds: if instance.timeout_seconds == 0 {
                request.timeout_seconds
            } else {
                instance.timeout_seconds
            },
            role_arn: instance
                .role_arn
                .clone()
                .unwrap_or_else(|| request.role_arn.clone()),
            status,
        }
    }

    pub fn from_fallback_request(request: &LambdaFunctionRequest) -> Self {
        Self {
            name: request.name.clone(),
            arn: format!(
                "arn:aws:lambda:us-east-1:000000000000:function:{}",
                request.name
            ),
            package_type: request.package_type.clone(),
            runtime: request.runtime.clone(),
            handler: request.handler.clone(),
            memory_mb: request.memory_mb,
            timeout_seconds: request.timeout_seconds,
            role_arn: request.role_arn.clone(),
            status: "available".to_string(),
        }
    }

    pub fn is_available(&self) -> bool {
        self.status == "available"
    }

    pub fn mark_deleted(&mut self) {
        self.status = "deleted".to_string();
    }

    pub fn mark_failed(&mut self) {
        self.status = "failed".to_string();
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LambdaInvokeResult {
    pub status_code: u16,
    pub payload: String,
    pub function_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LambdaRecord {
    pub functions: Vec<LambdaFunctionRecord>,
}

impl LambdaRecord {
    pub fn is_empty(&self) -> bool {
        self.functions.is_empty()
    }

    pub fn find(&self, name: &str) -> Option<&LambdaFunctionRecord> {
        self.functions.iter().find(|function| function.name == name)
    }

    pub fn sort_canonical(&mut self) {
        self.functions
            .sort_by(|left, right| left.name.cmp(&right.name));
    }

    pub fn mark_deleted(&mut self) {
        for function in &mut self.functions {
            function.mark_deleted();
        }
    }

    pub fn mark_failed(&mut self) {
        for function in &mut self.functions {
            function.mark_failed();
        }
    }

    pub fn cleanup_pending(&self) -> bool {
        self.functions
            .iter()
            .any(|function| function.status != "deleted")
    }

    pub fn event_detail_json(&self) -> String {
        let mut out = String::from("{\"functions\":[");
        for (index, function) in self.functions.iter().enumerate() {
            if index > 0 {
                out.push(',');
            }
            out.push_str("{\"name\":");
            push_json_string(&mut out, &function.name);
            out.push_str(",\"arn\":");
            push_json_string(&mut out, &function.arn);
            out.push('}');
        }
        out.push_str("]}");
        out
    }
}

fn push_json_string(out: &mut String, value: &str) {
    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ch if (ch as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", ch as u32));
            }
            ch => out.push(ch),
        }
    }
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;

    fn invalid<T>(result: Result<T, EtherError>, token: &str) {
        let error = match result {
            Ok(_) => panic!("must reject"),
            Err(error) => error,
        };
        assert!(matches!(error, EtherError::InvalidManifest(_)), "{error:?}");
        assert!(error.to_string().contains(token), "{error}");
    }

    fn zip_config(name: &str, inline: Option<&str>) -> LambdaFunctionConfig {
        LambdaFunctionConfig::from_parts(
            name,
            Some("python3.12".to_string()),
            Some("index.handler".to_string()),
            inline.map(str::to_string),
            None,
            None,
            None,
            None,
            BTreeMap::new(),
            None,
            false,
        )
        .expect("function config")
    }

    #[test]
    fn lambda_config_builds_deterministic_zip_and_validates_sources() {
        let config = zip_config(
            "echo",
            Some("def handler(event, context):\n    return 'ok'\n"),
        );
        assert_eq!(config.name(), "echo");
        assert_eq!(config.runtime(), Some("python3.12"));
        assert_eq!(config.handler(), Some("index.handler"));
        assert_eq!(config.memory_mb(), 128);
        assert_eq!(config.timeout_seconds(), 3);
        assert_eq!(config.package_type(), "Zip");
        let request = config.to_request().expect("request");
        assert_eq!(request.package_type, "Zip");
        assert_eq!(request.env, Vec::new());

        let first = config.code_zip().unwrap();
        assert_eq!(first, config.code_zip().unwrap());
        assert!(first.starts_with(b"PK\x03\x04"));
        let code_len = "def handler(event, context):\n    return 'ok'\n".len();
        assert_eq!(first.len(), 30 + 8 + code_len + 46 + 8 + 22);
        assert_eq!(&first[30..38], b"index.py");
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);

        let node = LambdaFunctionConfig::from_parts(
            "node",
            Some("nodejs20.x".to_string()),
            Some("index.handler".to_string()),
            Some("exports.handler = async () => 'ok';".to_string()),
            None,
            None,
            None,
            None,
            BTreeMap::new(),
            None,
            true,
        )
        .expect("node function");
        assert_eq!(&node.code_zip().expect("node zip")[30..38], b"index.js");

        let stored = LambdaFunctionConfig::from_parts(
            "stored",
            Some("python3.12".to_string()),
            Some("index.handler".to_string()),
            None,
            Some(b"PK\x03\x04stored".to_vec()),
            None,
            Some(256),
            Some(30),
            BTreeMap::from([("KEY".to_string(), "value".to_string())]),
            Some("arn:aws:iam::000000000000:role/test".to_string()),
            true,
        )
        .expect("stored zip");
        assert_eq!(
            stored.code_zip().expect("stored bytes"),
            b"PK\x03\x04stored"
        );

        let image = LambdaFunctionConfig::from_parts(
            "image",
            None,
            None,
            None,
            None,
            Some("public.ecr.aws/lambda/python:3.12".to_string()),
            None,
            None,
            BTreeMap::new(),
            None,
            false,
        )
        .expect("image function");
        assert_eq!(image.package_type(), "Image");
        assert!(image.runtime().is_none());
        assert!(image.handler().is_none());
        assert!(image
            .to_request()
            .expect("image request")
            .zip_bytes
            .is_none());

        invalid(
            LambdaFunctionConfig::from_parts(
                "bad",
                Some("python3.12".to_string()),
                Some("index.handler".to_string()),
                Some("code".to_string()),
                Some(b"zip".to_vec()),
                None,
                None,
                None,
                BTreeMap::new(),
                None,
                false,
            ),
            "exactly one",
        );
        invalid(
            LambdaFunctionConfig::from_parts(
                "bad",
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                BTreeMap::new(),
                None,
                false,
            ),
            "exactly one",
        );
        invalid(
            LambdaFunctionConfig::from_parts(
                "bad",
                Some("python3.12".to_string()),
                Some("index.handler".to_string()),
                Some("code".to_string()),
                None,
                Some("image".to_string()),
                None,
                None,
                BTreeMap::new(),
                None,
                false,
            ),
            "exactly one",
        );
        invalid(
            LambdaFunctionConfig::from_parts(
                "bad",
                Some("python3.12".to_string()),
                None,
                None,
                None,
                Some("image".to_string()),
                None,
                None,
                BTreeMap::new(),
                None,
                false,
            ),
            "must not set runtime or handler",
        );
        invalid(
            LambdaFunctionConfig::from_parts(
                "bad name",
                Some("python3.12".to_string()),
                Some("index.handler".to_string()),
                Some("code".to_string()),
                None,
                None,
                None,
                None,
                BTreeMap::new(),
                None,
                false,
            ),
            "functions[].name",
        );
        invalid(
            LambdaFunctionConfig::from_parts(
                "bad",
                Some("ruby3.2".to_string()),
                Some("index.handler".to_string()),
                Some("code".to_string()),
                None,
                None,
                None,
                None,
                BTreeMap::new(),
                None,
                false,
            ),
            "runtime",
        );
        invalid(
            LambdaFunctionConfig::from_parts(
                "bad",
                Some("python3.12".to_string()),
                Some("index.handler".to_string()),
                Some("code".to_string()),
                None,
                None,
                Some(127),
                None,
                BTreeMap::new(),
                None,
                false,
            ),
            "memory_mb",
        );
        invalid(
            LambdaFunctionConfig::from_parts(
                "bad",
                Some("python3.12".to_string()),
                Some("index.handler".to_string()),
                Some("code".to_string()),
                None,
                None,
                None,
                Some(901),
                BTreeMap::new(),
                None,
                false,
            ),
            "timeout_seconds",
        );
        invalid(
            LambdaFunctionConfig::from_parts(
                "bad",
                Some("python3.12".to_string()),
                Some("index.handler".to_string()),
                Some("code".to_string()),
                None,
                None,
                None,
                None,
                BTreeMap::from([("bad-key".to_string(), "value".to_string())]),
                None,
                false,
            ),
            "env key",
        );
        invalid(
            LambdaConfig::new(
                true,
                false,
                vec![zip_config("echo", Some("a")), zip_config("echo", Some("b"))],
            ),
            "duplicate",
        );

        let config = LambdaConfig::new(
            true,
            true,
            vec![
                zip_config("zeta", Some("z")),
                zip_config("alpha", Some("a")),
            ],
        )
        .expect("lambda config");
        assert!(config.enabled());
        assert!(config.strict());
        assert_eq!(
            config
                .functions()
                .iter()
                .map(LambdaFunctionConfig::name)
                .collect::<Vec<_>>(),
            vec!["alpha", "zeta"]
        );
    }
}
