# Ether Repository Review Standards

This repository adheres to strict hexagonal architecture, open-core, and deterministic-contract guidelines:

## 1. Hexagonal Architecture & Dependency Inversion

- **Layer Separation**:
  - `crates/ether-core/src/domain/`: Pure domain entities, value objects, lifecycle events, and error types. No serialization derives, no I/O, and no infrastructure imports.
  - `crates/ether-core/src/ports/`: Port traits (`ContainerRuntime`, `SandboxStateRepository`, `EventSink`). Depends only on `domain`.
  - `crates/ether-core/src/application/`: Use-case orchestrators that depend strictly on `domain` and `ports`. Zero `std::fs`, `std::net`, `std::process`, `tokio::fs`, `tokio::net`, or `serde` imports.
  - `crates/ether-core/src/infrastructure/`: Concrete adapters (manifest loader, JSONL event sink, Unix socket transport).
  - `crates/ether-cli/`: Presentation only. Parses arguments, renders output, and contains no business logic.
- **Fitness Verification**: Boundary invariants are enforced by `crates/ether-core/tests/architecture.rs`.

## 2. Open-Core Feature Discipline

- Both `ether-core` and `ether-cli` declare `default = ["oss"]`, `oss = []`, and `pro = []`.
- The CLI depends on `ether-core` with `default-features = false` and forwards `oss` and `pro`.
- `BuildEdition` is the single compile-time edition authority. `--features pro` must compile using only public, FOSS code and no private submodules.
- `ether-core` must never depend on `clap`, `ether-cli`, or private path dependencies.
- Resource naming and labels are single-source domain constants: containers `ether-sandbox-<id>-ministack`, networks `ether-net-<id>`, and managed labels `ether.managed=true`, `ether.sandbox=<id>`, `ether.role=ministack|network`. Prune re-derives sandbox ids from container names and must leave no `ether.managed=true` or legacy `codeloop-sandbox-*` / `ether-sandbox-*` orphans behind.

## 3. Pure-Rust Dependency Policy

- The dependency tree for `--workspace --all-features` must contain zero `openssl-sys` and no native TLS/C bindings.
- `http` is acceptable as a pure-Rust HTTP primitive; TLS or OpenSSL-backed HTTP clients are not.

## 4. Deterministic Output Contracts

- CLI `--json` output is one compact line with one trailing newline and fixed envelope field order: `ok`, `command`, `sandbox_id`, `timestamp`, `data`, `error`. `timestamp` is fixed to `null` in Phase 1 so output stays byte-identical across runs. No environment data or unordered maps. Successes emit `ok: true`, `error: null`; failures emit `ok: false`, `data: null`, and `error: { code, message }` with stable codes (e.g. `invalid_manifest`, `manifest_parse`, `manifest_read`, `workspace`). `sandbox_id` is `"ether"` (or the manifest sandbox name) for `up` and `null` for `doctor`, `init`, `down`, `status`, and `prune`.
- Command payloads are nested under `data`: `up` emits `status`, `worktree`, `edition`, `manifest_source` (`"file"` or `"zero-file-default"`), container/network names, `endpoint_url`, `port`, seeded resource lists, the six ordered `env` AWS keys (`AWS_ENDPOINT_URL`, `AWS_DEFAULT_REGION`, `AWS_REGION`, `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY`, `ETHER_SANDBOX_ID` with dummy `ether-local` credentials), then `image`, `nested` (`enabled`, `runtime_socket`, `full_image`, `image`, `docker_network`, `ministack_hostname`, `services`, `rds_base_port`, `elasticache_base_port`, `opensearch_base_port`, `opensearch_dataplane`, `opensearch_dashboards`, `lambda_executor`, `lambda_strict`, `elasticache_cluster_mode_real`, `ministack_rds_public_endpoint`), and `warnings`; `up` mounts `/var/run/docker.sock` (rootless Podman/Docker with private relabel `z`) and passes deterministic `DOCKER_HOST`, `DOCKER_NETWORK=ether-net-<sandbox>`, `MINISTACK_HOSTNAME`, `SERVICES`, and nested service port/flag env; `nested_containers = false` omits sockets and nested env, unsupported runtimes warn and fall back, invalid nested manifest values fail `invalid_manifest`, and missing/inaccessible sockets fail `runtime`/`socket_permission_denied`; `up` appends optional `services.postgres` after `warnings` and optional database env bindings after the six AWS keys (`DATABASE_URL` + `PGHOST`/`PGPORT`/`PGUSER`/`PGPASSWORD`/`PGDATABASE` for Postgres-family or `DATABASE_URL` + `MYSQL_HOST`/`MYSQL_TCP_PORT`/`MYSQL_USER`/`MYSQL_PASSWORD`/`MYSQL_DATABASE` for MySQL/MariaDB; local dummy `ether-local` credentials are emitted, custom passwords are `<redacted>` with `%3Credacted%3E` in `DATABASE_URL`, and secrets never appear in checkpoints/events); `status` emits `status`, `worktree`, `edition`, `sandbox_id`, container details, `health`, `uptime_seconds`, `ports`, `endpoint_url`, and optional `database`; `down` emits `status`, `worktree`, `edition`, `sandbox_id`, `container_name`, `network_name`, and optional `rds_instance`; `prune` emits `worktree`, `edition`, `removed_sandboxes`, `removed_networks`, and optional `removed_rds_instances`; `init` emits `{ manifest: ".ether.toml", gitignore: ".gitignore", manifest_written, gitignore_updated }`; `doctor` emits `edition`, `status` (`ok` / `degraded` / `unavailable`), `engine`, `version`, `socket_path`, `rootless`, `arch` (`x86_64` / `aarch64`), `os`, and `warnings`. Unavailable runtimes are valid diagnostics and still exit 0. Invalid manifests and no-runtime `up` failures return a failure envelope and exit non-zero.
- Sandbox states serialize as uppercase `DEFINED`, `RUNNING`, `DEGRADED`, `STOPPED`, and `FAILED` in `.ether/sandboxes/<id>.json` checkpoints; status is read-only for absent checkpoints and reconciles only previously persisted records.
- JSONL lifecycle events use fixed key order (`schema_version`, `sandbox_id`, `kind`, `timestamp`, `duration_ms`, `detail`), compact serialization, one trailing newline per event, ISO-8601 UTC millisecond timestamps, and supervision kinds `SANDBOX_INITIALIZED`, `IMAGE_VERIFIED`, `CONTAINER_STARTED`, `HEALTHCHECK_PASSED`, `SEED_COMPLETED`, `SANDBOX_STOPPED`, `SANDBOX_PRUNED`, and `SANDBOX_ERROR`. `.ether/sandboxes/<id>.events.jsonl` files are strictly append-only (including across prune) and every lifecycle transition appends one line with duration metadata.
- Prune and down invariants: `down` deletes any RDS instance via `DeleteDBInstance` while MiniStack is alive, verifies no nested RDS container remains, removes the active container and bridge network, marks the checkpoint database `deleted`, and persists a `STOPPED` checkpoint; `prune --all` deletes pending RDS instances, verifies nested RDS containers, reaps managed and legacy orphan containers/networks, removes checkpoints idempotently, reports `removed_rds_instances`, and emits `SANDBOX_PRUNED` per removed sandbox. RDS cleanup failures emit `SANDBOX_ERROR` with redacted detail, keep retryable checkpoints, and still clean up other sandboxes best-effort.
- Application call ordering (event emission, runtime calls, repository persistence) is pinned by recording fakes.

## 5. Testing & Verification

- 100% test pass rate under both default (`oss`) and `--features pro` builds.
- `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo test --workspace` are required quality gates.
- Workflows are validated with `rhysd/actionlint@v1.7.12`.
- Prefer unit/application tests with fakes over real OS side effects in Phase 1 stubs.
