mod cli;
mod output;

use clap::Parser;
use cli::{Cli, Command};
use ether_core::{build_edition, RuntimeHealthReport, RuntimeStatus};

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let cli = Cli::parse();
    let command = cli.command.name();
    let edition = build_edition().as_str();

    if matches!(&cli.command, Command::Doctor) {
        let health = ether_core::diagnose_runtime().await.unwrap_or_else(|_| {
            RuntimeHealthReport::new(
                RuntimeStatus::Unavailable,
                "none",
                None,
                None,
                false,
                std::env::consts::ARCH,
                std::env::consts::OS,
                vec!["container runtime diagnosis failed".to_string()],
            )
            .expect("fallback runtime health report must be valid")
        });
        let rendered = if cli.json {
            output::render_doctor_json(&health, cli.worktree.as_deref(), edition)
        } else {
            output::render_doctor_human(&health, edition)
        };
        print!("{rendered}");
        return;
    }

    let rendered = if cli.json {
        output::render_json(command, cli.worktree.as_deref(), edition)
    } else {
        output::render_human(command, cli.worktree.as_deref(), edition)
    };

    print!("{rendered}");
}
