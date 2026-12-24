use std::process::{Command, Output};

fn ether(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ether"))
        .args(args)
        .output()
        .expect("failed to execute ether binary")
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
fn json_output_uses_deterministic_envelope_for_all_subcommands() {
    let edition = expected_edition();
    for command in ["doctor", "up", "down", "status", "prune"] {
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
