"""Stdlib-only clients for the fullstack smoke fixture.

Covers Postgres wire protocol, RESP (Redis), Memcached text protocol, SigV4
S3/SQS/SNS/EventBridge/Secrets Manager HTTP APIs, SQS/SNS/EventBridge XML and
JSON helpers, OpenSearch/API Gateway/Lambda HTTP helpers.
"""

import base64
import datetime
import hashlib
import hmac
import json
import os
import socket
import struct
import time
import urllib.error
import urllib.request
import xml.etree.ElementTree as ET

ALGORITHM = "AWS4-HMAC-SHA256"
SERVICE_S3 = "s3"
SERVICE_SQS = "sqs"
SERVICE_SNS = "sns"
SERVICE_SECRETS = "secretsmanager"
SERVICE_EVENTS = "events"


class SmokeError(RuntimeError):
    pass


def percent_encode(value):
    encoded = []
    for byte in str(value).encode("utf-8"):
        char = chr(byte)
        if char.isascii() and (char.isalnum() or char in "-_.~"):
            encoded.append(char)
        else:
            encoded.append(f"%{byte:02X}")
    return "".join(encoded)


def uri_encode(value, safe="/-_.~"):
    encoded = []
    for byte in value.encode("utf-8"):
        char = chr(byte)
        if char.isascii() and (char.isalnum() or char in safe):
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
        raise SmokeError(f"unsupported AWS_ENDPOINT_URL: {endpoint}")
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
        [method, path, "", canonical_headers, signed_headers, payload_hash]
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
        data=body if method in ("POST", "PUT") else None,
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
        raise SmokeError(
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
        raise SmokeError(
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
        raise SmokeError(f"invalid XML response: {error}") from error


def first_text(root, name):
    for element in root.iter():
        if local_name(element.tag) == name and element.text is not None:
            return element.text
    return None


def parse_sqs_messages(root):
    messages = []
    for message in root.iter():
        if local_name(message.tag) == "Message":
            body = None
            receipt = None
            for child in message:
                if local_name(child.tag) == "Body":
                    body = child.text or ""
                elif local_name(child.tag) == "ReceiptHandle":
                    receipt = child.text or ""
            messages.append((body, receipt))
    return messages


def sqs_send(queue_url, message_body, env, fifo=False, dedup_id=None):
    params = [("QueueUrl", queue_url), ("MessageBody", message_body)]
    if fifo:
        params.append(("MessageGroupId", "ether-fullstack"))
        params.append(
            (
                "MessageDeduplicationId",
                dedup_id or hashlib.sha256(message_body.encode()).hexdigest(),
            )
        )
    call_query(SERVICE_SQS, "2012-11-05", "SendMessage", params, env)


def sqs_receive(queue_url, env, wait_seconds=0, max_messages=1):
    body = call_query(
        SERVICE_SQS,
        "2012-11-05",
        "ReceiveMessage",
        [
            ("QueueUrl", queue_url),
            ("MaxNumberOfMessages", str(max_messages)),
            ("WaitTimeSeconds", str(wait_seconds)),
            ("VisibilityTimeout", "30"),
        ],
        env,
    )
    return parse_sqs_messages(parse_xml(body))


def sqs_delete(queue_url, receipt_handle, env):
    call_query(
        SERVICE_SQS,
        "2012-11-05",
        "DeleteMessage",
        [("QueueUrl", queue_url), ("ReceiptHandle", receipt_handle)],
        env,
    )


def wait_for_sqs_message(queue_url, env, predicate, timeout=20.0, delete=True):
    deadline = time.time() + timeout
    while time.time() < deadline:
        for body, receipt in sqs_receive(queue_url, env, wait_seconds=1):
            if body is not None and predicate(body):
                if delete and receipt:
                    sqs_delete(queue_url, receipt, env)
                return body
        time.sleep(0.25)
    return None


def sns_publish(topic_arn, message, env):
    call_query(
        SERVICE_SNS,
        "2010-03-31",
        "Publish",
        [("TopicArn", topic_arn), ("Message", message)],
        env,
    )


def eventbridge_put_event(bus_name, source, detail_type, detail, env):
    response = call_json(
        SERVICE_EVENTS,
        "AWSEvents",
        "PutEvents",
        {
            "Entries": [
                {
                    "Source": source,
                    "DetailType": detail_type,
                    "Detail": json.dumps(detail, separators=(",", ":")),
                    "EventBusName": bus_name,
                }
            ]
        },
        env,
    )
    if int(response.get("FailedEntryCount", 0)) != 0:
        raise SmokeError(f"EventBridge PutEvents reported failures: {response}")


def get_secret(name, env):
    response = call_json(
        SERVICE_SECRETS,
        "secretsmanager",
        "GetSecretValue",
        {"SecretId": name},
        env,
    )
    return response.get("SecretString")


def s3_request(method, path, body, env):
    if body is None:
        body = b""
    status, response = signed_request(
        SERVICE_S3,
        method,
        uri_encode(path),
        body,
        {},
        env,
    )
    return status, response


def s3_ensure_bucket(bucket, env):
    status, body = s3_request("PUT", "/" + bucket, b"", env)
    if status not in (200, 204, 409):
        raise SmokeError(
            f"S3 bucket create failed: HTTP {status}: {body.decode('utf-8', 'replace')}"
        )


def s3_put_object(bucket, key, payload, env):
    body = payload.encode("utf-8") if isinstance(payload, str) else payload
    status, response = s3_request("PUT", f"/{bucket}/{key}", body, env)
    if not (200 <= status < 300):
        raise SmokeError(
            f"S3 PUT failed: HTTP {status}: {response.decode('utf-8', 'replace')}"
        )


def s3_get_object(bucket, key, env):
    status, response = s3_request("GET", f"/{bucket}/{key}", None, env)
    if status != 200:
        raise SmokeError(
            f"S3 GET failed: HTTP {status}: {response.decode('utf-8', 'replace')}"
        )
    return response


# --- Redis RESP ---


def encode_resp(*parts):
    encoded = bytearray()
    encoded.extend(f"*{len(parts)}\r\n".encode("utf-8"))
    for part in parts:
        data = part.encode("utf-8") if isinstance(part, str) else part
        encoded.extend(f"${len(data)}\r\n".encode("utf-8"))
        encoded.extend(data)
        encoded.extend(b"\r\n")
    return bytes(encoded)


class RespConnection:
    def __init__(self, host, port, timeout=10.0):
        self.sock = socket.create_connection((host, port), timeout=timeout)
        self.sock.settimeout(timeout)
        self.buffer = b""

    def close(self):
        try:
            self.sock.close()
        except OSError:
            pass

    def read_line(self):
        while b"\r\n" not in self.buffer:
            chunk = self.sock.recv(4096)
            if not chunk:
                raise SmokeError("unexpected EOF while reading RESP response")
            self.buffer += chunk
        line, self.buffer = self.buffer.split(b"\r\n", 1)
        return line

    def read_exact(self, length):
        while len(self.buffer) < length:
            chunk = self.sock.recv(4096)
            if not chunk:
                raise SmokeError("unexpected EOF while reading RESP bulk string")
            self.buffer += chunk
        data = self.buffer[:length]
        self.buffer = self.buffer[length:]
        return data

    def read_value(self):
        line = self.read_line()
        if not line:
            raise SmokeError("empty RESP response line")
        prefix = line[:1]
        payload = line[1:]
        if prefix == b"+":
            return payload.decode("utf-8")
        if prefix == b"-":
            raise SmokeError(f"RESP error: {payload.decode('utf-8', 'replace')}")
        if prefix == b":":
            return int(payload)
        if prefix == b"$":
            length = int(payload)
            if length < 0:
                return None
            data = self.read_exact(length)
            self.read_exact(2)
            return data.decode("utf-8")
        if prefix == b"*":
            count = int(payload)
            if count < 0:
                return None
            return [self.read_value() for _ in range(count)]
        raise SmokeError(f"unsupported RESP prefix: {prefix!r}")

    def command(self, *parts):
        self.sock.sendall(encode_resp(*parts))
        return self.read_value()


# --- Memcached ---


class MemcachedConnection:
    def __init__(self, host, port, timeout=10.0):
        self.sock = socket.create_connection((host, port), timeout=timeout)
        self.sock.settimeout(timeout)
        self.buffer = b""

    def close(self):
        try:
            self.sock.close()
        except OSError:
            pass

    def read_line(self):
        while b"\r\n" not in self.buffer:
            chunk = self.sock.recv(4096)
            if not chunk:
                raise SmokeError("unexpected EOF while reading Memcached response")
            self.buffer += chunk
        line, self.buffer = self.buffer.split(b"\r\n", 1)
        return line

    def read_exact(self, length):
        while len(self.buffer) < length:
            chunk = self.sock.recv(4096)
            if not chunk:
                raise SmokeError("unexpected EOF while reading Memcached data")
            self.buffer += chunk
        data = self.buffer[:length]
        self.buffer = self.buffer[length:]
        return data

    def set(self, key, value):
        data = value.encode("utf-8")
        self.sock.sendall(
            f"set {key} 0 60 {len(data)}\r\n".encode("utf-8") + data + b"\r\n"
        )
        response = self.read_line().decode("utf-8", "replace")
        if response != "STORED":
            raise SmokeError(f"Memcached set failed: {response!r}")

    def get(self, key):
        self.sock.sendall(f"get {key}\r\n".encode("utf-8"))
        header = self.read_line().decode("utf-8", "replace")
        parts = header.split()
        if len(parts) != 4 or parts[0] != "VALUE" or parts[1] != key:
            raise SmokeError(f"unexpected Memcached VALUE header: {header!r}")
        length = int(parts[3])
        data = self.read_exact(length)
        self.read_exact(2)
        end_line = self.read_line().decode("utf-8", "replace")
        if end_line != "END":
            raise SmokeError(f"missing Memcached END marker: {end_line!r}")
        return data.decode("utf-8")


# --- Postgres wire client ---


class PgError(SmokeError):
    pass


def parse_error_response(payload):
    fields = {}
    index = 0
    while index < len(payload):
        code = payload[index : index + 1]
        if code == b"\x00":
            break
        end = payload.find(b"\x00", index + 1)
        if end == -1:
            break
        fields[code] = payload[index + 1 : end].decode("utf-8", "replace")
        index = end + 1
    severity = fields.get(b"S", "ERROR")
    message = fields.get(b"M", "unknown error")
    detail = fields.get(b"D")
    if detail:
        return f"{severity}: {message} ({detail})"
    return f"{severity}: {message}"


class PgConnection:
    def __init__(self, host, port, database, user, password, timeout=15.0):
        self.host = host
        self.port = int(port)
        self.database = database
        self.user = user
        self.password = password
        self.sock = socket.create_connection((host, self.port), timeout=timeout)
        self.sock.settimeout(timeout)
        self.auth_state = {}

    def close(self):
        try:
            self.sock.close()
        except OSError:
            pass

    def _recv_exact(self, count):
        chunks = []
        remaining = count
        while remaining > 0:
            chunk = self.sock.recv(remaining)
            if not chunk:
                raise PgError("server closed the connection")
            chunks.append(chunk)
            remaining -= len(chunk)
        return b"".join(chunks)

    def _read_message(self):
        msg_type = self._recv_exact(1)
        length = struct.unpack("!I", self._recv_exact(4))[0]
        if length < 4:
            raise PgError(f"invalid postgres message length {length}")
        payload = self._recv_exact(length - 4)
        return msg_type, payload

    def _send(self, msg_type, payload):
        self.sock.sendall(msg_type + struct.pack("!I", len(payload) + 4) + payload)

    def connect(self):
        params = [
            b"user\x00" + self.user.encode("utf-8") + b"\x00",
            b"database\x00" + self.database.encode("utf-8") + b"\x00",
            b"client_encoding\x00UTF8\x00",
        ]
        body = struct.pack("!I", 196608) + b"".join(params) + b"\x00"
        self.sock.sendall(struct.pack("!I", len(body) + 4) + body)
        self._authenticate()

    def _authenticate(self):
        while True:
            msg_type, payload = self._read_message()
            if msg_type == b"R":
                auth_code = struct.unpack("!I", payload[:4])[0]
                data = payload[4:]
                if auth_code == 0:
                    continue
                if auth_code == 3:
                    self._send(b"p", self.password.encode("utf-8") + b"\x00")
                    continue
                if auth_code == 5:
                    salt = data[:4]
                    inner = hashlib.md5(
                        (self.password + self.user).encode("utf-8")
                    ).hexdigest().encode("ascii")
                    outer = b"md5" + hashlib.md5(inner + salt).hexdigest().encode("ascii")
                    self._send(b"p", outer + b"\x00")
                    continue
                if auth_code == 10:
                    mechanisms = [item.decode("ascii") for item in data.split(b"\x00") if item]
                    if "SCRAM-SHA-256" not in mechanisms:
                        raise PgError(
                            "server does not offer SCRAM-SHA-256: " + ", ".join(mechanisms)
                        )
                    nonce = base64.b64encode(os.urandom(18)).decode("ascii")
                    escaped_user = self.user.replace("=", "=3D").replace(",", "=2C")
                    client_first_bare = f"n={escaped_user},r={nonce}"
                    client_first = f"n,,{client_first_bare}"
                    initial = (
                        b"SCRAM-SHA-256\x00"
                        + struct.pack("!I", len(client_first.encode("utf-8")))
                        + client_first.encode("utf-8")
                    )
                    self._send(b"p", initial)
                    self.auth_state["client_first_bare"] = client_first_bare
                    self.auth_state["nonce"] = nonce
                    continue
                if auth_code == 11:
                    server_first = data.decode("utf-8")
                    attrs = dict(
                        item.split("=", 1)
                        for item in server_first.split(",")
                        if "=" in item
                    )
                    combined_nonce = attrs.get("r", "")
                    if not combined_nonce.startswith(self.auth_state.get("nonce", "")):
                        raise PgError("server nonce does not extend client nonce")
                    salt = base64.b64decode(attrs["s"])
                    iterations = int(attrs["i"])
                    salted_password = hashlib.pbkdf2_hmac(
                        "sha256", self.password.encode("utf-8"), salt, iterations
                    )
                    client_key = hmac.new(
                        salted_password, b"Client Key", hashlib.sha256
                    ).digest()
                    stored_key = hashlib.sha256(client_key).digest()
                    client_final_without_proof = f"c=biws,r={combined_nonce}"
                    auth_message = (
                        f"{self.auth_state['client_first_bare']},"
                        f"{server_first},{client_final_without_proof}"
                    )
                    client_signature = hmac.new(
                        stored_key, auth_message.encode("utf-8"), hashlib.sha256
                    ).digest()
                    proof = bytes(
                        left ^ right
                        for left, right in zip(client_key, client_signature)
                    )
                    client_final = (
                        f"{client_final_without_proof},"
                        f"p={base64.b64encode(proof).decode('ascii')}"
                    )
                    self._send(b"p", client_final.encode("utf-8"))
                    self.auth_state["auth_message"] = auth_message
                    self.auth_state["server_key"] = hmac.new(
                        salted_password, b"Server Key", hashlib.sha256
                    ).digest()
                    continue
                if auth_code == 12:
                    server_final = data.decode("utf-8")
                    attrs = dict(
                        item.split("=", 1)
                        for item in server_final.split(",")
                        if "=" in item
                    )
                    if "v" in attrs:
                        expected = hmac.new(
                            self.auth_state["server_key"],
                            self.auth_state["auth_message"].encode("utf-8"),
                            hashlib.sha256,
                        ).digest()
                        if not hmac.compare_digest(
                            attrs["v"], base64.b64encode(expected).decode("ascii")
                        ):
                            raise PgError("SCRAM server signature mismatch")
                    continue
                raise PgError(f"unsupported authentication request {auth_code}")
            if msg_type == b"E":
                raise PgError(parse_error_response(payload))
            if msg_type == b"Z":
                return
            if msg_type in (b"S", b"K", b"N"):
                continue

    def query(self, sql):
        self._send(b"Q", sql.encode("utf-8") + b"\x00")
        rows = []
        while True:
            msg_type, payload = self._read_message()
            if msg_type == b"D":
                num_columns = struct.unpack("!H", payload[:2])[0]
                index = 2
                values = []
                for _ in range(num_columns):
                    length = struct.unpack("!i", payload[index : index + 4])[0]
                    index += 4
                    if length == -1:
                        values.append("NULL")
                    else:
                        value = payload[index : index + length]
                        index += length
                        values.append(value.decode("utf-8", "replace"))
                rows.append("\t".join(values))
            elif msg_type == b"E":
                raise PgError(parse_error_response(payload))
            elif msg_type == b"Z":
                return rows
            elif msg_type in (b"T", b"C", b"I", b"N", b"S", b"A"):
                continue


def http_request(url, method="GET", body=None, headers=None, timeout=60):
    headers = dict(headers or {})
    data = body.encode("utf-8") if isinstance(body, str) else body
    req = urllib.request.Request(url, data=data, method=method, headers=headers)
    try:
        with urllib.request.urlopen(req, timeout=timeout) as response:
            return (
                response.status,
                dict(response.headers),
                response.read().decode("utf-8", "replace"),
            )
    except urllib.error.HTTPError as error:
        return error.code, dict(error.headers), error.read().decode("utf-8", "replace")


def opensearch_request(endpoint, method, path, body=None, timeout=10):
    headers = {}
    payload = None
    if body is not None:
        headers["Content-Type"] = "application/json"
        payload = json.dumps(body, separators=(",", ":"))
    status, _headers, text = http_request(
        endpoint.rstrip("/") + path,
        method=method,
        body=payload,
        headers=headers,
        timeout=timeout,
    )
    return status, text
