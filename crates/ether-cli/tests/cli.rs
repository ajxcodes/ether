#![deny(unused_must_use)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

fn ether(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ether"))
        .args(args)
        .output()
        .expect("failed to execute ether binary")
}

fn ether_in(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ether"))
        .current_dir(dir)
        .args(args)
        .output()
        .expect("failed to execute ether binary")
}

fn ether_with_env(args: &[&str], envs: &[(&str, &str)], remove: &[&str]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_ether"));
    command.args(args);
    for key in remove {
        command.env_remove(key);
    }
    for (key, value) in envs {
        command.env(key, value);
    }
    command.output().expect("failed to execute ether binary")
}

fn ether_in_with_env(dir: &Path, args: &[&str], envs: &[(&str, &str)], remove: &[&str]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_ether"));
    command.current_dir(dir);
    command.args(args);
    for key in remove {
        command.env_remove(key);
    }
    for (key, value) in envs {
        command.env(key, value);
    }
    command.output().expect("failed to execute ether binary")
}

fn stdout(output: Output) -> String {
    assert!(
        output.status.success(),
        "ether failed: stdout={} stderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).expect("stdout must be utf8")
}

fn expected_edition() -> &'static str {
    if cfg!(feature = "pro") {
        "pro"
    } else {
        "oss"
    }
}

fn unique_temp_path(prefix: &str) -> PathBuf {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let count = COUNTER.fetch_add(1, Ordering::SeqCst);
    std::env::temp_dir().join(format!("{prefix}-{}-{count}", std::process::id()))
}

struct TempWorkspace {
    path: PathBuf,
}

impl TempWorkspace {
    fn new(prefix: &str) -> Self {
        let path = unique_temp_path(prefix);
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempWorkspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn assert_envelope_key_order(raw: &str) {
    assert!(
        raw.ends_with('\n') && raw.matches('\n').count() == 1,
        "JSON output must be one line ending in a single newline: {raw:?}"
    );
    let keys = [
        "\"ok\":",
        "\"command\":",
        "\"sandbox_id\":",
        "\"timestamp\":",
        "\"data\":",
        "\"error\":",
    ];
    assert!(raw.starts_with("{\"ok\":"), "envelope: {raw}");
    let mut cursor = 0;
    for key in keys {
        let position = raw[cursor..]
            .find(key)
            .unwrap_or_else(|| panic!("missing key {key:?} in {raw:?}"));
        cursor += position + key.len();
    }
}

fn parse_json(raw: &str) -> serde_json::Value {
    serde_json::from_str(raw).unwrap_or_else(|error| panic!("invalid JSON ({error}): {raw:?}"))
}

fn assert_json_fields_in_order(raw: &str, start_needle: &str, fields: &[&str]) {
    let start = raw
        .find(start_needle)
        .unwrap_or_else(|| panic!("missing {start_needle:?} in {raw:?}"));
    let slice = &raw[start + start_needle.len()..];
    let mut cursor = 0usize;
    for field in fields {
        let needle = format!("\"{field}\":");
        let position = slice[cursor..]
            .find(&needle)
            .unwrap_or_else(|| panic!("missing field {field:?} in {slice:?}"));
        cursor += position + needle.len();
    }
}

#[test]
fn version_prints_crate_version() {
    let output = stdout(ether(&["--version"]));
    assert_eq!(output, "ether 0.1.5\n");
}

#[test]
fn help_documents_phase_one_command_surface() {
    let output = stdout(ether(&["--help"]));
    for token in [
        "doctor",
        "init",
        "up",
        "down",
        "status",
        "prune",
        "--json",
        "--worktree",
    ] {
        assert!(
            output.contains(token),
            "help output must mention {token:?}: {output}"
        );
    }
}

#[test]
fn json_output_uses_deterministic_envelope_for_no_runtime_status() {
    let workspace = TempWorkspace::new("ether-cli-status");
    let missing = workspace.path().join("missing.sock");
    let missing_string = missing.to_string_lossy().into_owned();
    let env = [("ETHER_CONTAINER_SOCKET", missing_string.as_str())];

    let first = stdout(ether_in_with_env(
        workspace.path(),
        &["--json", "status"],
        &env,
        &["DOCKER_HOST"],
    ));
    let second = stdout(ether_in_with_env(
        workspace.path(),
        &["--json", "status"],
        &env,
        &["DOCKER_HOST"],
    ));
    assert_eq!(
        first, second,
        "status output must be byte-identical across runs"
    );
    assert_envelope_key_order(&first);
    let value = parse_json(&first);
    assert_eq!(value["ok"], true);
    assert_eq!(value["command"], "status");
    assert_eq!(value["data"]["status"], "STOPPED");
    assert_eq!(value["data"]["health"], "stopped");
}

#[test]
fn worktree_flag_is_accepted_before_and_after_subcommand() {
    let workspace = TempWorkspace::new("ether-cli-worktree");
    let missing = workspace.path().join("missing.sock");
    let missing_string = missing.to_string_lossy().into_owned();
    let env = [("ETHER_CONTAINER_SOCKET", missing_string.as_str())];
    let before = stdout(ether_in_with_env(
        workspace.path(),
        &["--json", "--worktree", "wt-1", "status"],
        &env,
        &["DOCKER_HOST"],
    ));
    let after = stdout(ether_in_with_env(
        workspace.path(),
        &["status", "--json", "--worktree", "wt-1"],
        &env,
        &["DOCKER_HOST"],
    ));
    assert_eq!(before, after);
    assert!(before.contains("\"worktree\":\"wt-1\""));
    assert_eq!(
        before,
        format!(
            "{{\"ok\":true,\"command\":\"status\",\"sandbox_id\":null,\"timestamp\":null,\"data\":{{\"status\":\"STOPPED\",\"worktree\":\"wt-1\",\"edition\":\"{}\",\"sandbox_id\":\"ether\",\"container_id\":null,\"container_name\":\"ether-sandbox-ether-ministack\",\"container_running\":false,\"container_state\":\"unknown\",\"health\":\"stopped\",\"uptime_seconds\":null,\"ports\":[],\"endpoint_url\":null}},\"error\":null}}\n",
            expected_edition()
        )
    );
}

#[test]
fn up_json_uses_zero_file_default_blueprint_without_ether_toml() {
    let workspace = TempWorkspace::new("ether-cli-up-default");
    let missing = workspace.path().join("missing.sock");
    let missing_string = missing.to_string_lossy().into_owned();
    let env = [("ETHER_CONTAINER_SOCKET", missing_string.as_str())];
    let output = ether_in_with_env(workspace.path(), &["up", "--json"], &env, &["DOCKER_HOST"]);
    assert!(!output.status.success());
    let raw = String::from_utf8(output.stdout).expect("stdout must be utf8");
    let value = parse_json(&raw);
    assert_eq!(value["ok"], false);
    assert_eq!(value["command"], "up");
    assert_eq!(value["data"], serde_json::Value::Null);
    assert_eq!(value["error"]["code"], "runtime");
    assert!(!workspace.path().join(".ether.toml").exists());
    assert!(!workspace.path().join(".ether").exists());
}

#[test]
fn up_json_reports_invalid_manifest_error_envelope() {
    let workspace = TempWorkspace::new("ether-cli-up-invalid");
    fs::write(
        workspace.path().join(".ether.toml"),
        "[sandbox]\nname = \"demo\"\n\n[cloud.ministack]\nport = 70000\n",
    )
    .expect("write manifest");

    let output = ether_in(workspace.path(), &["up", "--json"]);
    assert!(!output.status.success());
    let raw = String::from_utf8(output.stdout).expect("stdout must be utf8");
    let value = parse_json(&raw);
    assert_eq!(value["ok"], false);
    assert_eq!(value["command"], "up");
    assert_eq!(value["data"], serde_json::Value::Null);
    assert_eq!(value["error"]["code"], "invalid_manifest");
    let message = value["error"]["message"]
        .as_str()
        .expect("error message string");
    assert!(message.contains("port"), "{message}");
    assert!(message.contains("65535"), "{message}");

    fs::write(
        workspace.path().join(".ether.toml"),
        "[sandbox]\nname = \"demo\"\n\n[cloud.ministack]\nservices = [\"s3\", \"S3!\"]\n",
    )
    .expect("write manifest");
    let output = ether_in(workspace.path(), &["up", "--json"]);
    assert!(!output.status.success());
    let raw = String::from_utf8(output.stdout).expect("stdout must be utf8");
    let value = parse_json(&raw);
    assert_eq!(value["ok"], false);
    assert_eq!(value["command"], "up");
    assert_eq!(value["data"], serde_json::Value::Null);
    assert_eq!(value["error"]["code"], "invalid_manifest");
    let message = value["error"]["message"]
        .as_str()
        .expect("error message string");
    assert!(message.to_lowercase().contains("service"), "{message}");
    assert!(message.contains("S3!"), "{message}");
}

#[test]
fn init_json_writes_valid_manifest_and_gitignore_idempotently() {
    let workspace = TempWorkspace::new("ether-cli-init");
    fs::write(workspace.path().join(".gitignore"), "node_modules/\n").expect("write gitignore");

    let first = stdout(ether_in(workspace.path(), &["init", "--json"]));
    let first_value = parse_json(&first);
    assert_eq!(first_value["ok"], true);
    assert_eq!(first_value["command"], "init");
    assert_eq!(first_value["sandbox_id"], serde_json::Value::Null);
    assert_eq!(first_value["timestamp"], serde_json::Value::Null);
    assert_eq!(first_value["error"], serde_json::Value::Null);
    assert_eq!(
        first_value["data"],
        serde_json::json!({
            "manifest": ".ether.toml",
            "gitignore": ".gitignore",
            "manifest_written": true,
            "gitignore_updated": true,
        })
    );

    let manifest_path = workspace.path().join(".ether.toml");
    let manifest_bytes = fs::read(&manifest_path).expect("manifest written");
    let manifest_text = String::from_utf8(manifest_bytes.clone()).expect("manifest utf8");
    assert!(manifest_text.starts_with('#'));
    let parsed =
        ether_core::FileManifestLoader::load_ether_manifest(&manifest_path).expect("parseable");
    assert_eq!(parsed, ether_core::EtherManifest::zero_file_default());

    let gitignore_path = workspace.path().join(".gitignore");
    let gitignore_bytes = fs::read(&gitignore_path).expect("gitignore updated");
    let gitignore_text = String::from_utf8(gitignore_bytes.clone()).expect("gitignore utf8");
    let lines: Vec<&str> = gitignore_text.lines().map(str::trim).collect();
    assert_eq!(lines.iter().filter(|line| **line == ".ether/").count(), 1);
    assert!(lines.contains(&"node_modules/"));

    let second = stdout(ether_in(workspace.path(), &["init", "--json"]));
    let second_value = parse_json(&second);
    assert_eq!(second_value["ok"], true);
    assert_eq!(second_value["data"]["manifest_written"], false);
    assert_eq!(second_value["data"]["gitignore_updated"], false);
    assert_eq!(fs::read(&manifest_path).expect("manifest"), manifest_bytes);
    assert_eq!(
        fs::read(&gitignore_path).expect("gitignore"),
        gitignore_bytes
    );
}

#[test]
fn init_force_rewrites_manifest_and_json_reports_writes() {
    let workspace = TempWorkspace::new("ether-cli-init-force");
    let initial = stdout(ether_in(workspace.path(), &["init", "--json"]));
    let initial_value = parse_json(&initial);
    assert_eq!(initial_value["data"]["manifest_written"], true);
    assert_eq!(initial_value["data"]["gitignore_updated"], true);

    let manifest_path = workspace.path().join(".ether.toml");
    let template_bytes = fs::read(&manifest_path).expect("manifest");
    let gitignore_path = workspace.path().join(".gitignore");
    let gitignore_bytes = fs::read(&gitignore_path).expect("gitignore");

    fs::write(&manifest_path, "[sandbox]\nname = \"edited\"\n").expect("modify manifest");
    let forced = stdout(ether_in(workspace.path(), &["init", "--force", "--json"]));
    let forced_value = parse_json(&forced);
    assert_eq!(forced_value["ok"], true);
    assert_eq!(forced_value["command"], "init");
    assert_eq!(forced_value["data"]["manifest_written"], true);
    assert_eq!(forced_value["data"]["gitignore_updated"], false);
    assert_eq!(fs::read(&manifest_path).expect("manifest"), template_bytes);
    assert_eq!(
        fs::read(&gitignore_path).expect("gitignore"),
        gitignore_bytes
    );
    let gitignore_text = String::from_utf8(gitignore_bytes).expect("gitignore utf8");
    assert_eq!(
        gitignore_text
            .lines()
            .map(str::trim)
            .filter(|line| *line == ".ether/")
            .count(),
        1
    );
}

#[test]
fn json_envelope_uses_standardized_contract_for_all_subcommands() {
    let workspace = TempWorkspace::new("ether-cli-envelope");
    let missing_socket = workspace.path().join("missing-podman.sock");
    let missing_socket_string = missing_socket.to_string_lossy().into_owned();
    let env = [("ETHER_CONTAINER_SOCKET", missing_socket_string.as_str())];

    let doctor_first = stdout(ether_in_with_env(
        workspace.path(),
        &["doctor", "--json"],
        &env,
        &["DOCKER_HOST"],
    ));
    let doctor_second = stdout(ether_in_with_env(
        workspace.path(),
        &["doctor", "--json"],
        &env,
        &["DOCKER_HOST"],
    ));
    assert_eq!(doctor_first, doctor_second);
    assert_envelope_key_order(&doctor_first);
    assert_eq!(
        parse_json(&doctor_first)["timestamp"],
        serde_json::Value::Null
    );

    let status_first = stdout(ether_in_with_env(
        workspace.path(),
        &["--json", "status"],
        &env,
        &["DOCKER_HOST"],
    ));
    let status_second = stdout(ether_in_with_env(
        workspace.path(),
        &["--json", "status"],
        &env,
        &["DOCKER_HOST"],
    ));
    assert_eq!(status_first, status_second);
    assert_envelope_key_order(&status_first);
    let status_value = parse_json(&status_first);
    assert_eq!(status_value["ok"], true);
    assert_eq!(status_value["command"], "status");
    assert_eq!(status_value["timestamp"], serde_json::Value::Null);

    let up_output = ether_in_with_env(workspace.path(), &["--json", "up"], &env, &["DOCKER_HOST"]);
    assert!(!up_output.status.success());
    let up_raw = String::from_utf8(up_output.stdout).expect("stdout must be utf8");
    assert_envelope_key_order(&up_raw);
    let up_value = parse_json(&up_raw);
    assert_eq!(up_value["ok"], false);
    assert_eq!(up_value["command"], "up");
    assert_eq!(up_value["timestamp"], serde_json::Value::Null);

    let down_raw = stdout(ether_in_with_env(
        workspace.path(),
        &["--json", "down"],
        &env,
        &["DOCKER_HOST"],
    ));
    assert_envelope_key_order(&down_raw);
    let down_value = parse_json(&down_raw);
    assert_eq!(down_value["ok"], true);
    assert_eq!(down_value["command"], "down");
    assert_eq!(down_value["timestamp"], serde_json::Value::Null);
    assert_eq!(down_value["data"]["status"], "STOPPED");

    let prune_raw = stdout(ether_in_with_env(
        workspace.path(),
        &["--json", "prune", "--all"],
        &env,
        &["DOCKER_HOST"],
    ));
    assert_envelope_key_order(&prune_raw);
    let prune_value = parse_json(&prune_raw);
    assert_eq!(prune_value["ok"], true);
    assert_eq!(prune_value["command"], "prune");
    assert_eq!(prune_value["timestamp"], serde_json::Value::Null);

    let init_workspace = TempWorkspace::new("ether-cli-envelope-init");
    let init_first = stdout(ether_in(init_workspace.path(), &["init", "--json"]));
    assert_envelope_key_order(&init_first);
    assert_eq!(
        parse_json(&init_first)["timestamp"],
        serde_json::Value::Null
    );
    let init_second = stdout(ether_in(init_workspace.path(), &["init", "--json"]));
    let init_third = stdout(ether_in(init_workspace.path(), &["init", "--json"]));
    assert_eq!(init_second, init_third);
    assert_envelope_key_order(&init_second);
}

#[test]
fn doctor_json_emits_standardized_envelope_with_nested_report() {
    let workspace = TempWorkspace::new("ether-cli-doctor-standard");
    let missing = workspace.path().join("missing-podman.sock");
    let missing_string = missing.to_string_lossy().into_owned();
    let env = [("ETHER_CONTAINER_SOCKET", missing_string.as_str())];

    let output = ether_in_with_env(
        workspace.path(),
        &["doctor", "--json"],
        &env,
        &["DOCKER_HOST"],
    );
    assert!(
        output.status.success(),
        "unavailable runtime is a valid diagnostic: stderr={}",
        String::from_utf8_lossy(&output.stderr)
    );
    let raw = String::from_utf8(output.stdout).expect("stdout must be utf8");
    assert_envelope_key_order(&raw);
    let value = parse_json(&raw);
    assert_eq!(value["ok"], true);
    assert_eq!(value["command"], "doctor");
    assert_eq!(value["sandbox_id"], serde_json::Value::Null);
    assert_eq!(value["timestamp"], serde_json::Value::Null);
    assert_eq!(value["error"], serde_json::Value::Null);
    let data = value["data"].as_object().expect("data object");
    assert_eq!(data.len(), 9);
    let expected_fields = [
        "\"edition\":",
        "\"status\":",
        "\"engine\":",
        "\"version\":",
        "\"socket_path\":",
        "\"rootless\":",
        "\"arch\":",
        "\"os\":",
        "\"warnings\":",
    ];
    let mut cursor = raw.find("\"data\":").expect("data key");
    for field in expected_fields {
        let position = raw[cursor..]
            .find(field)
            .unwrap_or_else(|| panic!("missing data field {field:?} in {raw:?}"));
        cursor += position + field.len();
    }
    assert_eq!(value["data"]["edition"], expected_edition());
    assert_eq!(value["data"]["status"], "unavailable");
    assert_eq!(value["data"]["engine"], "none");
    assert_eq!(value["data"]["version"], serde_json::Value::Null);
    assert_eq!(value["data"]["socket_path"], serde_json::Value::Null);
    assert_eq!(value["data"]["rootless"], false);
    assert_eq!(value["data"]["arch"], std::env::consts::ARCH);
    assert_eq!(value["data"]["os"], std::env::consts::OS);
    assert!(value["data"]["warnings"].is_array());
}

#[cfg(unix)]
#[test]
fn doctor_json_reports_detected_runtime_schema() {
    use std::io::{Read, Write};
    use std::os::unix::net::UnixListener;
    use std::sync::atomic::AtomicBool;
    use std::sync::Arc;
    use std::thread;
    use std::time::Duration;

    let dir = unique_temp_path("ether-cli-doctor-mock");
    fs::create_dir_all(&dir).expect("create temp dir");
    let socket_path = dir.join("podman.sock");
    let listener = UnixListener::bind(&socket_path).expect("bind unix listener");
    listener
        .set_nonblocking(true)
        .expect("set listener nonblocking");
    let stop = Arc::new(AtomicBool::new(false));
    let stop_thread = stop.clone();

    let server = thread::spawn(move || {
        while !stop_thread.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let mut request = Vec::new();
                    let mut buffer = [0u8; 1024];
                    loop {
                        match stream.read(&mut buffer) {
                            Ok(0) => break,
                            Ok(read) => {
                                request.extend_from_slice(&buffer[..read]);
                                if request.windows(4).any(|window| window == b"\r\n\r\n") {
                                    break;
                                }
                            }
                            Err(_) => break,
                        }
                    }
                    let request_line = request.split(|&byte| byte == b'\n').next().unwrap_or(&[]);
                    let request_text = String::from_utf8_lossy(request_line);
                    let body: &[u8] = if request_text.contains("/_ping") {
                        b"OK"
                    } else {
                        br#"{"Version":"5.2.1","ApiVersion":"5.2.1","Rootless":true}"#
                    };
                    let headers = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all(headers.as_bytes());
                    let _ = stream.write_all(body);
                    let _ = stream.flush();
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(5));
                }
                Err(_) => break,
            }
        }
    });

    let socket_string = socket_path.to_string_lossy().into_owned();
    let first = stdout(ether_with_env(
        &["doctor", "--json"],
        &[("ETHER_CONTAINER_SOCKET", socket_string.as_str())],
        &["DOCKER_HOST"],
    ));
    let second = stdout(ether_with_env(
        &["doctor", "--json"],
        &[("ETHER_CONTAINER_SOCKET", socket_string.as_str())],
        &["DOCKER_HOST"],
    ));

    stop.store(true, Ordering::SeqCst);
    server.join().expect("mock server thread");
    let _ = fs::remove_dir_all(&dir);

    assert_eq!(first, second, "doctor JSON must be deterministic");
    assert_eq!(first.matches('\n').count(), 1);
    assert_envelope_key_order(&first);
    let report = parse_json(&first);
    assert_eq!(report["ok"], true);
    assert_eq!(report["command"], "doctor");
    assert_eq!(report["sandbox_id"], serde_json::Value::Null);
    assert_eq!(report["timestamp"], serde_json::Value::Null);
    assert_eq!(report["error"], serde_json::Value::Null);
    assert_eq!(report["data"]["edition"], expected_edition());
    assert_eq!(report["data"]["status"], "ok");
    assert_eq!(report["data"]["engine"], "podman");
    assert_eq!(report["data"]["version"], "5.2.1");
    assert_eq!(report["data"]["socket_path"], socket_string);
    assert_eq!(report["data"]["rootless"], true);
    assert_eq!(report["data"]["arch"], std::env::consts::ARCH);
    assert_eq!(report["data"]["os"], std::env::consts::OS);
    assert_eq!(report["data"]["warnings"], serde_json::json!([]));

    let socket_json = serde_json::to_string(&socket_string).expect("socket json");
    let expected = format!(
        "{{\"ok\":true,\"command\":\"doctor\",\"sandbox_id\":null,\"timestamp\":null,\"data\":{{\"edition\":\"{}\",\"status\":\"ok\",\"engine\":\"podman\",\"version\":\"5.2.1\",\"socket_path\":{socket_json},\"rootless\":true,\"arch\":\"{}\",\"os\":\"{}\",\"warnings\":[]}},\"error\":null}}\n",
        expected_edition(),
        std::env::consts::ARCH,
        std::env::consts::OS,
    );
    assert_eq!(first, expected);
}

#[test]
fn doctor_json_reports_unavailable_schema_deterministically() {
    let missing = unique_temp_path("ether-cli-doctor-missing").join("podman.sock");
    let missing_string = missing.to_string_lossy().into_owned();
    let env = [("ETHER_CONTAINER_SOCKET", missing_string.as_str())];

    let first = stdout(ether_with_env(
        &["doctor", "--json"],
        &env,
        &["DOCKER_HOST"],
    ));
    let second = stdout(ether_with_env(
        &["doctor", "--json"],
        &env,
        &["DOCKER_HOST"],
    ));

    assert_eq!(first, second, "doctor JSON must be deterministic");
    assert!(first.ends_with('\n') && first.matches('\n').count() == 1);
    let report = parse_json(&first);
    assert_eq!(report["ok"], true);
    assert_eq!(report["command"], "doctor");
    assert_eq!(report["sandbox_id"], serde_json::Value::Null);
    assert_eq!(report["timestamp"], serde_json::Value::Null);
    assert_eq!(report["error"], serde_json::Value::Null);
    assert_eq!(report["data"]["edition"], expected_edition());
    assert_eq!(report["data"]["status"], "unavailable");
    assert_eq!(report["data"]["engine"], "none");
    assert_eq!(report["data"]["version"], serde_json::Value::Null);
    assert_eq!(report["data"]["socket_path"], serde_json::Value::Null);
    assert_eq!(report["data"]["rootless"], false);
    assert_eq!(report["data"]["arch"], std::env::consts::ARCH);
    assert_eq!(report["data"]["os"], std::env::consts::OS);
    let warnings = report["data"]["warnings"]
        .as_array()
        .expect("warnings array");
    assert!(warnings
        .iter()
        .any(|warning| warning.as_str().unwrap_or_default().contains("override")));

    let expected_warnings = vec![
        format!("explicit container socket override is not a usable socket: {missing_string}"),
        "no supported container runtime endpoint detected".to_string(),
        "hint: grant Docker socket access with: sudo usermod -aG docker \"$USER\" && newgrp docker"
            .to_string(),
        "hint: start the rootless Podman socket with: systemctl --user enable --now podman.socket"
            .to_string(),
    ];
    let warnings_json = serde_json::to_string(&expected_warnings).expect("warnings json");
    let expected = format!(
        "{{\"ok\":true,\"command\":\"doctor\",\"sandbox_id\":null,\"timestamp\":null,\"data\":{{\"edition\":\"{}\",\"status\":\"unavailable\",\"engine\":\"none\",\"version\":null,\"socket_path\":null,\"rootless\":false,\"arch\":\"{}\",\"os\":\"{}\",\"warnings\":{warnings_json}}},\"error\":null}}\n",
        expected_edition(),
        std::env::consts::ARCH,
        std::env::consts::OS,
    );
    assert_eq!(first, expected);
}

#[test]
fn doctor_human_output_is_deterministic() {
    let missing = unique_temp_path("ether-cli-doctor-human").join("podman.sock");
    let missing_string = missing.to_string_lossy().into_owned();
    let env = [("ETHER_CONTAINER_SOCKET", missing_string.as_str())];

    let first = stdout(ether_with_env(&["doctor"], &env, &["DOCKER_HOST"]));
    let second = stdout(ether_with_env(&["doctor"], &env, &["DOCKER_HOST"]));

    assert_eq!(first, second, "doctor human output must be deterministic");
    for label in [
        "status:",
        "engine:",
        "version:",
        "socket_path:",
        "rootless:",
        "arch:",
        "os:",
        "warnings:",
    ] {
        assert!(
            first.contains(&format!("\n{label}")) || first.starts_with(label),
            "human output must contain {label:?}: {first}"
        );
    }
    let expected = format!(
        "status: unavailable\nengine: none\nversion: none\nsocket_path: none\nrootless: false\narch: {}\nos: {}\nwarnings:\n  - explicit container socket override is not a usable socket: {missing_string}\n  - no supported container runtime endpoint detected\n  - hint: grant Docker socket access with: sudo usermod -aG docker \"$USER\" && newgrp docker\n  - hint: start the rootless Podman socket with: systemctl --user enable --now podman.socket\n",
        std::env::consts::ARCH,
        std::env::consts::OS,
    );
    assert_eq!(first, expected);
}

#[cfg(unix)]
mod mock_support {
    use std::collections::BTreeMap;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::os::unix::net::UnixListener;
    use std::path::Path;
    use std::sync::{Arc, Mutex};
    use std::thread;

    #[derive(Clone)]
    pub struct MockCacheCluster {
        pub engine: String,
        pub port: u16,
        pub num_cache_nodes: u16,
        pub auth_token_enabled: bool,
        pub transit_encryption_enabled: bool,
    }

    #[derive(Clone)]
    pub struct MockReplicationGroup {
        pub engine: String,
        pub num_node_groups: u16,
        pub replicas_per_node_group: u16,
        pub auth_token_enabled: bool,
        pub transit_encryption_enabled: bool,
    }

    #[derive(Clone)]
    pub struct MockSecret {
        pub value: String,
        pub description: Option<String>,
    }

    #[derive(Clone)]
    pub struct MockQueue {
        pub url: String,
        pub arn: String,
    }

    #[derive(Clone)]
    pub struct MockSubscription {
        pub arn: String,
        pub topic_arn: String,
        pub queue_arn: String,
    }

    #[derive(Clone)]
    #[allow(dead_code)]
    pub struct MockEventRule {
        pub event_pattern: String,
        pub state: String,
        pub description: Option<String>,
    }

    #[derive(Clone)]
    #[allow(dead_code)]
    pub struct MockEventTarget {
        pub target_arn: String,
        pub input: Option<String>,
    }

    #[derive(Clone)]
    pub struct MockEcsCluster {
        pub arn: String,
        pub status: String,
    }

    #[derive(Clone)]
    pub struct MockEcsTaskDefinition {
        pub arn: String,
        pub family: String,
        pub revision: u32,
        pub status: String,
        pub payload: serde_json::Value,
    }

    #[derive(Clone)]
    pub struct MockEcsService {
        pub arn: String,
        pub task_definition: String,
        pub status: String,
        pub desired_count: u16,
        pub network_configuration: serde_json::Value,
        pub polls: u32,
    }

    #[derive(Clone)]
    pub struct MockEcsTask {
        pub arn: String,
        pub task_definition_arn: String,
        pub family: String,
        pub cluster: String,
        pub last_status: String,
        pub desired_status: String,
        pub stop_code: Option<String>,
        pub stopped_reason: Option<String>,
        pub private_ip: Option<String>,
        pub network_mode: String,
        pub container_defs: Vec<serde_json::Value>,
        pub container_status: String,
        pub health_status: String,
        pub describe_ticks: u32,
        pub service: Option<String>,
    }

    pub struct MockState {
        pub alive: bool,
        pub port: u16,
        pub port_conflict: bool,
        pub sandbox_id: String,
        pub objects: BTreeMap<String, Vec<u8>>,
        pub rds_created: bool,
        pub rds_engine: String,
        pub rds_identifier: String,
        pub rds_port: u16,
        pub rds_actions: Vec<String>,
        pub rds_post_bodies: Vec<String>,
        pub cache_clusters: BTreeMap<String, MockCacheCluster>,
        pub replication_groups: BTreeMap<String, MockReplicationGroup>,
        pub secrets: BTreeMap<String, MockSecret>,
        pub queues: BTreeMap<String, MockQueue>,
        pub topics: BTreeMap<String, String>,
        pub subscriptions: BTreeMap<String, MockSubscription>,
        pub event_buses: BTreeMap<String, bool>,
        pub event_rules: BTreeMap<(String, String), MockEventRule>,
        pub event_targets: BTreeMap<(String, String, String), MockEventTarget>,
        pub ecs_clusters: BTreeMap<String, MockEcsCluster>,
        pub ecs_task_definitions: BTreeMap<String, Vec<MockEcsTaskDefinition>>,
        pub ecs_services: BTreeMap<(String, String), MockEcsService>,
        pub ecs_tasks: BTreeMap<String, MockEcsTask>,
        pub ecs_delete_not_found: bool,
        pub ecs_mutation_error: Option<String>,
        pub opensearch_domains: BTreeMap<String, serde_json::Value>,
        pub lambda_functions: BTreeMap<String, serde_json::Value>,
        pub api_apis: BTreeMap<String, serde_json::Value>,
        pub api_integrations: BTreeMap<String, Vec<serde_json::Value>>,
        pub api_routes: BTreeMap<String, Vec<serde_json::Value>>,
        pub api_stages: BTreeMap<String, serde_json::Value>,
        pub api_deployments: BTreeMap<String, Vec<serde_json::Value>>,
        pub api_calls: Vec<String>,
    }

    fn percent_decode(value: &str) -> String {
        let bytes = value.as_bytes();
        let mut decoded = Vec::with_capacity(bytes.len());
        let mut index = 0;
        while index < bytes.len() {
            if bytes[index] == b'+' {
                decoded.push(b' ');
                index += 1;
            } else if bytes[index] == b'%' && index + 2 < bytes.len() {
                let hex = &value[index + 1..index + 3];
                if let Ok(byte) = u8::from_str_radix(hex, 16) {
                    decoded.push(byte);
                    index += 3;
                } else {
                    decoded.push(bytes[index]);
                    index += 1;
                }
            } else {
                decoded.push(bytes[index]);
                index += 1;
            }
        }
        String::from_utf8_lossy(&decoded).into_owned()
    }

    fn form_params(body: &str) -> BTreeMap<String, String> {
        let mut params = BTreeMap::new();
        for pair in body.split('&') {
            if let Some((key, value)) = pair.split_once('=') {
                params.insert(percent_decode(key), percent_decode(value));
            }
        }
        params
    }

    fn rds_mock_instance_xml(identifier: &str, engine: &str, port: u16, status: &str) -> String {
        format!(
            "<DBInstance><DBInstanceIdentifier>{identifier}</DBInstanceIdentifier><DBInstanceStatus>{status}</DBInstanceStatus><Engine>{engine}</Engine><EngineVersion>16</EngineVersion><DBInstanceClass>db.t3.micro</DBInstanceClass><AllocatedStorage>20</AllocatedStorage><MasterUsername>ether</MasterUsername><DBName>ether</DBName><DBInstanceArn>arn:aws:rds:us-east-1:000000000000:db:{identifier}</DBInstanceArn><Endpoint><Address>rds-internal</Address><Port>{port}</Port></Endpoint></DBInstance>"
        )
    }

    fn rds_error_xml(code: &str, message: &str) -> String {
        format!(
            "<ErrorResponse><Error><Type>Sender</Type><Code>{code}</Code><Message>{message}</Message></Error></ErrorResponse>"
        )
    }

    fn cache_cluster_mock_xml(
        identifier: &str,
        cluster: &MockCacheCluster,
        status: &str,
    ) -> String {
        format!(
            "<CacheCluster><CacheClusterId>{identifier}</CacheClusterId><CacheClusterStatus>{status}</CacheClusterStatus><Engine>{}</Engine><EngineVersion>{}</EngineVersion><CacheNodeType>cache.t3.micro</CacheNodeType><NumCacheNodes>{}</NumCacheNodes><ARN>arn:aws:elasticache:us-east-1:000000000000:cluster:{identifier}</ARN><AuthTokenEnabled>{}</AuthTokenEnabled><TransitEncryptionEnabled>{}</TransitEncryptionEnabled><CacheNodes><CacheNode><Endpoint><Address>cache-internal</Address><Port>{}</Port></Endpoint></CacheNode></CacheNodes></CacheCluster>",
            cluster.engine,
            if cluster.engine == "memcached" { "1.6.17" } else { "7.0.12" },
            cluster.num_cache_nodes,
            cluster.auth_token_enabled,
            cluster.transit_encryption_enabled,
            cluster.port,
        )
    }

    fn describe_cache_clusters_mock_response(cluster_xml: &str) -> String {
        format!(
            "<DescribeCacheClustersResponse><DescribeCacheClustersResult><CacheClusters>{cluster_xml}</CacheClusters></DescribeCacheClustersResult></DescribeCacheClustersResponse>"
        )
    }

    fn replication_group_mock_xml(
        identifier: &str,
        group: &MockReplicationGroup,
        status: &str,
    ) -> String {
        let mut node_groups = String::new();
        for index in 0..group.num_node_groups {
            node_groups.push_str(&format!(
                "<NodeGroup><PrimaryEndpoint><Address>172.18.0.{}</Address><Port>6379</Port></PrimaryEndpoint></NodeGroup>",
                11 + index
            ));
        }
        format!(
            "<ReplicationGroup><ReplicationGroupId>{identifier}</ReplicationGroupId><Status>{status}</Status><Engine>{}</Engine><EngineVersion>{}</EngineVersion><CacheNodeType>cache.t3.micro</CacheNodeType><ClusterEnabled>true</ClusterEnabled><ClusterMode>enabled</ClusterMode><NumNodeGroups>{}</NumNodeGroups><ReplicasPerNodeGroup>{}</ReplicasPerNodeGroup><AuthTokenEnabled>{}</AuthTokenEnabled><TransitEncryptionEnabled>{}</TransitEncryptionEnabled><ARN>arn:aws:elasticache:us-east-1:000000000000:replicationgroup:{identifier}</ARN><ConfigurationEndpoint><Address>172.18.0.10</Address><Port>6379</Port></ConfigurationEndpoint><NodeGroups>{node_groups}</NodeGroups></ReplicationGroup>",
            group.engine,
            if group.engine == "valkey" { "8.0" } else { "7.0.12" },
            group.num_node_groups,
            group.replicas_per_node_group,
            group.auth_token_enabled,
            group.transit_encryption_enabled,
        )
    }

    fn describe_replication_groups_mock_response(group_xml: &str) -> String {
        format!(
            "<DescribeReplicationGroupsResponse><DescribeReplicationGroupsResult><ReplicationGroups>{group_xml}</ReplicationGroups></DescribeReplicationGroupsResult></DescribeReplicationGroupsResponse>"
        )
    }

    fn xml_error(code: &str, message: &str) -> String {
        format!(
            "<ErrorResponse><Error><Type>Sender</Type><Code>{code}</Code><Message>{message}</Message></Error></ErrorResponse>"
        )
    }

    fn json_error(kind: &str, message: &str) -> String {
        serde_json::json!({"__type": kind, "message": message}).to_string()
    }

    fn json_body(body: &[u8]) -> serde_json::Value {
        serde_json::from_slice(body).unwrap_or_else(|_| serde_json::json!({}))
    }

    fn route_json(
        target: &str,
        body: &[u8],
        state: &Arc<Mutex<MockState>>,
    ) -> (u16, &'static str, Vec<u8>) {
        let payload = json_body(body);
        let mut guard = state.lock().expect("state mutex");
        guard.api_calls.push(format!(
            "target={target} body={}",
            String::from_utf8_lossy(body)
        ));
        let string_field = |key: &str| {
            payload
                .get(key)
                .and_then(|value| value.as_str())
                .unwrap_or_default()
                .to_string()
        };
        match target {
            "secretsmanager.DescribeSecret" => {
                let name = string_field("SecretId");
                let Some(secret) = guard.secrets.get(&name).cloned() else {
                    return (
                        400,
                        "application/x-amz-json-1.1",
                        json_error("ResourceNotFoundException", "secret not found").into_bytes(),
                    );
                };
                let mut response = serde_json::json!({
                    "ARN": format!("arn:aws:secretsmanager:us-east-1:000000000000:secret:{name}"),
                    "Name": name,
                });
                if let Some(description) = secret.description {
                    response["Description"] = serde_json::Value::String(description);
                }
                (
                    200,
                    "application/x-amz-json-1.1",
                    response.to_string().into_bytes(),
                )
            }
            "secretsmanager.CreateSecret" => {
                let name = string_field("Name");
                if guard.secrets.contains_key(&name) {
                    return (
                        400,
                        "application/x-amz-json-1.1",
                        json_error("ResourceExistsException", "secret exists").into_bytes(),
                    );
                }
                let description = payload
                    .get("Description")
                    .and_then(|value| value.as_str())
                    .map(str::to_string);
                let secret = MockSecret {
                    value: string_field("SecretString"),
                    description,
                };
                guard.secrets.insert(name.clone(), secret);
                (
                    200,
                    "application/x-amz-json-1.1",
                    serde_json::json!({
                        "ARN": format!("arn:aws:secretsmanager:us-east-1:000000000000:secret:{name}"),
                        "Name": name,
                    })
                    .to_string()
                    .into_bytes(),
                )
            }
            "secretsmanager.PutSecretValue" => {
                let name = string_field("SecretId");
                let Some(secret) = guard.secrets.get_mut(&name) else {
                    return (
                        400,
                        "application/x-amz-json-1.1",
                        json_error("ResourceNotFoundException", "secret not found").into_bytes(),
                    );
                };
                secret.value = string_field("SecretString");
                (
                    200,
                    "application/x-amz-json-1.1",
                    serde_json::json!({
                        "ARN": format!("arn:aws:secretsmanager:us-east-1:000000000000:secret:{name}"),
                        "Name": name,
                        "VersionId": "v1",
                    })
                    .to_string()
                    .into_bytes(),
                )
            }
            "secretsmanager.DeleteSecret" => {
                let name = string_field("SecretId");
                if guard.secrets.remove(&name).is_none() {
                    return (
                        400,
                        "application/x-amz-json-1.1",
                        json_error("ResourceNotFoundException", "secret not found").into_bytes(),
                    );
                }
                (200, "application/x-amz-json-1.1", b"{}".to_vec())
            }
            "AWSEvents.CreateEventBus" => {
                let name = string_field("Name");
                if guard.event_buses.contains_key(&name) {
                    return (
                        400,
                        "application/x-amz-json-1.1",
                        json_error("ResourceAlreadyExistsException", "bus exists").into_bytes(),
                    );
                }
                guard.event_buses.insert(name, true);
                (200, "application/x-amz-json-1.1", b"{}".to_vec())
            }
            "AWSEvents.DeleteEventBus" => {
                let name = string_field("Name");
                if guard.event_buses.remove(&name).is_none() {
                    return (
                        400,
                        "application/x-amz-json-1.1",
                        json_error("ResourceNotFoundException", "bus not found").into_bytes(),
                    );
                }
                (200, "application/x-amz-json-1.1", b"{}".to_vec())
            }
            "AWSEvents.PutRule" => {
                let name = string_field("Name");
                let bus = string_field("EventBusName");
                if !guard.event_buses.contains_key(&bus) {
                    return (
                        400,
                        "application/x-amz-json-1.1",
                        json_error("ResourceNotFoundException", "bus not found").into_bytes(),
                    );
                }
                let rule = MockEventRule {
                    event_pattern: string_field("EventPattern"),
                    state: payload
                        .get("State")
                        .and_then(|value| value.as_str())
                        .unwrap_or("ENABLED")
                        .to_string(),
                    description: payload
                        .get("Description")
                        .and_then(|value| value.as_str())
                        .map(str::to_string),
                };
                guard.event_rules.insert((bus.clone(), name.clone()), rule);
                (
                    200,
                    "application/x-amz-json-1.1",
                    serde_json::json!({
                        "RuleArn": format!("arn:aws:events:us-east-1:000000000000:rule/{bus}/{name}"),
                    })
                    .to_string()
                    .into_bytes(),
                )
            }
            "AWSEvents.DeleteRule" => {
                let name = string_field("Name");
                let bus = string_field("EventBusName");
                if guard.event_rules.remove(&(bus, name)).is_none() {
                    return (
                        400,
                        "application/x-amz-json-1.1",
                        json_error("ResourceNotFoundException", "rule not found").into_bytes(),
                    );
                }
                (200, "application/x-amz-json-1.1", b"{}".to_vec())
            }
            "AWSEvents.PutTargets" => {
                let rule = string_field("Rule");
                let bus = string_field("EventBusName");
                if !guard.event_rules.contains_key(&(bus.clone(), rule.clone())) {
                    return (
                        400,
                        "application/x-amz-json-1.1",
                        json_error("ResourceNotFoundException", "rule not found").into_bytes(),
                    );
                }
                if let Some(targets) = payload.get("Targets").and_then(|value| value.as_array()) {
                    for target in targets {
                        let id = target
                            .get("Id")
                            .and_then(|value| value.as_str())
                            .unwrap_or_default()
                            .to_string();
                        let arn = target
                            .get("Arn")
                            .and_then(|value| value.as_str())
                            .unwrap_or_default()
                            .to_string();
                        let input = target
                            .get("Input")
                            .and_then(|value| value.as_str())
                            .map(str::to_string);
                        guard.event_targets.insert(
                            (bus.clone(), rule.clone(), id),
                            MockEventTarget {
                                target_arn: arn,
                                input,
                            },
                        );
                    }
                }
                (
                    200,
                    "application/x-amz-json-1.1",
                    serde_json::json!({"FailedEntryCount": 0, "FailedEntries": []})
                        .to_string()
                        .into_bytes(),
                )
            }
            "AWSEvents.RemoveTargets" => {
                let rule = string_field("Rule");
                let bus = string_field("EventBusName");
                if !guard.event_rules.contains_key(&(bus.clone(), rule.clone())) {
                    return (
                        400,
                        "application/x-amz-json-1.1",
                        json_error("ResourceNotFoundException", "rule not found").into_bytes(),
                    );
                }
                if let Some(ids) = payload.get("Ids").and_then(|value| value.as_array()) {
                    for id in ids {
                        if let Some(id) = id.as_str() {
                            guard.event_targets.remove(&(
                                bus.clone(),
                                rule.clone(),
                                id.to_string(),
                            ));
                        }
                    }
                }
                (
                    200,
                    "application/x-amz-json-1.1",
                    serde_json::json!({"FailedEntryCount": 0, "FailedEntries": []})
                        .to_string()
                        .into_bytes(),
                )
            }
            _ => (
                400,
                "application/x-amz-json-1.1",
                json_error("UnknownOperationException", target).into_bytes(),
            ),
        }
    }

    fn ecs_family_from_reference(reference: &str) -> String {
        let after_slash = reference.rsplit('/').next().unwrap_or(reference);
        after_slash
            .split(':')
            .next()
            .unwrap_or(after_slash)
            .to_string()
    }

    fn ecs_task_definition_json(definition: &MockEcsTaskDefinition) -> serde_json::Value {
        let mut object = match &definition.payload {
            serde_json::Value::Object(map) => map.clone(),
            _ => serde_json::Map::new(),
        };
        object.insert(
            "taskDefinitionArn".to_string(),
            serde_json::json!(definition.arn),
        );
        object.insert("family".to_string(), serde_json::json!(definition.family));
        object.insert(
            "revision".to_string(),
            serde_json::json!(definition.revision),
        );
        object.insert("status".to_string(), serde_json::json!(definition.status));
        serde_json::Value::Object(object)
    }

    fn ecs_find_task_definition<'a>(
        state: &'a MockState,
        reference: &str,
    ) -> Option<&'a MockEcsTaskDefinition> {
        if reference.contains("task-definition/") {
            return state
                .ecs_task_definitions
                .values()
                .flat_map(|items| items.iter())
                .find(|item| item.arn == reference);
        }
        let family = ecs_family_from_reference(reference);
        state
            .ecs_task_definitions
            .get(&family)
            .and_then(|items| items.last())
    }

    fn ecs_task_def_parts(
        state: &MockState,
        task_definition: &str,
        fallback_family: &str,
    ) -> (Vec<serde_json::Value>, String, String) {
        match ecs_find_task_definition(state, task_definition) {
            Some(definition) => {
                let containers = definition
                    .payload
                    .get("containerDefinitions")
                    .and_then(|value| value.as_array())
                    .cloned()
                    .unwrap_or_default();
                let network_mode = definition
                    .payload
                    .get("networkMode")
                    .and_then(|value| value.as_str())
                    .unwrap_or("bridge")
                    .to_string();
                let family = definition.family.clone();
                (containers, network_mode, family)
            }
            None => (
                vec![serde_json::json!({"name": fallback_family, "image": "redis:7-alpine"})],
                "bridge".to_string(),
                fallback_family.to_string(),
            ),
        }
    }

    fn ecs_container_json(template: &serde_json::Value, task: &MockEcsTask) -> serde_json::Value {
        let name = template
            .get("name")
            .and_then(|value| value.as_str())
            .unwrap_or("container");
        let task_suffix = task.arn.rsplit('/').next().unwrap_or(&task.arn);
        let mut object = serde_json::Map::new();
        object.insert("name".to_string(), serde_json::json!(name));
        object.insert(
            "containerArn".to_string(),
            serde_json::json!(format!(
                "arn:aws:ecs:us-east-1:000000000000:container/{task_suffix}/{name}"
            )),
        );
        object.insert(
            "runtimeId".to_string(),
            serde_json::json!(format!("runtime-{task_suffix}-{name}")),
        );
        object.insert(
            "lastStatus".to_string(),
            serde_json::json!(task.container_status),
        );
        object.insert(
            "healthStatus".to_string(),
            serde_json::json!(task.health_status),
        );
        if let Some(bindings) = template
            .get("portMappings")
            .and_then(|value| value.as_array())
        {
            let mut network_bindings = Vec::new();
            for binding in bindings {
                let Some(container_port) = binding
                    .get("containerPort")
                    .and_then(|value| value.as_u64())
                else {
                    continue;
                };
                if task.network_mode == "bridge" {
                    let host_port = binding
                        .get("hostPort")
                        .and_then(|value| value.as_u64())
                        .unwrap_or(container_port);
                    network_bindings.push(serde_json::json!({
                        "containerPort": container_port,
                        "hostPort": host_port,
                        "protocol": "tcp",
                    }));
                } else {
                    network_bindings.push(serde_json::json!({
                        "containerPort": container_port,
                        "protocol": "tcp",
                    }));
                }
            }
            if !network_bindings.is_empty() {
                object.insert(
                    "networkBindings".to_string(),
                    serde_json::Value::Array(network_bindings),
                );
            }
        }
        if task.network_mode == "awsvpc" {
            if let Some(ip) = &task.private_ip {
                object.insert(
                    "networkInterfaces".to_string(),
                    serde_json::json!([{"privateIpv4Address": ip}]),
                );
            }
        }
        serde_json::Value::Object(object)
    }

    fn ecs_task_json(task: &MockEcsTask) -> serde_json::Value {
        let mut object = serde_json::Map::new();
        object.insert("taskArn".to_string(), serde_json::json!(task.arn));
        object.insert(
            "taskDefinitionArn".to_string(),
            serde_json::json!(task.task_definition_arn),
        );
        object.insert(
            "lastStatus".to_string(),
            serde_json::json!(task.last_status),
        );
        object.insert(
            "desiredStatus".to_string(),
            serde_json::json!(task.desired_status),
        );
        if let Some(stop_code) = &task.stop_code {
            object.insert("stopCode".to_string(), serde_json::json!(stop_code));
        }
        if let Some(reason) = &task.stopped_reason {
            object.insert("stoppedReason".to_string(), serde_json::json!(reason));
        }
        if task.network_mode == "awsvpc" {
            if let Some(ip) = &task.private_ip {
                object.insert(
                    "attachments".to_string(),
                    serde_json::json!([{
                        "type": "ElasticNetworkInterface",
                        "details": [{"name": "privateIPv4Address", "value": ip}],
                    }]),
                );
            }
        }
        let containers: Vec<serde_json::Value> = task
            .container_defs
            .iter()
            .map(|template| ecs_container_json(template, task))
            .collect();
        object.insert(
            "containers".to_string(),
            serde_json::Value::Array(containers),
        );
        serde_json::Value::Object(object)
    }

    fn ecs_service_json(
        service: &MockEcsService,
        service_name: &str,
        running_count: u16,
        pending_count: u16,
    ) -> serde_json::Value {
        serde_json::json!({
            "serviceName": service_name,
            "serviceArn": service.arn,
            "taskDefinition": service.task_definition,
            "status": service.status,
            "desiredCount": service.desired_count,
            "runningCount": running_count,
            "pendingCount": pending_count,
            "networkConfiguration": service.network_configuration,
            "deployments": [{"rolloutState": "COMPLETED", "rolloutStateReason": ""}],
        })
    }

    fn ecs_service_counts(state: &MockState, cluster: &str, service_name: &str) -> (u16, u16) {
        let mut running = 0u16;
        let mut pending = 0u16;
        for task in state.ecs_tasks.values() {
            if task.cluster == cluster && task.service.as_deref() == Some(service_name) {
                match task.last_status.as_str() {
                    "RUNNING" => running += 1,
                    "STOPPED" => {}
                    _ => pending += 1,
                }
            }
        }
        (running, pending)
    }

    fn ecs_ensure_service_tasks(state: &mut MockState, cluster: &str, service_name: &str) {
        let Some(service) = state
            .ecs_services
            .get(&(cluster.to_string(), service_name.to_string()))
            .cloned()
        else {
            return;
        };
        let existing: Vec<String> = state
            .ecs_tasks
            .values()
            .filter(|task| task.cluster == cluster && task.service.as_deref() == Some(service_name))
            .map(|task| task.arn.clone())
            .collect();
        let mut index = existing.len();
        while index < usize::from(service.desired_count) {
            let fallback_family = ecs_family_from_reference(&service.task_definition);
            let (container_defs, network_mode, family) =
                ecs_task_def_parts(state, &service.task_definition, &fallback_family);
            let arn = format!("arn:aws:ecs:us-east-1:000000000000:task/{cluster}/{family}-{index}");
            let private_ip = if network_mode == "awsvpc" {
                Some(format!("172.18.0.{}", 10 + index))
            } else {
                None
            };
            state.ecs_tasks.insert(
                arn.clone(),
                MockEcsTask {
                    arn,
                    task_definition_arn: service.task_definition.clone(),
                    family,
                    cluster: cluster.to_string(),
                    last_status: "PENDING".to_string(),
                    desired_status: "RUNNING".to_string(),
                    stop_code: None,
                    stopped_reason: None,
                    private_ip,
                    network_mode,
                    container_defs,
                    container_status: "PENDING".to_string(),
                    health_status: "UNKNOWN".to_string(),
                    describe_ticks: 0,
                    service: Some(service_name.to_string()),
                },
            );
            index += 1;
        }
    }

    fn ecs_advance_service(state: &mut MockState, cluster: &str, service_name: &str) {
        let key = (cluster.to_string(), service_name.to_string());
        let ready = {
            let Some(service) = state.ecs_services.get_mut(&key) else {
                return;
            };
            service.polls += 1;
            service.polls >= 2
        };
        let task_arns: Vec<String> = if ready {
            state
                .ecs_tasks
                .values()
                .filter(|task| {
                    task.cluster == cluster && task.service.as_deref() == Some(service_name)
                })
                .map(|task| task.arn.clone())
                .collect()
        } else {
            Vec::new()
        };
        for arn in task_arns {
            if let Some(task) = state.ecs_tasks.get_mut(&arn) {
                if task.last_status != "STOPPED" {
                    task.last_status = "RUNNING".to_string();
                    task.desired_status = "RUNNING".to_string();
                    task.container_status = "RUNNING".to_string();
                }
            }
        }
    }

    fn route_ecs(
        action: &str,
        body: &[u8],
        state: &Arc<Mutex<MockState>>,
    ) -> (u16, &'static str, Vec<u8>) {
        let content_type = "application/x-amz-json-1.1";
        let payload = json_body(body);
        let mut guard = state.lock().expect("state mutex");
        guard.api_calls.push(format!(
            "target=AmazonEC2ContainerServiceV20141113.{action} body={}",
            String::from_utf8_lossy(body)
        ));
        let string_field = |key: &str| {
            payload
                .get(key)
                .and_then(|value| value.as_str())
                .unwrap_or_default()
                .to_string()
        };
        let error = |code: &str, message: &str| -> (u16, &'static str, Vec<u8>) {
            (400, content_type, json_error(code, message).into_bytes())
        };
        if let Some(message) = guard.ecs_mutation_error.clone() {
            if matches!(
                action,
                "CreateCluster"
                    | "DeleteCluster"
                    | "RegisterTaskDefinition"
                    | "DeregisterTaskDefinition"
                    | "RunTask"
                    | "CreateService"
                    | "UpdateService"
                    | "DeleteService"
                    | "StopTask"
            ) {
                return error("ServerException", &message);
            }
        }
        match action {
            "DescribeClusters" => {
                let names: Vec<String> = payload
                    .get("clusters")
                    .and_then(|value| value.as_array())
                    .map(|items| {
                        items
                            .iter()
                            .filter_map(|item| item.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default();
                let mut clusters = Vec::new();
                let mut failures = Vec::new();
                for name in names {
                    if let Some(cluster) = guard.ecs_clusters.get(&name) {
                        clusters.push(serde_json::json!({
                            "clusterName": name,
                            "clusterArn": cluster.arn,
                            "status": cluster.status,
                        }));
                    } else {
                        failures.push(serde_json::json!({"arn": name, "reason": "MISSING"}));
                    }
                }
                (
                    200,
                    content_type,
                    serde_json::json!({"clusters": clusters, "failures": failures})
                        .to_string()
                        .into_bytes(),
                )
            }
            "CreateCluster" => {
                let name = string_field("clusterName");
                let arn = format!("arn:aws:ecs:us-east-1:000000000000:cluster/{name}");
                guard
                    .ecs_clusters
                    .entry(name.clone())
                    .or_insert_with(|| MockEcsCluster {
                        arn: arn.clone(),
                        status: "ACTIVE".to_string(),
                    });
                let cluster = guard.ecs_clusters.get(&name).cloned().expect("cluster");
                (
                    200,
                    content_type,
                    serde_json::json!({
                        "cluster": {
                            "clusterName": name,
                            "clusterArn": cluster.arn,
                            "status": cluster.status,
                        }
                    })
                    .to_string()
                    .into_bytes(),
                )
            }
            "DeleteCluster" => {
                let name = string_field("cluster");
                if guard.ecs_delete_not_found || guard.ecs_clusters.remove(&name).is_none() {
                    return error("ClusterNotFoundException", "cluster not found");
                }
                (
                    200,
                    content_type,
                    serde_json::json!({
                        "cluster": {
                            "clusterName": name,
                            "clusterArn": format!("arn:aws:ecs:us-east-1:000000000000:cluster/{name}"),
                            "status": "INACTIVE",
                        }
                    })
                    .to_string()
                    .into_bytes(),
                )
            }
            "DescribeTaskDefinition" => {
                let reference = string_field("taskDefinition");
                let Some(definition) = ecs_find_task_definition(&guard, &reference) else {
                    return error("ClientException", "Unable to describe task definition.");
                };
                let json = ecs_task_definition_json(definition);
                (
                    200,
                    content_type,
                    serde_json::json!({"taskDefinition": json})
                        .to_string()
                        .into_bytes(),
                )
            }
            "RegisterTaskDefinition" => {
                let family = string_field("family");
                let entries = guard
                    .ecs_task_definitions
                    .entry(family.clone())
                    .or_default();
                let revision = entries.len() as u32 + 1;
                let arn = format!(
                    "arn:aws:ecs:us-east-1:000000000000:task-definition/{family}:{revision}"
                );
                let definition = MockEcsTaskDefinition {
                    arn,
                    family,
                    revision,
                    status: "ACTIVE".to_string(),
                    payload: payload.clone(),
                };
                let json = ecs_task_definition_json(&definition);
                entries.push(definition);
                (
                    200,
                    content_type,
                    serde_json::json!({"taskDefinition": json})
                        .to_string()
                        .into_bytes(),
                )
            }
            "DeregisterTaskDefinition" => {
                let arn = string_field("taskDefinition");
                if guard.ecs_delete_not_found {
                    return error("ClientException", "Unable to describe task definition.");
                }
                let mut found = None;
                for definitions in guard.ecs_task_definitions.values_mut() {
                    if let Some(definition) = definitions.iter_mut().find(|item| item.arn == arn) {
                        definition.status = "INACTIVE".to_string();
                        found = Some(ecs_task_definition_json(definition));
                        break;
                    }
                }
                let Some(json) = found else {
                    return error("ClientException", "Unable to describe task definition.");
                };
                (
                    200,
                    content_type,
                    serde_json::json!({"taskDefinition": json})
                        .to_string()
                        .into_bytes(),
                )
            }
            "RunTask" => {
                let cluster = string_field("cluster");
                let task_definition = string_field("taskDefinition");
                let desired = payload
                    .get("count")
                    .and_then(|value| value.as_u64())
                    .unwrap_or(1) as u16;
                let fallback_family = ecs_family_from_reference(&task_definition);
                let existing: Vec<String> = guard
                    .ecs_tasks
                    .values()
                    .filter(|task| {
                        task.cluster == cluster
                            && task.family == fallback_family
                            && task.service.is_none()
                            && task.task_definition_arn == task_definition
                            && task.last_status != "STOPPED"
                    })
                    .map(|task| task.arn.clone())
                    .collect();
                if existing.len() < usize::from(desired) {
                    let (container_defs, network_mode, family) =
                        ecs_task_def_parts(&guard, &task_definition, &fallback_family);
                    let mut index = existing.len();
                    while index < usize::from(desired) {
                        let arn = format!(
                            "arn:aws:ecs:us-east-1:000000000000:task/{cluster}/{family}-{index}"
                        );
                        let private_ip = if network_mode == "awsvpc" {
                            Some(format!("172.18.0.{}", 10 + index))
                        } else {
                            None
                        };
                        guard.ecs_tasks.insert(
                            arn.clone(),
                            MockEcsTask {
                                arn,
                                task_definition_arn: task_definition.clone(),
                                family: family.clone(),
                                cluster: cluster.clone(),
                                last_status: "PENDING".to_string(),
                                desired_status: "RUNNING".to_string(),
                                stop_code: None,
                                stopped_reason: None,
                                private_ip,
                                network_mode: network_mode.clone(),
                                container_defs: container_defs.clone(),
                                container_status: "PENDING".to_string(),
                                health_status: "UNKNOWN".to_string(),
                                describe_ticks: 0,
                                service: None,
                            },
                        );
                        index += 1;
                    }
                }
                let tasks: Vec<serde_json::Value> = guard
                    .ecs_tasks
                    .values()
                    .filter(|task| {
                        task.cluster == cluster
                            && task.family == fallback_family
                            && task.service.is_none()
                            && task.task_definition_arn == task_definition
                            && task.last_status != "STOPPED"
                    })
                    .map(ecs_task_json)
                    .collect();
                (
                    200,
                    content_type,
                    serde_json::json!({"tasks": tasks, "failures": []})
                        .to_string()
                        .into_bytes(),
                )
            }
            "DescribeTasks" => {
                let arns: Vec<String> = payload
                    .get("tasks")
                    .and_then(|value| value.as_array())
                    .map(|items| {
                        items
                            .iter()
                            .filter_map(|item| item.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default();
                let mut tasks = Vec::new();
                let mut failures = Vec::new();
                for arn in arns {
                    let Some(task) = guard.ecs_tasks.get_mut(&arn) else {
                        failures.push(serde_json::json!({"arn": arn, "reason": "MISSING"}));
                        continue;
                    };
                    if task.service.is_none()
                        && task.last_status != "STOPPED"
                        && task.last_status != "RUNNING"
                    {
                        if task.describe_ticks == 0 {
                            task.last_status = "ACTIVATING".to_string();
                            task.container_status = "PENDING".to_string();
                            task.describe_ticks = 1;
                        } else {
                            task.last_status = "RUNNING".to_string();
                            task.desired_status = "RUNNING".to_string();
                            task.container_status = "RUNNING".to_string();
                            task.describe_ticks = 2;
                        }
                    }
                    tasks.push(ecs_task_json(task));
                }
                (
                    200,
                    content_type,
                    serde_json::json!({"tasks": tasks, "failures": failures})
                        .to_string()
                        .into_bytes(),
                )
            }
            "CreateService" => {
                let cluster = string_field("cluster");
                let name = string_field("serviceName");
                let key = (cluster.clone(), name.clone());
                if guard.ecs_services.contains_key(&key) {
                    return error("ClientException", "Creation of service was not idempotent.");
                }
                let service = MockEcsService {
                    arn: format!("arn:aws:ecs:us-east-1:000000000000:service/{cluster}/{name}"),
                    task_definition: string_field("taskDefinition"),
                    status: "ACTIVE".to_string(),
                    desired_count: payload
                        .get("desiredCount")
                        .and_then(|value| value.as_u64())
                        .unwrap_or(0) as u16,
                    network_configuration: payload
                        .get("networkConfiguration")
                        .cloned()
                        .unwrap_or(serde_json::Value::Null),
                    polls: 0,
                };
                let json = ecs_service_json(&service, &name, 0, 0);
                guard.ecs_services.insert(key, service);
                (
                    200,
                    content_type,
                    serde_json::json!({"service": json})
                        .to_string()
                        .into_bytes(),
                )
            }
            "UpdateService" => {
                let cluster = string_field("cluster");
                let name = string_field("service");
                let key = (cluster.clone(), name.clone());
                let Some(service) = guard.ecs_services.get_mut(&key) else {
                    return error("ServiceNotFoundException", "service not found");
                };
                service.task_definition = string_field("taskDefinition");
                service.desired_count = payload
                    .get("desiredCount")
                    .and_then(|value| value.as_u64())
                    .unwrap_or(u64::from(service.desired_count))
                    as u16;
                if let Some(configuration) = payload.get("networkConfiguration") {
                    service.network_configuration = configuration.clone();
                }
                service.status = "ACTIVE".to_string();
                service.polls = 0;
                let json = ecs_service_json(service, &name, 0, 0);
                (
                    200,
                    content_type,
                    serde_json::json!({"service": json})
                        .to_string()
                        .into_bytes(),
                )
            }
            "DescribeServices" => {
                let cluster = string_field("cluster");
                let names: Vec<String> = payload
                    .get("services")
                    .and_then(|value| value.as_array())
                    .map(|items| {
                        items
                            .iter()
                            .filter_map(|item| item.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default();
                for name in &names {
                    ecs_ensure_service_tasks(&mut guard, &cluster, name);
                    ecs_advance_service(&mut guard, &cluster, name);
                }
                let mut services = Vec::new();
                let mut failures = Vec::new();
                for name in names {
                    let key = (cluster.clone(), name.clone());
                    let Some(service) = guard.ecs_services.get(&key).cloned() else {
                        failures.push(serde_json::json!({"arn": name, "reason": "MISSING"}));
                        continue;
                    };
                    let (running, pending) = ecs_service_counts(&guard, &cluster, &name);
                    services.push(ecs_service_json(&service, &name, running, pending));
                }
                (
                    200,
                    content_type,
                    serde_json::json!({"services": services, "failures": failures})
                        .to_string()
                        .into_bytes(),
                )
            }
            "ListTasks" => {
                let cluster = string_field("cluster");
                let service_name = string_field("serviceName");
                let desired_status = string_field("desiredStatus");
                ecs_ensure_service_tasks(&mut guard, &cluster, &service_name);
                let mut arns: Vec<String> = guard
                    .ecs_tasks
                    .values()
                    .filter(|task| {
                        task.cluster == cluster
                            && task.service.as_deref() == Some(service_name.as_str())
                            && if desired_status == "STOPPED" {
                                task.last_status == "STOPPED"
                            } else {
                                task.last_status != "STOPPED"
                            }
                    })
                    .map(|task| task.arn.clone())
                    .collect();
                arns.sort();
                (
                    200,
                    content_type,
                    serde_json::json!({"taskArns": arns})
                        .to_string()
                        .into_bytes(),
                )
            }
            "DeleteService" => {
                let cluster = string_field("cluster");
                let name = string_field("service");
                if guard.ecs_delete_not_found {
                    return error("ServiceNotFoundException", "service not found");
                }
                let key = (cluster, name);
                if guard.ecs_services.remove(&key).is_none() {
                    return error("ServiceNotFoundException", "service not found");
                }
                (200, content_type, b"{}".to_vec())
            }
            "StopTask" => {
                let cluster = string_field("cluster");
                let arn = string_field("task");
                if guard.ecs_delete_not_found {
                    return error(
                        "InvalidParameterException",
                        "The referenced task was not found.",
                    );
                }
                let Some(task) = guard.ecs_tasks.get_mut(&arn) else {
                    return error(
                        "InvalidParameterException",
                        "The referenced task was not found.",
                    );
                };
                task.last_status = "STOPPED".to_string();
                task.desired_status = "STOPPED".to_string();
                task.container_status = "STOPPED".to_string();
                task.stop_code = Some("UserInitiated".to_string());
                task.stopped_reason = Some("ether cleanup".to_string());
                let json = ecs_task_json(task);
                let _ = cluster;
                (
                    200,
                    content_type,
                    serde_json::json!({"task": json}).to_string().into_bytes(),
                )
            }
            _ => error("UnknownOperationException", action),
        }
    }

    fn route_query_resources(
        action: &str,
        params: &BTreeMap<String, String>,
        state: &Arc<Mutex<MockState>>,
    ) -> Option<(u16, &'static str, Vec<u8>)> {
        let mut guard = state.lock().expect("state mutex");
        match action {
            "GetQueueUrl" => {
                let name = params.get("QueueName").cloned().unwrap_or_default();
                match guard.queues.get(&name) {
                    Some(queue) => Some((
                        200,
                        "application/xml",
                        format!(
                            "<GetQueueUrlResponse><GetQueueUrlResult><QueueUrl>{}</QueueUrl></GetQueueUrlResult></GetQueueUrlResponse>",
                            queue.url
                        )
                        .into_bytes(),
                    )),
                    None => Some((
                        400,
                        "application/xml",
                        xml_error("AWS.SimpleQueueService.NonExistentQueue", "queue not found")
                            .into_bytes(),
                    )),
                }
            }
            "CreateQueue" => {
                let name = params.get("QueueName").cloned().unwrap_or_default();
                if guard.queues.contains_key(&name) {
                    return Some((
                        400,
                        "application/xml",
                        xml_error("AWS.SimpleQueueService.QueueNameExists", "queue exists")
                            .into_bytes(),
                    ));
                }
                let url = format!("http://localhost:{}/000000000000/{name}", guard.port);
                let arn = format!("arn:aws:sqs:us-east-1:000000000000:{name}");
                guard.queues.insert(
                    name,
                    MockQueue {
                        url: url.clone(),
                        arn,
                    },
                );
                Some((
                    200,
                    "application/xml",
                    format!(
                        "<CreateQueueResponse><CreateQueueResult><QueueUrl>{url}</QueueUrl></CreateQueueResult></CreateQueueResponse>"
                    )
                    .into_bytes(),
                ))
            }
            "GetQueueAttributes" => {
                let url = params.get("QueueUrl").cloned().unwrap_or_default();
                let arn = guard
                    .queues
                    .values()
                    .find(|queue| queue.url == url)
                    .map(|queue| queue.arn.clone());
                match arn {
                    Some(arn) => Some((
                        200,
                        "application/xml",
                        format!(
                            "<GetQueueAttributesResponse><GetQueueAttributesResult><Attributes><Attribute><Name>QueueArn</Name><Value>{arn}</Value></Attribute></Attributes></GetQueueAttributesResult></GetQueueAttributesResponse>"
                        )
                        .into_bytes(),
                    )),
                    None => Some((
                        400,
                        "application/xml",
                        xml_error("AWS.SimpleQueueService.NonExistentQueue", "queue not found")
                            .into_bytes(),
                    )),
                }
            }
            "DeleteQueue" => {
                let url = params.get("QueueUrl").cloned().unwrap_or_default();
                let name = guard
                    .queues
                    .iter()
                    .find(|(_, queue)| queue.url == url)
                    .map(|(name, _)| name.clone());
                match name {
                    Some(name) => {
                        guard.queues.remove(&name);
                        Some((200, "application/xml", b"<DeleteQueueResponse/>".to_vec()))
                    }
                    None => Some((
                        400,
                        "application/xml",
                        xml_error("AWS.SimpleQueueService.NonExistentQueue", "queue not found")
                            .into_bytes(),
                    )),
                }
            }
            "CreateTopic" => {
                let name = params.get("Name").cloned().unwrap_or_default();
                let arn = guard
                    .topics
                    .entry(name.clone())
                    .or_insert_with(|| format!("arn:aws:sns:us-east-1:000000000000:{name}"))
                    .clone();
                Some((
                    200,
                    "application/xml",
                    format!(
                        "<CreateTopicResponse><CreateTopicResult><TopicArn>{arn}</TopicArn></CreateTopicResult></CreateTopicResponse>"
                    )
                    .into_bytes(),
                ))
            }
            "DeleteTopic" => {
                let arn = params.get("TopicArn").cloned().unwrap_or_default();
                let existed = guard.topics.values().any(|topic| topic == &arn);
                guard.topics.retain(|_, topic| topic != &arn);
                guard
                    .subscriptions
                    .retain(|_, subscription| subscription.topic_arn != arn);
                if existed {
                    Some((200, "application/xml", b"<DeleteTopicResponse/>".to_vec()))
                } else {
                    Some((
                        400,
                        "application/xml",
                        xml_error("NotFound", "topic not found").into_bytes(),
                    ))
                }
            }
            "ListSubscriptionsByTopic" => {
                let arn = params.get("TopicArn").cloned().unwrap_or_default();
                if !guard.topics.values().any(|topic| topic == &arn) {
                    return Some((
                        400,
                        "application/xml",
                        xml_error("NotFound", "topic not found").into_bytes(),
                    ));
                }
                let mut entries = String::new();
                for subscription in guard
                    .subscriptions
                    .values()
                    .filter(|subscription| subscription.topic_arn == arn)
                {
                    entries.push_str(&format!(
                        "<Subscription><SubscriptionArn>{}</SubscriptionArn><Protocol>sqs</Protocol><Endpoint>{}</Endpoint></Subscription>",
                        subscription.arn, subscription.queue_arn
                    ));
                }
                Some((
                    200,
                    "application/xml",
                    format!(
                        "<ListSubscriptionsByTopicResponse><ListSubscriptionsByTopicResult><Subscriptions>{entries}</Subscriptions></ListSubscriptionsByTopicResult></ListSubscriptionsByTopicResponse>"
                    )
                    .into_bytes(),
                ))
            }
            "Subscribe" => {
                let topic_arn = params.get("TopicArn").cloned().unwrap_or_default();
                let queue_arn = params.get("Endpoint").cloned().unwrap_or_default();
                if !guard.topics.values().any(|topic| topic == &topic_arn) {
                    return Some((
                        400,
                        "application/xml",
                        xml_error("NotFound", "topic not found").into_bytes(),
                    ));
                }
                if let Some(existing) = guard
                    .subscriptions
                    .values()
                    .find(|subscription| {
                        subscription.topic_arn == topic_arn && subscription.queue_arn == queue_arn
                    })
                    .cloned()
                {
                    return Some((
                        200,
                        "application/xml",
                        format!(
                            "<SubscribeResponse><SubscribeResult><SubscriptionArn>{}</SubscriptionArn></SubscribeResult></SubscribeResponse>",
                            existing.arn
                        )
                        .into_bytes(),
                    ));
                }
                let arn = format!("{topic_arn}:{}", guard.subscriptions.len() + 1);
                guard.subscriptions.insert(
                    arn.clone(),
                    MockSubscription {
                        arn: arn.clone(),
                        topic_arn,
                        queue_arn,
                    },
                );
                Some((
                    200,
                    "application/xml",
                    format!(
                        "<SubscribeResponse><SubscribeResult><SubscriptionArn>{arn}</SubscriptionArn></SubscribeResult></SubscribeResponse>"
                    )
                    .into_bytes(),
                ))
            }
            "Unsubscribe" => {
                let arn = params.get("SubscriptionArn").cloned().unwrap_or_default();
                if guard.subscriptions.remove(&arn).is_some() {
                    Some((200, "application/xml", b"<UnsubscribeResponse/>".to_vec()))
                } else {
                    Some((
                        400,
                        "application/xml",
                        xml_error("NotFound", "subscription not found").into_bytes(),
                    ))
                }
            }
            _ => None,
        }
    }

    fn route_rds(body: &[u8], state: &Arc<Mutex<MockState>>) -> (u16, &'static str, Vec<u8>) {
        let raw_body = String::from_utf8_lossy(body).into_owned();
        let params = form_params(&raw_body);
        let action = params.get("Action").cloned().unwrap_or_default();
        {
            let mut guard = state.lock().expect("state mutex");
            guard.api_calls.push(format!("body={raw_body}"));
        }
        if let Some(response) = route_query_resources(&action, &params, state) {
            return response;
        }
        let mut guard = state.lock().expect("state mutex");
        guard.rds_post_bodies.push(raw_body);
        guard.rds_actions.push(action.clone());
        match action.as_str() {
            "DescribeDBInstances" => {
                let requested = params
                    .get("DBInstanceIdentifier")
                    .cloned()
                    .unwrap_or_default();
                if !guard.rds_created
                    || (!requested.is_empty() && requested != guard.rds_identifier)
                {
                    return (
                        400,
                        "application/xml",
                        b"<ErrorResponse><Error><Code>DBInstanceNotFound</Code><Message>not found</Message></Error></ErrorResponse>".to_vec(),
                    );
                }
                let instance = rds_mock_instance_xml(
                    &guard.rds_identifier,
                    &guard.rds_engine,
                    guard.rds_port,
                    "available",
                );
                let xml = format!(
                    "<DescribeDBInstancesResponse><DescribeDBInstancesResult><DBInstances>{instance}</DBInstances></DescribeDBInstancesResult></DescribeDBInstancesResponse>"
                );
                (200, "application/xml", xml.into_bytes())
            }
            "CreateDBInstance" => {
                guard.rds_created = true;
                guard.rds_engine = params
                    .get("Engine")
                    .cloned()
                    .unwrap_or_else(|| "postgres".to_string());
                guard.rds_identifier = params
                    .get("DBInstanceIdentifier")
                    .cloned()
                    .unwrap_or_default();
                guard.rds_port = params
                    .get("Port")
                    .and_then(|value| value.parse::<u16>().ok())
                    .unwrap_or(5432);
                let instance = rds_mock_instance_xml(
                    &guard.rds_identifier,
                    &guard.rds_engine,
                    guard.rds_port,
                    "creating",
                );
                let xml = format!(
                    "<CreateDBInstanceResponse><CreateDBInstanceResult>{instance}</CreateDBInstanceResult></CreateDBInstanceResponse>"
                );
                (200, "application/xml", xml.into_bytes())
            }
            "DeleteDBInstance" => {
                guard.rds_created = false;
                let identifier = params
                    .get("DBInstanceIdentifier")
                    .cloned()
                    .unwrap_or_else(|| guard.rds_identifier.clone());
                let xml = format!(
                    "<DeleteDBInstanceResponse><DeleteDBInstanceResult><DBInstance><DBInstanceIdentifier>{identifier}</DBInstanceIdentifier><DBInstanceStatus>deleting</DBInstanceStatus><Engine>{}</Engine><EngineVersion>16</EngineVersion><DBInstanceClass>db.t3.micro</DBInstanceClass><AllocatedStorage>20</AllocatedStorage></DBInstance></DeleteDBInstanceResult></DeleteDBInstanceResponse>",
                    guard.rds_engine
                );
                (200, "application/xml", xml.into_bytes())
            }
            "ExecuteStatement" => (
                200,
                "application/xml",
                b"<ExecuteStatementResponse><ExecuteStatementResult><records>[]</records></ExecuteStatementResult></ExecuteStatementResponse>".to_vec(),
            ),
            "DescribeCacheClusters" => {
                let identifier = params
                    .get("CacheClusterId")
                    .cloned()
                    .unwrap_or_default();
                let Some(cluster) = guard.cache_clusters.get(&identifier).cloned() else {
                    return (
                        400,
                        "application/xml",
                        cache_error_xml("CacheClusterNotFound", "not found").into_bytes(),
                    );
                };
                let cluster_xml = cache_cluster_mock_xml(&identifier, &cluster, "available");
                (
                    200,
                    "application/xml",
                    describe_cache_clusters_mock_response(&cluster_xml).into_bytes(),
                )
            }
            "CreateCacheCluster" => {
                let identifier = params
                    .get("CacheClusterId")
                    .cloned()
                    .unwrap_or_default();
                if guard.cache_clusters.contains_key(&identifier) {
                    return (
                        400,
                        "application/xml",
                        cache_error_xml("CacheClusterAlreadyExists", "already exists")
                            .into_bytes(),
                    );
                }
                let cluster = MockCacheCluster {
                    engine: params
                        .get("Engine")
                        .cloned()
                        .unwrap_or_else(|| "redis".to_string()),
                    port: params
                        .get("Port")
                        .and_then(|value| value.parse::<u16>().ok())
                        .unwrap_or(6379),
                    num_cache_nodes: params
                        .get("NumCacheNodes")
                        .and_then(|value| value.parse::<u16>().ok())
                        .unwrap_or(1),
                    auth_token_enabled: params.contains_key("AuthToken"),
                    transit_encryption_enabled: params
                        .get("TransitEncryptionEnabled")
                        .is_some_and(|value| value == "true"),
                };
                guard
                    .cache_clusters
                    .insert(identifier.clone(), cluster.clone());
                let cluster_xml = cache_cluster_mock_xml(&identifier, &cluster, "creating");
                (
                    200,
                    "application/xml",
                    format!(
                        "<CreateCacheClusterResponse><CreateCacheClusterResult>{cluster_xml}</CreateCacheClusterResult></CreateCacheClusterResponse>"
                    )
                    .into_bytes(),
                )
            }
            "DeleteCacheCluster" => {
                let identifier = params
                    .get("CacheClusterId")
                    .cloned()
                    .unwrap_or_default();
                if guard.cache_clusters.remove(&identifier).is_none() {
                    return (
                        400,
                        "application/xml",
                        cache_error_xml("CacheClusterNotFound", "not found").into_bytes(),
                    );
                }
                (
                    200,
                    "application/xml",
                    b"<DeleteCacheClusterResponse><DeleteCacheClusterResult/></DeleteCacheClusterResponse>".to_vec(),
                )
            }
            "DescribeReplicationGroups" => {
                let identifier = params
                    .get("ReplicationGroupId")
                    .cloned()
                    .unwrap_or_default();
                let Some(group) = guard.replication_groups.get(&identifier).cloned() else {
                    return (
                        400,
                        "application/xml",
                        cache_error_xml("ReplicationGroupNotFoundFault", "not found")
                            .into_bytes(),
                    );
                };
                let group_xml = replication_group_mock_xml(&identifier, &group, "available");
                (
                    200,
                    "application/xml",
                    describe_replication_groups_mock_response(&group_xml).into_bytes(),
                )
            }
            "CreateReplicationGroup" => {
                let identifier = params
                    .get("ReplicationGroupId")
                    .cloned()
                    .unwrap_or_default();
                if guard.replication_groups.contains_key(&identifier) {
                    return (
                        400,
                        "application/xml",
                        cache_error_xml("ReplicationGroupAlreadyExists", "already exists")
                            .into_bytes(),
                    );
                }
                let group = MockReplicationGroup {
                    engine: params
                        .get("Engine")
                        .cloned()
                        .unwrap_or_else(|| "redis".to_string()),
                    num_node_groups: params
                        .get("NumNodeGroups")
                        .and_then(|value| value.parse::<u16>().ok())
                        .unwrap_or(1),
                    replicas_per_node_group: params
                        .get("ReplicasPerNodeGroup")
                        .and_then(|value| value.parse::<u16>().ok())
                        .unwrap_or(0),
                    auth_token_enabled: params.contains_key("AuthToken"),
                    transit_encryption_enabled: params
                        .get("TransitEncryptionEnabled")
                        .is_some_and(|value| value == "true"),
                };
                guard
                    .replication_groups
                    .insert(identifier.clone(), group.clone());
                let group_xml = replication_group_mock_xml(&identifier, &group, "creating");
                (
                    200,
                    "application/xml",
                    format!(
                        "<CreateReplicationGroupResponse><CreateReplicationGroupResult>{group_xml}</CreateReplicationGroupResult></CreateReplicationGroupResponse>"
                    )
                    .into_bytes(),
                )
            }
            "DeleteReplicationGroup" => {
                let identifier = params
                    .get("ReplicationGroupId")
                    .cloned()
                    .unwrap_or_default();
                if guard.replication_groups.remove(&identifier).is_none() {
                    return (
                        400,
                        "application/xml",
                        cache_error_xml("ReplicationGroupNotFoundFault", "not found")
                            .into_bytes(),
                    );
                }
                (
                    200,
                    "application/xml",
                    b"<DeleteReplicationGroupResponse><DeleteReplicationGroupResult/></DeleteReplicationGroupResponse>".to_vec(),
                )
            }
            _ => (
                400,
                "application/xml",
                format!(
                    "<ErrorResponse><Error><Code>InvalidAction</Code><Message>{action}</Message></Error></ErrorResponse>"
                )
                .into_bytes(),
            ),
        }
    }

    fn cache_error_xml(code: &str, message: &str) -> String {
        rds_error_xml(code, message)
    }

    fn reason_phrase(status: u16) -> &'static str {
        match status {
            200 => "OK",
            204 => "No Content",
            404 => "Not Found",
            500 => "Internal Server Error",
            _ => "OK",
        }
    }

    fn route_service_mesh(
        method: &str,
        base: &str,
        body: &[u8],
        state: &Arc<Mutex<MockState>>,
    ) -> Option<(u16, &'static str, Vec<u8>)> {
        let json = |status: u16, value: serde_json::Value| {
            Some((status, "application/json", value.to_string().into_bytes()))
        };
        if method == "GET" && base == "/_cluster/health" {
            return json(200, serde_json::json!({"status": "green"}));
        }
        if base == "/2021-01-01/opensearch/domain" && method == "POST" {
            let payload = json_body(body);
            let name = payload["DomainName"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            let mut guard = state.lock().expect("state mutex");
            guard.api_calls.push(format!(
                "opensearch create {name} {}",
                String::from_utf8_lossy(body)
            ));
            if guard.opensearch_domains.contains_key(&name) {
                return json(
                    409,
                    serde_json::json!({"__type": "ResourceAlreadyExistsException", "message": "exists"}),
                );
            }
            guard
                .opensearch_domains
                .insert(name.clone(), payload.clone());
            return json(
                200,
                serde_json::json!({"DomainStatus": {
                    "DomainName": name,
                    "EngineVersion": payload["EngineVersion"],
                    "ClusterConfig": payload["ClusterConfig"],
                    "Endpoint": "127.0.0.1:9200",
                    "DashboardEndpoint": "127.0.0.1:5601",
                    "Processing": false,
                    "DomainProcessingStatus": "Active",
                    "ARN": format!("arn:aws:es:us-east-1:000000000000:domain/{name}")
                }}),
            );
        }
        if let Some(rest) = base.strip_prefix("/2021-01-01/opensearch/domain/") {
            let name = rest.to_string();
            let mut guard = state.lock().expect("state mutex");
            match method {
                "GET" => {
                    let payload = guard.opensearch_domains.get(&name).cloned();
                    return match payload {
                        Some(payload) => json(
                            200,
                            serde_json::json!({"DomainStatus": {
                                "DomainName": name,
                                "EngineVersion": payload["EngineVersion"],
                                "ClusterConfig": payload["ClusterConfig"],
                                "Endpoint": "127.0.0.1:9200",
                                "DashboardEndpoint": "127.0.0.1:5601",
                                "Processing": false,
                                "DomainProcessingStatus": "Active",
                                "ARN": format!("arn:aws:es:us-east-1:000000000000:domain/{name}")
                            }}),
                        ),
                        None => json(
                            404,
                            serde_json::json!({"__type": "ResourceNotFoundException", "message": "missing"}),
                        ),
                    };
                }
                "DELETE" => {
                    if guard.opensearch_domains.remove(&name).is_some() {
                        return Some((204, "application/json", Vec::new()));
                    }
                    return json(
                        404,
                        serde_json::json!({"__type": "ResourceNotFoundException", "message": "missing"}),
                    );
                }
                _ => {}
            }
        }
        if base == "/v2/apis" && method == "GET" {
            let guard = state.lock().expect("state mutex");
            let items: Vec<_> = guard.api_apis.values().cloned().collect();
            return json(200, serde_json::json!({"items": items}));
        }
        if base == "/v2/apis" && method == "POST" {
            let payload = json_body(body);
            let mut guard = state.lock().expect("state mutex");
            let api_id = payload["tags"]["ms-custom-id"]
                .as_str()
                .unwrap_or("api")
                .to_string();
            guard.api_calls.push(format!(
                "apigw create {api_id} {}",
                String::from_utf8_lossy(body)
            ));
            if guard.api_apis.contains_key(&api_id) {
                return json(
                    409,
                    serde_json::json!({"__type": "ConflictException", "message": "exists"}),
                );
            }
            let api = serde_json::json!({
                "apiId": api_id,
                "name": payload["name"],
                "apiEndpoint": "http://localhost:4566",
                "protocolType": "HTTP"
            });
            guard.api_apis.insert(api_id, api.clone());
            return json(200, api);
        }
        if let Some(rest) = base.strip_prefix("/v2/apis/") {
            let mut parts = rest.split('/');
            let api_id = parts.next().unwrap_or_default().to_string();
            let section = parts.next().unwrap_or_default();
            let tail = parts.next().unwrap_or_default();
            let mut guard = state.lock().expect("state mutex");
            if section.is_empty() && method == "DELETE" {
                if guard.api_apis.remove(&api_id).is_some() {
                    guard.api_integrations.remove(&api_id);
                    guard.api_routes.remove(&api_id);
                    return Some((204, "application/json", Vec::new()));
                }
                return json(
                    404,
                    serde_json::json!({"__type": "NotFoundException", "message": "missing"}),
                );
            }
            if section == "integrations" && tail.is_empty() {
                if method == "GET" {
                    let items = guard
                        .api_integrations
                        .get(&api_id)
                        .cloned()
                        .unwrap_or_default();
                    return json(200, serde_json::json!({"items": items}));
                }
                if method == "POST" {
                    let payload = json_body(body);
                    let list = guard.api_integrations.entry(api_id).or_default();
                    let mut item = payload;
                    item["integrationId"] =
                        serde_json::Value::String(format!("integ-{}", list.len() + 1));
                    list.push(item.clone());
                    return json(200, item);
                }
            }
            if section == "routes" && tail.is_empty() {
                if method == "GET" {
                    let items = guard.api_routes.get(&api_id).cloned().unwrap_or_default();
                    return json(200, serde_json::json!({"items": items}));
                }
                if method == "POST" {
                    let payload = json_body(body);
                    let list = guard.api_routes.entry(api_id).or_default();
                    let mut item = payload;
                    item["routeId"] =
                        serde_json::Value::String(format!("route-{}", list.len() + 1));
                    list.push(item.clone());
                    return json(200, item);
                }
            }
            if section == "stages" {
                if tail.is_empty() && method == "POST" {
                    let payload = json_body(body);
                    let stage_name = payload["stageName"]
                        .as_str()
                        .unwrap_or_default()
                        .to_string();
                    let item = serde_json::json!({
                        "stageName": stage_name,
                        "deploymentId": "dep-1",
                        "status": "available"
                    });
                    guard
                        .api_stages
                        .insert(format!("{api_id}:{stage_name}"), item.clone());
                    return json(200, item);
                }
                if method == "GET" {
                    let stage = guard.api_stages.get(&format!("{api_id}:{tail}")).cloned();
                    return match stage {
                        Some(stage) => json(200, stage),
                        None => json(
                            404,
                            serde_json::json!({"__type": "NotFoundException", "message": "missing"}),
                        ),
                    };
                }
            }
            if section == "deployments" && method == "POST" {
                let item = serde_json::json!({
                    "deploymentId": "dep-1",
                    "deploymentStatus": "DEPLOYED",
                    "stageName": json_body(body)["stageName"]
                });
                guard
                    .api_deployments
                    .entry(api_id)
                    .or_default()
                    .push(item.clone());
                return json(200, item);
            }
        }
        if base == "/2015-03-31/functions" && method == "POST" {
            let payload = json_body(body);
            let name = payload["FunctionName"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            let mut guard = state.lock().expect("state mutex");
            guard.api_calls.push(format!(
                "lambda create {name} {}",
                String::from_utf8_lossy(body)
            ));
            if guard.lambda_functions.contains_key(&name) {
                return json(
                    409,
                    serde_json::json!({"__type": "ResourceConflictException", "message": "exists"}),
                );
            }
            guard.lambda_functions.insert(name.clone(), payload.clone());
            let mut response = serde_json::json!({
                "FunctionName": name,
                "FunctionArn": format!("arn:aws:lambda:us-east-1:000000000000:function:{name}"),
                "PackageType": payload["PackageType"],
                "MemorySize": payload["MemorySize"],
                "Timeout": payload["Timeout"],
                "Role": payload["Role"],
                "State": "Active",
                "LastUpdateStatus": "Successful"
            });
            if let Some(runtime) = payload.get("Runtime") {
                response["Runtime"] = runtime.clone();
            }
            if let Some(handler) = payload.get("Handler") {
                response["Handler"] = handler.clone();
            }
            return json(200, response);
        }
        if let Some(rest) = base.strip_prefix("/2015-03-31/functions/") {
            let name = rest
                .strip_suffix("/configuration")
                .or_else(|| rest.strip_suffix("/invocations"))
                .unwrap_or(rest)
                .to_string();
            let mut guard = state.lock().expect("state mutex");
            if method == "GET" && rest.ends_with("/configuration") {
                let Some(payload) = guard.lambda_functions.get(&name).cloned() else {
                    return json(
                        404,
                        serde_json::json!({"__type": "ResourceNotFoundException", "message": "missing"}),
                    );
                };
                let mut response = serde_json::json!({
                    "FunctionName": name,
                    "FunctionArn": format!("arn:aws:lambda:us-east-1:000000000000:function:{name}"),
                    "PackageType": payload["PackageType"],
                    "MemorySize": payload["MemorySize"],
                    "Timeout": payload["Timeout"],
                    "Role": payload["Role"],
                    "State": "Active",
                    "LastUpdateStatus": "Successful"
                });
                if let Some(runtime) = payload.get("Runtime") {
                    response["Runtime"] = runtime.clone();
                }
                if let Some(handler) = payload.get("Handler") {
                    response["Handler"] = handler.clone();
                }
                return json(200, response);
            }
            if method == "POST" && rest.ends_with("/invocations") {
                return json(200, serde_json::json!({"statusCode": 200, "body": "ok"}));
            }
            if method == "DELETE" {
                if guard.lambda_functions.remove(&name).is_some() {
                    return Some((204, "application/json", Vec::new()));
                }
                return json(
                    404,
                    serde_json::json!({"__type": "ResourceNotFoundException", "message": "missing"}),
                );
            }
        }
        if base.starts_with("/_aws/execute-api/") && method == "GET" {
            return json(200, serde_json::json!({"ok": true}));
        }
        None
    }

    fn route(
        method: &str,
        path: &str,
        headers: &BTreeMap<String, String>,
        body: &[u8],
        state: &Arc<Mutex<MockState>>,
    ) -> (u16, &'static str, Vec<u8>) {
        let base = path.split('?').next().unwrap_or(path);
        if method == "GET" && base == "/_ping" {
            return (200, "text/plain", b"OK".to_vec());
        }
        if method == "GET" && base == "/version" {
            return (
                200,
                "application/json",
                b"{\"Version\":\"5.2.1\",\"ApiVersion\":\"5.2.1\",\"Rootless\":true}".to_vec(),
            );
        }
        if method == "GET" && (base == "/_ministack/health" || base == "/_localstack/health") {
            return (200, "application/json", b"{\"status\":\"ok\"}".to_vec());
        }
        if let Some(response) = route_service_mesh(method, base, body, state) {
            return response;
        }
        if method == "POST" && base == "/images/create" {
            return (
                200,
                "application/json",
                b"{\"Id\":\"sha256:ministack\"}".to_vec(),
            );
        }
        if method == "POST" && base == "/networks/create" {
            return (200, "application/json", b"{\"Id\":\"net-123\"}".to_vec());
        }
        if method == "GET" && base == "/networks" {
            let (alive, sandbox_id) = {
                let guard = state.lock().expect("state mutex");
                (guard.alive, guard.sandbox_id.clone())
            };
            let body = if alive || path.contains("filters=") {
                format!("[{{\"Id\":\"net-123\",\"Name\":\"ether-net-{sandbox_id}\"}}]")
            } else {
                "[]".to_string()
            };
            return (200, "application/json", body.into_bytes());
        }
        if method == "DELETE" && base.starts_with("/networks/") {
            return (204, "application/json", Vec::new());
        }
        if method == "GET" && base == "/volumes" {
            return (
                200,
                "application/json",
                b"{\"Volumes\":[],\"Warnings\":null}".to_vec(),
            );
        }
        if method == "DELETE" && base.starts_with("/volumes/") {
            return (204, "application/json", Vec::new());
        }
        if method == "POST" && base == "/containers/create" {
            state.lock().expect("state mutex").alive = true;
            return (200, "application/json", b"{\"Id\":\"ctr-123\"}".to_vec());
        }
        if method == "POST" && base == "/containers/prune" {
            let (existed, sandbox_id) = {
                let mut guard = state.lock().expect("state mutex");
                let existed = guard.alive;
                guard.alive = false;
                (existed, guard.sandbox_id.clone())
            };
            let deleted = if existed {
                format!("[\"ether-sandbox-{sandbox_id}-ministack\"]")
            } else {
                "[]".to_string()
            };
            return (
                200,
                "application/json",
                format!("{{\"ContainersDeleted\":{deleted},\"SpaceReclaimed\":0}}").into_bytes(),
            );
        }
        if method == "POST" && base.starts_with("/containers/") && base.ends_with("/start") {
            let port_conflict = state.lock().expect("state mutex").port_conflict;
            if port_conflict {
                return (
                    500,
                    "application/json",
                    b"{\"message\":\"Bind for 127.0.0.1:4566 failed: port is already allocated\"}"
                        .to_vec(),
                );
            }
            state.lock().expect("state mutex").alive = true;
            return (204, "application/json", Vec::new());
        }
        if method == "POST" && base.starts_with("/containers/") && base.ends_with("/stop") {
            return (204, "application/json", Vec::new());
        }
        if method == "DELETE" && base.starts_with("/containers/") {
            state.lock().expect("state mutex").alive = false;
            return (204, "application/json", Vec::new());
        }
        if method == "GET" && base == "/containers/json" {
            let (alive, sandbox_id) = {
                let guard = state.lock().expect("state mutex");
                (guard.alive, guard.sandbox_id.clone())
            };
            let body = if alive {
                format!(
                    "[{{\"Id\":\"ctr-123\",\"Names\":[\"/ether-sandbox-{sandbox_id}-ministack\"],\"State\":\"running\",\"Status\":\"Up\"}}]"
                )
            } else {
                "[]".to_string()
            };
            return (200, "application/json", body.into_bytes());
        }
        if method == "GET" && base.starts_with("/containers/") && base.ends_with("/json") {
            let (alive, port, sandbox_id) = {
                let guard = state.lock().expect("state mutex");
                (guard.alive, guard.port, guard.sandbox_id.clone())
            };
            if !alive {
                return (
                    404,
                    "application/json",
                    b"{\"message\":\"No such container\"}".to_vec(),
                );
            }
            let body = format!(
                "{{\"Id\":\"ctr-123\",\"Name\":\"/ether-sandbox-{sandbox_id}-ministack\",\"State\":{{\"Running\":true,\"Status\":\"running\",\"ExitCode\":0,\"StartedAt\":\"2026-12-24T00:00:00Z\"}},\"NetworkSettings\":{{\"Ports\":{{\"4566/tcp\":[{{\"HostIp\":\"127.0.0.1\",\"HostPort\":\"{port}\"}}]}}}}}}"
            );
            return (200, "application/json", body.into_bytes());
        }
        if method == "PUT" {
            let trimmed = base.trim_start_matches('/');
            if let Some((bucket, key)) = trimmed.split_once('/') {
                if !bucket.is_empty() && !key.is_empty() {
                    state
                        .lock()
                        .expect("state mutex")
                        .objects
                        .insert(format!("{bucket}/{key}"), body.to_vec());
                }
            }
            return (200, "application/xml", Vec::new());
        }
        if method == "GET" {
            let trimmed = base.trim_start_matches('/');
            if let Some((bucket, key)) = trimmed.split_once('/') {
                if !bucket.is_empty() && !key.is_empty() {
                    let stored = state
                        .lock()
                        .expect("state mutex")
                        .objects
                        .get(&format!("{bucket}/{key}"))
                        .cloned();
                    return match stored {
                        Some(data) => (200, "application/octet-stream", data),
                        None => (
                            404,
                            "application/xml",
                            b"<Error><Code>NoSuchKey</Code></Error>".to_vec(),
                        ),
                    };
                }
            }
            return (
                404,
                "application/json",
                b"{\"message\":\"unhandled\"}".to_vec(),
            );
        }
        if method == "POST" && base == "/" {
            if let Some(target) = headers.get("x-amz-target") {
                if target.starts_with("secretsmanager.") || target.starts_with("AWSEvents.") {
                    return route_json(target, body, state);
                }
                if let Some(action) = target.strip_prefix("AmazonEC2ContainerServiceV20141113.") {
                    return route_ecs(action, body, state);
                }
                if target.starts_with("DynamoDB") {
                    return (
                        200,
                        "application/json",
                        b"{\"TableDescription\":{\"TableName\":\"smoke-table\"}}".to_vec(),
                    );
                }
                return route_json(target, body, state);
            }
            if String::from_utf8_lossy(body).contains("Action=") {
                return route_rds(body, state);
            }
            return (
                200,
                "application/json",
                b"{\"TableDescription\":{\"TableName\":\"smoke-table\"}}".to_vec(),
            );
        }
        if method == "HEAD" {
            return (200, "application/json", Vec::new());
        }
        (
            404,
            "application/json",
            b"{\"message\":\"unhandled\"}".to_vec(),
        )
    }

    fn handle_stream<S: Read + Write>(stream: &mut S, state: &Arc<Mutex<MockState>>) {
        let mut raw = Vec::new();
        let mut buffer = [0u8; 1024];
        let header_end = loop {
            match stream.read(&mut buffer) {
                Ok(0) => return,
                Ok(read) => {
                    raw.extend_from_slice(&buffer[..read]);
                    if let Some(position) = raw.windows(4).position(|window| window == b"\r\n\r\n")
                    {
                        break position;
                    }
                }
                Err(_) => return,
            }
        };
        let head = String::from_utf8_lossy(&raw[..header_end]).into_owned();
        let mut lines = head.lines();
        let Some(request_line) = lines.next() else {
            return;
        };
        let mut parts = request_line.split_whitespace();
        let method = parts.next().unwrap_or("GET").to_string();
        let path = parts.next().unwrap_or("/").to_string();
        let mut content_length = 0usize;
        let mut headers = BTreeMap::new();
        for line in lines {
            if let Some((name, value)) = line.split_once(':') {
                let name = name.trim().to_ascii_lowercase();
                let value = value.trim().to_string();
                if name == "content-length" {
                    content_length = value.parse().unwrap_or(0);
                }
                headers.insert(name, value);
            }
        }
        let body_start = header_end + 4;
        let mut body_len = raw.len().saturating_sub(body_start);
        while body_len < content_length {
            match stream.read(&mut buffer) {
                Ok(0) => break,
                Ok(read) => {
                    raw.extend_from_slice(&buffer[..read]);
                    body_len += read;
                }
                Err(_) => break,
            }
        }
        let body_end = (body_start + content_length).min(raw.len());
        let body = &raw[body_start..body_end];

        let (status, content_type, response_body) = route(&method, &path, &headers, body, state);
        let header = format!(
            "HTTP/1.1 {status} {}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            reason_phrase(status),
            response_body.len()
        );
        let _ = stream.write_all(header.as_bytes());
        if status != 204 {
            let _ = stream.write_all(&response_body);
        }
        let _ = stream.flush();
    }

    fn spawn_mock_server_with_options(
        socket_path: &Path,
        port_conflict: bool,
        sandbox_id: &str,
    ) -> (u16, Arc<Mutex<MockState>>) {
        let tcp = TcpListener::bind("127.0.0.1:0").expect("bind mock tcp");
        let port = tcp.local_addr().expect("local addr").port();
        let state = Arc::new(Mutex::new(MockState {
            alive: false,
            port,
            port_conflict,
            sandbox_id: sandbox_id.to_string(),
            objects: BTreeMap::new(),
            rds_created: false,
            rds_engine: String::new(),
            rds_identifier: String::new(),
            rds_port: 0,
            rds_actions: Vec::new(),
            rds_post_bodies: Vec::new(),
            cache_clusters: BTreeMap::new(),
            replication_groups: BTreeMap::new(),
            secrets: BTreeMap::new(),
            queues: BTreeMap::new(),
            topics: BTreeMap::new(),
            subscriptions: BTreeMap::new(),
            event_buses: BTreeMap::new(),
            event_rules: BTreeMap::new(),
            event_targets: BTreeMap::new(),
            ecs_clusters: BTreeMap::new(),
            ecs_task_definitions: BTreeMap::new(),
            ecs_services: BTreeMap::new(),
            ecs_tasks: BTreeMap::new(),
            ecs_delete_not_found: false,
            ecs_mutation_error: None,
            opensearch_domains: BTreeMap::new(),
            lambda_functions: BTreeMap::new(),
            api_apis: BTreeMap::new(),
            api_integrations: BTreeMap::new(),
            api_routes: BTreeMap::new(),
            api_stages: BTreeMap::new(),
            api_deployments: BTreeMap::new(),
            api_calls: Vec::new(),
        }));

        let unix = UnixListener::bind(socket_path).expect("bind mock unix socket");
        let unix_state = state.clone();
        let _ = thread::spawn(move || {
            for stream in unix.incoming() {
                let Ok(mut stream) = stream else { break };
                handle_stream(&mut stream, &unix_state);
            }
        });

        let tcp_state = state.clone();
        let _ = thread::spawn(move || {
            for stream in tcp.incoming() {
                let Ok(mut stream) = stream else { break };
                handle_stream(&mut stream, &tcp_state);
            }
        });

        (port, state)
    }

    pub fn spawn_mock_server(socket_path: &Path) -> (u16, Arc<Mutex<MockState>>) {
        spawn_mock_server_with_options(socket_path, false, "ether")
    }

    pub fn spawn_mock_server_with_port_conflict(
        socket_path: &Path,
    ) -> (u16, Arc<Mutex<MockState>>) {
        spawn_mock_server_with_options(socket_path, true, "ether")
    }

    pub fn spawn_mock_server_named(
        socket_path: &Path,
        sandbox_id: &str,
    ) -> (u16, Arc<Mutex<MockState>>) {
        spawn_mock_server_with_options(socket_path, false, sandbox_id)
    }
}

#[cfg(unix)]
fn mock_http_request(port: u16, method: &str, path: &str, body: &[u8]) -> (u16, Vec<u8>) {
    use std::io::{Read, Write};
    use std::net::TcpStream;

    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect mock tcp port");
    let request = format!(
        "{method} {path} HTTP/1.1\r\nHost: localhost:{port}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
        body.len()
    );
    stream
        .write_all(request.as_bytes())
        .expect("write request headers");
    stream.write_all(body).expect("write request body");
    stream.flush().expect("flush request");
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).expect("read response");
    let header_end = raw
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .expect("response header terminator");
    let head = String::from_utf8_lossy(&raw[..header_end]);
    let status = head
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse::<u16>().ok())
        .expect("response status code");
    (status, raw[header_end + 4..].to_vec())
}

#[cfg(unix)]
fn assert_iso8601_utc_millis(timestamp: &str) {
    let bytes = timestamp.as_bytes();
    assert_eq!(bytes.len(), 24, "timestamp must be 24 chars: {timestamp}");
    let digit_positions = [0, 1, 2, 3, 5, 6, 8, 9, 11, 12, 14, 15, 17, 18, 20, 21, 22];
    for position in digit_positions {
        assert!(
            bytes[position].is_ascii_digit(),
            "timestamp digit expected at {position}: {timestamp}"
        );
    }
    for (position, expected) in [
        (4, b'-'),
        (7, b'-'),
        (10, b'T'),
        (13, b':'),
        (16, b':'),
        (19, b'.'),
        (23, b'Z'),
    ] {
        assert_eq!(
            bytes[position], expected,
            "timestamp separator mismatch at {position}: {timestamp}"
        );
    }
}

#[cfg(unix)]
#[test]
fn full_lifecycle_e2e_with_s3_roundtrip_and_ordered_events() {
    let workspace = TempWorkspace::new("ether-cli-e2e");
    let socket_path = workspace.path().join("runtime.sock");
    let (port, _state) = mock_support::spawn_mock_server_named(&socket_path, "default");
    let socket_string = socket_path.to_string_lossy().into_owned();
    let env = [("ETHER_CONTAINER_SOCKET", socket_string.as_str())];
    let remove = ["DOCKER_HOST"];

    let init_raw = stdout(ether_in_with_env(
        workspace.path(),
        &["init", "--json"],
        &env,
        &remove,
    ));
    let init = parse_json(&init_raw);
    assert_eq!(init["ok"], true);
    assert_eq!(init["command"], "init");
    assert_eq!(init["data"]["manifest"], ".ether.toml");
    let manifest_path = workspace.path().join(".ether.toml");
    assert!(manifest_path.exists());
    fs::write(
        &manifest_path,
        format!(
            "[sandbox]\nname = \"default\"\nstartup_timeout_ms = 5000\n\n[cloud.ministack]\nport = {port}\n"
        ),
    )
    .expect("write default sandbox manifest");

    let doctor_raw = stdout(ether_in_with_env(
        workspace.path(),
        &["doctor", "--json"],
        &env,
        &remove,
    ));
    let doctor = parse_json(&doctor_raw);
    assert_eq!(doctor["ok"], true);
    assert_eq!(doctor["command"], "doctor");
    assert_eq!(doctor["data"]["status"], "ok");

    let up_raw = stdout(ether_in_with_env(
        workspace.path(),
        &["up", "--json"],
        &env,
        &remove,
    ));
    assert_envelope_key_order(&up_raw);
    let up = parse_json(&up_raw);
    assert_eq!(up["ok"], true);
    assert_eq!(up["command"], "up");
    assert_eq!(up["sandbox_id"], "default");
    let data = &up["data"];
    assert_eq!(data["status"], "RUNNING");
    assert_eq!(data["worktree"], serde_json::Value::Null);
    assert_eq!(data["edition"], expected_edition());
    assert_eq!(data["manifest_source"], "file");
    assert_eq!(data["container_name"], "ether-sandbox-default-ministack");
    assert_eq!(data["network_name"], "ether-net-default");
    assert_eq!(data["endpoint_url"], format!("http://localhost:{port}"));
    assert_eq!(
        data["env"]["AWS_ENDPOINT_URL"],
        format!("http://localhost:{port}")
    );
    let endpoint = data["env"]["AWS_ENDPOINT_URL"]
        .as_str()
        .expect("AWS_ENDPOINT_URL string");
    let host_port = endpoint
        .strip_prefix("http://localhost:")
        .expect("localhost endpoint")
        .parse::<u16>()
        .expect("endpoint port");
    assert_eq!(host_port, port);

    let bucket = "ether-e2e-bucket";
    let key = "e2e/object.txt";
    let payload = b"ether-e2e-payload";
    let (bucket_status, _) = mock_http_request(host_port, "PUT", &format!("/{bucket}"), b"");
    assert!(
        matches!(bucket_status, 200 | 204 | 409),
        "bucket PUT status: {bucket_status}"
    );
    let (put_status, _) = mock_http_request(host_port, "PUT", &format!("/{bucket}/{key}"), payload);
    assert_eq!(put_status, 200);
    let (get_status, get_body) =
        mock_http_request(host_port, "GET", &format!("/{bucket}/{key}"), b"");
    assert_eq!(get_status, 200);
    assert_eq!(get_body, payload);

    let status_raw = stdout(ether_in_with_env(
        workspace.path(),
        &["status", "--json"],
        &env,
        &remove,
    ));
    let status = parse_json(&status_raw);
    assert_eq!(status["ok"], true);
    assert_eq!(status["command"], "status");
    assert_eq!(status["data"]["status"], "RUNNING");
    assert_eq!(status["data"]["sandbox_id"], "default");
    assert_eq!(status["data"]["health"], "ok");

    let down_raw = stdout(ether_in_with_env(
        workspace.path(),
        &["down", "--json"],
        &env,
        &remove,
    ));
    let down = parse_json(&down_raw);
    assert_eq!(down["ok"], true);
    assert_eq!(down["command"], "down");
    assert_eq!(down["data"]["status"], "STOPPED");
    assert_eq!(down["data"]["sandbox_id"], "default");
    assert_eq!(
        down["data"]["container_name"],
        "ether-sandbox-default-ministack"
    );
    assert_eq!(down["data"]["network_name"], "ether-net-default");

    let prune_raw = stdout(ether_in_with_env(
        workspace.path(),
        &["prune", "--all", "--json"],
        &env,
        &remove,
    ));
    let prune = parse_json(&prune_raw);
    assert_eq!(prune["ok"], true);
    assert_eq!(prune["command"], "prune");
    assert_eq!(
        prune["data"]["removed_sandboxes"],
        serde_json::json!(["default"])
    );
    assert_eq!(
        prune["data"]["removed_networks"],
        serde_json::json!(["ether-net-default"])
    );

    let checkpoint_path = workspace.path().join(".ether/sandboxes/default.json");
    assert!(!checkpoint_path.exists(), "prune must remove checkpoint");

    let events_path = workspace
        .path()
        .join(".ether/sandboxes/default.events.jsonl");
    let event_raw = fs::read_to_string(&events_path).expect("read events");
    let lines: Vec<&str> = event_raw.lines().collect();
    let expected_kinds = [
        "SANDBOX_INITIALIZED",
        "IMAGE_VERIFIED",
        "CONTAINER_STARTED",
        "HEALTHCHECK_PASSED",
        "SEED_COMPLETED",
        "SANDBOX_STOPPED",
        "SANDBOX_PRUNED",
    ];
    assert_eq!(lines.len(), expected_kinds.len(), "event lines: {lines:?}");
    for (line, expected_kind) in lines.iter().zip(expected_kinds.iter()) {
        assert!(
            line.starts_with('{') && line.ends_with('}') && !line.contains(": "),
            "event line must be compact JSON: {line}"
        );
        let positions = [
            line.find("\"schema_version\":1").expect("schema_version"),
            line.find("\"sandbox_id\":\"default\"").expect("sandbox_id"),
            line.find("\"kind\":").expect("kind"),
            line.find("\"timestamp\":").expect("timestamp"),
            line.find("\"duration_ms\":").expect("duration_ms"),
            line.find("\"detail\":").expect("detail"),
        ];
        assert!(
            positions.windows(2).all(|pair| pair[0] < pair[1]),
            "event keys out of order: {line}"
        );
        let event = parse_json(line);
        assert_eq!(event["schema_version"], 1);
        assert_eq!(event["sandbox_id"], "default");
        assert_eq!(event["kind"], *expected_kind);
        let timestamp = event["timestamp"].as_str().expect("timestamp string");
        assert_iso8601_utc_millis(timestamp);
    }
}

#[cfg(unix)]
#[test]
fn up_status_down_prune_lifecycle_uses_mock_runtime_and_records_events() {
    let workspace = TempWorkspace::new("ether-cli-lifecycle");
    let socket_path = workspace.path().join("runtime.sock");
    let (port, _state) = mock_support::spawn_mock_server(&socket_path);
    fs::write(
        workspace.path().join(".ether.toml"),
        format!(
            "[sandbox]\nname = \"ether\"\nstartup_timeout_ms = 5000\n\n[cloud.ministack]\nport = {port}\ninit_buckets = [\"smoke-bucket\"]\ninit_tables = [\"smoke-table\"]\n"
        ),
    )
    .expect("write manifest");
    let socket_string = socket_path.to_string_lossy().into_owned();
    let env = [("ETHER_CONTAINER_SOCKET", socket_string.as_str())];
    let remove = ["DOCKER_HOST"];

    let up_raw = stdout(ether_in_with_env(
        workspace.path(),
        &["up", "--json"],
        &env,
        &remove,
    ));
    assert_envelope_key_order(&up_raw);
    let up = parse_json(&up_raw);
    assert_eq!(up["ok"], true);
    assert_eq!(up["command"], "up");
    assert_eq!(up["sandbox_id"], "ether");
    assert_eq!(up["timestamp"], serde_json::Value::Null);
    assert_eq!(up["error"], serde_json::Value::Null);
    let data = &up["data"];
    assert_eq!(data["status"], "RUNNING");
    assert_eq!(data["manifest_source"], "file");
    assert_eq!(data["container_name"], "ether-sandbox-ether-ministack");
    assert_eq!(data["network_name"], "ether-net-ether");
    assert_eq!(data["endpoint_url"], format!("http://localhost:{port}"));
    assert_eq!(data["seeded_buckets"], serde_json::json!(["smoke-bucket"]));
    assert_eq!(data["seeded_tables"], serde_json::json!(["smoke-table"]));
    assert_eq!(
        data["env"]["AWS_ENDPOINT_URL"],
        format!("http://localhost:{port}")
    );
    assert_eq!(data["env"]["AWS_ACCESS_KEY_ID"], "ether-local");
    assert_eq!(data["env"]["AWS_SECRET_ACCESS_KEY"], "ether-local");
    let env_position = up_raw.find("\"env\":").expect("env key present");
    let env_slice = &up_raw[env_position..];
    let mut cursor = 0usize;
    for key in [
        "AWS_ENDPOINT_URL",
        "AWS_DEFAULT_REGION",
        "AWS_REGION",
        "AWS_ACCESS_KEY_ID",
        "AWS_SECRET_ACCESS_KEY",
        "ETHER_SANDBOX_ID",
    ] {
        let needle = format!("\"{key}\":");
        let position = env_slice[cursor..]
            .find(&needle)
            .unwrap_or_else(|| panic!("missing env key {key} in {env_slice:?}"));
        cursor += position + needle.len();
    }

    let checkpoint_path = workspace.path().join(".ether/sandboxes/ether.json");
    assert!(checkpoint_path.exists());
    let checkpoint: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&checkpoint_path).expect("read checkpoint"))
            .expect("checkpoint json");
    assert_eq!(checkpoint["id"], "ether");
    assert_eq!(checkpoint["state"], "RUNNING");

    let events_path = workspace.path().join(".ether/sandboxes/ether.events.jsonl");
    let event_lines: Vec<String> = fs::read_to_string(&events_path)
        .expect("read events")
        .lines()
        .map(str::to_string)
        .collect();
    let event_values: Vec<serde_json::Value> = event_lines
        .iter()
        .map(|line| serde_json::from_str(line).expect("event json"))
        .collect();
    let kinds: Vec<&str> = event_values
        .iter()
        .map(|event| event["kind"].as_str().expect("kind string"))
        .collect();
    for expected in [
        "SANDBOX_INITIALIZED",
        "IMAGE_VERIFIED",
        "CONTAINER_STARTED",
        "HEALTHCHECK_PASSED",
        "SEED_COMPLETED",
    ] {
        assert!(kinds.contains(&expected), "missing {expected}: {kinds:?}");
    }
    for line in &event_lines {
        let positions = [
            line.find("\"schema_version\":1").expect("schema_version"),
            line.find("\"sandbox_id\":\"ether\"").expect("sandbox_id"),
            line.find("\"kind\":").expect("kind"),
            line.find("\"timestamp\":").expect("timestamp"),
            line.find("\"duration_ms\":").expect("duration_ms"),
            line.find("\"detail\":").expect("detail"),
        ];
        assert!(
            positions.windows(2).all(|pair| pair[0] < pair[1]),
            "event keys out of order: {line}"
        );
    }
    for event in &event_values {
        let timestamp = event["timestamp"].as_str().expect("timestamp string");
        assert_eq!(timestamp.len(), 24, "timestamp: {timestamp}");
        assert_eq!(timestamp.as_bytes()[10], b'T', "timestamp: {timestamp}");
        assert!(timestamp.ends_with('Z'), "timestamp: {timestamp}");
    }

    let status_raw = stdout(ether_in_with_env(
        workspace.path(),
        &["status", "--json"],
        &env,
        &remove,
    ));
    let status = parse_json(&status_raw);
    assert_eq!(status["ok"], true);
    assert_eq!(status["command"], "status");
    assert_eq!(status["sandbox_id"], serde_json::Value::Null);
    assert_eq!(status["data"]["status"], "RUNNING");
    assert_eq!(status["data"]["sandbox_id"], "ether");
    assert_eq!(status["data"]["health"], "ok");
    assert_eq!(status["data"]["container_running"], true);
    assert_eq!(
        status["data"]["ports"],
        serde_json::json!([{"container_port": 4566, "host_port": port}])
    );
    assert!(status["data"]["uptime_seconds"].as_u64().is_some());

    let down_raw = stdout(ether_in_with_env(
        workspace.path(),
        &["down", "--json"],
        &env,
        &remove,
    ));
    let down = parse_json(&down_raw);
    assert_eq!(down["ok"], true);
    assert_eq!(down["command"], "down");
    assert_eq!(down["sandbox_id"], serde_json::Value::Null);
    assert_eq!(down["data"]["status"], "STOPPED");
    assert_eq!(
        down["data"]["container_name"],
        "ether-sandbox-ether-ministack"
    );
    assert_eq!(down["data"]["network_name"], "ether-net-ether");

    let stopped_raw = stdout(ether_in_with_env(
        workspace.path(),
        &["status", "--json"],
        &env,
        &remove,
    ));
    let stopped = parse_json(&stopped_raw);
    assert_eq!(stopped["data"]["status"], "STOPPED");
    assert_eq!(stopped["data"]["health"], "stopped");
    assert_eq!(stopped["data"]["container_running"], false);

    let checkpoint: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&checkpoint_path).expect("read checkpoint"))
            .expect("checkpoint json");
    assert_eq!(checkpoint["state"], "STOPPED");
    let latest_events: Vec<serde_json::Value> = fs::read_to_string(&events_path)
        .expect("read events")
        .lines()
        .map(|line| serde_json::from_str(line).expect("event json"))
        .collect();
    assert_eq!(
        latest_events.last().expect("last event")["kind"],
        "SANDBOX_STOPPED"
    );

    let _ = stdout(ether_in_with_env(
        workspace.path(),
        &["up", "--json"],
        &env,
        &remove,
    ));
    let prune_raw = stdout(ether_in_with_env(
        workspace.path(),
        &["prune", "--all", "--json"],
        &env,
        &remove,
    ));
    let prune = parse_json(&prune_raw);
    assert_eq!(prune["ok"], true);
    assert_eq!(prune["command"], "prune");
    assert_eq!(prune["sandbox_id"], serde_json::Value::Null);
    assert_eq!(
        prune["data"]["removed_sandboxes"],
        serde_json::json!(["ether"])
    );
    assert_eq!(
        prune["data"]["removed_networks"],
        serde_json::json!(["ether-net-ether"])
    );
    assert!(!checkpoint_path.exists());
    let final_events: Vec<serde_json::Value> = fs::read_to_string(&events_path)
        .expect("read events")
        .lines()
        .map(|line| serde_json::from_str(line).expect("event json"))
        .collect();
    assert!(final_events
        .iter()
        .any(|event| event["kind"] == "SANDBOX_PRUNED"));
}

#[test]
fn up_json_reports_runtime_error_when_no_runtime_detected() {
    let workspace = TempWorkspace::new("ether-cli-up-no-runtime");
    let missing = workspace.path().join("missing.sock");
    let missing_string = missing.to_string_lossy().into_owned();
    let output = ether_in_with_env(
        workspace.path(),
        &["up", "--json"],
        &[("ETHER_CONTAINER_SOCKET", missing_string.as_str())],
        &["DOCKER_HOST"],
    );
    assert!(!output.status.success());
    let raw = String::from_utf8(output.stdout).expect("stdout must be utf8");
    assert_envelope_key_order(&raw);
    let value = parse_json(&raw);
    assert_eq!(value["ok"], false);
    assert_eq!(value["command"], "up");
    assert_eq!(value["data"], serde_json::Value::Null);
    assert_eq!(value["error"]["code"], "runtime");
}

#[test]
fn status_and_prune_json_work_without_runtime_and_reconcile_checkpoints() {
    let workspace = TempWorkspace::new("ether-cli-no-runtime");
    let missing = workspace.path().join("missing.sock");
    let missing_string = missing.to_string_lossy().into_owned();
    let env = [("ETHER_CONTAINER_SOCKET", missing_string.as_str())];
    let remove = ["DOCKER_HOST"];

    let status_raw = stdout(ether_in_with_env(
        workspace.path(),
        &["status", "--json"],
        &env,
        &remove,
    ));
    let status = parse_json(&status_raw);
    assert_eq!(status["ok"], true);
    assert_eq!(status["command"], "status");
    assert_eq!(status["sandbox_id"], serde_json::Value::Null);
    assert_eq!(status["data"]["status"], "STOPPED");
    assert_eq!(status["data"]["health"], "stopped");

    let checkpoint_path = workspace.path().join(".ether/sandboxes/ether.json");
    assert!(!checkpoint_path.exists());

    let down_raw = stdout(ether_in_with_env(
        workspace.path(),
        &["down", "--json"],
        &env,
        &remove,
    ));
    let down = parse_json(&down_raw);
    assert_eq!(down["ok"], true);
    assert_eq!(down["command"], "down");
    assert_eq!(down["data"]["status"], "STOPPED");
    assert!(checkpoint_path.exists());
    let events_path = workspace.path().join(".ether/sandboxes/ether.events.jsonl");
    let events: Vec<serde_json::Value> = fs::read_to_string(&events_path)
        .expect("read events")
        .lines()
        .map(|line| serde_json::from_str(line).expect("event json"))
        .collect();
    assert!(events
        .iter()
        .any(|event| event["kind"] == "SANDBOX_STOPPED"));

    let prune_raw = stdout(ether_in_with_env(
        workspace.path(),
        &["prune", "--all", "--json"],
        &env,
        &remove,
    ));
    let prune = parse_json(&prune_raw);
    assert_eq!(prune["ok"], true);
    assert_eq!(prune["command"], "prune");
    assert_eq!(
        prune["data"]["removed_sandboxes"],
        serde_json::json!(["ether"])
    );
    assert_eq!(prune["data"]["removed_networks"], serde_json::json!([]));
    assert!(!checkpoint_path.exists());
    let final_events: Vec<serde_json::Value> = fs::read_to_string(&events_path)
        .expect("read events")
        .lines()
        .map(|line| serde_json::from_str(line).expect("event json"))
        .collect();
    assert!(final_events
        .iter()
        .any(|event| event["kind"] == "SANDBOX_PRUNED"));
}

#[test]
fn doctor_json_reports_unavailable_socket_remediation_hints() {
    let missing = unique_temp_path("ether-cli-doctor-hints").join("podman.sock");
    let missing_string = missing.to_string_lossy().into_owned();
    let env = [("ETHER_CONTAINER_SOCKET", missing_string.as_str())];

    let json_raw = stdout(ether_with_env(
        &["doctor", "--json"],
        &env,
        &["DOCKER_HOST"],
    ));
    let report = parse_json(&json_raw);
    assert_eq!(report["ok"], true);
    assert_eq!(report["data"]["status"], "unavailable");
    let warnings = report["data"]["warnings"]
        .as_array()
        .expect("warnings array");
    assert!(warnings.iter().any(|warning| warning
        .as_str()
        .unwrap_or_default()
        .contains("sudo usermod -aG docker \"$USER\" && newgrp docker")));
    assert!(warnings.iter().any(|warning| warning
        .as_str()
        .unwrap_or_default()
        .contains("systemctl --user enable --now podman.socket")));

    let human = stdout(ether_with_env(&["doctor"], &env, &["DOCKER_HOST"]));
    assert!(human.contains("sudo usermod -aG docker \"$USER\" && newgrp docker"));
    assert!(human.contains("systemctl --user enable --now podman.socket"));
}

#[cfg(unix)]
#[test]
fn status_reconciles_externally_killed_container_with_mock_runtime() {
    let workspace = TempWorkspace::new("ether-cli-killed-container");
    let socket_path = workspace.path().join("runtime.sock");
    let (port, state) = mock_support::spawn_mock_server(&socket_path);
    fs::write(
        workspace.path().join(".ether.toml"),
        format!(
            "[sandbox]\nname = \"ether\"\nstartup_timeout_ms = 5000\n\n[cloud.ministack]\nport = {port}\n"
        ),
    )
    .expect("write manifest");
    let socket_string = socket_path.to_string_lossy().into_owned();
    let env = [("ETHER_CONTAINER_SOCKET", socket_string.as_str())];
    let remove = ["DOCKER_HOST"];

    let _ = stdout(ether_in_with_env(
        workspace.path(),
        &["up", "--json"],
        &env,
        &remove,
    ));
    state.lock().expect("state mutex").alive = false;

    let status_raw = stdout(ether_in_with_env(
        workspace.path(),
        &["status", "--json"],
        &env,
        &remove,
    ));
    let status = parse_json(&status_raw);
    assert_eq!(status["ok"], true);
    assert_eq!(status["data"]["status"], "STOPPED");
    assert_eq!(status["data"]["container_id"], serde_json::Value::Null);
    assert_eq!(status["data"]["container_state"], "missing");

    let checkpoint_path = workspace.path().join(".ether/sandboxes/ether.json");
    let checkpoint: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&checkpoint_path).expect("read checkpoint"))
            .expect("checkpoint json");
    assert_eq!(checkpoint["state"], "STOPPED");
    assert_eq!(checkpoint["container_id"], serde_json::Value::Null);

    let down_raw = stdout(ether_in_with_env(
        workspace.path(),
        &["down", "--json"],
        &env,
        &remove,
    ));
    let down = parse_json(&down_raw);
    assert_eq!(down["ok"], true);
    assert_eq!(down["data"]["status"], "STOPPED");

    let prune_raw = stdout(ether_in_with_env(
        workspace.path(),
        &["prune", "--all", "--json"],
        &env,
        &remove,
    ));
    let prune = parse_json(&prune_raw);
    assert_eq!(prune["ok"], true);
    assert!(prune["data"]["removed_sandboxes"]
        .as_array()
        .expect("removed sandboxes")
        .iter()
        .any(|value| value == "ether"));
}

#[cfg(unix)]
#[test]
fn up_json_reports_port_conflict_error_code() {
    let workspace = TempWorkspace::new("ether-cli-port-conflict");
    let socket_path = workspace.path().join("runtime.sock");
    let (_port, _state) = mock_support::spawn_mock_server_with_port_conflict(&socket_path);
    fs::write(
        workspace.path().join(".ether.toml"),
        "[sandbox]\nname = \"ether\"\nstartup_timeout_ms = 5000\n\n[cloud.ministack]\nport = 4566\n",
    )
    .expect("write manifest");
    let socket_string = socket_path.to_string_lossy().into_owned();
    let env = [("ETHER_CONTAINER_SOCKET", socket_string.as_str())];

    let output = ether_in_with_env(workspace.path(), &["up", "--json"], &env, &["DOCKER_HOST"]);
    assert!(!output.status.success());
    let raw = String::from_utf8(output.stdout).expect("stdout must be utf8");
    let value = parse_json(&raw);
    assert_eq!(value["ok"], false);
    assert_eq!(value["error"]["code"], "port_conflict");
    let message = value["error"]["message"]
        .as_str()
        .expect("error message string");
    assert!(message.contains("4566"), "{message}");
    assert!(message.contains("[cloud.ministack].port"), "{message}");
    assert!(!workspace
        .path()
        .join(".ether/sandboxes/ether.json")
        .exists());
}

#[cfg(unix)]
fn permission_denied_socket(
    workspace: &TempWorkspace,
) -> Option<(PathBuf, std::os::unix::net::UnixListener)> {
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::{UnixListener, UnixStream};

    let socket_path = workspace.path().join("docker.sock");
    let listener = UnixListener::bind(&socket_path).expect("bind unix listener");
    fs::set_permissions(&socket_path, fs::Permissions::from_mode(0o000))
        .expect("chmod permission denied socket");
    if UnixStream::connect(&socket_path).is_ok() {
        let _ = fs::set_permissions(&socket_path, fs::Permissions::from_mode(0o600));
        return None;
    }
    Some((socket_path, listener))
}

#[cfg(unix)]
#[test]
fn doctor_json_reports_permission_denied_socket_with_remediation_hint() {
    let workspace = TempWorkspace::new("ether-cli-doctor-permission");
    let Some((socket_path, _listener)) = permission_denied_socket(&workspace) else {
        return;
    };
    let socket_string = socket_path.to_string_lossy().into_owned();
    let env = [("ETHER_CONTAINER_SOCKET", socket_string.as_str())];

    let raw = stdout(ether_with_env(
        &["doctor", "--json"],
        &env,
        &["DOCKER_HOST"],
    ));
    let report = parse_json(&raw);
    assert_eq!(report["ok"], true);
    assert_eq!(report["data"]["status"], "unavailable");
    let warnings = report["data"]["warnings"]
        .as_array()
        .expect("warnings array");
    assert!(warnings.iter().any(|warning| warning
        .as_str()
        .unwrap_or_default()
        .contains("container socket permission denied")));
    assert!(warnings.iter().any(|warning| warning
        .as_str()
        .unwrap_or_default()
        .contains("sudo usermod -aG docker \"$USER\" && newgrp docker")));
}

#[cfg(unix)]
#[test]
fn up_json_reports_nested_config_full_image_and_deterministic_order() {
    let workspace = TempWorkspace::new("ether-cli-up-nested");
    let socket_path = workspace.path().join("runtime.sock");
    let (port, _state) = mock_support::spawn_mock_server(&socket_path);
    fs::write(
        workspace.path().join(".ether.toml"),
        format!(
            "[sandbox]\nname = \"ether\"\nstartup_timeout_ms = 5000\n\n[cloud.ministack]\nport = {port}\nfull_image = true\nservices = [\"s3\", \"dynamodb\"]\nrds_base_port = 25432\nelasticache_base_port = 26379\nopensearch_base_port = 24571\nopensearch_dataplane = true\nopensearch_dashboards = true\nlambda_executor = \"docker\"\nlambda_strict = true\nelasticache_cluster_mode_real = true\nministack_rds_public_endpoint = true\n"
        ),
    )
    .expect("write manifest");
    let socket_string = socket_path.to_string_lossy().into_owned();
    let env = [("ETHER_CONTAINER_SOCKET", socket_string.as_str())];

    let raw = stdout(ether_in_with_env(
        workspace.path(),
        &["up", "--json"],
        &env,
        &["DOCKER_HOST"],
    ));
    assert_envelope_key_order(&raw);
    let value = parse_json(&raw);
    assert_eq!(value["ok"], true);
    let data = &value["data"];
    assert_eq!(data["image"], "ministackorg/ministack:full");
    let nested = &data["nested"];
    assert_eq!(nested["enabled"], true);
    assert_eq!(nested["runtime_socket"], socket_string);
    assert_eq!(nested["full_image"], true);
    assert_eq!(nested["image"], "ministackorg/ministack:full");
    assert_eq!(nested["docker_network"], "ether-net-ether");
    assert_eq!(nested["ministack_hostname"], "ether");
    assert_eq!(nested["services"], "s3,dynamodb");
    assert_eq!(nested["rds_base_port"], 25432);
    assert_eq!(nested["elasticache_base_port"], 26379);
    assert_eq!(nested["opensearch_base_port"], 24571);
    assert_eq!(nested["opensearch_dashboards_base_port"], 15601);
    assert_eq!(nested["opensearch_dataplane"], true);
    assert_eq!(nested["opensearch_dashboards"], true);
    assert_eq!(nested["lambda_executor"], "docker");
    assert_eq!(nested["lambda_strict"], true);
    assert_eq!(nested["elasticache_cluster_mode_real"], true);
    assert_eq!(nested["ministack_rds_public_endpoint"], true);
    assert_eq!(data["warnings"], serde_json::json!([]));

    let env_position = raw.find("\"env\":").expect("env field");
    let data_slice = &raw[env_position..];
    let mut cursor = 0usize;
    for key in ["\"image\":", "\"nested\":", "\"warnings\":"] {
        let position = data_slice[cursor..]
            .find(key)
            .unwrap_or_else(|| panic!("missing top-level field {key} in {data_slice:?}"));
        cursor += position + key.len();
    }

    let nested_position = raw.find("\"nested\":{").expect("nested object");
    let nested_slice = &raw[nested_position..];
    let mut cursor = 0usize;
    for key in [
        "\"enabled\":",
        "\"runtime_socket\":",
        "\"full_image\":",
        "\"image\":",
        "\"docker_network\":",
        "\"ministack_hostname\":",
        "\"services\":",
        "\"rds_base_port\":",
        "\"elasticache_base_port\":",
        "\"opensearch_base_port\":",
        "\"opensearch_dashboards_base_port\":",
        "\"opensearch_dataplane\":",
        "\"opensearch_dashboards\":",
        "\"lambda_executor\":",
        "\"lambda_strict\":",
        "\"elasticache_cluster_mode_real\":",
        "\"ministack_rds_public_endpoint\":",
    ] {
        let position = nested_slice[cursor..]
            .find(key)
            .unwrap_or_else(|| panic!("missing nested field {key} in {nested_slice:?}"));
        cursor += position + key.len();
    }
}

#[cfg(unix)]
#[test]
fn up_json_reports_non_nested_fallback_without_socket() {
    let workspace = TempWorkspace::new("ether-cli-up-non-nested");
    let socket_path = workspace.path().join("runtime.sock");
    let (port, _state) = mock_support::spawn_mock_server(&socket_path);
    fs::write(
        workspace.path().join(".ether.toml"),
        format!(
            "[sandbox]\nname = \"ether\"\nstartup_timeout_ms = 5000\n\n[cloud.ministack]\nport = {port}\nnested_containers = false\nservices = [\"s3\", \"dynamodb\"]\n"
        ),
    )
    .expect("write manifest");
    let socket_string = socket_path.to_string_lossy().into_owned();
    let env = [("ETHER_CONTAINER_SOCKET", socket_string.as_str())];

    let raw = stdout(ether_in_with_env(
        workspace.path(),
        &["up", "--json"],
        &env,
        &["DOCKER_HOST"],
    ));
    let value = parse_json(&raw);
    assert_eq!(value["ok"], true);
    let nested = &value["data"]["nested"];
    assert_eq!(nested["enabled"], false);
    assert_eq!(nested["runtime_socket"], serde_json::Value::Null);
    assert_eq!(value["data"]["warnings"], serde_json::json!([]));
    assert_eq!(nested["services"], "s3,dynamodb");
}

#[cfg(unix)]
#[test]
fn up_json_reports_socket_permission_denied_code() {
    let workspace = TempWorkspace::new("ether-cli-up-permission");
    let Some((socket_path, _listener)) = permission_denied_socket(&workspace) else {
        return;
    };
    let socket_string = socket_path.to_string_lossy().into_owned();
    let env = [("ETHER_CONTAINER_SOCKET", socket_string.as_str())];

    let output = ether_in_with_env(workspace.path(), &["up", "--json"], &env, &["DOCKER_HOST"]);
    assert!(!output.status.success());
    let raw = String::from_utf8(output.stdout).expect("stdout must be utf8");
    let value = parse_json(&raw);
    assert_eq!(value["ok"], false);
    assert_eq!(value["error"]["code"], "socket_permission_denied");
}

#[cfg(unix)]
#[test]
fn up_json_reports_postgres_metadata_env_order_and_database_bindings() {
    let workspace = TempWorkspace::new("ether-cli-up-postgres");
    let socket_path = workspace.path().join("runtime.sock");
    let (port, state) = mock_support::spawn_mock_server(&socket_path);
    fs::write(
        workspace.path().join(".ether.toml"),
        format!(
            "[sandbox]\nname = \"ether\"\nstartup_timeout_ms = 5000\n\n[cloud.ministack]\nport = {port}\nrds_base_port = 15532\nservices = [\"s3\", \"dynamodb\"]\n\n[services.postgres]\nenabled = true\n"
        ),
    )
    .expect("write manifest");
    let socket_string = socket_path.to_string_lossy().into_owned();
    let env = [("ETHER_CONTAINER_SOCKET", socket_string.as_str())];

    let raw = stdout(ether_in_with_env(
        workspace.path(),
        &["up", "--json"],
        &env,
        &["DOCKER_HOST"],
    ));
    assert_envelope_key_order(&raw);
    let value = parse_json(&raw);
    assert_eq!(value["ok"], true);
    let data = &value["data"];
    let postgres = &data["services"]["postgres"];
    assert_json_fields_in_order(
        &raw,
        "\"postgres\":{",
        &[
            "engine",
            "engine_version",
            "instance_class",
            "allocated_storage",
            "instance_identifier",
            "host",
            "port",
            "database",
            "user",
            "password",
            "local_dummy_credentials",
            "status",
            "available",
            "extensions",
            "init_sql_applied",
        ],
    );
    assert_eq!(postgres["engine"], "postgres");
    assert_eq!(postgres["engine_version"], "16");
    assert_eq!(postgres["instance_class"], "db.t3.micro");
    assert_eq!(postgres["allocated_storage"], 20);
    assert_eq!(postgres["instance_identifier"], "ether-ether-postgres");
    assert_eq!(postgres["host"], "127.0.0.1");
    assert_eq!(postgres["port"], 15532);
    assert_eq!(postgres["database"], "ether");
    assert_eq!(postgres["user"], "ether");
    assert_eq!(postgres["password"], "ether-local");
    assert_eq!(postgres["local_dummy_credentials"], true);
    assert_eq!(postgres["status"], "available");
    assert_eq!(postgres["available"], true);
    assert_eq!(postgres["extensions"], serde_json::json!([]));
    assert_eq!(postgres["init_sql_applied"], false);

    assert_json_fields_in_order(
        &raw,
        "\"env\":{",
        &[
            "AWS_ENDPOINT_URL",
            "AWS_DEFAULT_REGION",
            "AWS_REGION",
            "AWS_ACCESS_KEY_ID",
            "AWS_SECRET_ACCESS_KEY",
            "ETHER_SANDBOX_ID",
            "DATABASE_URL",
            "PGHOST",
            "PGPORT",
            "PGUSER",
            "PGPASSWORD",
            "PGDATABASE",
        ],
    );
    assert_eq!(
        data["env"]["DATABASE_URL"],
        "postgres://ether:ether-local@127.0.0.1:15532/ether"
    );
    assert_eq!(data["env"]["PGHOST"], "127.0.0.1");
    assert_eq!(data["env"]["PGPORT"], "15532");
    assert_eq!(data["env"]["PGUSER"], "ether");
    assert_eq!(data["env"]["PGPASSWORD"], "ether-local");
    assert_eq!(data["env"]["PGDATABASE"], "ether");

    let checkpoint_raw = fs::read_to_string(workspace.path().join(".ether/sandboxes/ether.json"))
        .expect("checkpoint");
    assert!(
        checkpoint_raw.contains("\"database\":{"),
        "{checkpoint_raw}"
    );
    let checkpoint = parse_json(&checkpoint_raw);
    assert_eq!(
        checkpoint["database"]["instance_identifier"],
        "ether-ether-postgres"
    );
    assert_eq!(checkpoint["database"]["port"], 15532);

    let (creates, post_bodies) = {
        let guard = state.lock().expect("state mutex");
        let creates = guard
            .rds_actions
            .iter()
            .filter(|action| action.as_str() == "CreateDBInstance")
            .count();
        (creates, guard.rds_post_bodies.clone())
    };
    assert_eq!(creates, 1);
    assert!(post_bodies.iter().any(|body| {
        body.contains("Action=CreateDBInstance")
            && body.contains("DBInstanceIdentifier=ether-ether-postgres")
            && body.contains("Engine=postgres")
            && body.contains("MasterUserPassword=ether-local")
    }));

    let second = stdout(ether_in_with_env(
        workspace.path(),
        &["up", "--json"],
        &env,
        &["DOCKER_HOST"],
    ));
    let second_value = parse_json(&second);
    assert_eq!(second_value["ok"], true);
    let creates_after = state
        .lock()
        .expect("state mutex")
        .rds_actions
        .iter()
        .filter(|action| action.as_str() == "CreateDBInstance")
        .count();
    assert_eq!(creates_after, 1, "second up must not create again");
}

#[cfg(unix)]
#[test]
fn up_json_uses_mysql_bindings_and_redacts_custom_password() {
    let workspace = TempWorkspace::new("ether-cli-up-mysql");
    let socket_path = workspace.path().join("runtime.sock");
    let (port, _state) = mock_support::spawn_mock_server(&socket_path);
    fs::write(
        workspace.path().join(".ether.toml"),
        format!(
            "[sandbox]\nname = \"ether\"\nstartup_timeout_ms = 5000\n\n[cloud.ministack]\nport = {port}\nrds_base_port = 15534\nservices = [\"s3\", \"dynamodb\"]\n\n[services.postgres]\nenabled = true\nengine = \"mysql\"\npassword = \"super-secret\"\n"
        ),
    )
    .expect("write manifest");
    let socket_string = socket_path.to_string_lossy().into_owned();
    let env = [("ETHER_CONTAINER_SOCKET", socket_string.as_str())];

    let raw = stdout(ether_in_with_env(
        workspace.path(),
        &["up", "--json"],
        &env,
        &["DOCKER_HOST"],
    ));
    assert!(!raw.contains("super-secret"), "{raw}");
    let value = parse_json(&raw);
    assert_eq!(value["ok"], true);
    let postgres = &value["data"]["services"]["postgres"];
    assert_eq!(postgres["engine"], "mysql");
    assert_eq!(postgres["password"], "<redacted>");
    assert_eq!(postgres["local_dummy_credentials"], false);
    assert_json_fields_in_order(
        &raw,
        "\"env\":{",
        &[
            "AWS_ENDPOINT_URL",
            "AWS_DEFAULT_REGION",
            "AWS_REGION",
            "AWS_ACCESS_KEY_ID",
            "AWS_SECRET_ACCESS_KEY",
            "ETHER_SANDBOX_ID",
            "DATABASE_URL",
            "MYSQL_HOST",
            "MYSQL_TCP_PORT",
            "MYSQL_USER",
            "MYSQL_PASSWORD",
            "MYSQL_DATABASE",
        ],
    );
    assert_eq!(value["data"]["env"]["MYSQL_HOST"], "127.0.0.1");
    assert_eq!(value["data"]["env"]["MYSQL_TCP_PORT"], "15534");
    assert_eq!(value["data"]["env"]["MYSQL_USER"], "ether");
    assert_eq!(value["data"]["env"]["MYSQL_PASSWORD"], "<redacted>");
    assert_eq!(value["data"]["env"]["MYSQL_DATABASE"], "ether");
    let database_url = value["data"]["env"]["DATABASE_URL"]
        .as_str()
        .expect("database url");
    assert!(database_url.contains("%3Credacted%3E"), "{database_url}");
    assert!(database_url.starts_with("mysql://"), "{database_url}");
    assert!(!database_url.contains("super-secret"), "{database_url}");

    let events = fs::read_to_string(workspace.path().join(".ether/sandboxes/ether.events.jsonl"))
        .expect("events");
    assert!(!events.contains("super-secret"), "{events}");
    let checkpoint = fs::read_to_string(workspace.path().join(".ether/sandboxes/ether.json"))
        .expect("checkpoint");
    assert!(!checkpoint.contains("super-secret"), "{checkpoint}");
}

#[cfg(unix)]
#[test]
fn status_down_prune_json_report_rds_cleanup_without_changing_no_database_shape() {
    let workspace = TempWorkspace::new("ether-cli-rds-lifecycle");
    let socket_path = workspace.path().join("runtime.sock");
    let (port, state) = mock_support::spawn_mock_server(&socket_path);
    fs::write(
        workspace.path().join(".ether.toml"),
        format!(
            "[sandbox]\nname = \"ether\"\nstartup_timeout_ms = 5000\n\n[cloud.ministack]\nport = {port}\nrds_base_port = 15535\nservices = [\"s3\", \"dynamodb\"]\n\n[services.postgres]\nenabled = true\n"
        ),
    )
    .expect("write manifest");
    let socket_string = socket_path.to_string_lossy().into_owned();
    let env = [("ETHER_CONTAINER_SOCKET", socket_string.as_str())];
    let remove = ["DOCKER_HOST"];

    let up_raw = stdout(ether_in_with_env(
        workspace.path(),
        &["up", "--json"],
        &env,
        &remove,
    ));
    assert_eq!(parse_json(&up_raw)["ok"], true);

    let status_raw = stdout(ether_in_with_env(
        workspace.path(),
        &["status", "--json"],
        &env,
        &remove,
    ));
    assert_envelope_key_order(&status_raw);
    let status = parse_json(&status_raw);
    assert_eq!(status["ok"], true);
    let database = &status["data"]["database"];
    assert_eq!(database["engine"], "postgres");
    assert_eq!(database["instance_identifier"], "ether-ether-postgres");
    assert_eq!(database["host"], "127.0.0.1");
    assert_eq!(database["port"], 15535);
    assert_eq!(database["database"], "ether");
    assert_eq!(database["user"], "ether");
    assert_eq!(database["status"], "available");
    assert_eq!(database["available"], true);

    let down_raw = stdout(ether_in_with_env(
        workspace.path(),
        &["down", "--json"],
        &env,
        &remove,
    ));
    assert_envelope_key_order(&down_raw);
    let down = parse_json(&down_raw);
    assert_eq!(down["ok"], true);
    assert_eq!(down["data"]["status"], "STOPPED");
    assert_eq!(down["data"]["rds_instance"], "ether-ether-postgres");

    let prune_raw = stdout(ether_in_with_env(
        workspace.path(),
        &["prune", "--all", "--json"],
        &env,
        &remove,
    ));
    assert_envelope_key_order(&prune_raw);
    let prune = parse_json(&prune_raw);
    assert_eq!(prune["ok"], true);
    assert_eq!(
        prune["data"]["removed_rds_instances"],
        serde_json::json!(["ether-ether-postgres"])
    );
    assert_eq!(
        prune["data"]["removed_sandboxes"],
        serde_json::json!(["ether"])
    );
    assert!(!state.lock().expect("state mutex").rds_created);

    let plain = TempWorkspace::new("ether-cli-no-database-shape");
    let missing = plain.path().join("missing.sock");
    let missing_string = missing.to_string_lossy().into_owned();
    let plain_env = [("ETHER_CONTAINER_SOCKET", missing_string.as_str())];
    let status_raw = stdout(ether_in_with_env(
        plain.path(),
        &["status", "--json"],
        &plain_env,
        &remove,
    ));
    let down_raw = stdout(ether_in_with_env(
        plain.path(),
        &["down", "--json"],
        &plain_env,
        &remove,
    ));
    let prune_raw = stdout(ether_in_with_env(
        plain.path(),
        &["prune", "--all", "--json"],
        &plain_env,
        &remove,
    ));
    for raw in [&status_raw, &down_raw, &prune_raw] {
        for forbidden in [
            "\"database\"",
            "\"rds_instance\"",
            "\"removed_rds_instances\"",
            "\"services\"",
        ] {
            assert!(!raw.contains(forbidden), "unexpected {forbidden} in {raw}");
        }
    }
    assert_json_fields_in_order(
        &status_raw,
        "\"data\":{",
        &[
            "status",
            "worktree",
            "edition",
            "sandbox_id",
            "container_id",
            "container_name",
            "container_running",
            "container_state",
            "health",
            "uptime_seconds",
            "ports",
            "endpoint_url",
        ],
    );
    assert_json_fields_in_order(
        &down_raw,
        "\"data\":{",
        &[
            "status",
            "worktree",
            "edition",
            "sandbox_id",
            "container_name",
            "network_name",
        ],
    );
    assert_json_fields_in_order(
        &prune_raw,
        "\"data\":{",
        &[
            "worktree",
            "edition",
            "removed_sandboxes",
            "removed_networks",
        ],
    );
}

#[cfg(unix)]
#[test]
fn up_json_reports_redis_memcached_metadata_env_order_and_bindings() {
    let workspace = TempWorkspace::new("ether-cli-up-cache");
    let socket_path = workspace.path().join("runtime.sock");
    let (port, state) = mock_support::spawn_mock_server(&socket_path);
    fs::write(
        workspace.path().join(".ether.toml"),
        format!(
            "[sandbox]\nname = \"ether\"\nstartup_timeout_ms = 5000\n\n[cloud.ministack]\nport = {port}\nelasticache_base_port = 16500\nservices = [\"s3\", \"dynamodb\"]\n\n[services.redis]\nenabled = true\n\n[services.memcached]\nenabled = true\n"
        ),
    )
    .expect("write manifest");
    let socket_string = socket_path.to_string_lossy().into_owned();
    let env = [("ETHER_CONTAINER_SOCKET", socket_string.as_str())];

    let raw = stdout(ether_in_with_env(
        workspace.path(),
        &["up", "--json"],
        &env,
        &["DOCKER_HOST"],
    ));
    assert_envelope_key_order(&raw);
    assert!(raw.contains("\"services\":{\"redis\":{"), "{raw}");
    assert!(
        raw.find("\"redis\":{").expect("redis") < raw.find("\"memcached\":{").expect("memcached"),
        "{raw}"
    );
    let value = parse_json(&raw);
    assert_eq!(value["ok"], true);
    let data = &value["data"];
    let redis = &data["services"]["redis"];
    assert_json_fields_in_order(
        &raw,
        "\"services\":{\"redis\":{",
        &[
            "engine",
            "engine_version",
            "node_type",
            "instance_identifier",
            "host",
            "port",
            "cluster_mode",
            "cluster_endpoints",
            "num_node_groups",
            "replicas_per_node_group",
            "auth_token_enabled",
            "local_dummy_credentials",
            "transit_encryption_enabled",
            "status",
            "available",
        ],
    );
    assert_eq!(redis["engine"], "redis");
    assert_eq!(redis["engine_version"], "7.0.12");
    assert_eq!(redis["node_type"], "cache.t3.micro");
    assert_eq!(redis["instance_identifier"], "ether-ether-redis");
    assert_eq!(redis["host"], "127.0.0.1");
    assert_eq!(redis["port"], 16500);
    assert_eq!(redis["cluster_mode"], false);
    assert_eq!(redis["cluster_endpoints"], serde_json::json!([]));
    assert_eq!(redis["num_node_groups"], 1);
    assert_eq!(redis["replicas_per_node_group"], 0);
    assert_eq!(redis["auth_token_enabled"], false);
    assert_eq!(redis["transit_encryption_enabled"], false);
    assert_eq!(redis["status"], "available");
    assert_eq!(redis["available"], true);
    assert!(redis.get("auth_token").is_none(), "{redis}");

    let memcached = &data["services"]["memcached"];
    assert_json_fields_in_order(
        &raw,
        "\"memcached\":{",
        &[
            "engine",
            "engine_version",
            "node_type",
            "instance_identifier",
            "host",
            "port",
            "num_cache_nodes",
            "endpoints",
            "status",
            "available",
        ],
    );
    assert_eq!(memcached["engine"], "memcached");
    assert_eq!(memcached["engine_version"], "1.6.17");
    assert_eq!(memcached["node_type"], "cache.t3.micro");
    assert_eq!(memcached["instance_identifier"], "ether-ether-memcached");
    assert_eq!(memcached["host"], "127.0.0.1");
    assert_eq!(memcached["port"], 16501);
    assert_eq!(memcached["num_cache_nodes"], 1);
    assert_eq!(
        memcached["endpoints"],
        serde_json::json!(["127.0.0.1:16501"])
    );
    assert_eq!(memcached["status"], "available");
    assert_eq!(memcached["available"], true);

    assert_json_fields_in_order(
        &raw,
        "\"env\":{",
        &[
            "AWS_ENDPOINT_URL",
            "AWS_DEFAULT_REGION",
            "AWS_REGION",
            "AWS_ACCESS_KEY_ID",
            "AWS_SECRET_ACCESS_KEY",
            "ETHER_SANDBOX_ID",
            "REDIS_URL",
            "REDIS_HOST",
            "REDIS_PORT",
            "MEMCACHED_SERVERS",
            "MEMCACHED_HOST",
            "MEMCACHED_PORT",
        ],
    );
    assert_eq!(data["env"]["REDIS_URL"], "redis://127.0.0.1:16500/0");
    assert_eq!(data["env"]["REDIS_HOST"], "127.0.0.1");
    assert_eq!(data["env"]["REDIS_PORT"], "16500");
    assert_eq!(data["env"]["MEMCACHED_SERVERS"], "127.0.0.1:16501");
    assert_eq!(data["env"]["MEMCACHED_HOST"], "127.0.0.1");
    assert_eq!(data["env"]["MEMCACHED_PORT"], "16501");

    let checkpoint_raw = fs::read_to_string(workspace.path().join(".ether/sandboxes/ether.json"))
        .expect("checkpoint");
    assert!(checkpoint_raw.contains("\"redis\":{"), "{checkpoint_raw}");
    assert!(
        checkpoint_raw.contains("\"memcached\":{"),
        "{checkpoint_raw}"
    );
    let checkpoint = parse_json(&checkpoint_raw);
    assert_eq!(
        checkpoint["redis"]["instance_identifier"],
        "ether-ether-redis"
    );
    assert_eq!(
        checkpoint["memcached"]["instance_identifier"],
        "ether-ether-memcached"
    );

    let creates = state
        .lock()
        .expect("state mutex")
        .rds_actions
        .iter()
        .filter(|action| action.as_str() == "CreateCacheCluster")
        .count();
    assert_eq!(creates, 2, "one cluster per cache service");
    let bodies = state.lock().expect("state mutex").rds_post_bodies.clone();
    assert!(bodies.iter().any(|body| {
        body.contains("Action=CreateCacheCluster")
            && body.contains("CacheClusterId=ether-ether-redis")
            && body.contains("Engine=redis")
    }));
    assert!(bodies.iter().any(|body| {
        body.contains("Action=CreateCacheCluster")
            && body.contains("CacheClusterId=ether-ether-memcached")
            && body.contains("Engine=memcached")
    }));

    let second = stdout(ether_in_with_env(
        workspace.path(),
        &["up", "--json"],
        &env,
        &["DOCKER_HOST"],
    ));
    assert_eq!(parse_json(&second)["ok"], true);
    let creates_after = state
        .lock()
        .expect("state mutex")
        .rds_actions
        .iter()
        .filter(|action| action.as_str() == "CreateCacheCluster")
        .count();
    assert_eq!(creates_after, 2, "second up must not create again");
}

#[cfg(unix)]
#[test]
fn up_json_uses_valkey_tls_redacts_custom_auth_token_and_cluster_metadata() {
    let workspace = TempWorkspace::new("ether-cli-up-valkey");
    let socket_path = workspace.path().join("runtime.sock");
    let (port, state) = mock_support::spawn_mock_server(&socket_path);
    fs::write(
        workspace.path().join(".ether.toml"),
        format!(
            "[sandbox]\nname = \"ether\"\nstartup_timeout_ms = 5000\n\n[cloud.ministack]\nport = {port}\nelasticache_base_port = 16500\nservices = [\"s3\", \"dynamodb\"]\n\n[services.redis]\nenabled = true\nengine = \"valkey\"\ntransit_encryption_enabled = true\nauth_token = \"super-secret-token\"\ncluster_mode = true\nnum_node_groups = 3\nreplicas_per_node_group = 1\n"
        ),
    )
    .expect("write manifest");
    let socket_string = socket_path.to_string_lossy().into_owned();
    let env = [("ETHER_CONTAINER_SOCKET", socket_string.as_str())];

    let raw = stdout(ether_in_with_env(
        workspace.path(),
        &["up", "--json"],
        &env,
        &["DOCKER_HOST"],
    ));
    assert_envelope_key_order(&raw);
    assert!(!raw.contains("super-secret-token"), "{raw}");
    let value = parse_json(&raw);
    assert_eq!(value["ok"], true);
    let redis = &value["data"]["services"]["redis"];
    assert_eq!(redis["engine"], "valkey");
    assert_eq!(redis["cluster_mode"], true);
    assert_eq!(
        redis["cluster_endpoints"].as_array().expect("array").len(),
        3
    );
    assert_eq!(redis["auth_token"], "<redacted>");
    assert_eq!(redis["local_dummy_credentials"], false);
    assert_eq!(redis["transit_encryption_enabled"], true);
    assert_eq!(redis["auth_token_enabled"], true);
    assert_eq!(redis["num_node_groups"], 3);
    assert_eq!(redis["replicas_per_node_group"], 1);
    assert_eq!(redis["status"], "available");
    assert_eq!(redis["available"], true);
    let env_data = &value["data"]["env"];
    let redis_url = env_data["REDIS_URL"].as_str().expect("redis url");
    assert!(redis_url.starts_with("rediss://"), "{redis_url}");
    assert!(redis_url.contains("%3Credacted%3E"), "{redis_url}");
    assert!(!redis_url.contains("super-secret-token"), "{redis_url}");
    assert_eq!(env_data["REDIS_PASSWORD"], "<redacted>");
    assert_eq!(env_data["REDIS_TLS"], "true");

    let events = fs::read_to_string(workspace.path().join(".ether/sandboxes/ether.events.jsonl"))
        .expect("events");
    assert!(!events.contains("super-secret-token"), "{events}");
    let checkpoint = fs::read_to_string(workspace.path().join(".ether/sandboxes/ether.json"))
        .expect("checkpoint");
    assert!(!checkpoint.contains("super-secret-token"), "{checkpoint}");
    let bodies = state.lock().expect("state mutex").rds_post_bodies.clone();
    assert!(bodies.iter().any(|body| {
        body.contains("Action=CreateReplicationGroup")
            && body.contains("NumNodeGroups=3")
            && body.contains("ReplicasPerNodeGroup=1")
            && body.contains("AuthToken=super-secret-token")
    }));

    let tls_workspace = TempWorkspace::new("ether-cli-up-tls-dummy");
    let tls_socket = tls_workspace.path().join("runtime.sock");
    let (tls_port, _tls_state) = mock_support::spawn_mock_server(&tls_socket);
    fs::write(
        tls_workspace.path().join(".ether.toml"),
        format!(
            "[sandbox]\nname = \"ether\"\nstartup_timeout_ms = 5000\n\n[cloud.ministack]\nport = {tls_port}\nelasticache_base_port = 16500\nservices = [\"s3\", \"dynamodb\"]\n\n[services.redis]\nenabled = true\ntransit_encryption_enabled = true\n"
        ),
    )
    .expect("write tls manifest");
    let tls_socket_string = tls_socket.to_string_lossy().into_owned();
    let tls_env = [("ETHER_CONTAINER_SOCKET", tls_socket_string.as_str())];
    let tls_raw = stdout(ether_in_with_env(
        tls_workspace.path(),
        &["up", "--json"],
        &tls_env,
        &["DOCKER_HOST"],
    ));
    let tls_value = parse_json(&tls_raw);
    assert_eq!(tls_value["ok"], true);
    assert_eq!(tls_value["data"]["env"]["REDIS_PASSWORD"], "ether-local");
    assert_eq!(
        tls_value["data"]["services"]["redis"]["local_dummy_credentials"],
        true
    );
    assert_eq!(
        tls_value["data"]["services"]["redis"]["auth_token"],
        "ether-local"
    );
}

#[cfg(unix)]
#[test]
fn status_down_prune_json_report_cache_cleanup_without_changing_no_cache_shape() {
    let workspace = TempWorkspace::new("ether-cli-cache-lifecycle");
    let socket_path = workspace.path().join("runtime.sock");
    let (port, state) = mock_support::spawn_mock_server(&socket_path);
    fs::write(
        workspace.path().join(".ether.toml"),
        format!(
            "[sandbox]\nname = \"ether\"\nstartup_timeout_ms = 5000\n\n[cloud.ministack]\nport = {port}\nelasticache_base_port = 16500\nservices = [\"s3\", \"dynamodb\"]\n\n[services.redis]\nenabled = true\n\n[services.memcached]\nenabled = true\n"
        ),
    )
    .expect("write manifest");
    let socket_string = socket_path.to_string_lossy().into_owned();
    let env = [("ETHER_CONTAINER_SOCKET", socket_string.as_str())];
    let remove = ["DOCKER_HOST"];

    let up_raw = stdout(ether_in_with_env(
        workspace.path(),
        &["up", "--json"],
        &env,
        &remove,
    ));
    assert_eq!(parse_json(&up_raw)["ok"], true);

    let status_raw = stdout(ether_in_with_env(
        workspace.path(),
        &["status", "--json"],
        &env,
        &remove,
    ));
    assert_envelope_key_order(&status_raw);
    let status = parse_json(&status_raw);
    assert_eq!(status["ok"], true);
    assert_eq!(status["data"]["redis"]["engine"], "redis");
    assert_eq!(
        status["data"]["redis"]["instance_identifier"],
        "ether-ether-redis"
    );
    assert_eq!(status["data"]["redis"]["host"], "127.0.0.1");
    assert_eq!(status["data"]["redis"]["port"], 16500);
    assert_eq!(status["data"]["redis"]["cluster_mode"], false);
    assert_eq!(
        status["data"]["redis"]["cluster_endpoints"],
        serde_json::json!([])
    );
    assert_eq!(status["data"]["redis"]["status"], "available");
    assert_eq!(status["data"]["redis"]["available"], true);
    assert_eq!(status["data"]["memcached"]["engine"], "memcached");
    assert_eq!(
        status["data"]["memcached"]["instance_identifier"],
        "ether-ether-memcached"
    );
    assert_eq!(status["data"]["memcached"]["port"], 16501);
    assert_eq!(
        status["data"]["memcached"]["endpoints"],
        serde_json::json!(["127.0.0.1:16501"])
    );
    assert_eq!(status["data"]["memcached"]["status"], "available");
    assert_eq!(status["data"]["memcached"]["available"], true);

    let down_raw = stdout(ether_in_with_env(
        workspace.path(),
        &["down", "--json"],
        &env,
        &remove,
    ));
    assert_envelope_key_order(&down_raw);
    let down = parse_json(&down_raw);
    assert_eq!(down["ok"], true);
    assert_eq!(down["data"]["status"], "STOPPED");
    assert_eq!(down["data"]["redis_instance"], "ether-ether-redis");
    assert_eq!(down["data"]["memcached_instance"], "ether-ether-memcached");

    let prune_raw = stdout(ether_in_with_env(
        workspace.path(),
        &["prune", "--all", "--json"],
        &env,
        &remove,
    ));
    assert_envelope_key_order(&prune_raw);
    let prune = parse_json(&prune_raw);
    assert_eq!(prune["ok"], true);
    assert_eq!(
        prune["data"]["removed_cache_instances"],
        serde_json::json!(["ether-ether-memcached", "ether-ether-redis"])
    );
    assert_eq!(
        prune["data"]["removed_sandboxes"],
        serde_json::json!(["ether"])
    );
    let guard = state.lock().expect("state mutex");
    assert!(guard.cache_clusters.is_empty());
    drop(guard);

    let plain = TempWorkspace::new("ether-cli-no-cache-shape");
    let missing = plain.path().join("missing.sock");
    let missing_string = missing.to_string_lossy().into_owned();
    let plain_env = [("ETHER_CONTAINER_SOCKET", missing_string.as_str())];
    let plain_status = stdout(ether_in_with_env(
        plain.path(),
        &["status", "--json"],
        &plain_env,
        &remove,
    ));
    let plain_down = stdout(ether_in_with_env(
        plain.path(),
        &["down", "--json"],
        &plain_env,
        &remove,
    ));
    let plain_prune = stdout(ether_in_with_env(
        plain.path(),
        &["prune", "--all", "--json"],
        &plain_env,
        &remove,
    ));
    for raw in [&plain_status, &plain_down, &plain_prune] {
        for forbidden in [
            "\"redis\"",
            "\"memcached\"",
            "\"redis_instance\"",
            "\"memcached_instance\"",
            "\"removed_cache_instances\"",
            "\"services\"",
        ] {
            assert!(!raw.contains(forbidden), "unexpected {forbidden} in {raw}");
        }
    }
    assert_json_fields_in_order(
        &plain_status,
        "\"data\":{",
        &[
            "status",
            "worktree",
            "edition",
            "sandbox_id",
            "container_id",
            "container_name",
            "container_running",
            "container_state",
            "health",
            "uptime_seconds",
            "ports",
            "endpoint_url",
        ],
    );
    assert_json_fields_in_order(
        &plain_down,
        "\"data\":{",
        &[
            "status",
            "worktree",
            "edition",
            "sandbox_id",
            "container_name",
            "network_name",
        ],
    );
    assert_json_fields_in_order(
        &plain_prune,
        "\"data\":{",
        &[
            "worktree",
            "edition",
            "removed_sandboxes",
            "removed_networks",
        ],
    );
}

#[cfg(unix)]
fn messaging_manifest(port: u16) -> String {
    format!(
        r#"[sandbox]
name = "ether"
startup_timeout_ms = 5000

[cloud.ministack]
port = {port}
services = ["s3", "dynamodb"]

[[secrets]]
name = "ether/smoke/dummy"
description = "local dummy secret"
value = "ether-local"

[[secrets]]
name = "ether/smoke/custom"
description = "custom redacted secret"
value = "super-secret-custom"

[[secrets]]
name = "ether/smoke/from-env"
value_env = "ETHER_SMOKE_CLI_SECRET"

[[queues]]
name = "ether-smoke-dlq"

[[queues]]
name = "ether-smoke-queue"
visibility_timeout_seconds = 45
dead_letter_queue = "ether-smoke-dlq"
max_receive_count = 3

[[queues]]
name = "ether-smoke-fifo.fifo"
fifo = true
content_based_deduplication = true

[[queues]]
name = "ether-smoke-fanout"

[[queues]]
name = "ether-smoke-events"

[[topics]]
name = "ether-smoke-topic"

[[subscriptions]]
topic = "ether-smoke-topic"
queue = "ether-smoke-queue"
raw_message_delivery = true

[[subscriptions]]
topic = "ether-smoke-topic"
queue = "ether-smoke-fanout"
raw_message_delivery = true

[[event_buses]]
name = "ether-smoke-bus"

[[event_rules]]
bus = "ether-smoke-bus"
name = "ether-smoke-rule"
event_pattern = '{{"source":["ether.smoke"]}}'

[[event_targets]]
bus = "ether-smoke-bus"
rule = "ether-smoke-rule"
id = "ether-smoke-target"
queue = "ether-smoke-events"
"#
    )
}

#[cfg(unix)]
const MESSAGING_ENV_KEYS: &[&str] = &[
    "AWS_ENDPOINT_URL",
    "AWS_DEFAULT_REGION",
    "AWS_REGION",
    "AWS_ACCESS_KEY_ID",
    "AWS_SECRET_ACCESS_KEY",
    "ETHER_SANDBOX_ID",
    "ETHER_SECRET_ETHER_SMOKE_CUSTOM_ARN",
    "ETHER_SECRET_ETHER_SMOKE_CUSTOM",
    "ETHER_SECRET_ETHER_SMOKE_DUMMY_ARN",
    "ETHER_SECRET_ETHER_SMOKE_DUMMY",
    "ETHER_SECRET_ETHER_SMOKE_FROM_ENV_ARN",
    "ETHER_SECRET_ETHER_SMOKE_FROM_ENV",
    "ETHER_QUEUE_ETHER_SMOKE_DLQ_URL",
    "ETHER_QUEUE_ETHER_SMOKE_DLQ_ARN",
    "ETHER_QUEUE_ETHER_SMOKE_EVENTS_URL",
    "ETHER_QUEUE_ETHER_SMOKE_EVENTS_ARN",
    "ETHER_QUEUE_ETHER_SMOKE_FANOUT_URL",
    "ETHER_QUEUE_ETHER_SMOKE_FANOUT_ARN",
    "ETHER_QUEUE_ETHER_SMOKE_FIFO_FIFO_URL",
    "ETHER_QUEUE_ETHER_SMOKE_FIFO_FIFO_ARN",
    "ETHER_QUEUE_ETHER_SMOKE_QUEUE_URL",
    "ETHER_QUEUE_ETHER_SMOKE_QUEUE_ARN",
    "ETHER_TOPIC_ETHER_SMOKE_TOPIC_ARN",
    "ETHER_EVENT_BUS_ETHER_SMOKE_BUS",
];

#[cfg(unix)]
#[test]
fn up_json_provisions_messaging_resources_with_mock_server_and_redacts_values() {
    let workspace = TempWorkspace::new("ether-cli-up-messaging");
    let socket_path = workspace.path().join("runtime.sock");
    let (port, state) = mock_support::spawn_mock_server(&socket_path);
    state.lock().expect("state").secrets.insert(
        "ether/smoke/custom".to_string(),
        mock_support::MockSecret {
            value: "previous-secret".to_string(),
            description: Some("custom redacted secret".to_string()),
        },
    );
    fs::write(
        workspace.path().join(".ether.toml"),
        messaging_manifest(port),
    )
    .expect("write manifest");
    let socket_string = socket_path.to_string_lossy().into_owned();
    let env = [
        ("ETHER_CONTAINER_SOCKET", socket_string.as_str()),
        ("ETHER_SMOKE_CLI_SECRET", "env-secret-value"),
    ];

    let raw = stdout(ether_in_with_env(
        workspace.path(),
        &["up", "--json"],
        &env,
        &["DOCKER_HOST"],
    ));
    assert!(!raw.contains("super-secret-custom"), "{raw}");
    assert!(!raw.contains("env-secret-value"), "{raw}");
    assert!(raw.contains("ether-local"), "{raw}");
    let value = parse_json(&raw);
    assert_eq!(value["ok"], true);
    assert_eq!(value["command"], "up");
    let data = &value["data"];
    assert_json_fields_in_order(&raw, "\"data\":{", &["status", "env", "resources"]);
    assert_json_fields_in_order(
        &raw,
        "\"resources\":{",
        &[
            "secrets",
            "queues",
            "topics",
            "subscriptions",
            "event_buses",
            "event_rules",
            "event_targets",
        ],
    );
    assert_eq!(
        data["resources"]["secrets"]
            .as_array()
            .expect("secrets")
            .iter()
            .map(|entry| entry["name"].as_str().expect("name"))
            .collect::<Vec<_>>(),
        vec![
            "ether/smoke/custom",
            "ether/smoke/dummy",
            "ether/smoke/from-env"
        ]
    );
    assert_eq!(data["resources"]["queues"][0]["name"], "ether-smoke-dlq");
    assert_json_fields_in_order(
        &raw,
        "\"secrets\":[{",
        &[
            "name",
            "arn",
            "description",
            "local_dummy_credentials",
            "status",
        ],
    );
    assert_json_fields_in_order(
        &raw,
        "\"queues\":[{",
        &["name", "queue_url", "queue_arn", "fifo", "status"],
    );
    for key in [
        "secrets",
        "queues",
        "topics",
        "subscriptions",
        "event_buses",
        "event_rules",
        "event_targets",
    ] {
        assert!(data["resources"][key]
            .as_array()
            .expect("resource array")
            .iter()
            .all(|entry| entry["status"] == "available"));
    }
    assert_json_fields_in_order(&raw, "\"env\":{", MESSAGING_ENV_KEYS);
    let env_value = &data["env"];
    assert_eq!(env_value["ETHER_SECRET_ETHER_SMOKE_DUMMY"], "ether-local");
    assert_eq!(env_value["ETHER_SECRET_ETHER_SMOKE_CUSTOM"], "<redacted>");
    assert_eq!(env_value["ETHER_SECRET_ETHER_SMOKE_FROM_ENV"], "<redacted>");
    assert_eq!(
        env_value["ETHER_EVENT_BUS_ETHER_SMOKE_BUS"],
        "ether-smoke-bus"
    );

    let checkpoint_raw = fs::read_to_string(workspace.path().join(".ether/sandboxes/ether.json"))
        .expect("checkpoint");
    assert!(
        !checkpoint_raw.contains("super-secret-custom"),
        "{checkpoint_raw}"
    );
    assert!(
        !checkpoint_raw.contains("env-secret-value"),
        "{checkpoint_raw}"
    );
    assert!(
        checkpoint_raw.contains("\"resources\":{"),
        "{checkpoint_raw}"
    );
    let events_raw =
        fs::read_to_string(workspace.path().join(".ether/sandboxes/ether.events.jsonl"))
            .expect("events");
    assert!(!events_raw.contains("super-secret-custom"), "{events_raw}");
    assert!(!events_raw.contains("env-secret-value"), "{events_raw}");
    let events: Vec<serde_json::Value> = events_raw
        .lines()
        .map(|line| serde_json::from_str(line).expect("event json"))
        .collect();
    let kinds: Vec<&str> = events
        .iter()
        .map(|event| event["kind"].as_str().expect("kind"))
        .collect();
    assert_eq!(
        kinds,
        vec![
            "SANDBOX_INITIALIZED",
            "IMAGE_VERIFIED",
            "CONTAINER_STARTED",
            "HEALTHCHECK_PASSED",
            "RESOURCES_PROVISIONED",
            "SEED_COMPLETED",
        ]
    );

    let calls = state.lock().expect("state").api_calls.clone();
    for token in [
        "secretsmanager.DescribeSecret",
        "secretsmanager.CreateSecret",
        "secretsmanager.PutSecretValue",
        "Action=CreateQueue",
        "Action=GetQueueAttributes",
        "Action=CreateTopic",
        "Action=Subscribe",
        "target=AWSEvents.CreateEventBus",
        "target=AWSEvents.PutRule",
        "target=AWSEvents.PutTargets",
    ] {
        assert!(
            calls.iter().any(|call| call.contains(token)),
            "missing {token}: {calls:?}"
        );
    }
    assert!(calls
        .iter()
        .any(|call| call.contains("secretsmanager.CreateSecret")
            && call.contains("ether/smoke/dummy")));
    assert!(calls
        .iter()
        .any(|call| call.contains("secretsmanager.PutSecretValue")
            && call.contains("ether/smoke/custom")));
    assert!(calls
        .iter()
        .any(|call| call.contains("Action=CreateQueue") && call.contains("ether-smoke-queue")));
    assert!(calls
        .iter()
        .any(|call| call.contains("Action=CreateTopic") && call.contains("ether-smoke-topic")));
    assert!(calls
        .iter()
        .any(|call| call.contains("AWSEvents.PutRule") && call.contains("ether-smoke-rule")));
    assert!(calls
        .iter()
        .any(|call| call.contains("AWSEvents.PutTargets") && call.contains("ether-smoke-target")));
}

#[cfg(unix)]
#[test]
fn up_json_messaging_resources_are_idempotent_and_respect_no_resource_shape() {
    let workspace = TempWorkspace::new("ether-cli-up-messaging-idem");
    let socket_path = workspace.path().join("runtime.sock");
    let (port, state) = mock_support::spawn_mock_server(&socket_path);
    fs::write(
        workspace.path().join(".ether.toml"),
        messaging_manifest(port),
    )
    .expect("write manifest");
    let socket_string = socket_path.to_string_lossy().into_owned();
    let env = [
        ("ETHER_CONTAINER_SOCKET", socket_string.as_str()),
        ("ETHER_SMOKE_CLI_SECRET", "env-secret-value"),
    ];
    let first_raw = stdout(ether_in_with_env(
        workspace.path(),
        &["up", "--json"],
        &env,
        &["DOCKER_HOST"],
    ));
    let second_raw = stdout(ether_in_with_env(
        workspace.path(),
        &["up", "--json"],
        &env,
        &["DOCKER_HOST"],
    ));
    assert!(!first_raw.contains("super-secret-custom"));
    assert!(!second_raw.contains("super-secret-custom"));
    assert!(!second_raw.contains("env-secret-value"));
    let first = parse_json(&first_raw);
    let second = parse_json(&second_raw);
    assert_eq!(first["ok"], true);
    assert_eq!(second["ok"], true);
    assert_eq!(first["data"]["resources"], second["data"]["resources"]);
    assert_eq!(first["data"]["env"], second["data"]["env"]);
    assert_eq!(
        second["data"]["env"]["ETHER_SECRET_ETHER_SMOKE_CUSTOM"],
        "<redacted>"
    );
    let calls = state.lock().expect("state").api_calls.clone();
    assert_eq!(
        calls
            .iter()
            .filter(|call| call.contains("secretsmanager.CreateSecret"))
            .count(),
        3,
        "{calls:?}"
    );
    assert_eq!(
        calls
            .iter()
            .filter(|call| call.contains("Action=CreateQueue"))
            .count(),
        5,
        "{calls:?}"
    );
    assert_eq!(
        calls
            .iter()
            .filter(|call| call.contains("Action=Subscribe"))
            .count(),
        2,
        "{calls:?}"
    );
    assert!(
        calls
            .iter()
            .filter(|call| call.contains("AWSEvents.CreateEventBus"))
            .count()
            >= 2,
        "{calls:?}"
    );
    assert!(
        calls
            .iter()
            .filter(|call| call.contains("AWSEvents.PutRule"))
            .count()
            >= 2
    );
    assert!(
        calls
            .iter()
            .filter(|call| call.contains("AWSEvents.PutTargets"))
            .count()
            >= 2
    );

    let plain_workspace = TempWorkspace::new("ether-cli-up-messaging-plain");
    let plain_socket = plain_workspace.path().join("runtime.sock");
    let (plain_port, _plain_state) = mock_support::spawn_mock_server(&plain_socket);
    fs::write(
        plain_workspace.path().join(".ether.toml"),
        format!(
            "[sandbox]\nname = \"ether\"\n\n[cloud.ministack]\nport = {plain_port}\nservices = [\"s3\", \"dynamodb\"]\n"
        ),
    )
    .expect("write plain manifest");
    let plain_socket_string = plain_socket.to_string_lossy().into_owned();
    let plain_env = [("ETHER_CONTAINER_SOCKET", plain_socket_string.as_str())];
    let plain_up = stdout(ether_in_with_env(
        plain_workspace.path(),
        &["up", "--json"],
        &plain_env,
        &["DOCKER_HOST"],
    ));
    assert!(!plain_up.contains("\"resources\""), "{plain_up}");
    assert_json_fields_in_order(
        &plain_up,
        "\"data\":{",
        &["status", "env", "image", "nested", "warnings"],
    );
    let plain_status = stdout(ether_in_with_env(
        plain_workspace.path(),
        &["status", "--json"],
        &plain_env,
        &["DOCKER_HOST"],
    ));
    assert!(!plain_status.contains("\"resources\""), "{plain_status}");
    let plain_down = stdout(ether_in_with_env(
        plain_workspace.path(),
        &["down", "--json"],
        &plain_env,
        &["DOCKER_HOST"],
    ));
    assert!(!plain_down.contains("\"resources\""), "{plain_down}");
    let plain_prune = stdout(ether_in_with_env(
        plain_workspace.path(),
        &["prune", "--all", "--json"],
        &plain_env,
        &["DOCKER_HOST"],
    ));
    assert!(!plain_prune.contains("removed_secrets"), "{plain_prune}");
    let plain_events = fs::read_to_string(
        plain_workspace
            .path()
            .join(".ether/sandboxes/ether.events.jsonl"),
    )
    .expect("plain events");
    let plain_kinds: Vec<String> = plain_events
        .lines()
        .map(|line| {
            serde_json::from_str::<serde_json::Value>(line).expect("event")["kind"]
                .as_str()
                .expect("kind")
                .to_string()
        })
        .collect();
    assert_eq!(plain_kinds.len(), 7, "{plain_kinds:?}");
    assert_eq!(
        plain_kinds,
        vec![
            "SANDBOX_INITIALIZED",
            "IMAGE_VERIFIED",
            "CONTAINER_STARTED",
            "HEALTHCHECK_PASSED",
            "SEED_COMPLETED",
            "SANDBOX_STOPPED",
            "SANDBOX_PRUNED",
        ]
    );
}

#[cfg(unix)]
#[test]
fn status_down_prune_json_report_messaging_resources_and_cleanup() {
    let workspace = TempWorkspace::new("ether-cli-messaging-lifecycle");
    let socket_path = workspace.path().join("runtime.sock");
    let (port, state) = mock_support::spawn_mock_server(&socket_path);
    fs::write(
        workspace.path().join(".ether.toml"),
        messaging_manifest(port),
    )
    .expect("write manifest");
    let socket_string = socket_path.to_string_lossy().into_owned();
    let env = [
        ("ETHER_CONTAINER_SOCKET", socket_string.as_str()),
        ("ETHER_SMOKE_CLI_SECRET", "env-secret-value"),
    ];
    let remove = ["DOCKER_HOST"];
    let up_raw = stdout(ether_in_with_env(
        workspace.path(),
        &["up", "--json"],
        &env,
        &remove,
    ));
    assert_eq!(parse_json(&up_raw)["ok"], true);

    let status_raw = stdout(ether_in_with_env(
        workspace.path(),
        &["status", "--json"],
        &env,
        &remove,
    ));
    assert!(!status_raw.contains("super-secret-custom"), "{status_raw}");
    assert!(!status_raw.contains("env-secret-value"), "{status_raw}");
    let status = parse_json(&status_raw);
    assert_eq!(status["ok"], true);
    assert_eq!(
        status["data"]["resources"]["secrets"]
            .as_array()
            .expect("secrets")
            .len(),
        3
    );
    assert_json_fields_in_order(
        &status_raw,
        "\"resources\":{",
        &[
            "secrets",
            "queues",
            "topics",
            "subscriptions",
            "event_buses",
            "event_rules",
            "event_targets",
        ],
    );

    let down_raw = stdout(ether_in_with_env(
        workspace.path(),
        &["down", "--json"],
        &env,
        &remove,
    ));
    assert!(!down_raw.contains("super-secret-custom"), "{down_raw}");
    assert!(!down_raw.contains("env-secret-value"), "{down_raw}");
    let down = parse_json(&down_raw);
    assert_eq!(down["ok"], true);
    assert_eq!(down["data"]["status"], "STOPPED");
    let down_resources = &down["data"]["resources"];
    for key in [
        "secrets",
        "queues",
        "topics",
        "subscriptions",
        "event_buses",
        "event_rules",
        "event_targets",
    ] {
        assert!(down_resources[key]
            .as_array()
            .expect("resource array")
            .iter()
            .all(|entry| entry["status"] == "deleted"));
    }
    let events_raw =
        fs::read_to_string(workspace.path().join(".ether/sandboxes/ether.events.jsonl"))
            .expect("events");
    assert!(!events_raw.contains("super-secret-custom"));
    assert!(!events_raw.contains("env-secret-value"));
    let kinds: Vec<String> = events_raw
        .lines()
        .map(|line| {
            serde_json::from_str::<serde_json::Value>(line).expect("event")["kind"]
                .as_str()
                .expect("kind")
                .to_string()
        })
        .collect();
    let cleaned_index = kinds
        .iter()
        .position(|kind| kind == "RESOURCES_CLEANED")
        .expect("cleaned event");
    let stopped_index = kinds
        .iter()
        .position(|kind| kind == "SANDBOX_STOPPED")
        .expect("stopped event");
    assert!(cleaned_index < stopped_index, "{kinds:?}");
    let calls = state.lock().expect("state").api_calls.clone();
    for token in [
        "AWSEvents.RemoveTargets",
        "AWSEvents.DeleteRule",
        "AWSEvents.DeleteEventBus",
        "Action=Unsubscribe",
        "Action=DeleteTopic",
        "Action=DeleteQueue",
        "secretsmanager.DeleteSecret",
    ] {
        assert!(
            calls.iter().any(|call| call.contains(token)),
            "missing {token}: {calls:?}"
        );
    }

    let prune_raw = stdout(ether_in_with_env(
        workspace.path(),
        &["prune", "--all", "--json"],
        &env,
        &remove,
    ));
    assert!(!prune_raw.contains("super-secret-custom"));
    assert!(!prune_raw.contains("env-secret-value"));
    let prune = parse_json(&prune_raw);
    assert_eq!(prune["ok"], true);
    assert!(prune["data"]["removed_sandboxes"]
        .as_array()
        .expect("sandboxes")
        .iter()
        .any(|id| id == "ether"));
    assert_eq!(
        prune["data"]["removed_secrets"],
        serde_json::json!([
            "ether/smoke/custom",
            "ether/smoke/dummy",
            "ether/smoke/from-env"
        ])
    );
    assert_eq!(
        prune["data"]["removed_queues"],
        serde_json::json!([
            "ether-smoke-dlq",
            "ether-smoke-events",
            "ether-smoke-fanout",
            "ether-smoke-fifo.fifo",
            "ether-smoke-queue"
        ])
    );
    assert_eq!(
        prune["data"]["removed_topics"],
        serde_json::json!(["ether-smoke-topic"])
    );
    assert_eq!(
        prune["data"]["removed_subscriptions"],
        serde_json::json!([
            "ether-smoke-topic->ether-smoke-fanout",
            "ether-smoke-topic->ether-smoke-queue"
        ])
    );
    assert_eq!(
        prune["data"]["removed_event_buses"],
        serde_json::json!(["ether-smoke-bus"])
    );
    assert_eq!(
        prune["data"]["removed_event_rules"],
        serde_json::json!(["ether-smoke-bus/ether-smoke-rule"])
    );
    assert_eq!(
        prune["data"]["removed_event_targets"],
        serde_json::json!(["ether-smoke-bus/ether-smoke-rule/ether-smoke-target"])
    );

    let second_prune_raw = stdout(ether_in_with_env(
        workspace.path(),
        &["prune", "--all", "--json"],
        &env,
        &remove,
    ));
    assert_eq!(parse_json(&second_prune_raw)["ok"], true);
    for key in [
        "removed_secrets",
        "removed_queues",
        "removed_topics",
        "removed_subscriptions",
        "removed_event_buses",
        "removed_event_rules",
        "removed_event_targets",
    ] {
        assert!(
            !second_prune_raw.contains(key),
            "second prune must omit empty {key}: {second_prune_raw}"
        );
    }
}

fn ecs_manifest(port: u16, disabled: bool) -> String {
    let enabled_line = if disabled { "enabled = false\n" } else { "" };
    format!(
        r#"
[sandbox]
name = "ether"

[[secrets]]
name = "app/known"
value = "super-secret-ecs-value"

[cloud.ministack]
port = {port}
services = ["s3", "dynamodb"]

[services.ecs]
{enabled_line}cluster_name = "smoke-cluster"
subnets = ["subnet-ether"]
security_groups = ["sg-ether"]

[[services.ecs.task_definitions]]
family = "web"
launch = "service"
desired_count = 1
network_mode = "bridge"

[[services.ecs.task_definitions.containers]]
name = "web"
image = "redis:7-alpine"
command = ["redis-server", "--port", "18080", "--save", ""]
ports = [18080]
essential = true
env = {{ ETHER_ECS_SMOKE = "ok" }}
secrets = {{ KNOWN = "app/known" }}
health_check = {{ command = ["CMD-SHELL", "redis-cli -p 18080 ping || exit 1"], interval_seconds = 5, timeout_seconds = 3, retries = 3, start_period_seconds = 0 }}

[[services.ecs.task_definitions]]
family = "worker"
launch = "run"
desired_count = 1
network_mode = "awsvpc"

[[services.ecs.task_definitions.containers]]
name = "worker"
image = "redis:7-alpine"
command = ["redis-server", "--port", "6379", "--save", ""]
ports = [6379]
"#
    )
}

#[cfg(unix)]
fn ecs_socket_env(socket_path: &Path) -> (String, String) {
    let socket_string = socket_path.to_string_lossy().into_owned();
    (socket_string.clone(), socket_string)
}

#[cfg(unix)]
#[test]
fn up_json_provisions_ecs_cluster_task_definitions_services_and_run_tasks() {
    let workspace = TempWorkspace::new("ether-cli-up-ecs");
    let socket_path = workspace.path().join("runtime.sock");
    let (port, state) = mock_support::spawn_mock_server(&socket_path);
    fs::write(
        workspace.path().join(".ether.toml"),
        ecs_manifest(port, false),
    )
    .expect("write manifest");
    let (socket_string, _) = ecs_socket_env(&socket_path);
    let env = [("ETHER_CONTAINER_SOCKET", socket_string.as_str())];
    let raw = stdout(ether_in_with_env(
        workspace.path(),
        &["up", "--json"],
        &env,
        &["DOCKER_HOST"],
    ));
    assert!(!raw.contains("super-secret-ecs-value"), "{raw}");
    let value = parse_json(&raw);
    assert_eq!(value["ok"], true);
    let data = &value["data"];
    assert_json_fields_in_order(&raw, "\"data\":{", &["status", "env", "resources", "ecs"]);
    let ecs = &data["ecs"];
    assert_eq!(
        ecs.as_object()
            .expect("ecs")
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        vec!["cluster", "services", "task_definitions", "tasks"]
    );
    assert_json_fields_in_order(
        &raw,
        "\"ecs\":{",
        &["cluster", "task_definitions", "services", "tasks"],
    );
    assert_eq!(ecs["cluster"]["name"], "smoke-cluster");
    assert_eq!(ecs["cluster"]["status"], "available");
    assert_eq!(ecs["cluster"]["available"], true);
    assert!(ecs["cluster"]["arn"]
        .as_str()
        .expect("arn")
        .starts_with("arn:aws:ecs:"));
    assert_json_fields_in_order(
        &raw,
        "\"cluster\":{",
        &["name", "arn", "status", "available"],
    );
    assert_eq!(
        ecs["task_definitions"]
            .as_array()
            .expect("tds")
            .iter()
            .map(|td| td["family"].as_str().expect("family"))
            .collect::<Vec<_>>(),
        vec!["web", "worker"]
    );
    assert_json_fields_in_order(
        &raw,
        "\"task_definitions\":[{",
        &["family", "revision", "arn", "status", "available"],
    );
    assert_eq!(ecs["services"].as_array().expect("svcs").len(), 1);
    let web_svc = &ecs["services"][0];
    assert_json_fields_in_order(
        &raw,
        "\"services\":[{",
        &[
            "family",
            "name",
            "arn",
            "task_definition",
            "desired_count",
            "running_count",
            "pending_count",
            "status",
            "available",
        ],
    );
    assert_eq!(web_svc["name"], "web");
    assert_eq!(web_svc["running_count"], 1);
    assert_eq!(web_svc["available"], true);
    assert_eq!(
        ecs["tasks"]
            .as_array()
            .expect("tasks")
            .iter()
            .map(|task| task["family"].as_str().expect("family"))
            .collect::<Vec<_>>(),
        vec!["web", "worker"]
    );
    assert_json_fields_in_order(
        &raw,
        "\"tasks\":[{",
        &[
            "family",
            "arn",
            "task_definition",
            "service_arn",
            "last_status",
            "desired_status",
            "status",
            "available",
            "containers",
        ],
    );
    let web_task = &ecs["tasks"][0];
    let worker_task = &ecs["tasks"][1];
    assert_eq!(web_task["last_status"], "RUNNING");
    assert_eq!(web_task["available"], true);
    assert_eq!(web_task["service_arn"], web_svc["arn"]);
    assert!(worker_task["service_arn"].is_null());
    assert_json_fields_in_order(
        &raw,
        "\"containers\":[{",
        &[
            "name",
            "image",
            "arn",
            "runtime_id",
            "last_status",
            "health_status",
            "exit_code",
            "private_ip",
            "ports",
            "available",
        ],
    );
    assert_json_fields_in_order(
        &raw,
        "\"ports\":[{",
        &["container_port", "host_port", "url"],
    );
    assert_eq!(web_task["containers"][0]["ports"][0]["host_port"], 18080);
    assert_eq!(
        web_task["containers"][0]["ports"][0]["url"],
        "http://127.0.0.1:18080"
    );
    assert_eq!(worker_task["containers"][0]["private_ip"], "172.18.0.10");
    assert_eq!(
        worker_task["containers"][0]["ports"][0]["url"],
        "http://172.18.0.10:6379"
    );

    let env_value = &data["env"];
    let expected_order = [
        "ECS_CLUSTER",
        "ECS_CLUSTER_ARN",
        "ECS_TASK_DEFINITION_WEB",
        "ECS_SERVICE_WEB",
        "ECS_SERVICE_WEB_ARN",
        "ECS_TASK_WEB_ARN",
        "ECS_SERVICE_URL_WEB",
        "ECS_TASK_DEFINITION_WORKER",
        "ECS_TASK_WORKER_ARN",
        "ECS_TASK_URL_WORKER",
    ];
    assert_json_fields_in_order(&raw, "\"env\":{", &expected_order);
    assert!(
        raw.find("\"ECS_CLUSTER\":").expect("ecs env")
            > raw
                .find("\"ETHER_SECRET_APP_KNOWN_ARN\":")
                .expect("secret arn env")
    );
    assert_eq!(env_value["ECS_CLUSTER"], "smoke-cluster");
    assert_eq!(env_value["ECS_SERVICE_URL_WEB"], "http://127.0.0.1:18080");
    assert_eq!(env_value["ECS_TASK_URL_WORKER"], "http://172.18.0.10:6379");

    let checkpoint_raw = fs::read_to_string(workspace.path().join(".ether/sandboxes/ether.json"))
        .expect("checkpoint");
    assert!(checkpoint_raw.contains("\"ecs\":{"), "{checkpoint_raw}");
    assert!(
        !checkpoint_raw.contains("super-secret-ecs-value"),
        "{checkpoint_raw}"
    );
    assert!(
        !checkpoint_raw.contains("ETHER_ECS_SMOKE"),
        "{checkpoint_raw}"
    );
    let events_raw =
        fs::read_to_string(workspace.path().join(".ether/sandboxes/ether.events.jsonl"))
            .expect("events");
    assert!(
        !events_raw.contains("super-secret-ecs-value"),
        "{events_raw}"
    );
    let events: Vec<serde_json::Value> = events_raw
        .lines()
        .map(|line| serde_json::from_str(line).expect("event"))
        .collect();
    let kinds: Vec<&str> = events
        .iter()
        .map(|event| event["kind"].as_str().expect("kind"))
        .collect();
    let ecs_pos = kinds
        .iter()
        .position(|kind| *kind == "ECS_PROVISIONED")
        .expect("ecs event");
    let seed_pos = kinds
        .iter()
        .position(|kind| *kind == "SEED_COMPLETED")
        .expect("seed");
    assert!(ecs_pos < seed_pos, "{kinds:?}");
    let calls = state.lock().expect("state").api_calls.clone();
    let joined = calls.join("\n");
    for token in [
        "AmazonEC2ContainerServiceV20141113.CreateCluster",
        "AmazonEC2ContainerServiceV20141113.RegisterTaskDefinition",
        "AmazonEC2ContainerServiceV20141113.CreateService",
        "AmazonEC2ContainerServiceV20141113.RunTask",
        "AmazonEC2ContainerServiceV20141113.DescribeTasks",
        "AmazonEC2ContainerServiceV20141113.DescribeServices",
        "AmazonEC2ContainerServiceV20141113.ListTasks",
        "\"assignPublicIp\":\"DISABLED\"",
        "\"subnets\":[\"subnet-ether\"]",
        "\"securityGroups\":[\"sg-ether\"]",
        "\"networkMode\":\"bridge\"",
        "\"hostPort\":18080",
        "\"interval\":5",
    ] {
        assert!(joined.contains(token), "missing {token} in {joined}");
    }
    assert!(joined.contains("arn:aws:secretsmanager:us-east-1:000000000000:secret:app/known"));
    let spec = state.lock().expect("state").sandbox_id.clone();
    assert_eq!(spec, "ether");
    let runtime_spec = fs::read_to_string(workspace.path().join(".ether/sandboxes/ether.json"))
        .expect("checkpoint");
    assert!(runtime_spec.contains("smoke-cluster"));
}

#[cfg(unix)]
#[test]
fn up_json_ecs_is_idempotent_and_preserves_no_ecs_shape() {
    let workspace = TempWorkspace::new("ether-cli-up-ecs-idem");
    let socket_path = workspace.path().join("runtime.sock");
    let (port, state) = mock_support::spawn_mock_server(&socket_path);
    fs::write(
        workspace.path().join(".ether.toml"),
        ecs_manifest(port, false),
    )
    .expect("manifest");
    let (socket_string, _) = ecs_socket_env(&socket_path);
    let env = [("ETHER_CONTAINER_SOCKET", socket_string.as_str())];
    let first_raw = stdout(ether_in_with_env(
        workspace.path(),
        &["up", "--json"],
        &env,
        &["DOCKER_HOST"],
    ));
    let calls_after_first = state.lock().expect("state").api_calls.len();
    let second_raw = stdout(ether_in_with_env(
        workspace.path(),
        &["up", "--json"],
        &env,
        &["DOCKER_HOST"],
    ));
    let first = parse_json(&first_raw);
    let second = parse_json(&second_raw);
    assert_eq!(first["data"]["ecs"], second["data"]["ecs"]);
    for key in [
        "ECS_CLUSTER",
        "ECS_CLUSTER_ARN",
        "ECS_TASK_DEFINITION_WEB",
        "ECS_SERVICE_WEB",
        "ECS_SERVICE_WEB_ARN",
        "ECS_TASK_WEB_ARN",
        "ECS_SERVICE_URL_WEB",
        "ECS_TASK_DEFINITION_WORKER",
        "ECS_TASK_WORKER_ARN",
        "ECS_TASK_URL_WORKER",
    ] {
        assert_eq!(
            first["data"]["env"][key], second["data"]["env"][key],
            "{key}"
        );
    }
    let second_calls = state.lock().expect("state").api_calls[calls_after_first..].to_vec();
    let second_joined = second_calls.join("\n");
    for action in ["CreateCluster", "RegisterTaskDefinition", "CreateService"] {
        assert!(
            !second_joined.contains(&format!("AmazonEC2ContainerServiceV20141113.{action}")),
            "{second_joined}"
        );
    }
    assert!(
        second_joined.contains("AmazonEC2ContainerServiceV20141113.DescribeClusters"),
        "{second_joined}"
    );
    assert!(
        second_joined.contains("AmazonEC2ContainerServiceV20141113.DescribeTaskDefinition"),
        "{second_joined}"
    );
    assert!(
        second_joined.contains("AmazonEC2ContainerServiceV20141113.DescribeServices"),
        "{second_joined}"
    );

    for disabled in [false, true] {
        let plain_workspace = TempWorkspace::new("ether-cli-no-ecs");
        let plain_socket = plain_workspace.path().join("runtime.sock");
        let (plain_port, _plain_state) = mock_support::spawn_mock_server(&plain_socket);
        let toml = if disabled {
            format!("[sandbox]\nname = \"ether\"\n[cloud.ministack]\nport = {plain_port}\nservices = [\"s3\"]\n[services.ecs]\nenabled = false\n[[services.ecs.task_definitions]]\nfamily = \"web\"\n[[services.ecs.task_definitions.containers]]\nname = \"web\"\nimage = \"redis:7-alpine\"\n")
        } else {
            format!("[sandbox]\nname = \"ether\"\n[cloud.ministack]\nport = {plain_port}\nservices = [\"s3\"]\n")
        };
        fs::write(plain_workspace.path().join(".ether.toml"), toml).expect("plain manifest");
        let plain_socket_string = plain_socket.to_string_lossy().into_owned();
        let plain_env = [("ETHER_CONTAINER_SOCKET", plain_socket_string.as_str())];
        let up_raw = stdout(ether_in_with_env(
            plain_workspace.path(),
            &["up", "--json"],
            &plain_env,
            &["DOCKER_HOST"],
        ));
        assert!(!up_raw.contains("\"ecs\""), "{up_raw}");
        assert!(!up_raw.contains("ECS_CLUSTER"), "{up_raw}");
        let status_raw = stdout(ether_in_with_env(
            plain_workspace.path(),
            &["status", "--json"],
            &plain_env,
            &["DOCKER_HOST"],
        ));
        assert!(!status_raw.contains("\"ecs\""), "{status_raw}");
        let down_raw = stdout(ether_in_with_env(
            plain_workspace.path(),
            &["down", "--json"],
            &plain_env,
            &["DOCKER_HOST"],
        ));
        assert!(!down_raw.contains("\"ecs\""), "{down_raw}");
        let prune_raw = stdout(ether_in_with_env(
            plain_workspace.path(),
            &["prune", "--all", "--json"],
            &plain_env,
            &["DOCKER_HOST"],
        ));
        assert!(!prune_raw.contains("removed_ecs_"), "{prune_raw}");
        let events_raw = fs::read_to_string(
            plain_workspace
                .path()
                .join(".ether/sandboxes/ether.events.jsonl"),
        )
        .expect("events");
        assert!(!events_raw.contains("ECS_"), "{events_raw}");
    }
}

#[cfg(unix)]
#[test]
fn status_down_prune_json_report_ecs_cleanup_lists_and_error_tolerance() {
    let workspace = TempWorkspace::new("ether-cli-ecs-lifecycle");
    let socket_path = workspace.path().join("runtime.sock");
    let (port, state) = mock_support::spawn_mock_server(&socket_path);
    fs::write(
        workspace.path().join(".ether.toml"),
        ecs_manifest(port, false),
    )
    .expect("manifest");
    let socket_string = socket_path.to_string_lossy().into_owned();
    let env = [("ETHER_CONTAINER_SOCKET", socket_string.as_str())];
    let up_raw = stdout(ether_in_with_env(
        workspace.path(),
        &["up", "--json"],
        &env,
        &["DOCKER_HOST"],
    ));
    let up = parse_json(&up_raw);
    let status_raw = stdout(ether_in_with_env(
        workspace.path(),
        &["status", "--json"],
        &env,
        &["DOCKER_HOST"],
    ));
    let status = parse_json(&status_raw);
    assert_eq!(status["ok"], true);
    assert_eq!(status["data"]["status"], "RUNNING");
    assert_eq!(status["data"]["ecs"], up["data"]["ecs"]);
    let status_ecs = &status["data"]["ecs"];
    assert_eq!(status_ecs["cluster"]["available"], true);
    assert_eq!(status_ecs["tasks"][0]["last_status"], "RUNNING");

    let calls_before_down = state.lock().expect("state").api_calls.len();
    let down_raw = stdout(ether_in_with_env(
        workspace.path(),
        &["down", "--json"],
        &env,
        &["DOCKER_HOST"],
    ));
    let down = parse_json(&down_raw);
    assert_eq!(down["ok"], true);
    assert_eq!(down["data"]["status"], "STOPPED");
    for item in down["data"]["ecs"]["services"]
        .as_array()
        .expect("services")
    {
        assert_eq!(item["status"], "deleted");
    }
    for item in down["data"]["ecs"]["task_definitions"]
        .as_array()
        .expect("defs")
    {
        assert_eq!(item["status"], "deleted");
    }
    for item in down["data"]["ecs"]["tasks"].as_array().expect("tasks") {
        assert_eq!(item["status"], "deleted");
    }
    assert_eq!(down["data"]["ecs"]["cluster"]["status"], "deleted");
    let down_calls = state.lock().expect("state").api_calls[calls_before_down..].to_vec();
    let down_joined = down_calls.join("\n");
    for token in [
        "AmazonEC2ContainerServiceV20141113.StopTask",
        "AmazonEC2ContainerServiceV20141113.DeleteService",
        "\"force\":true",
        "AmazonEC2ContainerServiceV20141113.DeregisterTaskDefinition",
        "AmazonEC2ContainerServiceV20141113.DeleteCluster",
    ] {
        assert!(
            down_joined.contains(token),
            "missing {token} in {down_joined}"
        );
    }
    let events_raw =
        fs::read_to_string(workspace.path().join(".ether/sandboxes/ether.events.jsonl"))
            .expect("events");
    let events: Vec<serde_json::Value> = events_raw
        .lines()
        .map(|line| serde_json::from_str(line).expect("event"))
        .collect();
    let kinds: Vec<&str> = events
        .iter()
        .map(|event| event["kind"].as_str().expect("kind"))
        .collect();
    let cleaned_pos = kinds
        .iter()
        .position(|kind| *kind == "ECS_CLEANED")
        .expect("ecs cleaned");
    let stopped_pos = kinds
        .iter()
        .position(|kind| *kind == "SANDBOX_STOPPED")
        .expect("stopped");
    assert!(cleaned_pos < stopped_pos, "{kinds:?}");

    let prune_raw = stdout(ether_in_with_env(
        workspace.path(),
        &["prune", "--all", "--json"],
        &env,
        &["DOCKER_HOST"],
    ));
    let prune = parse_json(&prune_raw);
    assert_eq!(prune["ok"], true);
    assert_eq!(
        prune["data"]["removed_ecs_clusters"],
        serde_json::json!(["smoke-cluster"])
    );
    assert_eq!(
        prune["data"]["removed_ecs_services"],
        serde_json::json!(["smoke-cluster/web"])
    );
    assert_eq!(
        prune["data"]["removed_ecs_tasks"]
            .as_array()
            .expect("tasks")
            .len(),
        2
    );
    assert_eq!(
        prune["data"]["removed_ecs_task_definitions"]
            .as_array()
            .expect("defs")
            .len(),
        2
    );
    assert!(!workspace
        .path()
        .join(".ether/sandboxes/ether.json")
        .exists());
    let second_prune_raw = stdout(ether_in_with_env(
        workspace.path(),
        &["prune", "--all", "--json"],
        &env,
        &["DOCKER_HOST"],
    ));
    assert!(
        !second_prune_raw.contains("removed_ecs_"),
        "{second_prune_raw}"
    );

    let tolerant_workspace = TempWorkspace::new("ether-cli-ecs-not-found");
    let tolerant_socket = tolerant_workspace.path().join("runtime.sock");
    let (tolerant_port, tolerant_state) = mock_support::spawn_mock_server(&tolerant_socket);
    fs::write(
        tolerant_workspace.path().join(".ether.toml"),
        ecs_manifest(tolerant_port, false),
    )
    .expect("manifest");
    let tolerant_socket_string = tolerant_socket.to_string_lossy().into_owned();
    let tolerant_env = [("ETHER_CONTAINER_SOCKET", tolerant_socket_string.as_str())];
    stdout(ether_in_with_env(
        tolerant_workspace.path(),
        &["up", "--json"],
        &tolerant_env,
        &["DOCKER_HOST"],
    ));
    tolerant_state.lock().expect("state").ecs_delete_not_found = true;
    let tolerant_down_raw = stdout(ether_in_with_env(
        tolerant_workspace.path(),
        &["down", "--json"],
        &tolerant_env,
        &["DOCKER_HOST"],
    ));
    let tolerant_down = parse_json(&tolerant_down_raw);
    assert_eq!(tolerant_down["ok"], true);
    assert_eq!(tolerant_down["data"]["ecs"]["cluster"]["status"], "deleted");
    let tolerant_prune_raw = stdout(ether_in_with_env(
        tolerant_workspace.path(),
        &["prune", "--all", "--json"],
        &tolerant_env,
        &["DOCKER_HOST"],
    ));
    assert!(parse_json(&tolerant_prune_raw)["ok"] == true);

    let error_workspace = TempWorkspace::new("ether-cli-ecs-mutation-error");
    let error_socket = error_workspace.path().join("runtime.sock");
    let (error_port, error_state) = mock_support::spawn_mock_server(&error_socket);
    fs::write(
        error_workspace.path().join(".ether.toml"),
        ecs_manifest(error_port, false),
    )
    .expect("manifest");
    let error_socket_string = error_socket.to_string_lossy().into_owned();
    let error_env = [("ETHER_CONTAINER_SOCKET", error_socket_string.as_str())];
    stdout(ether_in_with_env(
        error_workspace.path(),
        &["up", "--json"],
        &error_env,
        &["DOCKER_HOST"],
    ));
    error_state.lock().expect("state").ecs_mutation_error = Some("ecs mutation failed".to_string());
    let output = ether_in_with_env(
        error_workspace.path(),
        &["down", "--json"],
        &error_env,
        &["DOCKER_HOST"],
    );
    assert!(!output.status.success());
    let error_raw = String::from_utf8(output.stdout).expect("stdout");
    let error_value = parse_json(&error_raw);
    assert_eq!(error_value["ok"], false);
    assert_eq!(error_value["command"], "down");
    assert_eq!(error_value["error"]["code"], "runtime");
    assert!(error_workspace
        .path()
        .join(".ether/sandboxes/ether.json")
        .exists());
}

#[cfg(unix)]
fn service_mesh_manifest(port: u16, sandbox: &str, secret_value: &str) -> String {
    format!(
        r#"[sandbox]
name = "{sandbox}"
startup_timeout_ms = 30000

[cloud.ministack]
port = {port}
services = ["s3"]
opensearch_base_port = {port}
opensearch_dashboards_base_port = 25601

[services.opensearch]
enabled = true
domain_name = "ether-{sandbox}-search"
dashboards = true

[services.lambda]
strict = true

[[services.lambda.functions]]
name = "echo"
runtime = "python3.12"
handler = "index.handler"
inline_code = "import os\ndef handler(event, context):\n    return {{'statusCode': 200, 'body': os.environ.get('ETHER_SMOKE', 'missing')}}\n"
env = {{ ETHER_SMOKE = "{secret_value}" }}
warm = true

[services.api_gateway]
name = "ether-{sandbox}-api"
stage_name = "dev"

[[services.api_gateway.routes]]
route_key = "GET /hello"
lambda = "echo"
"#
    )
}

#[cfg(unix)]
#[test]
fn up_json_provisions_opensearch_api_gateway_and_lambda_with_mock_server() {
    let workspace = TempWorkspace::new("ether-cli-svcmesh-up");
    let socket_path = workspace.path().join("runtime.sock");
    let (port, state) = mock_support::spawn_mock_server_named(&socket_path, "svcmesh");
    let secret_value = "cli-secret-value";
    fs::write(
        workspace.path().join(".ether.toml"),
        service_mesh_manifest(port, "svcmesh", secret_value),
    )
    .expect("manifest");
    let socket_string = socket_path.to_string_lossy().into_owned();
    let env = [("ETHER_CONTAINER_SOCKET", socket_string.as_str())];

    let raw = stdout(ether_in_with_env(
        workspace.path(),
        &["up", "--json"],
        &env,
        &["DOCKER_HOST"],
    ));
    assert!(!raw.contains(secret_value), "{raw}");
    assert_envelope_key_order(&raw);
    assert_json_fields_in_order(
        &raw,
        "\"services\":{",
        &["opensearch", "api_gateway", "lambda"],
    );
    assert_json_fields_in_order(
        &raw,
        "\"env\":{",
        &[
            "AWS_ENDPOINT_URL",
            "AWS_DEFAULT_REGION",
            "AWS_REGION",
            "AWS_ACCESS_KEY_ID",
            "AWS_SECRET_ACCESS_KEY",
            "ETHER_SANDBOX_ID",
            "OPENSEARCH_ENDPOINT",
            "OPENSEARCH_DASHBOARDS_URL",
            "API_BASE_URL",
            "API_ID",
            "API_STAGE",
            "LAMBDA_ECHO_NAME",
            "LAMBDA_ECHO_ARN",
        ],
    );
    let value = parse_json(&raw);
    assert_eq!(value["ok"], true);
    let data = &value["data"];
    let opensearch = &data["services"]["opensearch"];
    assert_eq!(opensearch["domain_name"], "ether-svcmesh-search");
    assert_eq!(
        opensearch["endpoint_url"],
        format!("http://127.0.0.1:{port}")
    );
    assert_eq!(opensearch["dashboards_url"], "http://127.0.0.1:25601");
    assert_eq!(opensearch["status"], "available");
    assert_eq!(opensearch["available"], true);
    let api = &data["services"]["api_gateway"];
    let api_id = api["api_id"].as_str().expect("api id");
    assert_eq!(api_id.len(), 8, "{api_id}");
    assert!(api_id
        .chars()
        .all(|ch| ch.is_ascii_hexdigit() && !ch.is_ascii_uppercase()));
    assert_eq!(api["stage_name"], "dev");
    assert_eq!(api["status"], "available");
    let base_url = format!("http://localhost:{port}/_aws/execute-api/{api_id}/dev");
    assert_eq!(api["base_url"], base_url);
    assert_eq!(api["routes"][0]["route_key"], "GET /hello");
    assert_eq!(api["routes"][0]["url"], format!("{base_url}/hello"));
    let lambda = &data["services"]["lambda"];
    let function = &lambda["functions"][0];
    assert_eq!(function["name"], "echo");
    assert_eq!(function["package_type"], "Zip");
    assert_eq!(function["status"], "available");
    assert_eq!(function["available"], true);
    assert!(function["arn"]
        .as_str()
        .expect("arn")
        .starts_with("arn:aws:lambda:"));
    assert_eq!(data["nested"]["opensearch_dataplane"], true);
    assert_eq!(data["nested"]["opensearch_dashboards"], true);
    assert_eq!(data["nested"]["opensearch_dashboards_base_port"], 25601);
    assert_eq!(data["nested"]["lambda_executor"], "docker");
    assert_eq!(data["nested"]["lambda_strict"], true);
    let env_data = &data["env"];
    assert_eq!(
        env_data["OPENSEARCH_ENDPOINT"],
        format!("http://127.0.0.1:{port}")
    );
    assert_eq!(
        env_data["OPENSEARCH_DASHBOARDS_URL"],
        "http://127.0.0.1:25601"
    );
    assert_eq!(env_data["API_BASE_URL"], base_url);
    assert_eq!(env_data["API_ID"], api_id);
    assert_eq!(env_data["API_STAGE"], "dev");
    assert_eq!(env_data["LAMBDA_ECHO_NAME"], "echo");
    assert_eq!(env_data["LAMBDA_ECHO_ARN"], function["arn"]);

    let second_raw = stdout(ether_in_with_env(
        workspace.path(),
        &["up", "--json"],
        &env,
        &["DOCKER_HOST"],
    ));
    assert!(!second_raw.contains(secret_value));
    let second = parse_json(&second_raw);
    assert_eq!(second["ok"], true);
    let guard = state.lock().expect("state");
    assert_eq!(guard.opensearch_domains.len(), 1);
    assert_eq!(guard.lambda_functions.len(), 1);
    assert_eq!(guard.api_apis.len(), 1);
    assert_eq!(guard.api_integrations.get(api_id).map(Vec::len), Some(1));
    assert_eq!(guard.api_routes.get(api_id).map(Vec::len), Some(1));
    assert!(guard.api_stages.contains_key(&format!("{api_id}:dev")));
    drop(guard);

    let checkpoint = fs::read_to_string(workspace.path().join(".ether/sandboxes/svcmesh.json"))
        .expect("checkpoint");
    let events = fs::read_to_string(
        workspace
            .path()
            .join(".ether/sandboxes/svcmesh.events.jsonl"),
    )
    .expect("events");
    assert!(!checkpoint.contains(secret_value), "{checkpoint}");
    assert!(!events.contains(secret_value), "{events}");
    assert!(events.contains("OPENSEARCH_PROVISIONED"), "{events}");
    assert!(events.contains("LAMBDA_PROVISIONED"), "{events}");
    assert!(events.contains("API_GATEWAY_PROVISIONED"), "{events}");
}

#[cfg(unix)]
#[test]
fn status_down_prune_json_report_service_mesh_cleanup_without_changing_no_service_shape() {
    let workspace = TempWorkspace::new("ether-cli-svcmesh-lifecycle");
    let socket_path = workspace.path().join("runtime.sock");
    let (port, state) = mock_support::spawn_mock_server_named(&socket_path, "meshcli");
    let secret_value = "cli-secret-lifecycle";
    fs::write(
        workspace.path().join(".ether.toml"),
        service_mesh_manifest(port, "meshcli", secret_value),
    )
    .expect("manifest");
    let socket_string = socket_path.to_string_lossy().into_owned();
    let env = [("ETHER_CONTAINER_SOCKET", socket_string.as_str())];
    let up_raw = stdout(ether_in_with_env(
        workspace.path(),
        &["up", "--json"],
        &env,
        &["DOCKER_HOST"],
    ));
    let up = parse_json(&up_raw);
    let api_id = up["data"]["services"]["api_gateway"]["api_id"]
        .as_str()
        .expect("api id")
        .to_string();

    let status_raw = stdout(ether_in_with_env(
        workspace.path(),
        &["status", "--json"],
        &env,
        &["DOCKER_HOST"],
    ));
    let status = parse_json(&status_raw);
    assert_eq!(status["ok"], true);
    assert_eq!(status["data"]["opensearch"]["status"], "available");
    assert_eq!(status["data"]["api_gateway"]["status"], "available");
    assert_eq!(
        status["data"]["lambda"]["functions"][0]["status"],
        "available"
    );

    let down_raw = stdout(ether_in_with_env(
        workspace.path(),
        &["down", "--json"],
        &env,
        &["DOCKER_HOST"],
    ));
    assert!(!down_raw.contains(secret_value));
    let down = parse_json(&down_raw);
    assert_eq!(down["ok"], true);
    assert_eq!(down["data"]["opensearch"]["status"], "deleted");
    assert_eq!(down["data"]["api_gateway"]["status"], "deleted");
    assert_eq!(down["data"]["lambda"]["functions"][0]["status"], "deleted");
    let events = fs::read_to_string(
        workspace
            .path()
            .join(".ether/sandboxes/meshcli.events.jsonl"),
    )
    .expect("events");
    for token in [
        "OPENSEARCH_PROVISIONED",
        "LAMBDA_PROVISIONED",
        "API_GATEWAY_PROVISIONED",
        "OPENSEARCH_CLEANED",
        "LAMBDA_CLEANED",
        "API_GATEWAY_CLEANED",
    ] {
        assert!(events.contains(token), "missing {token} in {events}");
    }

    let prune_raw = stdout(ether_in_with_env(
        workspace.path(),
        &["prune", "--all", "--json"],
        &env,
        &["DOCKER_HOST"],
    ));
    assert!(!prune_raw.contains(secret_value));
    let prune = parse_json(&prune_raw);
    assert_eq!(prune["ok"], true);
    assert_eq!(
        prune["data"]["removed_opensearch_domains"],
        serde_json::json!(["ether-meshcli-search"])
    );
    assert_eq!(
        prune["data"]["removed_api_gateway_apis"],
        serde_json::json!([api_id])
    );
    assert_eq!(
        prune["data"]["removed_lambda_functions"],
        serde_json::json!(["echo"])
    );
    drop(state);

    let plain_workspace = TempWorkspace::new("ether-cli-plain-shape");
    let plain_socket = plain_workspace.path().join("runtime.sock");
    let (plain_port, plain_state) = mock_support::spawn_mock_server_named(&plain_socket, "plain");
    fs::write(
        plain_workspace.path().join(".ether.toml"),
        format!(
            "[sandbox]\nname = \"plain\"\nstartup_timeout_ms = 30000\n\n[cloud.ministack]\nport = {plain_port}\nservices = [\"s3\"]\n"
        ),
    )
    .expect("plain manifest");
    let plain_socket_string = plain_socket.to_string_lossy().into_owned();
    let plain_env = [("ETHER_CONTAINER_SOCKET", plain_socket_string.as_str())];
    let plain_up_raw = stdout(ether_in_with_env(
        plain_workspace.path(),
        &["up", "--json"],
        &plain_env,
        &["DOCKER_HOST"],
    ));
    let plain_up = parse_json(&plain_up_raw);
    assert!(plain_up["data"].get("services").is_none(), "{plain_up_raw}");
    let plain_status_raw = stdout(ether_in_with_env(
        plain_workspace.path(),
        &["status", "--json"],
        &plain_env,
        &["DOCKER_HOST"],
    ));
    let plain_status = parse_json(&plain_status_raw);
    for key in ["opensearch", "api_gateway", "lambda"] {
        assert!(
            plain_status["data"].get(key).is_none(),
            "{plain_status_raw}"
        );
    }
    let plain_down_raw = stdout(ether_in_with_env(
        plain_workspace.path(),
        &["down", "--json"],
        &plain_env,
        &["DOCKER_HOST"],
    ));
    let plain_down = parse_json(&plain_down_raw);
    for key in ["opensearch", "api_gateway", "lambda"] {
        assert!(plain_down["data"].get(key).is_none(), "{plain_down_raw}");
    }
    let plain_prune_raw = stdout(ether_in_with_env(
        plain_workspace.path(),
        &["prune", "--all", "--json"],
        &plain_env,
        &["DOCKER_HOST"],
    ));
    let plain_prune = parse_json(&plain_prune_raw);
    for key in [
        "removed_opensearch_domains",
        "removed_api_gateway_apis",
        "removed_lambda_functions",
    ] {
        assert!(plain_prune["data"].get(key).is_none(), "{plain_prune_raw}");
    }
    let plain_events = fs::read_to_string(
        plain_workspace
            .path()
            .join(".ether/sandboxes/plain.events.jsonl"),
    )
    .expect("plain events");
    for kind in [
        "OPENSEARCH_PROVISIONED",
        "OPENSEARCH_CLEANED",
        "LAMBDA_PROVISIONED",
        "LAMBDA_CLEANED",
        "API_GATEWAY_PROVISIONED",
        "API_GATEWAY_CLEANED",
    ] {
        assert!(!plain_events.contains(kind), "{plain_events}");
    }
    let guard = plain_state.lock().expect("state");
    assert!(guard.opensearch_domains.is_empty());
    assert!(guard.lambda_functions.is_empty());
    assert!(guard.api_apis.is_empty());
}

#[cfg(unix)]
#[test]
fn up_json_redacts_short_passwords_tokens_and_secret_values_including_value_env() {
    let workspace = TempWorkspace::new("ether-cli-short-redaction");
    let socket_path = workspace.path().join("runtime.sock");
    let (port, _state) = mock_support::spawn_mock_server(&socket_path);
    fs::write(
        workspace.path().join(".ether.toml"),
        format!(
            r#"[sandbox]
name = "ether"
startup_timeout_ms = 5000

[cloud.ministack]
port = {port}
rds_base_port = 15540
elasticache_base_port = 16550
services = ["s3", "dynamodb"]

[[secrets]]
name = "app/short-value"
value = "abc"

[[secrets]]
name = "app/short-env"
value_env = "ETHER_SMOKE_CLI_SHORT_SECRET"

[services.postgres]
enabled = true
password = "dbp"

[services.redis]
enabled = true
transit_encryption_enabled = true
auth_token = "rdt"
"#
        ),
    )
    .expect("write manifest");
    let socket_string = socket_path.to_string_lossy().into_owned();
    let env = [
        ("ETHER_CONTAINER_SOCKET", socket_string.as_str()),
        ("ETHER_SMOKE_CLI_SHORT_SECRET", "xyz"),
    ];
    let raw = stdout(ether_in_with_env(
        workspace.path(),
        &["up", "--json"],
        &env,
        &["DOCKER_HOST"],
    ));
    let short_secrets = ["abc", "dbp", "rdt", "xyz"];
    for secret in short_secrets {
        assert!(
            !raw.contains(secret),
            "secret {secret} leaked in stdout: {raw}"
        );
    }
    let value = parse_json(&raw);
    assert_eq!(value["ok"], true);
    let data = &value["data"];
    assert_eq!(data["services"]["postgres"]["password"], "<redacted>");
    assert_eq!(data["services"]["redis"]["auth_token"], "<redacted>");
    assert_eq!(data["env"]["PGPASSWORD"], "<redacted>");
    assert_eq!(data["env"]["REDIS_PASSWORD"], "<redacted>");
    assert_eq!(data["env"]["ETHER_SECRET_APP_SHORT_VALUE"], "<redacted>");
    assert_eq!(data["env"]["ETHER_SECRET_APP_SHORT_ENV"], "<redacted>");
    assert!(data["env"]["DATABASE_URL"]
        .as_str()
        .expect("database url")
        .contains("%3Credacted%3E"));
    assert!(data["env"]["REDIS_URL"]
        .as_str()
        .expect("redis url")
        .contains("%3Credacted%3E"));

    let events = fs::read_to_string(workspace.path().join(".ether/sandboxes/ether.events.jsonl"))
        .expect("events");
    let checkpoint = fs::read_to_string(workspace.path().join(".ether/sandboxes/ether.json"))
        .expect("checkpoint");
    for content in [&events, &checkpoint] {
        for secret in short_secrets {
            assert!(
                !content.contains(secret),
                "secret {secret} leaked: {content}"
            );
        }
    }
    assert!(events.contains("DATABASE_PROVISIONED"), "{events}");
    assert!(events.contains("CACHE_PROVISIONED"), "{events}");
}
