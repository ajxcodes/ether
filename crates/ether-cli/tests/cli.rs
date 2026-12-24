use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

fn ether(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ether"))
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
    for command in ["up", "down", "status", "prune"] {
        let first = stdout(ether(&["--json", command]));
        let second = stdout(ether(&["--json", command]));
        assert_eq!(first, second, "output must be byte-identical across runs");
        assert_eq!(
            first,
            format!(
                "{{\"schema_version\":1,\"command\":\"{command}\",\"worktree\":null,\"edition\":\"{edition}\",\"status\":\"stub\"}}\n"
            )
        );
    }
}

#[test]
fn worktree_flag_is_accepted_before_and_after_subcommand() {
    let before = stdout(ether(&["--json", "--worktree", "wt-1", "status"]));
    let after = stdout(ether(&["status", "--json", "--worktree", "wt-1"]));
    assert_eq!(before, after);
    assert!(before.contains("\"worktree\":\"wt-1\""));
    assert_eq!(
        before,
        format!(
            "{{\"schema_version\":1,\"command\":\"status\",\"worktree\":\"wt-1\",\"edition\":\"{}\",\"status\":\"stub\"}}\n",
            expected_edition()
        )
    );
}

#[cfg(unix)]
#[test]
fn doctor_json_reports_detected_runtime_schema() {
    use std::fs;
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
    assert!(first.ends_with('\n') && first.matches('\n').count() == 1);
    let report: serde_json::Value = serde_json::from_str(&first).expect("valid doctor JSON");
    assert_eq!(report["schema_version"], 1);
    assert_eq!(report["command"], "doctor");
    assert_eq!(report["worktree"], serde_json::Value::Null);
    assert_eq!(report["edition"], expected_edition());
    assert_eq!(report["status"], "ok");
    assert_eq!(report["engine"], "podman");
    assert_eq!(report["version"], "5.2.1");
    assert_eq!(report["socket_path"], socket_string);
    assert_eq!(report["rootless"], true);
    assert_eq!(report["arch"], std::env::consts::ARCH);
    assert_eq!(report["os"], std::env::consts::OS);
    assert_eq!(report["warnings"], serde_json::json!([]));

    let socket_json = serde_json::to_string(&socket_string).expect("socket json");
    let expected = format!(
        "{{\"schema_version\":1,\"command\":\"doctor\",\"worktree\":null,\"edition\":\"{}\",\"status\":\"ok\",\"engine\":\"podman\",\"version\":\"5.2.1\",\"socket_path\":{socket_json},\"rootless\":true,\"arch\":\"{}\",\"os\":\"{}\",\"warnings\":[]}}\n",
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
    let report: serde_json::Value = serde_json::from_str(&first).expect("valid doctor JSON");
    assert_eq!(report["schema_version"], 1);
    assert_eq!(report["command"], "doctor");
    assert_eq!(report["edition"], expected_edition());
    assert_eq!(report["status"], "unavailable");
    assert_eq!(report["engine"], "none");
    assert_eq!(report["version"], serde_json::Value::Null);
    assert_eq!(report["socket_path"], serde_json::Value::Null);
    assert_eq!(report["rootless"], false);
    assert_eq!(report["arch"], std::env::consts::ARCH);
    assert_eq!(report["os"], std::env::consts::OS);
    let warnings = report["warnings"].as_array().expect("warnings array");
    assert!(warnings
        .iter()
        .any(|warning| warning.as_str().unwrap_or_default().contains("override")));

    let expected_warnings = vec![
        format!("explicit container socket override is not a usable socket: {missing_string}"),
        "no supported container runtime endpoint detected".to_string(),
    ];
    let warnings_json = serde_json::to_string(&expected_warnings).expect("warnings json");
    let expected = format!(
        "{{\"schema_version\":1,\"command\":\"doctor\",\"worktree\":null,\"edition\":\"{}\",\"status\":\"unavailable\",\"engine\":\"none\",\"version\":null,\"socket_path\":null,\"rootless\":false,\"arch\":\"{}\",\"os\":\"{}\",\"warnings\":{warnings_json}}}\n",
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
