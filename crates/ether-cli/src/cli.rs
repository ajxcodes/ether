use clap::{Parser, Subcommand};

#[derive(Debug, Parser)]
#[command(
    name = "ether",
    version,
    about = "Ether sandbox lifecycle CLI",
    after_help = "Phase 1 command surface: doctor, init, up, down, status, prune. Global flags --json and --worktree <ID> may appear before or after the subcommand."
)]
pub struct Cli {
    #[arg(long, global = true, help = "Emit deterministic JSON output")]
    pub json: bool,

    #[arg(
        long,
        global = true,
        value_name = "ID",
        value_parser = parse_worktree_id,
        help = "Target worktree identifier"
    )]
    pub worktree: Option<String>,

    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Report runtime capabilities and build edition
    Doctor,
    /// Scaffold a starter .ether.toml manifest and update .gitignore
    Init {
        /// Overwrite an existing .ether.toml
        #[arg(long)]
        force: bool,
    },
    /// Bring up a sandbox (Phase 1 stub)
    Up,
    /// Tear down a sandbox (Phase 1 stub)
    Down,
    /// Show sandbox status (Phase 1 stub)
    Status,
    /// Remove stale sandboxes (Phase 1 stub)
    Prune,
}

impl Command {
    pub const fn name(&self) -> &'static str {
        match self {
            Self::Doctor => "doctor",
            Self::Init { .. } => "init",
            Self::Up => "up",
            Self::Down => "down",
            Self::Status => "status",
            Self::Prune => "prune",
        }
    }
}

fn parse_worktree_id(value: &str) -> Result<String, String> {
    if value.trim().is_empty() {
        return Err("worktree id must not be empty".to_string());
    }
    Ok(value.to_string())
}
