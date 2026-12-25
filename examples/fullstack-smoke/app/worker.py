#!/usr/bin/env python3
"""Deterministic worker consuming one fullstack job from SQS.

Processes a job by writing a record to Postgres, Redis, and OpenSearch, then
deletes the SQS message and exits. Prints a concise summary without secrets.
"""

import argparse
import json
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

# noqa: E402
import clients


def fail(message):
    print(f"fullstack worker failed: {message}", file=sys.stderr)
    sys.exit(1)


def main():
    parser = argparse.ArgumentParser(description="Fullstack smoke worker")
    parser.add_argument("--up", required=True, help="Path to ether up --json output")
    parser.add_argument("--queue", default="fullstack-jobs")
    parser.add_argument("--timeout", type=float, default=20.0)
    args = parser.parse_args()

    try:
        up = json.load(open(args.up, encoding="utf-8"))
    except (OSError, ValueError) as error:
        fail(f"failed to read {args.up}: {error}")
    if not up.get("ok"):
        fail("up.json is not a successful up response")
    data = up["data"]
    env = data["env"]
    resources = data.get("resources") or {}
    queues = {entry["name"]: entry for entry in resources.get("queues", [])}
    queue = queues.get(args.queue)
    if not queue:
        fail(f"queue {args.queue!r} missing from up.json resources")

    received = None
    deadline = time.time() + args.timeout
    while time.time() < deadline and received is None:
        messages = clients.sqs_receive(queue["queue_url"], env, wait_seconds=1)
        if messages:
            body, receipt = messages[0]
            if body is not None:
                received = (body, receipt)
    if received is None:
        fail("no job message arrived on the SQS queue")
    body, receipt = received
    try:
        job = json.loads(body)
    except ValueError as error:
        fail(f"invalid job JSON: {error}")
    job_id = str(job.get("job_id") or "job-1")
    item_name = str(job.get("item") or "processed-item")

    conn = clients.PgConnection(
        env["PGHOST"],
        int(env["PGPORT"]),
        env["PGDATABASE"],
        env["PGUSER"],
        env["PGPASSWORD"],
    )
    try:
        conn.connect()
        escaped_id = job_id.replace("'", "''")
        escaped_name = item_name.replace("'", "''")
        conn.query(
            "INSERT INTO items (id, name) VALUES "
            f"('worker-{escaped_id}', '{escaped_name}') "
            "ON CONFLICT (id) DO UPDATE SET name = EXCLUDED.name"
        )
        conn.query(
            "INSERT INTO processed_jobs (job_id, payload) VALUES "
            f"('{escaped_id}', '{escaped_name}') "
            "ON CONFLICT (job_id) DO UPDATE SET payload = EXCLUDED.payload"
        )
    finally:
        conn.close()

    redis = clients.RespConnection(env["REDIS_HOST"], int(env["REDIS_PORT"]))
    try:
        if redis.command("SET", f"fullstack:worker:{job_id}", item_name) != "OK":
            fail("redis SET failed")
        if redis.command("GET", f"fullstack:worker:{job_id}") != item_name:
            fail("redis GET mismatch")
    finally:
        redis.close()

    opensearch = env["OPENSEARCH_ENDPOINT"].rstrip("/")
    status, _headers, response = clients.http_request(
        opensearch + f"/fullstack-items/_doc/{job_id}?refresh=true",
        method="PUT",
        body=json.dumps(
            {"kind": "worker", "job_id": job_id, "item": item_name, "marker": job_id},
            separators=(",", ":"),
        ),
        headers={"Content-Type": "application/json"},
    )
    if status not in (200, 201):
        fail(f"OpenSearch worker index failed: HTTP {status}: {response[:300]}")

    if receipt:
        clients.sqs_delete(queue["queue_url"], receipt, env)
    print(f"worker processed job: {job_id}")


if __name__ == "__main__":
    try:
        main()
    except Exception as error:  # noqa: BLE001 - CLI entrypoint reports failure
        fail(str(error))
