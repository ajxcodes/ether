# Ether

Ether is a declarative local cloud sandbox CLI and pure-Rust core crate. Phase 1.5
provides a deterministic six-command lifecycle (`doctor`, `init`, `up`, `down`,
`status`, `prune`) for a single MiniStack sandbox with AWS-compatible S3,
DynamoDB, SQS, SNS, EventBridge, Lambda, real RDS Postgres/MySQL (plus pgvector),
ElastiCache Redis/Valkey/Memcached, ECS task containers, OpenSearch dataplane,
and API Gateway v2 Lambda proxy routes, append-only JSONL lifecycle events with
centralized redaction, and a stable JSON envelope contract for `codeloop` (#100)
and `codedeck` (#18).

Current version: **0.1.5**.

## Quickstart

Build the workspace and run the full Phase 1.5 lifecycle from a project directory.
Docker (`/var/run/docker.sock`) or rootless Podman (`/run/user/$UID/podman/podman.sock`)
is required for nested service containers; rootless Podman mounts the detected
socket at `/var/run/docker.sock` with `:z` relabeling, and `DOCKER_HOST`
selects an explicit socket. `ETHER_CONTAINER_SOCKET` and `DOCKER_HOST`
participate in endpoint detection.

```bash
cargo build --workspace
ether init --json
ether doctor --json
ether up --json
# Export the AWS bindings printed in data.env:
#   AWS_ENDPOINT_URL, AWS_DEFAULT_REGION, AWS_REGION,
#   AWS_ACCESS_KEY_ID, AWS_SECRET_ACCESS_KEY, ETHER_SANDBOX_ID
export AWS_ENDPOINT_URL="http://localhost:4566"
export AWS_DEFAULT_REGION="us-east-1"
export AWS_REGION="us-east-1"
export AWS_ACCESS_KEY_ID="ether-local"
export AWS_SECRET_ACCESS_KEY="ether-local"
export ETHER_SANDBOX_ID="ether"
aws --endpoint-url "$AWS_ENDPOINT_URL" s3 mb s3://smoke-bucket
printf 'ether-e2e-payload' > object.txt
aws --endpoint-url "$AWS_ENDPOINT_URL" s3api put-object \
  --bucket smoke-bucket --key e2e/object.txt --body object.txt
aws --endpoint-url "$AWS_ENDPOINT_URL" s3api get-object \
  --bucket smoke-bucket --key e2e/object.txt object.out
cmp object.txt object.out
ether status --json
ether down --json
ether prune --all --json
```

The tracked fullstack smoke fixture uses the same `ether up --json` env bindings
end-to-end (Postgres migrations, Redis/Memcached, Secrets Manager, S3, SQS/SNS/
EventBridge, OpenSearch, API Gateway v2/Lambda, ECS) and is run by
`scripts/smoke-fullstack.sh`; `scripts/smoke-cleanup-recovery.sh` covers failed
`up`, externally killed nested containers, and MiniStack crashes while preserving
unrelated user containers, networks, and volumes. Codeloop smoke-hook guidance is
in `docs/codeloop-smoke-hooks.md`.

The default sandbox id is `"ether"`. To exercise the issue-mandated
`.ether/sandboxes/default.events.jsonl` path, set `name = "default"` in the
`[sandbox]` section of `.ether.toml` before `ether up --json`; the live
container smoke script does this explicitly.

## CLI Reference

All commands accept the global flags anywhere on the command line:

- `--json` — emit the deterministic JSON envelope instead of human text.
- `--worktree <ID>` — attach a worktree identifier to `up`, `status`, `down`,
  and `prune` output; accepted before or after the subcommand.

Commands:

| Command | Flags | Behavior |
| --- | --- | --- |
| `doctor` | none (plus global flags) | Detect the container runtime endpoint and report health, engine, version, socket path, rootless mode, arch, OS, and remediation warnings. |
| `init` | `--force` | Write a starter `.ether.toml` and add `.ether/` to `.gitignore`. Without `--force`, an existing `.ether.toml` is left unchanged. |
| `up` | none (plus global flags) | Ensure the MiniStack image and network, start the sandbox container, wait for health, seed buckets/tables, record events, and print AWS environment bindings. |
| `down` | none (plus global flags) | Delete cloud resources in reverse dependency order, sweep nested containers/networks/volumes, verify reaper cleanup, stop/remove the sandbox container and bridge network, save a `STOPPED` checkpoint, and emit `SANDBOX_STOPPED`. |
| `status` | none (plus global flags) | Reconcile the checkpoint with runtime inspection and endpoint health, reporting state, container details, health, uptime, ports, and endpoint URL. |
| `prune` | `--all`, `--sandbox <ID>` | Remove managed/orphaned sandbox containers, networks, volumes, cloud resources, and checkpoints, verify nested cleanup, and emit `SANDBOX_PRUNED` for each removed sandbox. `--all` prunes every sandbox; `--sandbox <ID>` scopes removal to one sandbox id without touching unrelated user resources. |

## Deterministic JSON Contract

`--json` writes exactly one compact JSON line ending in `\n` to stdout. The
top-level envelope field order is fixed:

1. `ok` — boolean success indicator.
2. `command` — one of `doctor`, `init`, `up`, `down`, `status`, `prune`.
3. `sandbox_id` — resolved sandbox id where known (for example `up`), else `null`.
4. `timestamp` — always `null` for deterministic output.
5. `data` — command-specific payload, or `null` on failure.
6. `error` — `null` on success, or `{ "code", "message" }` on failure.

Stable `error.code` values are `invalid_sandbox_id`, `invalid_manifest`,
`manifest_read`, `manifest_parse`, `runtime`, `state`, `event`, `socket`,
`port_conflict`, `socket_permission_denied`, `not_implemented`, and `workspace`.
Failures exit non-zero while still printing the JSON envelope to stdout.

### `doctor --json`

Example envelope with all `doctor` data fields (`edition`, `status`, `engine`,
`version`, `socket_path`, `rootless`, `arch`, `os`, `warnings`):

```json
{"ok":true,"command":"doctor","sandbox_id":null,"timestamp":null,"data":{"edition":"oss","status":"ok","engine":"docker","version":"27.0.1","socket_path":"/var/run/docker.sock","rootless":false,"arch":"x86_64","os":"linux","warnings":[]},"error":null}
```

### `init --json`

Example envelope with all `init` data fields (`manifest`, `gitignore`,
`manifest_written`, `gitignore_updated`):

```json
{"ok":true,"command":"init","sandbox_id":null,"timestamp":null,"data":{"manifest":".ether.toml","gitignore":".gitignore","manifest_written":true,"gitignore_updated":true},"error":null}
```

### `up --json`

Example envelope with all `up` data fields (`status`, `worktree`, `edition`,
`manifest_source`, `container_id`, `container_name`, `network_name`,
`endpoint_url`, `port`, `seeded_buckets`, `seeded_tables`, `env`, `image`,
`nested`, `warnings`, and optional `services` appended last only when a service
record exists (`postgres`, `redis`, and `memcached` in that fixed key order).
The `env` object key order starts with `AWS_ENDPOINT_URL`,
`AWS_DEFAULT_REGION`, `AWS_REGION`, `AWS_ACCESS_KEY_ID`,
`AWS_SECRET_ACCESS_KEY`, `ETHER_SANDBOX_ID`; when a database is provisioned it
appends `DATABASE_URL`, `PGHOST`, `PGPORT`, `PGUSER`, `PGPASSWORD`,
`PGDATABASE` for Postgres/Aurora PostgreSQL or `DATABASE_URL`, `MYSQL_HOST`,
`MYSQL_TCP_PORT`, `MYSQL_USER`, `MYSQL_PASSWORD`, `MYSQL_DATABASE` for
MySQL/MariaDB; then Redis/Valkey appends `REDIS_URL`, `REDIS_HOST`,
`REDIS_PORT` and optionally `REDIS_PASSWORD` and `REDIS_TLS`; then Memcached
appends `MEMCACHED_SERVERS`, `MEMCACHED_HOST`, `MEMCACHED_PORT`. The `nested` object key order is `enabled`,
`runtime_socket`, `full_image`, `image`, `docker_network`, `ministack_hostname`,
`services`, `rds_base_port`, `elasticache_base_port`, `opensearch_base_port`,
`opensearch_dataplane`, `opensearch_dashboards`, `lambda_executor`,
`lambda_strict`, `elasticache_cluster_mode_real`,
`ministack_rds_public_endpoint`:

```json
{"ok":true,"command":"up","sandbox_id":"ether","timestamp":null,"data":{"status":"RUNNING","worktree":null,"edition":"oss","manifest_source":"file","container_id":"ctr-123","container_name":"ether-sandbox-ether-ministack","network_name":"ether-net-ether","endpoint_url":"http://localhost:4566","port":4566,"seeded_buckets":["smoke-bucket"],"seeded_tables":["smoke-table"],"env":{"AWS_ENDPOINT_URL":"http://localhost:4566","AWS_DEFAULT_REGION":"us-east-1","AWS_REGION":"us-east-1","AWS_ACCESS_KEY_ID":"ether-local","AWS_SECRET_ACCESS_KEY":"ether-local","ETHER_SANDBOX_ID":"ether"},"image":"ministackorg/ministack:latest","nested":{"enabled":true,"runtime_socket":"/var/run/docker.sock","full_image":false,"image":"ministackorg/ministack:latest","docker_network":"ether-net-ether","ministack_hostname":"ether","services":"s3,dynamodb,sqs,eventbridge,lambda","rds_base_port":15432,"elasticache_base_port":16379,"opensearch_base_port":14571,"opensearch_dashboards_base_port":15601,"opensearch_dataplane":false,"opensearch_dashboards":false,"lambda_executor":"local","lambda_strict":false,"elasticache_cluster_mode_real":false,"ministack_rds_public_endpoint":false},"warnings":[]},"error":null}
```

With `[services.postgres] enabled = true` the `up --json` payload additionally
contains `services.postgres` in fixed key order `engine`, `engine_version`,
`instance_class`, `allocated_storage`, `instance_identifier`, `host`, `port`,
`database`, `user`, `password`, `local_dummy_credentials`, `status`,
`available`, `extensions`, `init_sql_applied`. Local dummy credentials expose
`password: "ether-local"` and a directly usable `DATABASE_URL`; a custom
password is emitted as `<redacted>`, its env binding is `<redacted>`, and its
URL password segment is percent-encoded `%3Credacted%3E`. Example:

```json
{"ok":true,"command":"up","sandbox_id":"ether","timestamp":null,"data":{"status":"RUNNING","worktree":null,"edition":"oss","manifest_source":"file","container_id":"ctr-123","container_name":"ether-sandbox-ether-ministack","network_name":"ether-net-ether","endpoint_url":"http://localhost:4566","port":4566,"seeded_buckets":[],"seeded_tables":[],"env":{"AWS_ENDPOINT_URL":"http://localhost:4566","AWS_DEFAULT_REGION":"us-east-1","AWS_REGION":"us-east-1","AWS_ACCESS_KEY_ID":"ether-local","AWS_SECRET_ACCESS_KEY":"ether-local","ETHER_SANDBOX_ID":"ether","DATABASE_URL":"postgres://ether:ether-local@127.0.0.1:15532/ether","PGHOST":"127.0.0.1","PGPORT":"15532","PGUSER":"ether","PGPASSWORD":"ether-local","PGDATABASE":"ether"},"image":"ministackorg/ministack:latest","nested":{"enabled":true,"runtime_socket":"/var/run/docker.sock","full_image":false,"image":"ministackorg/ministack:latest","docker_network":"ether-net-ether","ministack_hostname":"ether","services":"s3,dynamodb,sqs,eventbridge,lambda","rds_base_port":15532,"elasticache_base_port":16379,"opensearch_base_port":14571,"opensearch_dashboards_base_port":15601,"opensearch_dataplane":false,"opensearch_dashboards":false,"lambda_executor":"local","lambda_strict":false,"elasticache_cluster_mode_real":false,"ministack_rds_public_endpoint":false},"warnings":[],"services":{"postgres":{"engine":"postgres","engine_version":"16","instance_class":"db.t3.micro","allocated_storage":20,"instance_identifier":"ether-ether-postgres","host":"127.0.0.1","port":15532,"database":"ether","user":"ether","password":"ether-local","local_dummy_credentials":true,"status":"available","available":true,"extensions":[],"init_sql_applied":false}}},"error":null}
```

With `[services.redis]` enabled, `up --json` appends `services.redis` with fixed
field order `engine`, `engine_version`, `node_type`, `instance_identifier`,
`host`, `port`, `cluster_mode`, `cluster_endpoints`, `num_node_groups`,
`replicas_per_node_group`, `auth_token_enabled`, optional `auth_token`,
`local_dummy_credentials`, `transit_encryption_enabled`, `status`, `available`.
The local dummy token `ether-local` is emitted for TLS without a custom token;
a custom `auth_token` is emitted as `<redacted>` and its `REDIS_URL` uses the
percent-encoded `%3Credacted%3E` password segment. With
`[services.memcached]` enabled, `up --json` appends `services.memcached` with
fixed field order `engine`, `engine_version`, `node_type`,
`instance_identifier`, `host`, `port`, `num_cache_nodes`, `endpoints`,
`status`, `available`.

### `status --json`

Example envelope with all `status` data fields (`status`, `worktree`,
`edition`, `sandbox_id`, `container_id`, `container_name`, `container_running`,
`container_state`, `health`, `uptime_seconds`, `ports` entries with
`container_port` and `host_port`, `endpoint_url`):

```json
{"ok":true,"command":"status","sandbox_id":null,"timestamp":null,"data":{"status":"RUNNING","worktree":null,"edition":"oss","sandbox_id":"ether","container_id":"ctr-123","container_name":"ether-sandbox-ether-ministack","container_running":true,"container_state":"running","health":"ok","uptime_seconds":12,"ports":[{"container_port":4566,"host_port":4566}],"endpoint_url":"http://localhost:4566"},"error":null}
```

When the checkpoint stores a database record, `status --json` appends optional
`data.database` with `engine`, `engine_version`, `instance_class`,
`allocated_storage`, `instance_identifier`, `host`, `port`, `database`, `user`,
`status` (`available`, `missing`, `unknown`, or `deleted`), and `available`.
When cache records exist, `status --json` appends optional `data.redis` and
`data.memcached` after `database`; Redis reports `cluster_mode`,
`cluster_endpoints`, `num_node_groups`, `replicas_per_node_group`,
`auth_token_enabled`, and `transit_encryption_enabled`, Memcached reports
`num_cache_nodes` and `endpoints`, and neither exposes secrets. Workspaces
without cache services omit these keys and keep the byte-identical shape above.

### `down --json`

Example envelope with all `down` data fields (`status`, `worktree`, `edition`,
`sandbox_id`, `container_name`, `network_name`):

```json
{"ok":true,"command":"down","sandbox_id":null,"timestamp":null,"data":{"status":"STOPPED","worktree":null,"edition":"oss","sandbox_id":"ether","container_name":"ether-sandbox-ether-ministack","network_name":"ether-net-ether"},"error":null}
```

When a database record is present, `down --json` appends optional
`data.rds_instance` with the deleted RDS instance identifier; the checkpoint
`database.status` becomes `deleted`. Cache records append optional
`redis_instance` and `memcached_instance` after `rds_instance` and mark their
checkpoint records `deleted`. Cleanup order is deterministic: cloud API deletes
first (API Gateway, Lambda, OpenSearch, ECS, resources, cache, database), then a
runtime sweep of nested containers, the sandbox container stop/remove, network
removal, post-MiniStack-stop verification (including reaper leftovers and
externally killed nested containers), and finally owned volume sweep/verification.
Nested cleanup only touches resources owned by the sandbox (`ministack.instance=
<id>:4566`, `ether.managed=true` + `ether.sandbox=<id>`, or exact sandbox ids/
names), so another sandbox or unrelated user containers/networks/volumes are
never deleted. If the MiniStack container is missing or stopped and the runtime
sweep verifies no owned nested resources remain, unreachable cloud delete APIs
are treated as already cleaned and `down` proceeds to `STOPPED`; if MiniStack is
still reachable and a cloud delete fails, runtime cleanup still runs, events use
`SANDBOX_ERROR`, the checkpoint stays retryable, and `SANDBOX_STOPPED` is
skipped. Cleanup events are emitted in reverse service order
(`API_GATEWAY_CLEANED`, `LAMBDA_CLEANED`, `OPENSEARCH_CLEANED`, `ECS_CLEANED`,
`RESOURCES_CLEANED`, optional `CACHE_CLEANED`, `DATABASE_CLEANED`), then
`NESTED_CLEANUP_VERIFIED`, then `SANDBOX_STOPPED`; no-service workspaces keep
the plain `SANDBOX_STOPPED`-only sequence.

### `prune --json`

Example envelope with all `prune` data fields (`worktree`, `edition`,
`removed_sandboxes`, `removed_networks`):

```json
{"ok":true,"command":"prune","sandbox_id":null,"timestamp":null,"data":{"worktree":null,"edition":"oss","removed_sandboxes":["ether"],"removed_networks":["ether-net-ether"]},"error":null}
```

When RDS instances were cleaned up, `prune --all --json` appends optional
`data.removed_rds_instances` after `removed_networks`; cache cleanup appends
optional `data.removed_cache_instances` after `removed_rds_instances`. Both keys
are omitted when empty so no-service workspaces keep the shape above. Pending
cache clusters and replication groups are deleted before runtime pruning,
already-deleted records still verify and remove nested ElastiCache containers,
and cleanup failures emit `SANDBOX_ERROR` while keeping retryable checkpoints.

### Error envelope

Example failure envelope:

```json
{"ok":false,"command":"up","sandbox_id":"ether","timestamp":null,"data":null,"error":{"code":"invalid_manifest","message":"[cloud.ministack].port must be in range 1..=65535 (got 70000)"}}
```

## `.ether.toml` Configuration Reference

`ether` reads a single `.ether.toml` manifest at the workspace root. If the file
is absent, `ether` uses the zero-file default blueprint: `[sandbox].name =
"ether"`, `airgap = false`, `startup_timeout_ms = 15000`, MiniStack enabled at
port `4566` with image `ministackorg/ministack:latest` and services
`["s3", "dynamodb", "sqs", "eventbridge", "lambda"]`.

### Default manifest example

```toml
[sandbox]
name = "ether"
airgap = false
startup_timeout_ms = 15000

[cloud.ministack]
enabled = true
image = "ministackorg/ministack:latest"
port = 4566
full_image = false
services = ["s3", "dynamodb", "sqs", "eventbridge", "lambda"]
nested_containers = true
rds_base_port = 15432
elasticache_base_port = 16379
opensearch_base_port = 14571
opensearch_dashboards_base_port = 15601
opensearch_dataplane = false
opensearch_dashboards = false
lambda_executor = "local"
lambda_strict = false
elasticache_cluster_mode_real = false
ministack_rds_public_endpoint = false
init_buckets = []
init_tables = []
```

Sections and fields:

- `[sandbox]`
  - `name` (string, required): sandbox id used in container names
    (`ether-sandbox-<id>-ministack`), network names (`ether-net-<id>`), and
    state/event paths. Default: `"ether"`.
  - `airgap` (boolean, default `false`): reserved airgap toggle.
  - `startup_timeout_ms` (integer > 0, default `15000`): healthcheck wait budget
    in milliseconds.
- `[cloud.ministack]`
  - `enabled` (boolean, default `true`): MiniStack provisioning toggle.
  - `image` (string, default `"ministackorg/ministack:latest"`): container image.
  - `port` (integer, default `4566`): host port in `1..=65535`.
  - `full_image` (boolean, default `false`): selects the full MiniStack image
    (`ministackorg/ministack:full`) when the resolved image is the default
    `ministackorg/ministack:latest`; an explicit custom `image` is preserved.
  - `services` (array of strings, default
    `["s3", "dynamodb", "sqs", "eventbridge", "lambda"]`): enabled service names.
  - `nested_containers` (boolean, default `true`): mounts the active container
    runtime socket into MiniStack and enables nested-container environment; set
    `false` to start MiniStack without a mounted socket.
  - `rds_base_port` (integer, default `15432`), `elasticache_base_port`
    (integer, default `16379`), `opensearch_base_port` (integer, default
    `14571`): distinct nested service base ports in `1..=65535`.
  - `opensearch_dataplane` (boolean, default `false`) and
    `opensearch_dashboards` (boolean, default `false`); dashboards require
    `opensearch_dataplane = true`.
  - `lambda_executor` (string, default `"local"`; `"local"` or `"docker"`) and
    `lambda_strict` (boolean, default `false`).
  - `elasticache_cluster_mode_real` (boolean, default `false`; requires
    `nested_containers = true`) and `ministack_rds_public_endpoint` (boolean,
    default `false`).
  - `init_buckets` (array of strings, default `[]`): buckets seeded by `up`.
  - `init_tables` (array of strings, default `[]`): DynamoDB tables seeded by `up`.

### Nested-container runtime contract

With `nested_containers = true` (the default), `ether up` asks the active
runtime for a runtime socket mount. Docker mounts `/var/run/docker.sock`, and
rootless Podman or rootless Docker mount their detected socket into MiniStack at
the fixed target `/var/run/docker.sock` with private SELinux relabeling (`z`).
MiniStack receives these nested-container environment variables:

- `DOCKER_HOST=unix:///var/run/docker.sock`
- `DOCKER_NETWORK=ether-net-<sandbox>`
- `MINISTACK_HOSTNAME=<sandbox>` and `SERVICES=<comma-joined services>`
- `RDS_BASE_PORT`, `ELASTICACHE_BASE_PORT`, `OPENSEARCH_BASE_PORT`,
  `OPENSEARCH_DATAPLANE`, `OPENSEARCH_DASHBOARDS`, `LAMBDA_EXECUTOR`,
  `LAMBDA_STRICT`, `ELASTICACHE_CLUSTER_MODE_REAL`, and
  `MINISTACK_RDS_PUBLIC_ENDPOINT`, serialized deterministically as decimal ports,
  `0`/`1` flags, and `local`/`docker` executors. `ELASTICACHE_CLUSTER_MODE_REAL`
  is `1` when `[cloud.ministack].elasticache_cluster_mode_real = true` or
  `[services.redis].cluster_mode = true`; both cache services require nested
  containers so `DOCKER_NETWORK` and `ELASTICACHE_BASE_PORT` are present.

When the runtime cannot support nested containers (for example Windows
named-pipe or WSLc), `ether up` emits a warning and starts MiniStack without a
socket mount or nested env; enabling `[services.redis]` or
`[services.memcached]` on an unsupported runtime fails with a clear `runtime`
error naming `DOCKER_NETWORK` and cluster mode instead of provisioning an
unreachable cache. Missing or inaccessible sockets surface actionable
`runtime` or `socket_permission_denied` errors naming the socket path; fix access
or set `[cloud.ministack].nested_containers = false`.
- `[services.postgres]` provisions a real RDS database container through
  MiniStack's local RDS Query API (`CreateDBInstance`, `DescribeDBInstances`,
  `DeleteDBInstance`, and `ExecuteStatement` for seeding). Supported engines
  are `postgres` (default), `mysql`, `mariadb`, and `aurora-postgresql`
  (Postgres-family pass-through). Postgres is live-smoked; MySQL/MariaDB are a
  unit-tested supported subset covering manifest validation, RDS request
  parameters, endpoint resolution, and `DATABASE_URL`/`MYSQL_*` bindings:
  - `enabled` (boolean, default `true`).
  - `image` (string, optional legacy field preserved for compatibility).
  - `engine` (string, default `"postgres"`).
  - `engine_version` (string, default `"16"` for Postgres/Aurora, `"8.0"` for
    MySQL, `"10.11"` for MariaDB), `instance_class` (string, default
    `"db.t3.micro"`), and `allocated_storage` (integer `20..=65535`, default
    `20`).
  - `database` (string, default `"ether"`), `user` (string, default `"ether"`).
  - `password` (string): omitted defaults to the deterministic local dummy
    credential `ether-local`, which is emitted in `up --json`, `DATABASE_URL`,
    and password env bindings for local development. Any custom `password` is
    never emitted: JSON output and events show `<redacted>`, the URL password
    segment is percent-encoded `%3Credacted%3E`, and checkpoints omit secrets.
  - `port` (integer, default engine port `5432` for Postgres/Aurora or `3306`
    for MySQL/MariaDB) in `1..=65535`.
  - `instance_identifier` (string, optional): must match
    `^[a-z][a-z0-9-]{0,62}$`; default is
    `ether-<normalized-sandbox>-postgres` (deterministic FNV-1a hash suffix
    when longer than 63 characters).
  - `init_sql` (string): optional semicolon-separated seed statements.
  - `extensions` (array of strings): optional unique entries, currently only
    `vector` (pgvector) and only for Postgres-family engines; seeds
    `CREATE EXTENSION IF NOT EXISTS vector`.
  - Non-empty `init_sql` or `extensions` require
    `[cloud.ministack].full_image = true` (the `ministackorg/ministack:full`
    image) and run through the RDS Data API `ExecuteStatement`; the slim
    default image remains supported for real containers and direct client
    connections. Enabling `[services.postgres]` requires
    `[cloud.ministack].nested_containers = true`; `up` automatically adds
    `rds`, `rds-data`, and `secretsmanager` to the MiniStack `SERVICES` list so
    the RDS Query API and full-image `ExecuteStatement` seeding path are
    available.
  - Host endpoint resolution binds clients to `127.0.0.1`; by default a
    container-internal engine port maps to `[cloud.ministack].rds_base_port`
    (default `15432`), matching `RDS_BASE_PORT` on Docker and rootless Podman.
    `MINISTACK_RDS_PUBLIC_ENDPOINT` / `ministack_rds_public_endpoint = true`
    trusts a returned host port and preserves non-loopback addresses.
    `DOCKER_NETWORK` remains `ether-net-<sandbox>` in the MiniStack container
    environment.
- `[services.redis]` provisions a real Redis or Valkey cache container through
  MiniStack's local ElastiCache Query API using `CreateCacheCluster`,
  `DescribeCacheClusters`, and `DeleteCacheCluster` for standalone caches, or
  `CreateReplicationGroup`, `DescribeReplicationGroups`, and
  `DeleteReplicationGroup` when `cluster_mode = true`. Enabling it requires
  `[cloud.ministack].nested_containers = true` and automatically adds
  `elasticache` to the MiniStack `SERVICES` list:
  - `enabled` (boolean, default `true`).
  - `image` (string, optional legacy field preserved for compatibility).
  - `engine` (string, default `"redis"`; `redis` or `valkey`).
  - `engine_version` (string, default `"7.0.12"` for Redis or `"8.0"` for
    Valkey), `node_type` (string, default `"cache.t3.micro"`).
  - `port` (integer, default `6379` for Redis/Valkey) in `1..=65535`.
  - `instance_identifier` (string, optional): must match
    `^[a-z][a-z0-9-]{0,62}$`; default is
    `ether-<normalized-sandbox>-redis` (deterministic FNV-1a hash suffix when
    longer than 63 characters).
  - `auth_token` (string, optional): 1 to 128 printable ASCII non-whitespace
    characters; requires `transit_encryption_enabled = true`. TLS without a
    custom token uses the local dummy `ether-local`; custom tokens are redacted
    as `<redacted>` in JSON and `%3Credacted%3E` in `REDIS_URL` and never stored
    in checkpoints or events.
  - `transit_encryption_enabled` (boolean, default `false`): requests TLS and
    changes the URL scheme to `rediss` with `REDIS_TLS=true`.
  - `cluster_mode` (boolean, default `false`): enables real cluster mode via a
    replication group with `ELASTICACHE_CLUSTER_MODE_REAL=1`,
    `DOCKER_NETWORK`, and `DOCKER_NETWORK`-reachable `cluster_endpoints`.
  - `num_node_groups` (integer, `3..=500`, default `3` when cluster mode is on;
    invalid when cluster mode is off) and `replicas_per_node_group` (integer,
    `0..=5`, default `0`; invalid when cluster mode is off).
  - Host endpoint resolution checks discovered nested container published ports
    first; otherwise standalone caches map the engine port to
    `ELASTICACHE_BASE_PORT` (default `16379`, Memcached uses the next slot), and
    cluster mode preserves MiniStack-reported node addresses.
- `[services.memcached]` provisions a real Memcached container through the same
  ElastiCache Query API (`CreateCacheCluster`, `DescribeCacheClusters`,
  `DeleteCacheCluster`) with `Engine=memcached`. Enabling it requires
  `[cloud.ministack].nested_containers = true`:
  - `enabled` (boolean, default `true`).
  - `port` (integer, default `11211`) in `1..=65535`.
  - `engine_version` (string, default `"1.6.17"`) and `node_type` (string,
    default `"cache.t3.micro"`).
  - `num_cache_nodes` (integer, `1..=40`, default `1`).
  - `instance_identifier` (string, optional): must match
    `^[a-z][a-z0-9-]{0,62}$`; default is
    `ether-<normalized-sandbox>-memcached`.
  - Bindings expose `MEMCACHED_SERVERS` (comma-joined unique `host:port`),
    `MEMCACHED_HOST`, and `MEMCACHED_PORT`; Memcached has no auth, TLS, or
    cluster-mode fields.
- `[sink]` (forward-compatible schema-only section): `enabled` (boolean, default
  `true`), `webhook_url` (string), `smtp_host` (string), `smtp_port` (integer,
  `1..=65535`), `smtp_from` (string), `smtp_to` (array of strings).

Validation rules: ports must be in `1..=65535`; service names must start with an
ASCII lowercase letter, may contain only ASCII lowercase letters, digits, `-`
or `_`, must be `1..=32` characters, and must not contain duplicates; list
entries must be non-empty and unique; unknown keys or sections are rejected as
`manifest_parse` errors, and invalid values are reported as `invalid_manifest`.

### Forward-compatible manifest example

```toml
[sandbox]
name = "demo"
airgap = true
startup_timeout_ms = 30000

[cloud.ministack]
enabled = true
image = "ministackorg/ministack:latest"
port = 4566
services = ["s3", "dynamodb"]
init_buckets = ["demo-bucket"]
init_tables = ["demo-table"]

[services.postgres]
enabled = true
image = "postgres:16"
engine = "postgres"
engine_version = "16"
instance_class = "db.t3.micro"
allocated_storage = 20
port = 5432
database = "ether"
user = "ether"
password = "ether-local"
instance_identifier = "custom-db"
init_sql = "SELECT 1"
extensions = []

[services.redis]
enabled = true
image = "redis:7"
port = 6379

[sink]
enabled = true
webhook_url = "https://example.invalid/webhook"
smtp_host = "localhost"
smtp_port = 1025
smtp_from = "ether@example.invalid"
smtp_to = ["dev@example.invalid"]
```


### ElastiCache Redis/Valkey and Memcached manifest example

```toml
[sandbox]
name = "demo-cache"
startup_timeout_ms = 60000

[cloud.ministack]
port = 4566
elasticache_base_port = 16539

[services.redis]
enabled = true
engine = "valkey"
engine_version = "8.0"
node_type = "cache.t3.micro"
port = 6379
auth_token = "ether-local"
transit_encryption_enabled = true
cluster_mode = true
num_node_groups = 3
replicas_per_node_group = 0

[services.memcached]
enabled = true
engine_version = "1.6.17"
node_type = "cache.t3.micro"
port = 11211
num_cache_nodes = 1
```

### Postgres/pgvector manifest example

```toml
[sandbox]
name = "demo-pg"
airgap = false
startup_timeout_ms = 60000

[cloud.ministack]
enabled = true
image = "ministackorg/ministack:latest"
port = 4566
full_image = true
services = ["s3", "dynamodb", "sqs", "eventbridge", "lambda"]
nested_containers = true
rds_base_port = 15532
ministack_rds_public_endpoint = false

[services.postgres]
enabled = true
engine = "postgres"
engine_version = "16"
instance_class = "db.t3.micro"
allocated_storage = 20
database = "ether"
user = "ether"
password = "ether-local"
instance_identifier = "ether-demo-pg-postgres"
extensions = ["vector"]
init_sql = "CREATE TABLE IF NOT EXISTS ether_smoke(id int); INSERT INTO ether_smoke VALUES (1);"
```

### Messaging resources (`secrets`, `queues`, `topics`, `subscriptions`, `event_buses`, `event_rules`, `event_targets`)

`.ether.toml` may declare Secrets Manager secrets, SQS queues, SNS topics and
subscriptions, and EventBridge event buses, rules, and targets. `ether up`
provisions them through MiniStack's local endpoint after buckets, tables,
database, and cache resources and before `SEED_COMPLETED`, appending one
`RESOURCES_PROVISIONED` event with redacted resource metadata. `down` and
`prune` delete them in reverse dependency order (event targets, event rules,
event buses, subscriptions, topics, queues, then secrets), emit
`RESOURCES_CLEANED`, and treat externally deleted resources as cleaned.

Example manifest with literal secret values (use `value_env` in prose instead
of a literal when the value should come from the host environment):

```toml
[sandbox]
name = "demo-messaging"
startup_timeout_ms = 60000

[cloud.ministack]
port = 4566
services = ["s3", "dynamodb"]

[[secrets]]
name = "app/dummy"
description = "local dummy secret"
value = "ether-local"

[[secrets]]
name = "app/custom"
value = "custom-secret"

[[queues]]
name = "app-dlq"

[[queues]]
name = "app-queue"
visibility_timeout_seconds = 45
dead_letter_queue = "app-dlq"
max_receive_count = 3

[[queues]]
name = "app-fifo.fifo"
fifo = true
content_based_deduplication = true

[[topics]]
name = "app-topic"

[[subscriptions]]
topic = "app-topic"
queue = "app-queue"
raw_message_delivery = true

[[event_buses]]
name = "app-bus"

[[event_rules]]
bus = "app-bus"
name = "app-rule"
event_pattern = '{"source":["ether.smoke"]}'

[[event_targets]]
bus = "app-bus"
rule = "app-rule"
id = "app-target"
queue = "app-queue"
```

- `[[secrets]]`: `name` (1 to 512 ASCII `[A-Za-z0-9/_+=.@-]` characters),
  optional non-empty `description`, and exactly one of `value` (literal) or
  `value_env` (host environment variable name matching
  `^[A-Za-z_][A-Za-z0-9_]*$`, resolved while loading `.ether.toml`; `value_env`
  is intentionally not used in the TOML example above so documentation
  contracts never need host variables). Secret values are never emitted:
  only the local dummy value `ether-local` is exposed in
  `ETHER_SECRET_<KEY>`, while every custom or `value_env` secret binding is
  `<redacted>`. Values never appear in `up`/`status`/`down`/`prune` JSON,
  events, checkpoints, logs, or error messages.
- `[[queues]]`: `name` (1 to 80 ASCII `[A-Za-z0-9_-]`; FIFO queues require a
  terminal `.fifo` suffix), `fifo` (default `false`),
  `content_based_deduplication` (default `false`; requires `fifo = true`),
  `visibility_timeout_seconds` (`0..=43200`, default `30`),
  `message_retention_seconds` (`60..=1209600`, default `345600`),
  `delay_seconds` (`0..=900`, default `0`), `receive_wait_time_seconds`
  (`0..=20`, default `0`), optional `dead_letter_queue` (declared queue of the
  same FIFO setting, acyclic), and optional `max_receive_count` (`1..=1000`,
  default `5` with a DLQ, invalid without one).
- `[[topics]]`: `name` (1 to 256 ASCII `[A-Za-z0-9_-]`).
- `[[subscriptions]]`: `topic` and `queue` (declared topic and declared
  non-FIFO queue), and `raw_message_delivery` (default `false`).
- `[[event_buses]]`: `name` (1 to 256 ASCII `[A-Za-z0-9._-]`; `default` and
  names beginning with `aws` are rejected).
- `[[event_rules]]`: `bus` (declared event bus), `name` (1 to 64 ASCII
  `[A-Za-z0-9._-]`), non-empty `event_pattern`, optional `state` (`ENABLED` by
  default or `DISABLED`), and optional `description`.
- `[[event_targets]]`: `bus`, `rule`, `id` (1 to 64 ASCII `[A-Za-z0-9._-]`),
  exactly one source of `queue`, `topic`, or `arn`, and optional non-empty
  `input`.

Names are trimmed, duplicates are rejected per collection, subscriptions may
not target FIFO queues, event rules and targets must resolve to declared
buses/rules, DLQ references must be acyclic and FIFO-compatible, and generated
env names must be collision-free. Collections are canonically sorted (secrets,
topics, and buses by name; subscriptions by `(topic, queue)`; rules by
`(bus, name)`; targets by `(bus, rule, id)`; queues DLQ-first with
lexicographic tie-breaks) so provisioning, output, env key order, events, and
cleanup are deterministic.

Provisioning calls MiniStack through the deterministic request set: Secrets
Manager AWS JSON 1.1 (`DescribeSecret`, `CreateSecret`, `PutSecretValue`,
`DeleteSecret`), SQS Query API `2012-11-05` (`GetQueueUrl`, `CreateQueue`,
`GetQueueAttributes`, `DeleteQueue`), SNS Query API `2010-03-31`
(`CreateTopic`, `ListSubscriptionsByTopic`, `Subscribe`, `Unsubscribe`,
`DeleteTopic`), and EventBridge AWS JSON 1.1 (`CreateEventBus`, `PutRule`,
`PutTargets`, `RemoveTargets`, `DeleteRule`, `DeleteEventBus`). Existing
resources are reused or updated idempotently.

Env bindings are appended after the existing database, Redis, and Memcached
keys in record order: `ETHER_SECRET_<KEY>_ARN` and `ETHER_SECRET_<KEY>` per
secret, `ETHER_QUEUE_<KEY>_URL` and `ETHER_QUEUE_<KEY>_ARN` per queue,
`ETHER_TOPIC_<KEY>_ARN` per topic, and `ETHER_EVENT_BUS_<KEY>` per event bus,
where `<KEY>` uppercases the resource name with each non-alphanumeric run
collapsed to `_`. `up` automatically adds `secretsmanager`, `sqs`, `sns`, or
`eventbridge` to MiniStack `SERVICES` when the declared resources require
them. `up`/`status`/`down` append optional `resources` metadata with the seven
lists; `prune` appends optional `removed_secrets`, `removed_queues`,
`removed_topics`, `removed_subscriptions`, `removed_event_buses`,
`removed_event_rules`, and `removed_event_targets` keys only when non-empty.

## ECS Services

`[services.ecs]` is optional. Omitting it, or setting `enabled = false`, leaves
existing output, events, call ordering, and checkpoints unchanged. ECS requires
`[cloud.ministack].nested_containers = true` and automatically adds `ecs` to
MiniStack `SERVICES` after manifest services and any auto-added resource
services. The manifest supports `cluster_name` (default
`ether-<normalized-sandbox>`), `subnets` (default
`subnet-ether-<normalized-sandbox>`), `security_groups` (default
`sg-ether-<normalized-sandbox>`), and one or more
`[[services.ecs.task_definitions]]` sorted by `family`. Each task definition has
`family`, `launch` (`run` default or `service`), `desired_count` (`1..=10`,
default `1`), `network_mode` (`bridge` default or `awsvpc`), optional `cpu` and
`memory` (`1..=65535`), and non-empty `containers` preserving declaration order.
Each container has `name`, `image`, optional `command`, `ports` (sorted
ascending without duplicates), `essential` (default `true`), `env` (sorted by
variable name), `secrets` (env var to declared `[[secrets]]` name, non-overlapping
with `env`), and optional `health_check` with `command` starting with `CMD` or
`CMD-SHELL` plus `interval_seconds`, `timeout_seconds`, `retries`, and
`start_period_seconds`. Validation failures return `invalid_manifest` naming the
offending field and never echo secret values.

The local MiniStack ECS endpoint uses AWS JSON 1.1 target prefix
`AmazonEC2ContainerServiceV20141113` and pure-Rust HTTP with no new
dependencies. Provisioning order is `up` image and network, MiniStack container
with `DOCKER_NETWORK=ether-net-<sandbox>`, health, resources, then ECS:
`DescribeClusters`/`CreateCluster`, `DescribeTaskDefinition`/
`RegisterTaskDefinition` per family, `RunTask` with `DescribeTasks` polling or
`CreateService`/`DescribeServices`/`UpdateService` with `ListTasks` and
`DescribeTasks` polling, then `ECS_PROVISIONED` before `SEED_COMPLETED`.
Task definitions register `secrets` as `valueFrom` ARNs only; container env
values are never persisted in checkpoints, events, or JSON output. Task
containers are managed by MiniStack with Docker names `ministack-ecs-<task-id>-`
and labels `ministack=ecs`, `ministack.instance=<sandbox>:4566`,
`com.amazonaws.ecs.cluster`, `com.amazonaws.ecs.task-arn`, and
`com.amazonaws.ecs.task-definition-family`; they run on the sandbox network and
receive `AWS_ENDPOINT_URL` so tasks can reach MiniStack services. Health-check
metadata is registered and validated, but MiniStack does not evaluate Docker
health checks, so `up` waits for task and essential containers to reach
`RUNNING` and accepts `UNKNOWN` or `HEALTHY` health status.

Deterministic `up --json`, `status --json`, and `down --json` data may include
`ecs` after optional `resources` with field order `cluster` (`name`, `arn`,
`status`, `available`), `task_definitions` (`family`, `revision`, `arn`,
`status`, `available`), `services` (`family`, `name`, `arn`,
`task_definition`, `desired_count`, `running_count`, `pending_count`, `status`,
`available`), and `tasks` (`family`, `arn`, `task_definition`, `service_arn`,
`last_status`, `desired_status`, `status`, `available`, `containers` where each
container has `name`, `image`, `arn`, `runtime_id`, `last_status`,
`health_status`, `exit_code`, `private_ip`, `ports` with `container_port`,
`host_port`, `url`, and `available`). Bridge task ports use
`http://127.0.0.1:<host_port>`; `awsvpc` tasks use the private IP and
`http://<private_ip>:<port>`. Env bindings append after resource bindings in
fixed interleaved order per task definition: `ECS_CLUSTER`, `ECS_CLUSTER_ARN`,
`ECS_TASK_DEFINITION_<KEY>`, then `ECS_SERVICE_<KEY>`,
`ECS_SERVICE_<KEY>_ARN`, `ECS_TASK_<KEY>_ARN`, `ECS_SERVICE_URL_<KEY>` for
service launches or `ECS_TASK_<KEY>_ARN`, `ECS_TASK_URL_<KEY>` for run launches;
missing task or URL values are omitted.

`down` deletes ECS services with `DeleteService` (`force: true`), stops tasks
with `StopTask`, deregisters task definitions with `DeregisterTaskDefinition`,
deletes the cluster with `DeleteCluster`, sweeps orphan task containers by task
ARN prefix, task label, and `ministack`/`ministack.instance` labels, removes the
sandbox container and network, marks ECS records `deleted`, and emits
`ECS_CLEANED` before `RESOURCES_CLEANED` and `SANDBOX_STOPPED`. `prune --all`
cleans ECS records before other cloud resources, sweeps containers for deleted
or pending records, and reports sorted `removed_ecs_clusters`,
`removed_ecs_services` (`cluster/service`), `removed_ecs_tasks` (task ARNs), and
`removed_ecs_task_definitions` (task definition ARNs) while omitting the keys
when empty. Missing resources are tolerated as idempotent cleanup; failed
deletes keep retryable checkpoints and emit `SANDBOX_ERROR`. Failed `up` launches
attempt reverse-order ECS cleanup and container sweeps before removing MiniStack
and the network, leaving zero orphaned containers.

Example ECS manifest:

```toml
[sandbox]
name = "ether"

[[secrets]]
name = "app/db"
value = "ether-local"

[services.ecs]
cluster_name = "demo-ecs"
subnets = ["subnet-demo"]
security_groups = ["sg-demo"]

[[services.ecs.task_definitions]]
family = "web"
launch = "service"
desired_count = 1
network_mode = "bridge"
cpu = 256
memory = 512

[[services.ecs.task_definitions.containers]]
name = "web"
image = "redis:7-alpine"
command = ["redis-server", "--port", "18080", "--save", ""]
ports = [18080]
essential = true
env = { APP_ENV = "local" }
secrets = { LOCAL_SECRET = "app/db" }
health_check = { command = ["CMD-SHELL", "redis-cli -p 18080 ping || exit 1"], interval_seconds = 5, timeout_seconds = 3, retries = 3, start_period_seconds = 0 }
```

Example `up --json` ECS payload and env bindings:

```json
{"ok":true,"command":"up","sandbox_id":"ether","timestamp":null,"data":{"ecs":{"cluster":{"name":"demo-ecs","arn":"arn:aws:ecs:us-east-1:000000000000:cluster/demo-ecs","status":"available","available":true},"task_definitions":[{"family":"web","revision":1,"arn":"arn:aws:ecs:us-east-1:000000000000:task-definition/web:1","status":"available","available":true}],"services":[{"family":"web","name":"web","arn":"arn:aws:ecs:us-east-1:000000000000:service/demo-ecs/web","task_definition":"arn:aws:ecs:us-east-1:000000000000:task-definition/web:1","desired_count":1,"running_count":1,"pending_count":0,"status":"available","available":true}],"tasks":[{"family":"web","arn":"arn:aws:ecs:us-east-1:000000000000:task/demo-ecs/web-0","task_definition":"arn:aws:ecs:us-east-1:000000000000:task-definition/web:1","service_arn":"arn:aws:ecs:us-east-1:000000000000:service/demo-ecs/web","last_status":"RUNNING","desired_status":"RUNNING","status":"available","available":true,"containers":[{"name":"web","image":"redis:7-alpine","arn":null,"runtime_id":null,"last_status":"RUNNING","health_status":"UNKNOWN","exit_code":null,"private_ip":null,"ports":[{"container_port":18080,"host_port":18080,"url":"http://127.0.0.1:18080"}],"available":true}]}]},"env":{"AWS_ENDPOINT_URL":"http://localhost:4566","ECS_CLUSTER":"demo-ecs","ECS_CLUSTER_ARN":"arn:aws:ecs:us-east-1:000000000000:cluster/demo-ecs","ECS_TASK_DEFINITION_WEB":"arn:aws:ecs:us-east-1:000000000000:task-definition/web:1","ECS_SERVICE_WEB":"web","ECS_SERVICE_WEB_ARN":"arn:aws:ecs:us-east-1:000000000000:service/demo-ecs/web","ECS_TASK_WEB_ARN":"arn:aws:ecs:us-east-1:000000000000:task/demo-ecs/web-0","ECS_SERVICE_URL_WEB":"http://127.0.0.1:18080"}},"error":null}
```

## OpenSearch, Lambda Docker Execution, and API Gateway v2

`[services.opensearch]` is optional. When `enabled = true`, `ether up` requires
`nested_containers = true`, auto-adds `opensearch` to the MiniStack `SERVICES`
list, sets `OPENSEARCH_DATAPLANE=1`, `OPENSEARCH_DASHBOARDS=1` when
`dashboards = true`, plus `OPENSEARCH_BASE_PORT` and
`OPENSEARCH_DASHBOARDS_BASE_PORT`. The MiniStack OpenSearch REST-JSON control
plane uses `CreateDomain`, `DescribeDomain`, and `DeleteDomain` under
`/2021-01-01/opensearch/domain`, polling `DescribeDomain` until processing
finishes, then waiting for the real dataplane `_cluster/health` endpoint
(`green` or `yellow`). Records carry deterministic `domain_name`,
`endpoint_url`, `dashboards_url`, `status`, and `available`; `up --json` exposes
`OPENSEARCH_ENDPOINT` and optional `OPENSEARCH_DASHBOARDS_URL` in `env`, and
emits `OPENSEARCH_PROVISIONED` before `SEED_COMPLETED`.
`scripts/opensearch-smoke.py` checks `_cluster/health`, creates an index, writes
a document with `refresh=true`, and verifies `_search`. `down` and `prune`
delete the domain (`DeleteDomain`), sweep `ministack-opensearch` and
`ministack-opensearch-dashboards` containers by name or domain labels, report
`removed_opensearch_domains`, and emit `OPENSEARCH_CLEANED`.

`[services.lambda]` is optional. Functions are sorted by `name` and support
inline code, a `zip_path` resolved relative to the manifest root, or
`image_uri`; ZIP functions use supported Python and Node.js runtimes, while
image functions reject `runtime` and `handler`. Lambda env values are sent only
to `CreateFunction` and never emitted in JSON, events, checkpoints, or error
detail. `ether up` sets `LAMBDA_EXECUTOR=docker` and `LAMBDA_STRICT=1` when
configured, calls `CreateFunction`, polls function configuration until Active,
optionally invokes a warm smoke request, exposes deterministic function ARNs
and `LAMBDA_<KEY>_NAME` / `LAMBDA_<KEY>_ARN` bindings, and emits
`LAMBDA_PROVISIONED`. `DeleteFunction` cleans functions and `prune` reports
`removed_lambda_functions`; container sweeps remove `ministack=lambda`
containers for the sandbox instance.

`[services.api_gateway]` is optional. HTTP API routes accept either a Lambda
function name or an HTTP URI, deriving `AWS_PROXY` or `HTTP_PROXY` integrations
with deterministic payload format defaults. `ether up` auto-adds `apigateway`,
calls `CreateApi` with the deterministic 8-hex API id pinned through the
MiniStack `ms-custom-id` tag, then `CreateIntegration`, `CreateRoute`,
`CreateStage`, and a deployment probe of `/_aws/execute-api/<api-id>/<stage>`.
`up --json` exposes `API_BASE_URL`, `API_ID`, and `API_STAGE`, plus
deterministic route URLs, and emits `API_GATEWAY_PROVISIONED` after
`LAMBDA_PROVISIONED` and before `SEED_COMPLETED`. `DeleteApi` cleans APIs on
`down`/`prune`; `prune` reports `removed_api_gateway_apis` and
`down`/`prune` emit `API_GATEWAY_CLEANED` in reverse cleanup order
(API Gateway, Lambda, OpenSearch).

Example service mesh manifest:

```toml
[sandbox]
name = "ether"

[cloud.ministack]
port = 4566
services = ["s3"]
opensearch_base_port = 14771
opensearch_dashboards_base_port = 15801

[services.opensearch]
enabled = true
domain_name = "ether-demo-search"
dashboards = true

[services.lambda]
strict = true

[[services.lambda.functions]]
name = "echo"
runtime = "python3.12"
handler = "index.handler"
inline_code = "import os\ndef handler(event, context):\n    return {'statusCode': 200, 'body': os.environ.get('ETHER_SMOKE', 'missing')}\n"
env = { ETHER_SMOKE = "docker-ok" }
warm = true

[services.api_gateway]
name = "ether-demo-api"
stage_name = "dev"

[[services.api_gateway.routes]]
route_key = "GET /hello"
lambda = "echo"
```

Example `up --json` service mesh output:

```json
{"ok":true,"command":"up","sandbox_id":"ether","timestamp":null,"data":{"status":"RUNNING","worktree":null,"edition":"oss","manifest_source":"file","container_id":"ctr-123","container_name":"ether-sandbox-ether-ministack","network_name":"ether-net-ether","endpoint_url":"http://localhost:4566","port":4566,"seeded_buckets":[],"seeded_tables":[],"env":{"AWS_ENDPOINT_URL":"http://localhost:4566","AWS_DEFAULT_REGION":"us-east-1","AWS_REGION":"us-east-1","AWS_ACCESS_KEY_ID":"ether-local","AWS_SECRET_ACCESS_KEY":"ether-local","ETHER_SANDBOX_ID":"ether","OPENSEARCH_ENDPOINT":"http://127.0.0.1:14771","OPENSEARCH_DASHBOARDS_URL":"http://127.0.0.1:15801","API_BASE_URL":"http://localhost:4566/_aws/execute-api/0123abcd/dev","API_ID":"0123abcd","API_STAGE":"dev","LAMBDA_ECHO_NAME":"echo","LAMBDA_ECHO_ARN":"arn:aws:lambda:us-east-1:000000000000:function:echo"},"image":"ministackorg/ministack:latest","nested":{"enabled":true,"runtime_socket":"/var/run/docker.sock","full_image":false,"image":"ministackorg/ministack:latest","docker_network":"ether-net-ether","ministack_hostname":"ether","services":"s3,opensearch,lambda,apigateway","rds_base_port":15432,"elasticache_base_port":16379,"opensearch_base_port":14771,"opensearch_dashboards_base_port":15801,"opensearch_dataplane":true,"opensearch_dashboards":true,"lambda_executor":"docker","lambda_strict":true,"elasticache_cluster_mode_real":false,"ministack_rds_public_endpoint":false},"warnings":[],"services":{"opensearch":{"domain_name":"ether-demo-search","engine_version":"OpenSearch_2.15","instance_type":"t3.small.search","instance_count":1,"endpoint_url":"http://127.0.0.1:14771","dashboards_url":"http://127.0.0.1:15801","endpoint":"127.0.0.1:9200","dashboard_endpoint":"127.0.0.1:5601","arn":"arn:aws:es:us-east-1:000000000000:domain/ether-demo-search","status":"available","available":true},"api_gateway":{"api_id":"0123abcd","name":"ether-demo-api","stage_name":"dev","base_url":"http://localhost:4566/_aws/execute-api/0123abcd/dev","api_endpoint":"http://localhost:4566","routes":[{"route_key":"GET /hello","path":"/hello","url":"http://localhost:4566/_aws/execute-api/0123abcd/dev/hello","lambda":"echo","uri":null,"integration_id":"integ-1","route_id":"route-1","status":"available"}],"status":"available","available":true},"lambda":{"functions":[{"name":"echo","arn":"arn:aws:lambda:us-east-1:000000000000:function:echo","package_type":"Zip","runtime":"python3.12","handler":"index.handler","memory_mb":128,"timeout_seconds":3,"role_arn":"arn:aws:iam::000000000000:role/ether-lambda","status":"available","available":true}]}}},"error":null}
```

`down` and `prune` report service mesh cleanup through
`removed_opensearch_domains`, `removed_api_gateway_apis`, and
`removed_lambda_functions`, and lifecycle events include
`OPENSEARCH_PROVISIONED`, `OPENSEARCH_CLEANED`, `LAMBDA_PROVISIONED`,
`LAMBDA_CLEANED`, `API_GATEWAY_PROVISIONED`, and `API_GATEWAY_CLEANED`.
`scripts/lambda-apigw-smoke.py` verifies direct Lambda invocation and the API
Gateway Lambda proxy route against the deterministic base URL.

## Runtime State and Telemetry

- Checkpoint: `.ether/sandboxes/<sandbox-id>.json` stores `schema_version`, `id`,
  `state`, `container_id`, `container_name`, `network_id`, `network_name`,
  `endpoint_url`, `port`, `image`, `started_at_unix_secs`,
  `updated_at_unix_secs`, `seeded_buckets`, `seeded_tables`, `warnings`,
  `nested_containers`, `runtime_socket`, and optional `database`, `redis`,
  `memcached`, and `resources` records (the database record has fixed order `service`, `engine`,
  `engine_version`, `instance_class`, `allocated_storage`,
  `instance_identifier`, `host`, `port`, `database`, `user`, `status`,
  `nested_container_name`, `extensions`, `init_sql_applied`; cache records use
  `service`, `engine`, `engine_version`, `node_type`, `instance_identifier`,
  `host`, `port`, `endpoints`, `cluster_mode`, `cluster_endpoints`,
  `num_node_groups`, `replicas_per_node_group`, `num_cache_nodes`,
  `auth_token_enabled`, `transit_encryption_enabled`, `status`,
  `nested_container_name`). The optional `resources` record stores fixed-order
  `secrets`, `queues`, `topics`, `subscriptions`, `event_buses`, `event_rules`,
  and `event_targets` metadata with no secret values. No password, `auth_token`,
  or secret value is persisted. The nested/warning/service/resource fields are
  additive and default cleanly when older checkpoints are loaded. `prune`
  removes the checkpoint.
- Events: `.ether/sandboxes/<sandbox-id>.events.jsonl` is append-only JSONL.
  Each line is one compact object with fixed key order `schema_version`,
  `sandbox_id`, `kind`, `timestamp`, `duration_ms`, `detail`. Event kinds are
  `SANDBOX_INITIALIZED`, `IMAGE_VERIFIED`, `CONTAINER_STARTED`,
  `HEALTHCHECK_PASSED`, `DATABASE_PROVISIONED`, `CACHE_PROVISIONED`,
  `SEED_COMPLETED`, `RESOURCES_PROVISIONED`, `ECS_PROVISIONED`,
  `OPENSEARCH_PROVISIONED`, `LAMBDA_PROVISIONED`, `API_GATEWAY_PROVISIONED`,
  `API_GATEWAY_CLEANED`, `LAMBDA_CLEANED`, `OPENSEARCH_CLEANED`, `ECS_CLEANED`,
  `RESOURCES_CLEANED`, `CACHE_CLEANED`, `DATABASE_CLEANED`,
  `NESTED_CLEANUP_VERIFIED`, `SANDBOX_STOPPED`, `SANDBOX_PRUNED`, and
  `SANDBOX_ERROR`. Service events are emitted only for enabled/provisioned or
  cleaned services, so no-service workspaces keep the seven-event sequence.
- Successful lifecycle order is `SANDBOX_INITIALIZED`, `IMAGE_VERIFIED`,
  `CONTAINER_STARTED`, `HEALTHCHECK_PASSED`, then optional
  `DATABASE_PROVISIONED`, `CACHE_PROVISIONED`, `RESOURCES_PROVISIONED`,
  `ECS_PROVISIONED`, `OPENSEARCH_PROVISIONED`, `LAMBDA_PROVISIONED`,
  `API_GATEWAY_PROVISIONED`, then `SEED_COMPLETED`. `down` emits reverse
  cleanup events, `NESTED_CLEANUP_VERIFIED`, then `SANDBOX_STOPPED`; `prune`
  emits cleaned/verification events before `SANDBOX_PRUNED` and omits
  `NESTED_CLEANUP_VERIFIED` when no nested cleanup or removal ran. `status`
  emits no events and `prune` keeps the append-only event file.
- Event details for database/cache/resources/ECS/Lambda/API Gateway/OpenSearch
  contain only non-secret metadata (`engine`, `instance_identifier`, `port`,
  `status`, `available`, sortable identifiers/names/ARNs). Centralized redaction
  (`<redacted>`) removes custom database passwords, cache auth tokens, secret
  `value`/`value_env` values, Lambda env values, and ECS container env values
  from errors, event details, JSON output, and checkpoints; only the local
  dummy secret `ether-local` is ever exposed.
- RDS and ElastiCache provisioning failures emit `SANDBOX_ERROR` with redacted
  detail (including raw and form-encoded auth tokens), attempt best-effort
  `DeleteDBInstance` and `DeleteCacheCluster`/`DeleteReplicationGroup` plus
  container/network/volume cleanup, persist a `FAILED` checkpoint, and never
  emit `SEED_COMPLETED`, `DATABASE_PROVISIONED`, or `CACHE_PROVISIONED`.
  `down` and `prune` failures emit `SANDBOX_ERROR` and keep retryable
  checkpoints without emitting `SANDBOX_STOPPED` or `SANDBOX_PRUNED` while
  MiniStack is reachable; MiniStack crashes and externally killed nested
  containers fall back to the verified runtime sweep/volume cleanup so no
  orphaned nested containers, networks, or volumes remain.
- Environment overrides: `ETHER_CONTAINER_SOCKET` selects an explicit container
  socket path; `DOCKER_HOST` participates in runtime endpoint detection;
  nested-service knobs `DOCKER_NETWORK`, `MINISTACK_HOSTNAME`, `RDS_BASE_PORT`,
  `ELASTICACHE_BASE_PORT`, `OPENSEARCH_BASE_PORT`, and
  `OPENSEARCH_DASHBOARDS_BASE_PORT` are forwarded to MiniStack.
- Cargo features: `oss` is the default build edition; `pro` enables the
  open-core pro hook. Both feature sets expose the same lifecycle and JSON
  contract.
- Versioning: the workspace version is `0.1.5`; `Cargo.toml`/`Cargo.lock` are the
  release source of truth, both crates inherit it, `.codeloop/phases/phase-1-5.json`
  targets `v0.1.5` (`tagPrefix = "v"`, `tagPolicy = "required"`), and
  `.codeloop/phases/phase-1.json` remains the historical `0.1.0` Phase 1 contract.

## Consumer Contracts

### `codeloop` (#100) JSON consumption

`codeloop` drives sandbox lifecycle by invoking
`ether --json --worktree <id> status|up|down|prune` (the `--worktree` flag may
also follow the subcommand). It should parse one line from stdout, check `ok`,
read `data` on success, and branch on `error.code` on failure:

- `invalid_manifest` / `manifest_parse` / `manifest_read`: surface manifest
  remediation and do not retry blindly.
- `runtime`, `socket`, `socket_permission_denied`, `port_conflict`: report the
  runtime or port issue and stop or retry after remediation.
- `invalid_sandbox_id`, `state`, `event`, `not_implemented`, `workspace`: treat
  as configuration or host-state errors.

The exit code is non-zero whenever `ok` is `false`; the JSON envelope is still
written to stdout so automation never has to parse human text. Smoke hooks
should consume `data.env`/`data.services`/`data.resources` from `ether up --json`
rather than hard-coding endpoints, and tear down with `ether down --json` plus
`ether prune --all --json`; see `docs/codeloop-smoke-hooks.md` and
`examples/fullstack-smoke/` for the canonical fullstack pattern and
`--worktree`/sandbox scoping notes.

### Fullstack smoke fixture and smoke scripts

`examples/fullstack-smoke/` is the tracked fullstack E2E reference app with
`migrations/001_init.sql`, `app/clients.py`, `app/api.py`, `app/worker.py`,
`app/run_smoke.py`, and `web/index.html`. `scripts/smoke-fullstack.sh` copies it
into a temporary sandbox, runs `ether up --json`, executes the full flow,
tears down with `ether down --json` and `ether prune --all --json`, and asserts
zero orphaned containers/networks/volumes. `scripts/smoke-cleanup-recovery.sh`
covers failed/partial `up`, externally killed nested containers, MiniStack
crashes, and cross-sandbox/user sentinel preservation. `scripts/smoke-container.sh`
remains the per-service live Docker matrix for Postgres/pgvector, Redis/Memcached,
messaging, ECS, OpenSearch, API Gateway v2, and Lambda Docker execution.

### `codedeck` (#18) CLI/JSON and `src-tauri` integration

`codedeck` can consume `ether` as a CLI by spawning `ether --json <command>` and
parsing the same envelope, or embed the pure-Rust `ether-core` crate directly in
its `src-tauri` backend. Use `ether-core` with `default-features = false` and
select `features = ["oss"]` or `features = ["pro"]`; call the use cases with
`tokio` as described in [ARCHITECTURE.md](ARCHITECTURE.md), and render the
`EtherCliResponse` envelope in the application layer. `ether-core` emits no
stdout or CLI presentation.
