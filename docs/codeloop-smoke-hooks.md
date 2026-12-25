# Codeloop Smoke Hooks and Ether Service Bindings

This document is the consumer contract for `codeloop` (#100) smoke hooks that
run against real Ether-provisioned services instead of live cloud endpoints.
The tracked reference implementation is `examples/fullstack-smoke/` executed by
`scripts/smoke-fullstack.sh`, with the single-service matrix in
`scripts/smoke-container.sh` and recovery coverage in
`scripts/smoke-cleanup-recovery.sh`.

## Up/down/prune lifecycle

A smoke implementation owns one deterministic sandbox per job:

```bash
workdir="$(mktemp -d)"
cp -R examples/fullstack-smoke/. "$workdir/"
cd "$workdir"
timeout 420 ether up --json > up.json
...

timeout 180 ether down --json > down.json
timeout 180 ether prune --all --json > prune.json
```

- `ether up --json` starts MiniStack, provisions declared nested services, and
  emits one JSON envelope line on stdout. On failure `ok` is `false` with a
  stable `error.code`; surface `error.message` without retrying blindly.
- `ether down --json` deletes cloud resources in reverse dependency order,
  sweeps nested containers/networks/volumes, verifies cleanup, marks checkpoint
  records `deleted`, and prints `status: "STOPPED"`. A reachable MiniStack
  delete failure keeps the checkpoint retryable and emits `SANDBOX_ERROR`; a
  stopped/missing MiniStack falls back to verified runtime cleanup.
- `ether prune --all --json` removes checkpoints and any discovered
  `ether-managed` sandbox resources, reports `removed_sandboxes`,
  `removed_networks`, and the per-service `removed_*` lists, and leaves
  unrelated user containers/networks/volumes untouched.
- Smoke hooks must run both `down` and `prune --all` (or `prune --sandbox
  <id>`) in a teardown trap so failed smoke steps still leave zero orphaned
  containers, networks, or volumes.

## Consuming `up --json` env bindings

Never hard-code ports or endpoints. Parse `data.env` from `ether up --json` and
export those bindings to the smoke process:

- Core: `AWS_ENDPOINT_URL`, `AWS_REGION`, `AWS_DEFAULT_REGION`,
  `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY`, `ETHER_SANDBOX_ID`.
- Postgres: `DATABASE_URL`, `PGHOST`, `PGPORT`, `PGUSER`, `PGPASSWORD`,
  `PGDATABASE` (or `MYSQL_*` for MySQL/MariaDB).
- ElastiCache: `REDIS_URL`, `REDIS_HOST`, `REDIS_PORT`, optional
  `REDIS_PASSWORD`/`REDIS_TLS`, and `MEMCACHED_SERVERS`, `MEMCACHED_HOST`,
  `MEMCACHED_PORT`.
- Secrets/queues/topics/buses: `ETHER_SECRET_<KEY>`, `ETHER_SECRET_<KEY>_ARN`,
  `ETHER_QUEUE_<KEY>_URL`, `ETHER_QUEUE_<KEY>_ARN`, `ETHER_TOPIC_<KEY>_ARN`,
  `ETHER_EVENT_BUS_<KEY>`; custom secret values are `<redacted>` in env and
  retrieved from Secrets Manager when the test needs the value.
- ECS: `ECS_CLUSTER`, `ECS_CLUSTER_ARN`, `ECS_TASK_DEFINITION_<KEY>`,
  `ECS_SERVICE_<KEY>`, `ECS_SERVICE_<KEY>_ARN`, `ECS_TASK_<KEY>_ARN`,
  `ECS_SERVICE_URL_<KEY>` (or `ECS_TASK_URL_<KEY>`).
- OpenSearch: `OPENSEARCH_ENDPOINT`, optional `OPENSEARCH_DASHBOARDS_URL`.
- Lambda/API Gateway: `LAMBDA_<KEY>_NAME`, `LAMBDA_<KEY>_ARN`, `API_BASE_URL`,
  `API_ID`, `API_STAGE`.

Example consumer pattern using only Python stdlib:

```bash
python3 - up.json <<'PY'
import json, sys
env = json.load(open(sys.argv[1], encoding="utf-8"))["data"]["env"]
assert env["AWS_ENDPOINT_URL"].startswith("http://")
assert env["ETHER_SECRET_APP_DUMMY"] == "ether-local"
PY
```

When migrating an existing smoke hook from live cloud endpoints, replace
hard-coded AWS account/region/endpoint/queue/secret identifiers with the
corresponding `data.resources` entries and `data.env` bindings, then replace
cleanup commands with `ether down --json` and `ether prune --all --json`.
Assertions should read deterministic JSON/resource fields rather than
provider-specific timing or location values.

## Fullstack fixture pattern

`examples/fullstack-smoke/` is the canonical pattern for smoke hooks that need
a full application stack rather than single-service calls:

- `.ether.toml` declares Postgres (`15532` RDS base port), Redis/Memcached
  (`16539` ElastiCache base port), messaging resources, OpenSearch (`14771` /
  `15801`), an inline Lambda handler, API Gateway v2 routes, and an ECS bridge
  service on `18090`.
- `migrations/001_init.sql` provisions idempotent schema and seed rows.
- `app/clients.py` contains stdlib-only SigV4, S3/SQS/SNS/EventBridge/Secrets
  Manager, Postgres wire, RESP, and Memcached clients.
- `app/run_smoke.py` consumes `ether up --json` and asserts DB migrations/
  read-write, Redis/Memcached, secrets, S3, SQS/FIFO, SNS→SQS, EventBridge,
  worker processing, OpenSearch index/search, API Gateway `GET /` + `GET
  /hello`, direct Lambda invoke, and the ECS service binding.
- `scripts/smoke-fullstack.sh` copies the fixture into a temporary sandbox,
  runs `ether up --json`, executes the flow, runs `ether down --json` and
  `ether prune --all --json`, checks emitted `removed_*` lists, asserts no
  secret values leak, and asserts zero orphaned containers/networks/volumes by
  name, `ether.managed=true`, and `ministack.instance=fullstack:4566`.
- `scripts/smoke-cleanup-recovery.sh` covers failed/partial `up`, externally
  killed nested containers, MiniStack crashes, and unrelated sentinel
  container/network/volume preservation.

## `--worktree` and sandbox scoping

`ether --worktree <worktree-id> ...` selects the workspace/state scope used by
codeloop worktrees while the manifest `[sandbox].name` selects the sandbox id
used in container names (`ether-sandbox-<id>-ministack`), network names
(`ether-net-<id>`), and nested ownership labels (`ministack.instance=<id>:4566`,
`ether.sandbox=<id>`). Use one unique sandbox name per worktree/job so parallel
smoke runs do not collide on MiniStack ports (`4566`) or nested-service base
ports, and keep cleanup sandbox-scoped when running `prune --sandbox <id>`.
Phase 3 worktree isolation builds on this same sandbox-id boundary: only
resources matching the target sandbox's labels/names/checkpoint identifiers are
removed; resources owned by another sandbox or unrelated user resources are
preserved.

## Stable outputs for codedeck and coverage

Smoke implementations should emit concise, deterministic summary lines (for
example `fullstack smoke ok: migrations=4 db=1 ...`) on success and write
failures to stderr with a non-zero exit code. Keep JSON consumption to the
single stdout envelope line from `ether`, assert exact resource/cleanup fields
and `removed_*` lists, and avoid printing secret values so codeloop coverage and
codedeck result capture remain stable and redacted.
