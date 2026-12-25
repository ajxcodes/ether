# Fullstack Smoke Fixture

This directory is the canonical reference fixture for `codeloop` smoke hooks
that need a full application stack rather than single-service calls. It is
tracked in the repository and copied into a temporary sandbox by
`scripts/smoke-fullstack.sh`.

## What it exercises

`app/run_smoke.py` reads the `ether up --json` output and uses the emitted
`data.env`, `data.services`, and `data.resources` bindings to exercise:

- Postgres migrations (`migrations/001_init.sql`) and read/write rows on RDS.
- Redis and Memcached set/get through `data.env` host/port bindings.
- Secrets Manager `GetSecretValue` for the local dummy and custom secrets.
- S3 object put/get in `fullstack-smoke-bucket`.
- SQS send/receive/delete on the FIFO queue and the worker job queue.
- SNS publish delivered to the subscribed SQS queue.
- EventBridge `PutEvents` delivered through the rule target queue.
- A real worker process (`app/worker.py`) that consumes a job, writes to
  Postgres, Redis, and OpenSearch, and deletes the SQS message.
- OpenSearch `_cluster/health`, index/refresh, and `_search`.
- API Gateway v2 Lambda proxy routes `GET /` (HTML) and `GET /hello` (JSON).
- Direct Lambda `RequestResponse` invocation.
- The ECS service binding and a real Redis check against the task endpoint.

`app/clients.py` is stdlib-only (SigV4 HTTP, SQS/SNS/EventBridge/Secrets/S3,
Postgres wire protocol, RESP, Memcached text protocol) so no third-party
packages are required.

## Consuming it from a codeloop smoke hook

```bash
workdir="$(mktemp -d)"
cp -R examples/fullstack-smoke/. "$workdir/"
cd "$workdir"
ether up --json > up.json
set -a
eval "$(python3 - up.json <<'PY'
import json, shlex, sys

env = json.load(open(sys.argv[1], encoding="utf-8"))["data"]["env"]
for key, value in env.items():
    print(f"export {key}={shlex.quote(str(value))}")
PY
)"
set +a
python3 app/run_smoke.py --up up.json
ether down --json
ether prune --all --json
```

The service bindings come from `ether up --json` (`data.env`); do not hard-code
ports or endpoints in the smoke implementation. Teardown must run both
`ether down --json` and `ether prune --all --json` so nested containers,
networks, and volumes are removed and verified.

## Sandbox and `--worktree` scoping

`ether --worktree <id> up --json` namespaces the sandbox state under the
selected worktree workspace, while the manifest sandbox `name` selects the
MiniStack instance id used for `ether-sandbox-<id>-ministack`,
`ether-net-<id>`, and `ministack.instance=<id>:4566` labels. Keep one sandbox
name per worktree/smoke job so parallel jobs do not share container names or
ports; nested cleanup only touches resources owned by that sandbox id and
`ministack.instance` label, preserving unrelated user containers, networks,
and volumes.

## Related files

- `scripts/smoke-fullstack.sh` copies this fixture into a temporary sandbox,
  runs `ether up --json`, executes `app/run_smoke.py`, tears down with
  `ether down --json` and `ether prune --all --json`, and asserts zero orphaned
  containers, networks, or volumes.
- `docs/codeloop-smoke-hooks.md` documents the codeloop consumer contract and
  the `ether up --json` / `data.env` binding pattern.
- `scripts/smoke-container.sh` runs the per-service live Docker matrix, and
  `scripts/smoke-cleanup-recovery.sh` exercises failed `up`, externally killed
  nested containers, MiniStack crashes, and cross-sandbox isolation.
