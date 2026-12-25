#!/usr/bin/env python3
"""End-to-end fullstack smoke driver for examples/fullstack-smoke.

Reads the `ether up --json` response, exercises Postgres migrations/read-write,
Redis, Memcached, Secrets Manager, S3, SQS (+FIFO), SNS fanout, EventBridge,
worker processing, OpenSearch, API Gateway v2 -> Lambda proxy, direct Lambda
invocation, and the ECS service binding. Prints a concise deterministic summary
without secret values.
"""

import argparse
import json
import subprocess
import sys
import time
import urllib.parse
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

import clients  # noqa: E402


def fail(message):
    print(f"fullstack-smoke: {message}", file=sys.stderr)
    sys.exit(1)


def resource_maps(up):
    data = up.get("data") or {}
    resources = data.get("resources") or {}
    queues = {entry["name"]: entry for entry in resources.get("queues", [])}
    topics = {entry["name"]: entry for entry in resources.get("topics", [])}
    secrets = {entry["name"]: entry for entry in resources.get("secrets", [])}
    buses = {entry["name"]: entry for entry in resources.get("event_buses", [])}
    subscriptions = resources.get("subscriptions", [])
    return queues, topics, secrets, buses, subscriptions


def apply_migrations(env, migration_path):
    sql = migration_path.read_text(encoding="utf-8")
    statements = [part.strip() for part in sql.split(";") if part.strip()]
    conn = clients.PgConnection(
        env["PGHOST"],
        int(env["PGPORT"]),
        env["PGDATABASE"],
        env["PGUSER"],
        env["PGPASSWORD"],
    )
    try:
        conn.connect()
        for statement in statements:
            conn.query(statement)
        conn.query(
            "INSERT INTO items (id, name) VALUES ('smoke-item', 'fullstack-smoke') "
            "ON CONFLICT (id) DO UPDATE SET name = EXCLUDED.name"
        )
        rows = conn.query("SELECT name FROM items WHERE id = 'smoke-item'")
        if rows != ["fullstack-smoke"]:
            raise clients.SmokeError(f"unexpected items row: {rows!r}")
        seed_rows = conn.query("SELECT name FROM items WHERE id = 'seed-item'")
        if seed_rows != ["fullstack-seed"]:
            raise clients.SmokeError(f"unexpected seed row: {seed_rows!r}")
    finally:
        conn.close()
    return len(statements)


def check_redis(env):
    conn = clients.RespConnection(env["REDIS_HOST"], int(env["REDIS_PORT"]))
    try:
        if conn.command("SET", "fullstack:redis", "redis-ok") != "OK":
            raise clients.SmokeError("Redis SET failed")
        if conn.command("GET", "fullstack:redis") != "redis-ok":
            raise clients.SmokeError("Redis GET mismatch")
    finally:
        conn.close()


def check_memcached(env):
    conn = clients.MemcachedConnection(
        env["MEMCACHED_HOST"], int(env["MEMCACHED_PORT"])
    )
    try:
        conn.set("fullstack:memcached", "memcached-ok")
        if conn.get("fullstack:memcached") != "memcached-ok":
            raise clients.SmokeError("Memcached GET mismatch")
    finally:
        conn.close()


def check_secrets(env, secrets):
    expected = {
        "fullstack/dummy": "ether-local",
        "fullstack/custom": "custom-fullstack-smoke-secret",
    }
    for name, value in expected.items():
        if name not in secrets:
            raise clients.SmokeError(f"secret {name!r} missing from up.json resources")
        actual = clients.get_secret(name, env)
        if actual != value:
            raise clients.SmokeError(f"secret {name!r} value mismatch")
    return len(expected)


def check_s3(env):
    bucket = "fullstack-smoke-bucket"
    key = "fullstack/object.txt"
    payload = "fullstack-s3-payload"
    clients.s3_ensure_bucket(bucket, env)
    clients.s3_put_object(bucket, key, payload, env)
    body = clients.s3_get_object(bucket, key, env)
    if body != payload.encode("utf-8"):
        raise clients.SmokeError("S3 GET payload mismatch")


def check_sqs_fifo(env, queues):
    name = "fullstack-fifo.fifo"
    queue = queues.get(name)
    if not queue:
        raise clients.SmokeError(f"FIFO queue {name!r} missing from up.json resources")
    marker = f"fullstack-fifo:{time.time_ns()}"
    clients.sqs_send(
        queue["queue_url"],
        marker,
        env,
        fifo=True,
        dedup_id=f"fullstack-fifo-{time.time_ns()}",
    )
    received = clients.wait_for_sqs_message(
        queue["queue_url"], env, lambda body: marker in body, timeout=20.0
    )
    if received is None:
        raise clients.SmokeError("FIFO queue did not deliver message")


def check_sns(env, topics, queues, subscriptions):
    topic = topics.get("fullstack-topic")
    if not topic:
        raise clients.SmokeError("SNS topic fullstack-topic missing")
    if not any(
        item.get("topic") == "fullstack-topic" and item.get("queue") == "fullstack-sns-events"
        for item in subscriptions
    ):
        raise clients.SmokeError("SNS subscription fullstack-topic->fullstack-sns-events missing")
    queue = queues.get("fullstack-sns-events")
    if not queue:
        raise clients.SmokeError("queue fullstack-sns-events missing")
    marker = f"fullstack-sns:{time.time_ns()}"
    clients.sns_publish(topic["topic_arn"], marker, env)
    received = clients.wait_for_sqs_message(
        queue["queue_url"], env, lambda body: marker in body, timeout=20.0
    )
    if received is None:
        raise clients.SmokeError("SNS fanout did not deliver message to SQS")


def check_eventbridge(env, buses, queues):
    if "fullstack-bus" not in buses:
        raise clients.SmokeError("event bus fullstack-bus missing")
    queue = queues.get("fullstack-event-events")
    if not queue:
        raise clients.SmokeError("queue fullstack-event-events missing")
    marker = f"fullstack-event:{time.time_ns()}"
    clients.eventbridge_put_event(
        "fullstack-bus",
        "ether.fullstack",
        "FullstackSmoke",
        {"marker": marker},
        env,
    )
    received = clients.wait_for_sqs_message(
        queue["queue_url"], env, lambda body: marker in body, timeout=20.0
    )
    if received is None:
        raise clients.SmokeError("EventBridge rule/target did not deliver event")


def wait_opensearch_health(endpoint, attempts=40):
    last = None
    for _ in range(attempts):
        try:
            status, _headers, body = clients.http_request(
                endpoint + "/_cluster/health", timeout=10
            )
        except OSError as error:
            last = str(error)
            time.sleep(0.5)
            continue
        if status == 200:
            payload = json.loads(body)
            cluster_status = str(payload.get("status", "")).lower()
            if cluster_status in {"green", "yellow"}:
                return cluster_status
            last = cluster_status
        else:
            last = f"HTTP {status}: {body[:200]}"
        time.sleep(0.5)
    raise clients.SmokeError(f"OpenSearch health did not become ready: {last}")


def opensearch_create_index(endpoint):
    status, _headers, body = clients.http_request(
        endpoint + "/fullstack-items",
        method="PUT",
        body=json.dumps(
            {"settings": {"number_of_shards": 1, "number_of_replicas": 0}}
        ),
        headers={"Content-Type": "application/json"},
    )
    if status not in (200, 201) and "resource_already_exists_exception" not in body:
        raise clients.SmokeError(f"OpenSearch create index failed: HTTP {status}: {body[:300]}")


def opensearch_search_marker(endpoint, marker, timeout=30.0):
    deadline = time.time() + timeout
    last_body = ""
    while time.time() < deadline:
        status, _headers, body = clients.http_request(
            endpoint + "/fullstack-items/_search",
            method="POST",
            body=json.dumps({"query": {"match": {"marker": marker}}}),
            headers={"Content-Type": "application/json"},
        )
        if status == 200:
            hits = json.loads(body).get("hits", {}).get("hits", [])
            if hits:
                return
            last_body = body[:300]
        else:
            last_body = f"HTTP {status}: {body[:300]}"
        time.sleep(0.5)
    raise clients.SmokeError(f"OpenSearch search did not find indexed document: {last_body}")


def check_worker(up_path, env, queues, endpoint):
    queue = queues.get("fullstack-jobs")
    if not queue:
        raise clients.SmokeError("queue fullstack-jobs missing")
    job_id = f"job-{time.time_ns()}"
    payload = json.dumps(
        {"job_id": job_id, "item": "worker-item"}, separators=(",", ":")
    )
    clients.sqs_send(queue["queue_url"], payload, env)
    worker_path = Path(__file__).resolve().parent / "worker.py"
    completed = subprocess.run(
        [sys.executable, str(worker_path), "--up", up_path],
        capture_output=True,
        text=True,
        timeout=60,
    )
    if completed.returncode != 0:
        raise clients.SmokeError(
            f"worker failed: {completed.stderr.strip() or completed.stdout.strip()}"
        )
    if f"worker processed job: {job_id}" not in completed.stdout:
        raise clients.SmokeError(f"worker summary mismatch: {completed.stdout.strip()}")

    conn = clients.PgConnection(
        env["PGHOST"],
        int(env["PGPORT"]),
        env["PGDATABASE"],
        env["PGUSER"],
        env["PGPASSWORD"],
    )
    try:
        conn.connect()
        rows = conn.query(
            f"SELECT payload FROM processed_jobs WHERE job_id = '{job_id}'"
        )
        if rows != ["worker-item"]:
            raise clients.SmokeError(f"worker Postgres row mismatch: {rows!r}")
    finally:
        conn.close()

    redis = clients.RespConnection(env["REDIS_HOST"], int(env["REDIS_PORT"]))
    try:
        if redis.command("GET", f"fullstack:worker:{job_id}") != "worker-item":
            raise clients.SmokeError("worker Redis key mismatch")
    finally:
        redis.close()

    opensearch_search_marker(endpoint, job_id)


def check_api_and_lambda(up, env):
    data = up["data"]
    api = (data.get("services") or {}).get("api_gateway")
    if not api:
        raise clients.SmokeError("api_gateway missing from up.json")
    base_url = api["base_url"]
    if env.get("API_BASE_URL") != base_url:
        raise clients.SmokeError("API_BASE_URL env binding mismatch")

    status, _headers, html = clients.http_request(base_url + "/")
    if status != 200 or "Ether Fullstack Smoke" not in html:
        raise clients.SmokeError(f"API GET / failed: HTTP {status}: {html[:300]}")
    status, _headers, body = clients.http_request(base_url + "/hello")
    if status != 200:
        raise clients.SmokeError(f"API GET /hello failed: HTTP {status}: {body[:300]}")
    try:
        parsed = json.loads(body)
    except ValueError as error:
        raise clients.SmokeError(f"API GET /hello returned invalid JSON: {error}") from error
    if parsed != {"ok": True, "service": "ether-fullstack"}:
        raise clients.SmokeError(f"API GET /hello JSON mismatch: {parsed!r}")

    functions = ((data.get("services") or {}).get("lambda") or {}).get("functions", [])
    if not functions:
        raise clients.SmokeError("lambda functions missing from up.json")
    function_name = functions[0]["name"]
    endpoint = env["AWS_ENDPOINT_URL"].rstrip("/")
    invoke_url = f"{endpoint}/2015-03-31/functions/{function_name}/invocations"
    status, headers, response = clients.http_request(
        invoke_url,
        method="POST",
        body=json.dumps({"rawPath": "/hello"}, separators=(",", ":")),
        headers={
            "Content-Type": "application/json",
            "X-Amz-Invocation-Type": "RequestResponse",
        },
    )
    if status < 200 or status >= 300:
        raise clients.SmokeError(f"Lambda invoke failed: HTTP {status}: {response[:300]}")
    function_error = headers.get("X-Amz-Function-Error") or headers.get(
        "x-amz-function-error"
    )
    if function_error:
        raise clients.SmokeError(f"Lambda invoke returned function error: {function_error}")
    if "ether-fullstack" not in response:
        raise clients.SmokeError(f"Lambda invoke payload missing service marker: {response[:300]}")


def check_ecs(env):
    if env.get("ECS_CLUSTER") != "ether-fullstack":
        raise clients.SmokeError("ECS_CLUSTER env binding mismatch")
    if env.get("ECS_SERVICE_CACHE") != "cache":
        raise clients.SmokeError("ECS_SERVICE_CACHE env binding mismatch")
    for key in (
        "ECS_TASK_DEFINITION_CACHE",
        "ECS_SERVICE_CACHE_ARN",
        "ECS_TASK_CACHE_ARN",
    ):
        if not env.get(key):
            raise clients.SmokeError(f"missing ECS env binding {key}")
    service_url = env.get("ECS_SERVICE_URL_CACHE", "")
    parsed = urllib.parse.urlparse(service_url)
    if parsed.hostname != "127.0.0.1" or parsed.port != 18090:
        raise clients.SmokeError(f"unexpected ECS service URL: {service_url!r}")
    conn = clients.RespConnection(parsed.hostname, parsed.port)
    try:
        if conn.command("SET", "fullstack:ecs", "ecs-ok") != "OK":
            raise clients.SmokeError("ECS task Redis SET failed")
        if conn.command("GET", "fullstack:ecs") != "ecs-ok":
            raise clients.SmokeError("ECS task Redis GET mismatch")
    finally:
        conn.close()


def main():
    parser = argparse.ArgumentParser(description="Fullstack Ether smoke flow")
    parser.add_argument("--up", required=True, help="Path to `ether up --json` output")
    args = parser.parse_args()

    try:
        up = json.load(open(args.up, encoding="utf-8"))
    except (OSError, ValueError) as error:
        fail(f"failed to read {args.up}: {error}")
    if not up.get("ok") or up.get("command") != "up":
        fail("up.json is not a successful up response")
    data = up["data"]
    env = data.get("env") or {}
    for key in (
        "AWS_ENDPOINT_URL",
        "AWS_ACCESS_KEY_ID",
        "AWS_SECRET_ACCESS_KEY",
        "PGHOST",
        "PGPORT",
        "PGDATABASE",
        "PGUSER",
        "PGPASSWORD",
        "REDIS_HOST",
        "REDIS_PORT",
        "MEMCACHED_HOST",
        "MEMCACHED_PORT",
        "OPENSEARCH_ENDPOINT",
        "API_BASE_URL",
    ):
        if not env.get(key):
            fail(f"up.json data.env.{key} is missing")
    queues, topics, secrets, buses, subscriptions = resource_maps(up)
    migration_path = Path(__file__).resolve().parent.parent / "migrations/001_init.sql"

    try:
        statements = apply_migrations(env, migration_path)
        check_redis(env)
        check_memcached(env)
        secret_count = check_secrets(env, secrets)
        check_s3(env)
        check_sqs_fifo(env, queues)
        check_sns(env, topics, queues, subscriptions)
        check_eventbridge(env, buses, queues)
        opensearch = env["OPENSEARCH_ENDPOINT"].rstrip("/")
        wait_opensearch_health(opensearch)
        opensearch_create_index(opensearch)
        marker = f"fullstack-opensearch:{time.time_ns()}"
        status, _headers, body = clients.http_request(
            opensearch + "/fullstack-items/_doc/smoke-doc?refresh=true",
            method="PUT",
            body=json.dumps({"marker": marker, "kind": "smoke"}, separators=(",", ":")),
            headers={"Content-Type": "application/json"},
        )
        if status not in (200, 201):
            raise clients.SmokeError(
                f"OpenSearch index failed: HTTP {status}: {body[:300]}"
            )
        opensearch_search_marker(opensearch, marker)
        check_worker(args.up, env, queues, opensearch)
        check_api_and_lambda(up, env)
        check_ecs(env)
    except clients.SmokeError as error:
        fail(str(error))
    except Exception as error:  # noqa: BLE001 - CLI entrypoint reports failure
        fail(str(error))

    print(
        "fullstack smoke ok: "
        f"migrations={statements} db=1 redis=1 memcached=1 secrets={secret_count} "
        "s3=1 sqs=1 sns=1 eventbridge=1 worker=1 opensearch=1 api=2 lambda=1 ecs=1"
    )


if __name__ == "__main__":
    main()
