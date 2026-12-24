mod cli;
mod output;

use clap::Parser;
use cli::Cli;
use ether_core::build_edition;

fn main() {
    let cli = Cli::parse();
    let command = cli.command.name();
    let edition = build_edition().as_str();

    let rendered = if cli.json {
        output::render_json(command, cli.worktree.as_deref(), edition)
    } else {
        output::render_human(command, cli.worktree.as_deref(), edition)
    };

    print!("{rendered}");
}
