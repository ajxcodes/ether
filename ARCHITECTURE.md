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
   statements), optional ElastiCache provisioning (`ensure_cache_instance`,
   `wait_until_cache_available`, nested published-port discovery, endpoint
   resolution), `SandboxStateRepository::save`, and `EventSink::emit`.
4. `DownUseCase` deletes any RDS instance through `DeleteDBInstance` and any
   cache instances through `DeleteCacheCluster` or `DeleteReplicationGroup`,
   verifies nested RDS and `ministack-elasticache` containers are gone,
   stops/removes the container and network, marks checkpoint database/cache
   records `deleted`, saves a `STOPPED` checkpoint, and emits
   `SANDBOX_STOPPED`.
5. `StatusUseCase` inspects the container, probes endpoint health, reconciles
   the checkpoint, describes the optional RDS instance and optional Redis and
   Memcached cache records (`available`, `missing`, `unknown`, or `deleted`)
   without failing status on describe errors, and emits no events.
6. `PruneUseCase` deletes pending RDS instances via `DeleteDBInstance` and
   pending cache clusters/replication groups before runtime pruning, removes
   managed/orphaned containers, nested RDS and ElastiCache containers,
   networks, and checkpoints, reports `removed_rds_instances` and
   `removed_cache_instances`, keeps the append-only event file, and emits
   `SANDBOX_PRUNED` per successful sandbox.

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

## ElastiCache Redis/Valkey and Memcached Provisioning

`[services.redis]` and `[services.memcached]` are validated in the pure domain
(`CacheEngine`, `RedisConfig`, `MemcachedConfig`, `CacheProvisionRequest`,
`CacheInstanceRecord`, `CacheEndpoint`, `CacheStatusReport`) with no I/O or
serialization dependencies. Redis and Valkey support `engine` (`redis` default
or `valkey`), `engine_version` (`7.0.12` or `8.0`), `node_type`
(`cache.t3.micro` default), `port` (`6379` default), `auth_token`,
`transit_encryption_enabled`, `cluster_mode`, `num_node_groups` (`3..=500`,
default `3` only in cluster mode), and `replicas_per_node_group` (`0..=5`,
default `0` only in cluster mode). Memcached supports `engine_version`
(`1.6.17`), `node_type`, `port` (`11211`), `num_cache_nodes` (`1..=40`,
default `1`), and `instance_identifier`. Identifier overrides match
`^[a-z][a-z0-9-]{0,62}$`; defaults are `ether-<normalized-sandbox>-redis` and
`ether-<normalized-sandbox>-memcached` with deterministic FNV-1a suffixes when
longer than 63 characters. Both services require
`[cloud.ministack].nested_containers = true` and add `elasticache` to the
MiniStack `SERVICES` environment.

`HttpMinistackClient` (ElastiCache Query API `Version=2015-02-02`, form-encoded
POST to `/`) issues `CreateCacheCluster`, `DescribeCacheClusters`, and
`DeleteCacheCluster` for standalone Redis/Valkey and Memcached, and
`CreateReplicationGroup`, `DescribeReplicationGroups`, and
`DeleteReplicationGroup` when `cluster_mode = true`. Provisioning is idempotent:
describe runs first and `CacheClusterAlreadyExists` or
`ReplicationGroupAlreadyExists` falls back to describe; `wait_until_cache_available`
polls with bounded backoff until status `available` and required endpoints are
present. `ELASTICACHE_BASE_PORT` is always forwarded; `ELASTICACHE_CLUSTER_MODE_REAL=1`
is forwarded when `[cloud.ministack].elasticache_cluster_mode_real = true` or
`[services.redis].cluster_mode = true`, and `DOCKER_NETWORK=ether-net-<sandbox>`
is present whenever nested support is active. Endpoint resolution prefers
discovered nested-container published ports, maps standalone engine ports to
`ELASTICACHE_BASE_PORT` (Redis slot 0, Memcached next slot) on `127.0.0.1`,
and preserves MiniStack-reported node addresses for cluster mode with
`cluster_endpoints` and a configuration endpoint primary. Cluster mode requires
nested container support; unsupported nested fallback with enabled cache
services returns a clear `runtime` error naming `DOCKER_NETWORK` and cluster
mode instead of provisioning unreachable metadata.

Bindings and JSON: `RedisEnvBindings` emits `REDIS_URL`, `REDIS_HOST`,
`REDIS_PORT`, optional `REDIS_PASSWORD`, and optional `REDIS_TLS` (`rediss`
scheme when TLS is enabled); `MemcachedEnvBindings` emits
`MEMCACHED_SERVERS`, `MEMCACHED_HOST`, and `MEMCACHED_PORT`. `up --json` appends
`services.redis` (`engine`, `engine_version`, `node_type`,
`instance_identifier`, `host`, `port`, `cluster_mode`, `cluster_endpoints`,
`num_node_groups`, `replicas_per_node_group`, `auth_token_enabled`, optional
`auth_token`, `local_dummy_credentials`, `transit_encryption_enabled`, `status`,
`available`) and `services.memcached` (`engine`, `engine_version`, `node_type`,
`instance_identifier`, `host`, `port`, `num_cache_nodes`, `endpoints`, `status`,
`available`); `status --json` adds `redis` and `memcached` status objects;
`down --json` adds `redis_instance` and `memcached_instance`; `prune --json`
adds `removed_cache_instances`. Local TLS dummy credentials (`ether-local`) are
emitted verbatim; custom `auth_token` values are `<redacted>` in JSON, use the
percent-encoded `%3Credacted%3E` segment in `REDIS_URL`, are redacted from raw
and form-encoded error/event detail, and are never persisted in checkpoints
(which store only `auth_token_enabled`). Failed provisioning emits one
redacted `SANDBOX_ERROR`, best-effort deletes cache instances and nested
containers, removes the network, persists `FAILED` cache status, and never
emits `SEED_COMPLETED`; `down` and `prune` cleanup failures keep retryable
checkpoints and skip `SANDBOX_STOPPED`/`SANDBOX_PRUNED`.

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
`SandboxEnvBindings`, `DatabaseEnvBindings`, `RedisEnvBindings`,
`MemcachedEnvBindings`, `FileSandboxStateRepository`,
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

## Messaging Resource Flow

`domain::messaging` defines validated, canonically ordered `ResourcesConfig`
values (secrets, queues, topics, subscriptions, event buses, event rules, event
targets) and persisted `ResourcesRecord` values that never carry secret values.
`infrastructure::manifest` resolves `value_env` host variables while loading
`.ether.toml`; `contract::resource_environment_pairs` emits ordered
`ETHER_SECRET_*`, `ETHER_QUEUE_*`, `ETHER_TOPIC_*`, and `ETHER_EVENT_BUS_*`
bindings with local dummy secret exposure and `<redacted>` custom values.
`CloudProvisioner` exposes default `NotImplemented` ensure/delete methods for
each resource kind, and `HttpMinistackClient` implements them over the existing
pure-Rust HTTP exchange using Secrets Manager/EventBridge AWS JSON 1.1 and
SQS/SNS Query APIs.

`application::resources` provisions resources after cache seeding and before
`SEED_COMPLETED` (secrets, DLQ-first queues, topics, subscriptions, event buses,
rules, targets) and cleans them in exact reverse dependency order. `up` emits
`RESOURCES_PROVISIONED`, `down` emits `RESOURCES_CLEANED` before
`SANDBOX_STOPPED`, and `prune` cleans pending resources before runtime pruning
while reporting removed resource lists. Any provisioning or deletion failure
emits a redacted `SANDBOX_ERROR` and keeps checkpoints retryable; no secret
value is ever persisted or emitted beyond the explicit local dummy
`ether-local` binding.

## ECS Provisioning Flow

`domain::ecs` defines validated `EcsConfig` values (cluster name, subnets,
security groups, sorted task definitions with ordered container definitions,
ports, env/secrets maps, flags, and health-check metadata), deterministic
`ecs_cluster_name` plus default subnet/security-group identifiers, request and
instance types, and persisted `EcsRecord` records (`cluster`,
`task_definitions`, `services`, `tasks`, containers, ports) with canonical
ordering and compact `event_detail_json`. `services.ecs` is optional and
`enabled = false` leaves existing behavior unchanged; ECS requires
`[cloud.ministack].nested_containers = true` and automatically adds `ecs` to
`SERVICES`. `domain::manifest` exposes `ServicesConfig::with_ecs` and
`ecs()`, `infrastructure::manifest` maps nested `[services.ecs]` DTOs and
validates secret references against `[[secrets]]`, and `contract::
ecs_environment_pairs` emits ordered `ECS_CLUSTER`, `ECS_CLUSTER_ARN`,
`ECS_TASK_DEFINITION_<KEY>`, service/task/URL bindings with no container env or
secret values.

`ports::CloudProvisioner` adds default `NotImplemented` ECS ensure/wait/stop/
delete methods. `HttpMinistackClient` implements them over AWS JSON 1.1 with
`X-Amz-Target: AmazonEC2ContainerServiceV20141113.<Action>` using
`DescribeClusters`/`CreateCluster`/`DeleteCluster`,
`DescribeTaskDefinition`/`RegisterTaskDefinition`/`DeregisterTaskDefinition`,
`RunTask`, `DescribeTasks`, `CreateService`/`DescribeServices`/`UpdateService`/
`DeleteService`, `ListTasks`, and `StopTask`; task definitions send secrets as
`valueFrom` ARNs, bridge port mappings include `hostPort`, `awsvpc` omits it,
and `networkConfiguration.awsvpcConfiguration` carries configured subnets,
security groups, and `assignPublicIp = "DISABLED"`. Task waits poll their state
boundedly and fail fast on stopped or unhealthy tasks; service waits fail fast
on stopped service tasks, failed deployments, or inactive services.

`application::ecs` provisions cluster, task definitions, RunTask or service
launches, and waits for running tasks after resources and before
`SEED_COMPLETED`, emitting `ECS_PROVISIONED`; failures and `down`/`prune` clean
services, tasks, task definitions, and cluster in reverse dependency order via
`StopTask`, `DeleteService` with `force: true`, `DeregisterTaskDefinition`, and
`DeleteCluster`, tolerating missing resources. Cleanup also sweeps MiniStack
task containers by `ministack-ecs-` task prefix, `com.amazonaws.ecs.task-arn`,
and `ministack`/`ministack.instance` labels before network removal so failed
launches leave zero orphans; `ECS_CLEANED` is emitted before
`RESOURCES_CLEANED` and `SANDBOX_STOPPED`, `status` passes ECS metadata through
without extra cloud calls, and `prune` reports sorted `removed_ecs_clusters`,
`removed_ecs_services`, `removed_ecs_tasks`, and
`removed_ecs_task_definitions` while keeping failed checkpoints retryable.

## OpenSearch, Lambda Docker, and API Gateway v2 Flow

`domain::opensearch`, `domain::lambda`, and `domain::api_gateway` are pure
validated configuration/request/instance/record modules. OpenSearch chooses
deterministic domain names (`ether-<sandbox>-search`, truncated with an FNV-1a
suffix) and validates engine version, instance type/count, and dashboards;
Lambda builds deterministic stored ZIP archives in pure Rust with CRC32 and
validates inline, zip bytes, or image sources plus runtime, handler, memory,
timeout, env keys, and sorted unique names; API Gateway validates route keys,
Lambda/URI integration exclusivity, integration types, payload formats, sorted
routes, deterministic 8-hex `api_gateway_id` values, and Lambda references.

`infrastructure::manifest` maps `[services.opensearch]`,
`[services.api_gateway]`, and `[services.lambda]`, resolves `zip_path` relative
to the manifest root, and validates API Gateway Lambda references.
`CloudProvisioner` adds default `NotImplemented` OpenSearch
(`CreateDomain`/`DescribeDomain`/`DeleteDomain`), API Gateway v2
(`CreateApi`/`CreateIntegration`/`CreateRoute`/`CreateStage`/deployments with
`ms-custom-id`), and Lambda (`CreateFunction`/`Invoke`/`DeleteFunction`) methods
implemented by `HttpMinistackClient` over REST-JSON, including base64 ZIP
uploads, header-aware `LambdaInvokeResult`, readiness polling, `_cluster/health`
checks, and idempotent not-found deletes. Lambda env values are redacted from
error detail and never serialized to checkpoints, events, or JSON output.

`application::up` requires nested containers for OpenSearch and Lambda,
auto-adds `opensearch`, `lambda`, and `apigateway` services, sets effective
`OPENSEARCH_DATAPLANE`, `OPENSEARCH_DASHBOARDS`, `OPENSEARCH_DASHBOARDS_BASE_PORT`,
`LAMBDA_EXECUTOR`, and `LAMBDA_STRICT` env knobs, and provisions in order
OpenSearch `OPENSEARCH_PROVISIONED`, Lambda `LAMBDA_PROVISIONED`, API Gateway
`API_GATEWAY_PROVISIONED` before `SEED_COMPLETED`. `down`/`prune` clean API
Gateway, Lambda, and OpenSearch in reverse order with container sweeps, emit
`API_GATEWAY_CLEANED`, `LAMBDA_CLEANED`, and `OPENSEARCH_CLEANED`, and report
`removed_opensearch_domains`, `removed_api_gateway_apis`, and
`removed_lambda_functions`. `status` reconciles OpenSearch tolerantly and passes
API Gateway/Lambda metadata through; checkpoints store service mesh records
without Lambda env values or ZIP bytes.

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
