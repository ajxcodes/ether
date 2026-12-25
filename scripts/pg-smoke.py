#!/usr/bin/env python3
"""Minimal pure-stdlib PostgreSQL wire client for Ether smoke tests.

Usage:
    python3 scripts/pg-smoke.py --host HOST --port PORT --database DB \
        --user USER --password PASSWORD --query "SELECT 1"

Supports TCP connect, StartupMessage, AuthenticationOk, CleartextPassword,
MD5Password, SCRAM-SHA-256, Simple Query, RowDescription, DataRow,
CommandComplete, and ErrorResponse. Prints tab-separated data rows.
"""

import argparse
import base64
import hashlib
import hmac
import os
import socket
import struct
import sys


class PgError(Exception):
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
        self.port = port
        self.database = database
        self.user = user
        self.password = password
        self.sock = socket.create_connection((host, port), timeout=timeout)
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
                            "server does not offer SCRAM-SHA-256: "
                            + ", ".join(mechanisms)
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


def main():
    parser = argparse.ArgumentParser(description="Query Postgres over the wire")
    parser.add_argument("--host", required=True)
    parser.add_argument("--port", required=True, type=int)
    parser.add_argument("--database", required=True)
    parser.add_argument("--user", required=True)
    parser.add_argument("--password", required=True)
    parser.add_argument("--query", required=True)
    args = parser.parse_args()

    connection = None
    try:
        connection = PgConnection(
            args.host,
            args.port,
            args.database,
            args.user,
            args.password,
        )
        connection.connect()
        rows = connection.query(args.query)
    except (OSError, PgError) as error:
        print(f"pg-smoke: {error}", file=sys.stderr)
        sys.exit(1)
    finally:
        if connection is not None:
            connection.close()

    for row in rows:
        print(row)


if __name__ == "__main__":
    main()
