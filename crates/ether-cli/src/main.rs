#![deny(unused_must_use)]

mod cli;
mod output;

use std::path::Path;
use std::process::ExitCode;

use clap::Parser;
use cli::{Cli, Command};
use ether_core::{
    api_gateway_id, build_edition, detect_container_runtime, manifest_secret_values,
    memcached_instance_identifier, ministack_endpoint_url, opensearch_domain_name,
    rds_instance_identifier, redis_instance_identifier, DownUseCase, EtherCliError, EtherError,
    FileManifestLoader, FileSandboxStateRepository, HttpMinistackClient, InitUseCase,
    JsonlSandboxEventSink, PruneScope, PruneUseCase, RuntimeHealthReport, RuntimeStatus,
    SandboxEnvBindings, SandboxId, StatusUseCase, SystemClock, SystemWorkspaceFiles, UpUseCase,
    DEFAULT_MINISTACK_PORT,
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
            let manifest = match FileManifestLoader::load_from_workspace(&cwd) {
                Ok(manifest) => manifest,
                Err(error) => {
                    let error = EtherCliError::from_domain(&error);
                    return emit_error(&cli, command, None, &error);
                }
            };
            let sandbox_id = match SandboxId::new(manifest.sandbox().name()) {
                Ok(id) => id,
                Err(error) => {
                    let error = EtherCliError::from_domain(&error);
                    return emit_error(&cli, command, None, &error);
                }
            };
            let manifest_source = if has_manifest_file(&cwd) {
                "file"
            } else {
                "zero-file-default"
            };
            let runtime = match detect_container_runtime() {
                Ok(Some(runtime)) => runtime,
                Ok(None) => {
                    let error = EtherError::Runtime(
                        "no supported container runtime endpoint detected".to_string(),
                    );
                    let error = EtherCliError::from_domain(&error);
                    return emit_error(&cli, command, Some(sandbox_id.as_str()), &error);
                }
                Err(error) => {
                    let error = EtherCliError::from_domain(&error);
                    return emit_error(&cli, command, Some(sandbox_id.as_str()), &error);
                }
            };
            let mut repository = FileSandboxStateRepository::new(&cwd);
            let mut events = JsonlSandboxEventSink::new(&cwd);
            let clock = SystemClock::new();
            let cloud = HttpMinistackClient::new();
            let result = UpUseCase::new(
                runtime.as_ref(),
                &mut repository,
                &mut events,
                &clock,
                &cloud,
            )
            .execute(&manifest)
            .await;
            match result {
                Ok(record) => {
                    let port = record.port.unwrap_or_else(|| manifest.ministack().port());
                    let bindings = match SandboxEnvBindings::for_ministack(record.id.as_str(), port)
                    {
                        Ok(bindings) => bindings,
                        Err(error) => {
                            let error = EtherCliError::from_domain(&error);
                            return emit_error(&cli, command, Some(sandbox_id.as_str()), &error);
                        }
                    };
                    let data = output::UpData::build(
                        &record,
                        &manifest,
                        &bindings,
                        cli.worktree.as_deref(),
                        edition,
                        manifest_source,
                    );
                    let rendered = if cli.json {
                        output::render_up_json(record.id.as_str(), &data)
                    } else {
                        output::render_up_human(&data)
                    };
                    print!("{rendered}");
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    let error = EtherCliError::from_domain(&error);
                    emit_error(&cli, command, Some(sandbox_id.as_str()), &error)
                }
            }
        }
        Command::Down => {
            let cwd = match current_dir() {
                Ok(cwd) => cwd,
                Err(error) => {
                    let error = EtherCliError::from_domain(&error);
                    return emit_error(&cli, command, None, &error);
                }
            };
            let manifest = match FileManifestLoader::load_from_workspace(&cwd) {
                Ok(manifest) => manifest,
                Err(error) => {
                    let error = EtherCliError::from_domain(&error);
                    return emit_error(&cli, command, None, &error);
                }
            };
            let id = match SandboxId::new(manifest.sandbox().name()) {
                Ok(id) => id,
                Err(error) => {
                    let error = EtherCliError::from_domain(&error);
                    return emit_error(&cli, command, None, &error);
                }
            };
            let runtime = match detect_container_runtime() {
                Ok(runtime) => runtime,
                Err(error) => {
                    let error = EtherCliError::from_domain(&error);
                    return emit_error(&cli, command, None, &error);
                }
            };
            let database_identifier = match manifest.services().postgres() {
                Some(postgres) if postgres.enabled() => {
                    match rds_instance_identifier(&id, postgres.instance_identifier()) {
                        Ok(identifier) => Some(identifier),
                        Err(error) => {
                            let error = EtherCliError::from_domain(&error);
                            return emit_error(&cli, command, None, &error);
                        }
                    }
                }
                _ => None,
            };
            let mut cache_identifiers = Vec::new();
            if let Some(redis) = manifest.services().redis() {
                if redis.enabled() {
                    match redis_instance_identifier(&id, redis.instance_identifier()) {
                        Ok(identifier) => cache_identifiers.push(identifier),
                        Err(error) => {
                            let error = EtherCliError::from_domain(&error);
                            return emit_error(&cli, command, None, &error);
                        }
                    }
                }
            }
            if let Some(memcached) = manifest.services().memcached() {
                if memcached.enabled() {
                    match memcached_instance_identifier(&id, memcached.instance_identifier()) {
                        Ok(identifier) => cache_identifiers.push(identifier),
                        Err(error) => {
                            let error = EtherCliError::from_domain(&error);
                            return emit_error(&cli, command, None, &error);
                        }
                    }
                }
            }
            let opensearch_domain = match manifest.services().opensearch() {
                Some(opensearch) if opensearch.enabled() => {
                    match opensearch_domain_name(&id, opensearch.domain_name()) {
                        Ok(domain_name) => Some(domain_name),
                        Err(error) => {
                            let error = EtherCliError::from_domain(&error);
                            return emit_error(&cli, command, None, &error);
                        }
                    }
                }
                _ => None,
            };
            let api_gateway_api = manifest
                .services()
                .api_gateway()
                .filter(|api_gateway| api_gateway.enabled())
                .map(|_| api_gateway_id(&id));
            let lambda_functions = manifest
                .services()
                .lambda()
                .filter(|lambda| lambda.enabled())
                .map(|lambda| {
                    lambda
                        .functions()
                        .iter()
                        .map(|function| function.name().to_string())
                        .collect()
                })
                .unwrap_or_default();
            let mut repository = FileSandboxStateRepository::new(&cwd);
            let mut events = JsonlSandboxEventSink::new(&cwd);
            let clock = SystemClock::new();
            let cloud = HttpMinistackClient::new();
            let secrets = manifest_secret_values(&manifest);
            let result = DownUseCase::new(runtime.as_deref(), &mut repository, &mut events, &clock)
                .with_cloud(&cloud)
                .with_db_instance(database_identifier)
                .with_cache_instances(cache_identifiers)
                .with_opensearch_domain(opensearch_domain)
                .with_api_gateway_api(api_gateway_api)
                .with_lambda_functions(lambda_functions)
                .with_secrets(secrets)
                .execute(&id)
                .await;
            match result {
                Ok(record) => {
                    let data = output::DownData::build(&record, cli.worktree.as_deref(), edition);
                    let rendered = if cli.json {
                        output::render_down_json(&data)
                    } else {
                        output::render_down_human(&data)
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
        Command::Status => {
            let cwd = match current_dir() {
                Ok(cwd) => cwd,
                Err(error) => {
                    let error = EtherCliError::from_domain(&error);
                    return emit_error(&cli, command, None, &error);
                }
            };
            let manifest = match FileManifestLoader::load_from_workspace(&cwd) {
                Ok(manifest) => manifest,
                Err(error) => {
                    let error = EtherCliError::from_domain(&error);
                    return emit_error(&cli, command, None, &error);
                }
            };
            let id = match SandboxId::new(manifest.sandbox().name()) {
                Ok(id) => id,
                Err(error) => {
                    let error = EtherCliError::from_domain(&error);
                    return emit_error(&cli, command, None, &error);
                }
            };
            let runtime = match detect_container_runtime() {
                Ok(runtime) => runtime,
                Err(error) => {
                    let error = EtherCliError::from_domain(&error);
                    return emit_error(&cli, command, None, &error);
                }
            };
            let mut repository = FileSandboxStateRepository::new(&cwd);
            let cloud = HttpMinistackClient::new();
            let clock = SystemClock::new();
            let result = StatusUseCase::new(runtime.as_deref(), &mut repository, &cloud, &clock)
                .execute(Some(&id))
                .await;
            match result {
                Ok(reports) => {
                    let Some(report) = reports.first() else {
                        let error =
                            EtherError::Runtime("status produced no sandbox report".to_string());
                        let error = EtherCliError::from_domain(&error);
                        return emit_error(&cli, command, None, &error);
                    };
                    let data = output::StatusData::build(report, cli.worktree.as_deref(), edition);
                    let rendered = if cli.json {
                        output::render_status_json(&data)
                    } else {
                        output::render_status_human(&data)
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
        Command::Prune { all: _, sandbox } => {
            let cwd = match current_dir() {
                Ok(cwd) => cwd,
                Err(error) => {
                    let error = EtherCliError::from_domain(&error);
                    return emit_error(&cli, command, None, &error);
                }
            };
            let scope = match sandbox {
                Some(raw) => match SandboxId::new(raw.clone()) {
                    Ok(id) => PruneScope::Sandbox(id),
                    Err(error) => {
                        let error = EtherCliError::from_domain(&error);
                        return emit_error(&cli, command, None, &error);
                    }
                },
                None => PruneScope::All,
            };
            let runtime = match detect_container_runtime() {
                Ok(runtime) => runtime,
                Err(error) => {
                    let error = EtherCliError::from_domain(&error);
                    return emit_error(&cli, command, None, &error);
                }
            };
            let cloud = HttpMinistackClient::new();
            let mut db_instances = Vec::new();
            let mut cache_instances = Vec::new();
            let mut opensearch_domains = Vec::new();
            let mut api_gateway_apis = Vec::new();
            let mut lambda_functions = Vec::new();
            let mut secrets = Vec::new();
            let endpoint_url = match FileManifestLoader::load_from_workspace(&cwd) {
                Ok(manifest) => {
                    secrets = manifest_secret_values(&manifest);
                    if let Some(postgres) = manifest.services().postgres() {
                        if postgres.enabled() {
                            if let Ok(id) = SandboxId::new(manifest.sandbox().name()) {
                                if let Ok(identifier) =
                                    rds_instance_identifier(&id, postgres.instance_identifier())
                                {
                                    db_instances.push(identifier);
                                }
                            }
                        }
                    }
                    if let Ok(id) = SandboxId::new(manifest.sandbox().name()) {
                        if let Some(redis) = manifest.services().redis() {
                            if redis.enabled() {
                                if let Ok(identifier) =
                                    redis_instance_identifier(&id, redis.instance_identifier())
                                {
                                    cache_instances.push(identifier);
                                }
                            }
                        }
                        if let Some(memcached) = manifest.services().memcached() {
                            if memcached.enabled() {
                                if let Ok(identifier) = memcached_instance_identifier(
                                    &id,
                                    memcached.instance_identifier(),
                                ) {
                                    cache_instances.push(identifier);
                                }
                            }
                        }
                        if let Some(opensearch) = manifest.services().opensearch() {
                            if opensearch.enabled() {
                                if let Ok(domain_name) =
                                    opensearch_domain_name(&id, opensearch.domain_name())
                                {
                                    opensearch_domains.push(domain_name);
                                }
                            }
                        }
                        if let Some(api_gateway) = manifest.services().api_gateway() {
                            if api_gateway.enabled() {
                                api_gateway_apis.push(api_gateway_id(&id));
                            }
                        }
                        if let Some(lambda) = manifest.services().lambda() {
                            if lambda.enabled() {
                                for function in lambda.functions() {
                                    lambda_functions.push(function.name().to_string());
                                }
                            }
                        }
                    }
                    ministack_endpoint_url(manifest.ministack().port())
                }
                Err(_) => ministack_endpoint_url(DEFAULT_MINISTACK_PORT),
            };
            let mut repository = FileSandboxStateRepository::new(&cwd);
            let mut events = JsonlSandboxEventSink::new(&cwd);
            let clock = SystemClock::new();
            let result =
                PruneUseCase::new(runtime.as_deref(), &mut repository, &mut events, &clock)
                    .with_cloud(&cloud)
                    .with_endpoint_url(endpoint_url)
                    .with_db_instances(db_instances)
                    .with_cache_instances(cache_instances)
                    .with_opensearch_domains(opensearch_domains)
                    .with_api_gateway_apis(api_gateway_apis)
                    .with_lambda_functions(lambda_functions)
                    .with_secrets(secrets)
                    .execute(scope)
                    .await;
            match result {
                Ok(report) => {
                    let data = output::PruneData::build(&report, cli.worktree.as_deref(), edition);
                    let rendered = if cli.json {
                        output::render_prune_json(&data)
                    } else {
                        output::render_prune_human(&data)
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
