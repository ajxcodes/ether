# Ether Architecture

This document describes the `ether` workspace layout, hexagonal layer rules,
lifecycle/event data flow, JSON contract ownership, and how `codedeck` embeds
`ether-core` in its `src-tauri` backend.

## Workspace Layout

- `crates/ether-core` — pure-Rust library crate containing the domain model,
  ports, application use cases, infrastructure adapters, and the stable JSON
  contract types. It performs no CLI parsing and emits no stdout/stderr.
- `crates/ether-cli` — the `ether` binary. It owns `clap` CLI parsing,
  `output.rs` presentation, and wiring of concrete infrastructure adapters
  into the `ether-core` use cases.

## Hexagonal Layers

`ether-core` is organized into five layers:

- `domain` — pure data types and validation rules (`EtherManifest`,
  `SandboxId`, `SandboxRecord`, `LifecycleEvent`, `EtherError`, naming and label
  helpers). No I/O, async runtime, serde, or outer-layer imports.
- `ports` — trait boundaries implemented by adapters: `ContainerRuntime`,
  `CloudProvisioner`, `EventSink`, `SandboxStateRepository`, `WorkspaceFiles`,
  and `Clock`.
- `application` — orchestration use cases that depend only on `domain` and
  `ports`: `DoctorUseCase`, `InitUseCase`, `UpUseCase`, `DownUseCase`,
  `StatusUseCase`, and `PruneUseCase`.
- `infrastructure` — concrete adapters: `FileManifestLoader`,
  `FileSandboxStateRepository`, `JsonlSandboxEventSink`, `HttpMinistackClient`,
  `SystemClock`, `SocketContainerRuntime`, socket detection, and the
  `diagnose_runtime` / `detect_container_runtime` entry points.
- `contract` — the deterministic JSON envelope (`EtherCliResponse`),
  `EtherCliError`, `SandboxEnvBindings`, and `DatabaseEnvBindings` with ordered
  `DATABASE_URL` plus `PG*` or `MYSQL_*` bindings and `<redacted>` custom
  password semantics.

Dependency and import rules:

- `domain` imports nothing from the crate's other layers and avoids `std::fs`,
  `std::net`, `std::process`, `std::env`, `serde`, `tokio`, and `async_trait`.
- `ports` depends only on `domain`.
- `application` depends only on `domain` and `ports`, and contains no `clap`,
  terminal output macros, filesystem, network, or `ether-cli` references.
- `contract` owns serialized envelope types and error-code mapping.
- `infrastructure` implements ports using pure-Rust I/O, `http`, `tokio`, and
  `serde_json`.
- `ether-core` has no dependency on `clap` or `ether-cli`.
- `crates/ether-core/tests/architecture.rs` enforces these import boundaries.

Feature flags and build constraints:

- `oss` is the default feature set on both `ether-core` and `ether-cli`.
- `pro` enables the open-core `pro` hook in `ether-core`.
- Both feature sets share the same lifecycle, event, and JSON contract.
- The workspace is pure Rust and must keep zero OpenSSL C dependencies;
  `scripts/check-no-openssl.sh` verifies both `oss` and `pro` resolution.

## Lifecycle and Event Data Flow

1. `ether-cli` parses flags and resolves the workspace root and manifest through
   `FileManifestLoader::load_from_workspace`.
2. `detect_container_runtime` / `diagnose_runtime` wrap `SocketDetector` and
   build a `SocketContainerRuntime`.
3. `UpUseCase` coordinates `ContainerRuntime::ensure_image`,
   `ensure_network`, `start_container`, `CloudProvisioner::wait_until_ready`,
   bucket/table seeding, optional RDS provisioning (`ensure_db_instance`,
   `wait_until_db_available`, endpoint resolution, `execute_db_sql` seed
   statements), `SandboxStateRepository::save`, and `EventSink::emit`.
4. `DownUseCase` deletes any RDS instance through `DeleteDBInstance`, verifies
   nested RDS containers are gone, stops/removes the container and network,
   marks the checkpoint database `deleted`, saves a `STOPPED` checkpoint, and
   emits `SANDBOX_STOPPED`.
5. `StatusUseCase` inspects the container, probes endpoint health, reconciles
   the checkpoint, describes the optional RDS instance (`available`, `missing`,
   `unknown`, or `deleted`) without failing status on describe errors, and
   emits no events.
6. `PruneUseCase` deletes pending RDS instances via `DeleteDBInstance`, removes
   managed/orphaned containers, nested RDS containers, networks, and
   checkpoints, reports `removed_rds_instances`, keeps the append-only event
   file, and emits `SANDBOX_PRUNED` per successful sandbox.

Event sink: `JsonlSandboxEventSink` appends one compact JSON object per line to
`.ether/sandboxes/<sandbox-id>.events.jsonl` with key order `schema_version`,
`sandbox_id`, `kind`, `timestamp`, `duration_ms`, `detail`. Event kinds are
`SANDBOX_INITIALIZED`, `IMAGE_VERIFIED`, `CONTAINER_STARTED`,
`HEALTHCHECK_PASSED`, `SEED_COMPLETED`, `SANDBOX_STOPPED`, `SANDBOX_PRUNED`,
and `SANDBOX_ERROR`.

State repository: `FileSandboxStateRepository` stores checkpoints at
`.ether/sandboxes/<sandbox-id>.json` with `schema_version = 1`, sandbox state,
container/network identifiers, endpoint and port, image, timestamps, and seeded
resource lists.

## RDS Database Provisioning

`[services.postgres]` is validated in the pure domain (`DatabaseEngine`,
`PostgresConfig`, `RdsProvisionRequest`, `RdsInstanceRecord`) and executed by
`HttpMinistackClient` over the local MiniStack RDS Query API using
form-encoded `CreateDBInstance`, `DescribeDBInstances`, `DeleteDBInstance`, and
`ExecuteStatement` requests with `Version=2014-10-31`. Provisioning is
idempotent: `describe_db_instance` runs first, and
`DBInstanceAlreadyExists` falls back to a describe. Endpoint resolution maps
container-internal engine ports to `RDS_BASE_PORT` on `127.0.0.1` by default
(Docker and rootless Podman host publishing with `DOCKER_NETWORK`) and honors
`MINISTACK_RDS_PUBLIC_ENDPOINT` when public endpoints are requested.
`init_sql` and `extensions = ["vector"]` (pgvector) require
`[cloud.ministack].full_image = true` and run via `ExecuteStatement` on the
full MiniStack image. Default local dummy credentials (`ether-local`) are
emitted for local use; custom passwords are redacted as `<redacted>` in JSON
and events and never written to checkpoints. Provisioning or seed failures
emit `SANDBOX_ERROR` with redacted detail, best-effort delete the RDS instance,
clean up the sandbox container/network, and persist a `FAILED` checkpoint.

## JSON Contract Ownership

`ether-core::contract` owns the serialized envelope type `EtherCliResponse`
with fixed field order `ok`, `command`, `sandbox_id`, `timestamp`, `data`,
`error`; `timestamp` is always `null`. `EtherCliError::from_domain` maps domain
errors to stable codes: `invalid_sandbox_id`, `invalid_manifest`,
`manifest_read`, `manifest_parse`, `runtime`, `state`, `event`, `socket`,
`port_conflict`, `socket_permission_denied`, `not_implemented`, and `workspace`.
`ether-cli` only owns per-command data DTOs (`output.rs`) and calls
`to_json_line()` so every consumer sees the same one-line envelope ending in
`\n`.

`ether-core` emits no stdout, stderr, or CLI presentation; presentation and
exit codes belong exclusively to `ether-cli` and embedding applications.

## `codedeck` `src-tauri` Integration

`codedeck`'s `src-tauri` backend can embed `ether-core` directly instead of
spawning the CLI. Add the crate with default features disabled and choose the
`oss` or `pro` feature:

```toml
[dependencies]
ether-core = { path = "../../ether/crates/ether-core", default-features = false, features = ["oss"] }
tokio = { version = "1", features = ["macros", "rt", "rt-multi-thread"] }
```

Use the same feature switch (`features = ["pro"]`) for pro builds. Public API
entry points include `EtherManifest`, `FileManifestLoader`,
`diagnose_runtime`, `detect_container_runtime`, `DoctorUseCase`, `UpUseCase`,
`DownUseCase`, `StatusUseCase`, `PruneUseCase`, `EtherCliResponse`,
`SandboxEnvBindings`, `DatabaseEnvBindings`, `FileSandboxStateRepository`,
`JsonlSandboxEventSink`, `HttpMinistackClient`, and `SystemClock`.

Example async wiring in a Tauri command or backend task:

```rust
use std::path::Path;

use ether_core::{
    detect_container_runtime, diagnose_runtime, DownUseCase, EtherManifest, FileManifestLoader,
    FileSandboxStateRepository, HttpMinistackClient, JsonlSandboxEventSink, PruneScope,
    PruneUseCase, SandboxEnvBindings, SandboxId, StatusUseCase, SystemClock, UpUseCase,
};

pub async fn sandbox_up(root: &Path) -> Result<SandboxEnvBindings, String> {
    let manifest: EtherManifest = FileManifestLoader::load_from_workspace(root)
        .map_err(|error| error.to_string())?;
    let runtime = detect_container_runtime()
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "no supported container runtime endpoint detected".to_string())?;
    let mut repository = FileSandboxStateRepository::new(root);
    let mut events = JsonlSandboxEventSink::new(root);
    let clock = SystemClock::new();
    let cloud = HttpMinistackClient::new();

    let record = UpUseCase::new(
        runtime.as_ref(),
        &mut repository,
        &mut events,
        &clock,
        &cloud,
    )
    .execute(&manifest)
    .await
    .map_err(|error| error.to_string())?;

    SandboxEnvBindings::for_ministack(
        record.id.as_str(),
        record.port.unwrap_or_else(|| manifest.ministack().port()),
    )
    .map_err(|error| error.to_string())
}

pub async fn sandbox_status(root: &Path) -> Result<String, String> {
    let manifest = FileManifestLoader::load_from_workspace(root)
        .map_err(|error| error.to_string())?;
    let id = SandboxId::new(manifest.sandbox().name()).map_err(|error| error.to_string())?;
    let runtime = detect_container_runtime().map_err(|error| error.to_string())?;
    let mut repository = FileSandboxStateRepository::new(root);
    let cloud = HttpMinistackClient::new();
    let clock = SystemClock::new();
    let reports = StatusUseCase::new(runtime.as_deref(), &mut repository, &cloud, &clock)
        .execute(Some(&id))
        .await
        .map_err(|error| error.to_string())?;
    Ok(reports
        .first()
        .map(|report| report.state.as_str().to_string())
        .unwrap_or_else(|| "STOPPED".to_string()))
}

pub async fn sandbox_down(root: &Path, id: &str) -> Result<(), String> {
    let id = SandboxId::new(id).map_err(|error| error.to_string())?;
    let runtime = detect_container_runtime().map_err(|error| error.to_string())?;
    let mut repository = FileSandboxStateRepository::new(root);
    let mut events = JsonlSandboxEventSink::new(root);
    let clock = SystemClock::new();
    DownUseCase::new(runtime.as_deref(), &mut repository, &mut events, &clock)
        .execute(&id)
        .await
        .map(|_| ())
        .map_err(|error| error.to_string())
}

pub async fn sandbox_prune(root: &Path) -> Result<(), String> {
    let runtime = detect_container_runtime().map_err(|error| error.to_string())?;
    let mut repository = FileSandboxStateRepository::new(root);
    let mut events = JsonlSandboxEventSink::new(root);
    let clock = SystemClock::new();
    PruneUseCase::new(runtime.as_deref(), &mut repository, &mut events, &clock)
        .execute(PruneScope::All)
        .await
        .map(|_| ())
        .map_err(|error| error.to_string())
}

pub async fn doctor_report() -> Result<String, String> {
    let health = diagnose_runtime().await.map_err(|error| error.to_string())?;
    Ok(health.status.as_str().to_string())
}
```

Render results in the Tauri/application layer. When reusing the CLI contract,
serialize `ether_core::EtherCliResponse` (success or failure) as the single
JSON line and let the frontend inspect `ok`, `data`, and `error.code`. The
`ether-core` crate itself never prints to stdout or stderr.

## Release and Versioning

- Workspace version is `0.1.0` in `Cargo.toml` `[workspace.package]`; both crates
  inherit it with `version.workspace = true` and `Cargo.lock` pins `ether-cli`
  and `ether-core` at `0.1.0`.
- `.codeloop/phases/phase-1.json` targets `0.1.0` with `tagPrefix = "v"` and
  `tagPolicy = "required"`, base branch `main`, collector branch
  `phase/1-core-scaffold`.
- `.github/workflows/ci.yml` runs `lint`, `test` (oss and pro), `smoke` (oss and
  pro), and `container-smoke`; the `tag` job runs on pushes to `main` after all
  four gates and uses `ajxcodes/auto-tag` with `default-bump: patch`,
  `package-json: 'false'`, and `create-release: 'true'` to publish `v0.1.0`.
