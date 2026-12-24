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
        "ether failed: stderr={}",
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

#[test]
fn version_prints_crate_version() {
    let output = stdout(ether(&["--version"]));
    assert_eq!(output, "ether 0.1.0\n");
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
fn json_output_uses_deterministic_envelope_for_stub_subcommands() {
    let edition = expected_edition();
    let workspace = TempWorkspace::new("ether-cli-stub");
    for command in ["down", "status", "prune"] {
        let first = stdout(ether_in(workspace.path(), &["--json", command]));
        let second = stdout(ether_in(workspace.path(), &["--json", command]));
        assert_eq!(first, second, "output must be byte-identical across runs");
        assert_eq!(
            first,
            format!(
                "{{\"ok\":true,\"command\":\"{command}\",\"sandbox_id\":null,\"timestamp\":null,\"data\":{{\"status\":\"stub\",\"worktree\":null,\"edition\":\"{edition}\"}},\"error\":null}}\n"
            )
        );
    }

    let first_up = stdout(ether_in(workspace.path(), &["--json", "up"]));
    let second_up = stdout(ether_in(workspace.path(), &["--json", "up"]));
    assert_eq!(first_up, second_up);
    assert_eq!(
        first_up,
        format!(
            "{{\"ok\":true,\"command\":\"up\",\"sandbox_id\":\"ether\",\"timestamp\":null,\"data\":{{\"status\":\"stub\",\"worktree\":null,\"edition\":\"{edition}\",\"manifest_source\":\"zero-file-default\"}},\"error\":null}}\n"
        )
    );
}

#[test]
fn worktree_flag_is_accepted_before_and_after_subcommand() {
    let workspace = TempWorkspace::new("ether-cli-worktree");
    let before = stdout(ether_in(
        workspace.path(),
        &["--json", "--worktree", "wt-1", "status"],
    ));
    let after = stdout(ether_in(
        workspace.path(),
        &["status", "--json", "--worktree", "wt-1"],
    ));
    assert_eq!(before, after);
    assert!(before.contains("\"worktree\":\"wt-1\""));
    assert_eq!(
        before,
        format!(
            "{{\"ok\":true,\"command\":\"status\",\"sandbox_id\":null,\"timestamp\":null,\"data\":{{\"status\":\"stub\",\"worktree\":\"wt-1\",\"edition\":\"{}\"}},\"error\":null}}\n",
            expected_edition()
        )
    );
}

#[test]
fn up_json_uses_zero_file_default_blueprint_without_ether_toml() {
    let edition = expected_edition();
    let workspace = TempWorkspace::new("ether-cli-up-default");
    let output = ether_in(workspace.path(), &["up", "--json"]);
    let raw = stdout(output);
    assert_eq!(
        raw,
        format!(
            "{{\"ok\":true,\"command\":\"up\",\"sandbox_id\":\"ether\",\"timestamp\":null,\"data\":{{\"status\":\"stub\",\"worktree\":null,\"edition\":\"{edition}\",\"manifest_source\":\"zero-file-default\"}},\"error\":null}}\n"
        )
    );
    assert!(!workspace.path().join(".ether.toml").exists());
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

    for command in ["up", "down", "status", "prune"] {
        let first = stdout(ether_in(workspace.path(), &["--json", command]));
        let second = stdout(ether_in(workspace.path(), &["--json", command]));
        assert_eq!(first, second, "{command} must be deterministic");
        assert_envelope_key_order(&first);
        let value = parse_json(&first);
        assert_eq!(value["ok"], true);
        assert_eq!(value["command"], command);
        assert_eq!(value["timestamp"], serde_json::Value::Null);
    }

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
        "status: unavailable\nengine: none\nversion: none\nsocket_path: none\nrootless: false\narch: {}\nos: {}\nwarnings:\n  - explicit container socket override is not a usable socket: {missing_string}\n  - no supported container runtime endpoint detected\n",
        std::env::consts::ARCH,
        std::env::consts::OS,
    );
    assert_eq!(first, expected);
}
