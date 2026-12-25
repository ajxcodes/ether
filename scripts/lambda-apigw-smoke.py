#!/usr/bin/env python3
"""Lambda Docker execution and API Gateway v2 Lambda proxy smoke helper.

Reads the `ether up --json` output, invokes the declared Lambda function
directly through the MiniStack Lambda REST API, and performs a GET against the
deterministic execute-api route to verify Lambda proxy invocation.
"""

import argparse
import json
import sys
import urllib.error
import urllib.request


def die(message):
    print(f"lambda-apigw-smoke: {message}", file=sys.stderr)
    sys.exit(1)


def http_request(url, method="GET", body=None, headers=None, timeout=60):
    headers = dict(headers or {})
    data = None
    if body is not None:
        data = body.encode("utf-8")
    req = urllib.request.Request(url, data=data, method=method, headers=headers)
    try:
        with urllib.request.urlopen(req, timeout=timeout) as response:
            return response.status, dict(response.headers), response.read().decode("utf-8", "replace")
    except urllib.error.HTTPError as error:
        return error.code, dict(error.headers), error.read().decode("utf-8", "replace")


def main():
    parser = argparse.ArgumentParser(description="Lambda + API Gateway v2 smoke helper")
    parser.add_argument("--up", required=True, help="Path to `ether up --json` output")
    parser.add_argument("--function", required=True)
    parser.add_argument("--route", required=True, help="HTTP route path such as /hello")
    parser.add_argument("--expected-body", required=True)
    args = parser.parse_args()

    with open(args.up, encoding="utf-8") as handle:
        response = json.load(handle)
    if not response.get("ok") or response.get("command") != "up":
        die(f"up response was not successful: {response}")
    data = response["data"]
    functions = data.get("services", {}).get("lambda", {}).get("functions", [])
    function = next((item for item in functions if item.get("name") == args.function), None)
    if function is None:
        die(f"lambda function {args.function!r} missing from up output")
    if not str(function.get("arn", "")).startswith("arn:aws:lambda:"):
        die(f"unexpected Lambda ARN: {function.get('arn')!r}")

    api = data.get("services", {}).get("api_gateway")
    if not api:
        die("api_gateway missing from up output")
    base_url = api.get("base_url", "")
    if data.get("env", {}).get("API_BASE_URL") != base_url:
        die("up env API_BASE_URL does not match api_gateway base_url")

    endpoint = data["env"]["AWS_ENDPOINT_URL"].rstrip("/")
    invoke_url = f"{endpoint}/2015-03-31/functions/{args.function}/invocations"
    status, headers, payload = http_request(
        invoke_url,
        method="POST",
        body="{}",
        headers={
            "Content-Type": "application/json",
            "X-Amz-Invocation-Type": "RequestResponse",
        },
    )
    if status < 200 or status >= 300:
        die(f"Lambda Invoke failed: HTTP {status}: {payload[:300]}")
    function_error = headers.get("X-Amz-Function-Error") or headers.get("x-amz-function-error")
    if function_error:
        die(f"Lambda Invoke returned function error: {function_error}")
    if args.expected_body not in payload:
        try:
            decoded = json.loads(payload)
        except ValueError:
            decoded = payload
        if isinstance(decoded, dict):
            body = decoded.get("body")
            if body != args.expected_body:
                die(f"Lambda Invoke payload missing expected body: {payload[:300]}")
        else:
            die(f"Lambda Invoke payload missing expected body: {payload[:300]}")
    print(f"lambda invoke status: {status}")

    route_path = args.route if args.route.startswith("/") else "/" + args.route
    route = next(
        (
            item
            for item in api.get("routes", [])
            if item.get("path") == route_path
            or str(item.get("route_key", "")).endswith(" " + route_path)
        ),
        None,
    )
    if route is None:
        die(f"route {route_path!r} missing from api_gateway metadata")
    if not str(route.get("url", "")).startswith(base_url):
        die(f"route URL {route.get('url')!r} does not use base URL {base_url!r}")
    status, _headers, body = http_request(route["url"], method="GET", timeout=60)
    if status != 200:
        die(f"API Gateway route {route_path} failed: HTTP {status}: {body[:300]}")
    if body != args.expected_body:
        die(f"API Gateway route returned {body!r}, expected {args.expected_body!r}")
    print(f"api gateway route status: {status}")


if __name__ == "__main__":
    try:
        main()
    except Exception as error:  # noqa: BLE001 - CLI smoke entrypoint reports failure
        die(str(error))
