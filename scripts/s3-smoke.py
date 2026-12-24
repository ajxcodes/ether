#!/usr/bin/env python3
"""S3 SigV4 round-trip helper for the Ether container smoke test.

Usage:
    python3 scripts/s3-smoke.py <up.json> <bucket> <key> <payload>

Reads the MiniStack endpoint and dummy credentials from the `data.env` object
emitted by `ether up --json`, signs requests with AWS Signature Version 4
(SigV4) using HMAC-SHA-256 and only the Python standard library, creates the
bucket, PUTs the payload object, and verifies a byte-exact GET round trip.
"""

import datetime
import hashlib
import hmac
import json
import sys
import urllib.error
import urllib.request

SERVICE = "s3"
ALGORITHM = "AWS4-HMAC-SHA256"


def die(message):
    print(f"s3-smoke: {message}", file=sys.stderr)
    sys.exit(1)


def uri_encode(value, safe="/-_.~"):
    encoded = []
    for byte in value.encode("utf-8"):
        char = chr(byte)
        if char.isascii() and (char.isalnum() or char in safe):
            encoded.append(char)
        else:
            encoded.append(f"%{byte:02X}")
    return "".join(encoded)


def sign(key, message):
    return hmac.new(key, message.encode("utf-8"), hashlib.sha256).digest()


def signing_key(secret_key, date_stamp, region):
    key = ("AWS4" + secret_key).encode("utf-8")
    key = sign(key, date_stamp)
    key = sign(key, region)
    key = sign(key, SERVICE)
    return sign(key, "aws4_request")


def request(method, path, body, env):
    if body is None:
        body = b""
    endpoint = env["AWS_ENDPOINT_URL"].rstrip("/")
    if not endpoint.startswith("http://"):
        die(f"unsupported AWS_ENDPOINT_URL: {endpoint}")
    host = endpoint[len("http://") :].split("/", 1)[0]
    region = env.get("AWS_REGION") or env.get("AWS_DEFAULT_REGION")
    access_key = env["AWS_ACCESS_KEY_ID"]
    secret_key = env["AWS_SECRET_ACCESS_KEY"]

    now = datetime.datetime.now(datetime.timezone.utc)
    amz_date = now.strftime("%Y%m%dT%H%M%SZ")
    date_stamp = now.strftime("%Y%m%d")
    payload_hash = hashlib.sha256(body).hexdigest()
    canonical_uri = uri_encode(path)
    signed_headers = "host;x-amz-content-sha256;x-amz-date"
    canonical_headers = (
        f"host:{host}\n"
        f"x-amz-content-sha256:{payload_hash}\n"
        f"x-amz-date:{amz_date}\n"
    )
    canonical_request = "\n".join(
        [
            method,
            canonical_uri,
            "",
            canonical_headers,
            signed_headers,
            payload_hash,
        ]
    )
    scope = f"{date_stamp}/{region}/{SERVICE}/aws4_request"
    string_to_sign = "\n".join(
        [
            ALGORITHM,
            amz_date,
            scope,
            hashlib.sha256(canonical_request.encode("utf-8")).hexdigest(),
        ]
    )
    signature = hmac.new(
        signing_key(secret_key, date_stamp, region),
        string_to_sign.encode("utf-8"),
        hashlib.sha256,
    ).hexdigest()
    authorization = (
        f"{ALGORITHM} Credential={access_key}/{scope}, "
        f"SignedHeaders={signed_headers}, Signature={signature}"
    )

    req = urllib.request.Request(
        f"{endpoint}{path}",
        data=body if method == "PUT" else None,
        method=method,
        headers={
            "Host": host,
            "x-amz-content-sha256": payload_hash,
            "x-amz-date": amz_date,
            "Authorization": authorization,
        },
    )
    try:
        with urllib.request.urlopen(req) as response:
            return response.status, response.read()
    except urllib.error.HTTPError as error:
        return error.code, error.read()


def main():
    if len(sys.argv) != 5:
        die("usage: s3-smoke.py <up.json> <bucket> <key> <payload>")
    up_path, bucket, key, payload = sys.argv[1:]
    try:
        up = json.load(open(up_path, encoding="utf-8"))
    except (OSError, ValueError) as error:
        die(f"failed to read {up_path}: {error}")

    try:
        env = up["data"]["env"]
        for field in (
            "AWS_ENDPOINT_URL",
            "AWS_ACCESS_KEY_ID",
            "AWS_SECRET_ACCESS_KEY",
        ):
            if not isinstance(env.get(field), str) or not env[field]:
                die(f"up.json data.env.{field} is missing")
        if not (env.get("AWS_REGION") or env.get("AWS_DEFAULT_REGION")):
            die("up.json data.env has no AWS_REGION or AWS_DEFAULT_REGION")
    except (KeyError, TypeError) as error:
        die(f"up.json is missing data.env fields: {error}")

    bucket_path = "/" + uri_encode(bucket)
    object_path = bucket_path + "/" + uri_encode(key)
    payload_bytes = payload.encode("utf-8")

    status, body = request("PUT", bucket_path, b"", env)
    if status not in (200, 204, 409):
        die(
            f"PUT {bucket_path} failed: HTTP {status}: "
            f"{body.decode('utf-8', 'replace')}"
        )

    status, body = request("PUT", object_path, payload_bytes, env)
    if not (200 <= status < 300):
        die(
            f"PUT {object_path} failed: HTTP {status}: "
            f"{body.decode('utf-8', 'replace')}"
        )

    status, body = request("GET", object_path, None, env)
    if status != 200:
        die(
            f"GET {object_path} failed: HTTP {status}: "
            f"{body.decode('utf-8', 'replace')}"
        )
    if body != payload_bytes:
        die(
            f"GET {object_path} payload mismatch: expected {payload_bytes!r}, "
            f"got {body!r}"
        )

    print(f"S3 round trip ok: PUT/GET {bucket}/{key} ({len(payload_bytes)} bytes)")


if __name__ == "__main__":
    main()
