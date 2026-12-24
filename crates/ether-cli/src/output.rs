use ether_core::{EtherCliError, EtherCliResponse, InitOutcome, RuntimeHealthReport};
use serde::Serialize;

#[derive(Debug, Serialize)]
pub struct StubData<'a> {
    pub status: &'a str,
    pub worktree: Option<&'a str>,
    pub edition: &'a str,
}

#[derive(Debug, Serialize)]
pub struct UpData<'a> {
    pub status: &'a str,
    pub worktree: Option<&'a str>,
    pub edition: &'a str,
    pub manifest_source: &'a str,
}

#[derive(Debug, Serialize)]
pub struct DoctorData<'a> {
    pub edition: &'a str,
    pub status: &'a str,
    pub engine: &'a str,
    pub version: Option<&'a str>,
    pub socket_path: Option<&'a str>,
    pub rootless: bool,
    pub arch: &'a str,
    pub os: &'a str,
    pub warnings: &'a [String],
}

#[derive(Debug, Serialize)]
pub struct InitData<'a> {
    pub manifest: &'a str,
    pub gitignore: &'a str,
    pub manifest_written: bool,
    pub gitignore_updated: bool,
}

pub fn render_json(command: &str, worktree: Option<&str>, edition: &str) -> String {
    let data = StubData {
        status: "stub",
        worktree,
        edition,
    };
    EtherCliResponse::success(command, None, data).to_json_line()
}

pub fn render_up_json(
    sandbox_id: &str,
    worktree: Option<&str>,
    edition: &str,
    manifest_source: &str,
) -> String {
    let data = UpData {
        status: "stub",
        worktree,
        edition,
        manifest_source,
    };
    EtherCliResponse::success("up", Some(sandbox_id.to_string()), data).to_json_line()
}

pub fn render_init_json(outcome: &InitOutcome) -> String {
    let data = InitData {
        manifest: ".ether.toml",
        gitignore: ".gitignore",
        manifest_written: outcome.manifest_written,
        gitignore_updated: outcome.gitignore_updated,
    };
    EtherCliResponse::success("init", None, data).to_json_line()
}

pub fn render_doctor_json(report: &RuntimeHealthReport, edition: &str) -> String {
    let data = DoctorData {
        edition,
        status: report.status.as_str(),
        engine: &report.engine,
        version: report.version.as_deref(),
        socket_path: report.socket_path.as_deref(),
        rootless: report.rootless,
        arch: &report.arch,
        os: &report.os,
        warnings: &report.warnings,
    };
    EtherCliResponse::success("doctor", None, data).to_json_line()
}

pub fn render_error_json(command: &str, sandbox_id: Option<&str>, error: &EtherCliError) -> String {
    EtherCliResponse::<serde_json::Value>::failure(
        command,
        sandbox_id.map(str::to_string),
        error.clone(),
    )
    .to_json_line()
}

pub fn render_human(command: &str, worktree: Option<&str>, edition: &str) -> String {
    let worktree = worktree.unwrap_or("none");
    format!("{command}: stub (edition {edition}, worktree {worktree})\n")
}

pub fn render_init_human(outcome: &InitOutcome) -> String {
    let manifest_state = if outcome.manifest_written {
        "written"
    } else {
        "unchanged"
    };
    let gitignore_state = if outcome.gitignore_updated {
        "updated"
    } else {
        "unchanged"
    };
    format!("init: .ether.toml {manifest_state}, .gitignore {gitignore_state}\n")
}

pub fn render_doctor_human(report: &RuntimeHealthReport, _edition: &str) -> String {
    let mut rendered = String::new();
    rendered.push_str(&format!("status: {}\n", report.status.as_str()));
    rendered.push_str(&format!("engine: {}\n", report.engine));
    rendered.push_str(&format!(
        "version: {}\n",
        report.version.as_deref().unwrap_or("none")
    ));
    rendered.push_str(&format!(
        "socket_path: {}\n",
        report.socket_path.as_deref().unwrap_or("none")
    ));
    rendered.push_str(&format!("rootless: {}\n", report.rootless));
    rendered.push_str(&format!("arch: {}\n", report.arch));
    rendered.push_str(&format!("os: {}\n", report.os));
    if report.warnings.is_empty() {
        rendered.push_str("warnings: none\n");
    } else {
        rendered.push_str("warnings:\n");
        for warning in &report.warnings {
            rendered.push_str(&format!("  - {warning}\n"));
        }
    }
    rendered
}
