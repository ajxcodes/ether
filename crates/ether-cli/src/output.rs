use serde::Serialize;

#[derive(Debug, Serialize)]
pub struct JsonEnvelope<'a> {
    pub schema_version: u8,
    pub command: &'a str,
    pub worktree: Option<&'a str>,
    pub edition: &'a str,
    pub status: &'a str,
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
