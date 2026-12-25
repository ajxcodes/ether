#!/usr/bin/env python3
"""Messaging smoke helper for the Ether container smoke test.

Exercises Secrets Manager, SQS (standard and FIFO), SNS fanout to SQS, and
EventBridge rule/target delivery through MiniStack using a pure Python stdlib
SigV4 client (HMAC-SHA-256). Emits no secret values in its own output.
"""

import argparse
import datetime
import hashlib
import hmac
import json
import sys
import time
import urllib.error
import urllib.request
import xml.etree.ElementTree as ET

ALGORITHM = "AWS4-HMAC-SHA256"
SERVICE_SQS = "sqs"
SERVICE_SNS = "sns"
SERVICE_SECRETS = "secretsmanager"
SERVICE_EVENTS = "events"


def die(message):
    print(f"messaging-smoke: {message}", file=sys.stderr)
    sys.exit(1)


def percent_encode(value):
    encoded = []
    for byte in str(value).encode("utf-8"):
        char = chr(byte)
        if char.isascii() and (char.isalnum() or char in "-_.~"):
            encoded.append(char)
        else:
            encoded.append(f"%{byte:02X}")
    return "".join(encoded)


def encode_form(params):
    return "&".join(
        f"{percent_encode(key)}={percent_encode(value)}" for key, value in params
    )


def sign(key, message):
    return hmac.new(key, message.encode("utf-8"), hashlib.sha256).digest()


def signing_key(secret_key, date_stamp, region, service):
    key = ("AWS4" + secret_key).encode("utf-8")
    key = sign(key, date_stamp)
    key = sign(key, region)
    key = sign(key, service)
    return sign(key, "aws4_request")


def signed_request(service, method, path, body, headers, env):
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

    request_headers = dict(headers)
    request_headers["Host"] = host
    request_headers["x-amz-date"] = amz_date
    request_headers["x-amz-content-sha256"] = payload_hash

    canonical = {}
    for key, value in request_headers.items():
        canonical[key.lower()] = " ".join(str(value).strip().split())
    signed_headers = ";".join(sorted(canonical))
    canonical_headers = "".join(
        f"{key}:{canonical[key]}\n" for key in sorted(canonical)
    )
    canonical_request = "\n".join(
        [
            method,
            path,
            "",
            canonical_headers,
            signed_headers,
            payload_hash,
        ]
    )
    scope = f"{date_stamp}/{region}/{service}/aws4_request"
    string_to_sign = "\n".join(
        [
            ALGORITHM,
            amz_date,
            scope,
            hashlib.sha256(canonical_request.encode("utf-8")).hexdigest(),
        ]
    )
    signature = hmac.new(
        signing_key(secret_key, date_stamp, region, service),
        string_to_sign.encode("utf-8"),
        hashlib.sha256,
    ).hexdigest()
    authorization = (
        f"{ALGORITHM} Credential={access_key}/{scope}, "
        f"SignedHeaders={signed_headers}, Signature={signature}"
    )
    final_headers = {key: str(value) for key, value in request_headers.items()}
    final_headers["Authorization"] = authorization

    req = urllib.request.Request(
        f"{endpoint}{path}",
        data=body if method == "POST" else None,
        method=method,
        headers=final_headers,
    )
    try:
        with urllib.request.urlopen(req) as response:
            return response.status, response.read()
    except urllib.error.HTTPError as error:
        return error.code, error.read()


def call_json(service, target_prefix, action, payload, env):
    body = json.dumps(payload, separators=(",", ":")).encode("utf-8")
    status, response_body = signed_request(
        service,
        "POST",
        "/",
        body,
        {
            "Content-Type": "application/x-amz-json-1.1",
            "X-Amz-Target": f"{target_prefix}.{action}",
        },
        env,
    )
    if not (200 <= status < 300):
        die(
            f"{target_prefix}.{action} failed: HTTP {status}: "
            f"{response_body.decode('utf-8', 'replace')[:400]}"
        )
    try:
        return json.loads(response_body.decode("utf-8"))
    except ValueError:
        return {}


def call_query(service, version, action, params, env):
    body = encode_form([("Action", action), ("Version", version), *params]).encode(
        "utf-8"
    )
    status, response_body = signed_request(
        service,
        "POST",
        "/",
        body,
        {"Content-Type": "application/x-www-form-urlencoded"},
        env,
    )
    if not (200 <= status < 300):
        die(
            f"{service.upper()} {action} failed: HTTP {status}: "
            f"{response_body.decode('utf-8', 'replace')[:400]}"
        )
    return response_body


def local_name(tag):
    return tag.rsplit("}", 1)[-1]


def parse_xml(body):
    try:
        return ET.fromstring(body)
    except ET.ParseError as error:
        die(f"invalid XML response: {error}")


def first_text(root, name):
    for element in root.iter():
        if local_name(element.tag) == name and element.text is not None:
            return element.text
    return None


def queue_body_messages(root):
    messages = []
    for message in root.iter():
        if local_name(message.tag) == "Message":
            for child in message:
                if local_name(child.tag) == "Body" and child.text is not None:
                    messages.append(child.text)
    return messages


def sqs_receive(queue_url, env, wait_seconds=0):
    body = call_query(
        SERVICE_SQS,
        "2012-11-05",
        "ReceiveMessage",
        [
            ("QueueUrl", queue_url),
            ("MaxNumberOfMessages", "1"),
            ("WaitTimeSeconds", str(wait_seconds)),
            ("VisibilityTimeout", "30"),
        ],
        env,
    )
    return queue_body_messages(parse_xml(body))


def sqs_send(queue_url, message_body, env, fifo=False, dedup_id=None):
    params = [
        ("QueueUrl", queue_url),
        ("MessageBody", message_body),
    ]
    if fifo:
        params.append(("MessageGroupId", "ether-smoke"))
        params.append(
            ("MessageDeduplicationId", dedup_id or hashlib.sha256(message_body.encode()).hexdigest())
        )
    call_query(SERVICE_SQS, "2012-11-05", "SendMessage", params, env)


def wait_for_queue_message(queue_url, env, predicate, timeout=15.0):
    deadline = time.time() + timeout
    while time.time() < deadline:
        for body in sqs_receive(queue_url, env, wait_seconds=1):
            if predicate(body):
                return body
        time.sleep(0.25)
    return None


def check_secrets(expectations, env):
    for name, expected in expectations:
        response = call_json(
            SERVICE_SECRETS,
            "secretsmanager",
            "GetSecretValue",
            {"SecretId": name},
            env,
        )
        actual = response.get("SecretString")
        if actual != expected:
            die(f"secret {name} value mismatch")
    if expectations:
        print(f"Secrets Manager read-back ok: {len(expectations)} secret(s)")


def resources_from_up(up):
    data = up.get("data") or {}
    resources = data.get("resources") or {}
    queues = {entry["name"]: entry for entry in resources.get("queues", [])}
    topics = {entry["name"]: entry for entry in resources.get("topics", [])}
    subscriptions = resources.get("subscriptions", [])
    return queues, topics, subscriptions


def check_sqs_queues(queue_names, env, queues):
    for name in queue_names:
        queue = queues.get(name)
        if not queue:
            die(f"SQS queue {name} missing from up.json resources")
        attributes = call_query(
            SERVICE_SQS,
            "2012-11-05",
            "GetQueueAttributes",
            [("QueueUrl", queue["queue_url"]), ("AttributeName.1", "QueueArn")],
            env,
        )
        root = parse_xml(attributes)
        arn = None
        for element in root.iter():
            if local_name(element.tag) == "Attribute":
                key = None
                value = None
                for child in element:
                    if local_name(child.tag) == "Name":
                        key = child.text
                    elif local_name(child.tag) == "Value":
                        value = child.text
                if key == "QueueArn":
                    arn = value
        if not arn or not arn.startswith("arn:aws:sqs:"):
            die(f"SQS queue {name} GetQueueAttributes missing QueueArn")
        payload = f"ether-sqs-smoke:{name}:{int(time.time() * 1000)}"
        sqs_send(queue["queue_url"], payload, env)
        received = wait_for_queue_message(
            queue["queue_url"], env, lambda body, payload=payload: payload in body
        )
        if received is None:
            die(f"SQS queue {name} did not deliver sent message")
    if queue_names:
        print(f"SQS send/receive ok: {len(queue_names)} queue(s)")


def check_fifo_queues(queue_names, env, queues):
    for name in queue_names:
        queue = queues.get(name)
        if not queue:
            die(f"SQS FIFO queue {name} missing from up.json resources")
        payload = f"ether-fifo-smoke:{name}:{int(time.time() * 1000)}"
        sqs_send(
            queue["queue_url"],
            payload,
            env,
            fifo=True,
            dedup_id=f"ether-fifo-{int(time.time() * 1000)}",
        )
        received = wait_for_queue_message(
            queue["queue_url"], env, lambda body, payload=payload: payload in body
        )
        if received is None:
            die(f"SQS FIFO queue {name} did not deliver sent message")
    if queue_names:
        print(f"SQS FIFO send/receive ok: {len(queue_names)} queue(s)")


def check_sns_fanout(topic_name, env, queues, topics, subscriptions):
    if not topic_name:
        return
    topic = topics.get(topic_name)
    if not topic:
        die(f"SNS topic {topic_name} missing from up.json resources")
    subscribed_queues = [
        subscription["queue"]
        for subscription in subscriptions
        if subscription["topic"] == topic_name
    ]
    if not subscribed_queues:
        die(f"SNS topic {topic_name} has no subscription queues in up.json")
    payload = f"ether-sns-smoke:{topic_name}:{int(time.time() * 1000)}"
    call_query(
        SERVICE_SNS,
        "2010-03-31",
        "Publish",
        [("TopicArn", topic["topic_arn"]), ("Message", payload)],
        env,
    )
    for queue_name in subscribed_queues:
        queue = queues.get(queue_name)
        if not queue:
            die(f"SNS subscribed queue {queue_name} missing from up.json resources")
        received = wait_for_queue_message(
            queue["queue_url"], env, lambda body, payload=payload: payload in body
        )
        if received is None:
            die(f"SNS fanout to {queue_name} did not deliver published message")
    print(f"SNS fanout ok: {len(subscribed_queues)} queue(s)")


def contains_string(value, needle):
    if isinstance(value, str):
        return needle in value
    if isinstance(value, dict):
        return any(contains_string(item, needle) for item in value.values())
    if isinstance(value, list):
        return any(contains_string(item, needle) for item in value)
    return False


def check_eventbridge(args, env, queues):
    if not args.event_bus:
        return
    detail = json.loads(args.event_detail)
    response = call_json(
        SERVICE_EVENTS,
        "AWSEvents",
        "PutEvents",
        {
            "Entries": [
                {
                    "Source": args.event_source,
                    "DetailType": args.event_detail_type,
                    "Detail": json.dumps(detail, separators=(",", ":")),
                    "EventBusName": args.event_bus,
                }
            ]
        },
        env,
    )
    if int(response.get("FailedEntryCount", 0)) != 0:
        die(f"EventBridge PutEvents reported failures: {response}")
    queue = queues.get(args.event_queue)
    if not queue:
        die(f"EventBridge target queue {args.event_queue} missing from up.json resources")

    def matches(body):
        try:
            parsed = json.loads(body)
        except ValueError:
            return args.event_source in body
        return contains_string(parsed, args.event_source) or contains_string(
            parsed, args.event_detail_type
        )

    received = wait_for_queue_message(queue["queue_url"], env, matches, timeout=20.0)
    if received is None:
        die(
            f"EventBridge rule/target {args.event_bus}/{args.event_rule} did not deliver event"
        )
    print(f"EventBridge rule/target delivery ok: {args.event_bus}/{args.event_rule}")


def main():
    parser = argparse.ArgumentParser(description="Ether messaging smoke client")
    parser.add_argument("--up", required=True)
    parser.add_argument("--expect-secret", action="append", default=[])
    parser.add_argument("--sqs-queue", action="append", default=[])
    parser.add_argument("--fifo-queue", action="append", default=[])
    parser.add_argument("--fanout-topic")
    parser.add_argument("--event-bus")
    parser.add_argument("--event-rule", default="")
    parser.add_argument("--event-queue", default="")
    parser.add_argument("--event-source", default="ether.smoke")
    parser.add_argument("--event-detail-type", default="EtherSmoke")
    parser.add_argument("--event-detail", default="{}")
    parser.add_argument("--assert-absent", action="append", default=[])
    args = parser.parse_args()

    try:
        up = json.load(open(args.up, encoding="utf-8"))
    except (OSError, ValueError) as error:
        die(f"failed to read {args.up}: {error}")
    if not up.get("ok"):
        die("up.json is not a successful up response")
    env = (up.get("data") or {}).get("env") or {}
    for field in (
        "AWS_ENDPOINT_URL",
        "AWS_ACCESS_KEY_ID",
        "AWS_SECRET_ACCESS_KEY",
    ):
        if not isinstance(env.get(field), str) or not env[field]:
            die(f"up.json data.env.{field} is missing")
    if not (env.get("AWS_REGION") or env.get("AWS_DEFAULT_REGION")):
        die("up.json data.env has no AWS_REGION or AWS_DEFAULT_REGION")

    expectations = []
    for item in args.expect_secret:
        if "=" not in item:
            die("--expect-secret must be name=value")
        expectations.append(tuple(item.split("=", 1)))
    queues, topics, subscriptions = resources_from_up(up)

    for path in args.assert_absent:
        try:
            contents = open(path, encoding="utf-8").read()
        except OSError as error:
            die(f"failed to read {path}: {error}")
        for name, value in expectations:
            if value != "ether-local" and value in contents:
                die(f"secret {name} value leaked into {path}")

    check_secrets(expectations, env)
    check_sqs_queues(args.sqs_queue, env, queues)
    check_fifo_queues(args.fifo_queue, env, queues)
    check_sns_fanout(args.fanout_topic, env, queues, topics, subscriptions)
    check_eventbridge(args, env, queues)


if __name__ == "__main__":
    main()
