#!/usr/bin/env python3
"""OpenSearch dataplane smoke helper for the Ether container smoke test.

Checks `_cluster/health`, creates an index, stores a document with refresh=true,
and verifies it through `_search` using only the Python standard library.
"""

import argparse
import json
import sys
import time
import urllib.error
import urllib.request

INDEX = "ether-smoke-index"
DOCUMENT_ID = "1"
MARKER = "ether-opensearch-smoke"


def die(message):
    print(f"opensearch-smoke: {message}", file=sys.stderr)
    sys.exit(1)


def request(endpoint, method, path, body=None, timeout=10):
    data = None
    headers = {}
    if body is not None:
        data = json.dumps(body).encode("utf-8")
        headers["Content-Type"] = "application/json"
    req = urllib.request.Request(
        f"{endpoint}{path}", data=data, method=method, headers=headers
    )
    try:
        with urllib.request.urlopen(req, timeout=timeout) as response:
            return response.status, response.read().decode("utf-8", "replace")
    except urllib.error.HTTPError as error:
        return error.code, error.read().decode("utf-8", "replace")


def wait_for_health(endpoint, attempts=30):
    last_error = None
    for _ in range(attempts):
        try:
            status, body = request(endpoint, "GET", "/_cluster/health")
        except OSError as error:
            last_error = str(error)
            time.sleep(0.5)
            continue
        if status == 200:
            payload = json.loads(body)
            cluster_status = str(payload.get("status", "")).lower()
            if cluster_status in {"green", "yellow"}:
                return cluster_status
            last_error = f"cluster status {cluster_status!r}"
        else:
            last_error = f"HTTP {status}: {body[:200]}"
        time.sleep(0.5)
    die(f"_cluster/health did not become ready: {last_error}")


def main():
    parser = argparse.ArgumentParser(description="OpenSearch health/index/search smoke helper")
    parser.add_argument("--endpoint", required=True)
    args = parser.parse_args()
    endpoint = args.endpoint.rstrip("/")

    cluster_status = wait_for_health(endpoint)
    print(f"cluster status: {cluster_status}")

    status, body = request(
        endpoint,
        "PUT",
        f"/{INDEX}?pretty",
        {"settings": {"number_of_shards": 1, "number_of_replicas": 0}},
    )
    if status not in (200, 201) and "resource_already_exists_exception" not in body:
        die(f"create index failed: HTTP {status}: {body[:300]}")

    status, body = request(
        endpoint,
        "PUT",
        f"/{INDEX}/_doc/{DOCUMENT_ID}?refresh=true",
        {"message": MARKER},
    )
    if status not in (200, 201):
        die(f"index document failed: HTTP {status}: {body[:300]}")

    status, body = request(
        endpoint,
        "POST",
        f"/{INDEX}/_search",
        {"query": {"match": {"message": MARKER}}},
    )
    if status != 200:
        die(f"_search failed: HTTP {status}: {body[:300]}")
    payload = json.loads(body)
    hits = payload.get("hits", {}).get("hits", [])
    if not hits:
        die(f"_search did not return the indexed document: {body[:300]}")
    print("search hits: " + str(len(hits)))


if __name__ == "__main__":
    try:
        main()
    except Exception as error:  # noqa: BLE001 - CLI smoke entrypoint reports failure
        die(str(error))
