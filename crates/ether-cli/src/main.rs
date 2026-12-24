mod cli;
mod output;

use std::path::Path;
use std::process::ExitCode;

use clap::Parser;
use cli::{Cli, Command};
use ether_core::{
    build_edition, EtherCliError, EtherError, FileManifestLoader, InitUseCase, RuntimeHealthReport,
    RuntimeStatus, SystemWorkspaceFiles,
};

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    let command = cli.command.name();
    let edition = build_edition().as_str();

    match &cli.command {
        Command::Doctor => {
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
                output::render_doctor_json(&health, edition)
            } else {
                output::render_doctor_human(&health, edition)
            };
            print!("{rendered}");
            ExitCode::SUCCESS
        }
        Command::Init { force } => {
            let cwd = match current_dir() {
                Ok(cwd) => cwd,
                Err(error) => {
                    let error = EtherCliError::from_domain(&error);
                    return emit_error(&cli, command, None, &error);
                }
            };
            let mut workspace = SystemWorkspaceFiles::new();
            let result = InitUseCase::new(&mut workspace).execute(&cwd, *force);
            match result {
                Ok(outcome) => {
                    let rendered = if cli.json {
                        output::render_init_json(&outcome)
                    } else {
                        output::render_init_human(&outcome)
                    };
                    print!("{rendered}");
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    let error = EtherCliError::from_domain(&error);
                    emit_error(&cli, command, None, &error)
                }
            }
        }
        Command::Up => {
            let cwd = match current_dir() {
                Ok(cwd) => cwd,
                Err(error) => {
                    let error = EtherCliError::from_domain(&error);
                    return emit_error(&cli, command, None, &error);
                }
            };
            match FileManifestLoader::load_from_workspace(&cwd) {
                Ok(manifest) => {
                    let sandbox_id = manifest.sandbox().name();
                    let manifest_source = if has_manifest_file(&cwd) {
                        "file"
                    } else {
                        "zero-file-default"
                    };
                    let rendered = if cli.json {
                        output::render_up_json(
                            sandbox_id,
                            cli.worktree.as_deref(),
                            edition,
                            manifest_source,
                        )
                    } else {
                        output::render_human(command, cli.worktree.as_deref(), edition)
                    };
                    print!("{rendered}");
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    let error = EtherCliError::from_domain(&error);
                    emit_error(&cli, command, None, &error)
                }
            }
        }
        _ => {
            let rendered = if cli.json {
                output::render_json(command, cli.worktree.as_deref(), edition)
            } else {
                output::render_human(command, cli.worktree.as_deref(), edition)
            };
            print!("{rendered}");
            ExitCode::SUCCESS
        }
    }
}

fn current_dir() -> Result<std::path::PathBuf, EtherError> {
    std::env::current_dir().map_err(|error| {
        EtherError::Workspace(format!("failed to resolve current directory: {error}"))
    })
}

fn has_manifest_file(root: &Path) -> bool {
    root.join(".ether.toml").exists()
}

fn emit_error(
    cli: &Cli,
    command: &str,
    sandbox_id: Option<&str>,
    error: &EtherCliError,
) -> ExitCode {
    if cli.json {
        print!("{}", output::render_error_json(command, sandbox_id, error));
    } else {
        eprintln!("error: {error}");
    }
    ExitCode::FAILURE
}
