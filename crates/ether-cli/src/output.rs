use ether_core::RuntimeHealthReport;
use serde::Serialize;

#[derive(Debug, Serialize)]
pub struct JsonEnvelope<'a> {
    pub schema_version: u8,
    pub command: &'a str,
    pub worktree: Option<&'a str>,
    pub edition: &'a str,
    pub status: &'a str,
}

#[derive(Debug, Serialize)]
pub struct DoctorJsonReport<'a> {
    pub schema_version: u8,
    pub command: &'a str,
    pub worktree: Option<&'a str>,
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

pub fn render_json(command: &str, worktree: Option<&str>, edition: &str) -> String {
    let envelope = JsonEnvelope {
        schema_version: 1,
        command,
        worktree,
        edition,
        status: "stub",
    };
    let mut rendered =
        serde_json::to_string(&envelope).expect("JSON envelope serialization cannot fail");
    rendered.push('\n');
    rendered
}

pub fn render_human(command: &str, worktree: Option<&str>, edition: &str) -> String {
    let worktree = worktree.unwrap_or("none");
    format!("{command}: stub (edition {edition}, worktree {worktree})\n")
}

pub fn render_doctor_json(
    report: &RuntimeHealthReport,
    worktree: Option<&str>,
    edition: &str,
) -> String {
    let rendered = DoctorJsonReport {
        schema_version: 1,
        command: "doctor",
        worktree,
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
    let mut rendered =
        serde_json::to_string(&rendered).expect("doctor JSON report serialization cannot fail");
    rendered.push('\n');
    rendered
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
