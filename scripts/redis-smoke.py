#!/usr/bin/env python3
"""Minimal RESP (Redis Serialization Protocol) smoke client using only stdlib.

Sends AUTH (when --password is supplied), SET, and GET over a socket and
asserts that GET returns the value written by SET.
"""

import argparse
import socket
import ssl
import sys


class RespError(RuntimeError):
    pass


def encode_command(*parts):
    """Encode a command as a RESP array of bulk strings."""
    encoded = bytearray()
    encoded.extend(f"*{len(parts)}\r\n".encode("utf-8"))
    for part in parts:
        data = part.encode("utf-8") if isinstance(part, str) else part
        encoded.extend(f"${len(data)}\r\n".encode("utf-8"))
        encoded.extend(data)
        encoded.extend(b"\r\n")
    return bytes(encoded)


class RespConnection:
    def __init__(self, sock):
        self.sock = sock
        self.buffer = b""

    def read_line(self):
        while b"\r\n" not in self.buffer:
            chunk = self.sock.recv(4096)
            if not chunk:
                raise RespError("unexpected EOF while reading RESP response")
            self.buffer += chunk
        line, self.buffer = self.buffer.split(b"\r\n", 1)
        return line

    def read_exact(self, length):
        while len(self.buffer) < length:
            chunk = self.sock.recv(4096)
            if not chunk:
                raise RespError("unexpected EOF while reading RESP bulk string")
            self.buffer += chunk
        data = self.buffer[:length]
        self.buffer = self.buffer[length:]
        return data

    def read_value(self):
        line = self.read_line()
        if not line:
            raise RespError("empty RESP response line")
        prefix = line[:1]
        payload = line[1:]
        if prefix == b"+":
            return payload.decode("utf-8")
        if prefix == b"-":
            raise RespError(f"RESP error: {payload.decode('utf-8', 'replace')}")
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
        raise RespError(f"unsupported RESP prefix: {prefix!r}")

    def command(self, *parts):
        self.sock.sendall(encode_command(*parts))
        return self.read_value()


def main():
    parser = argparse.ArgumentParser(description="Redis/Valkey RESP SET/GET smoke client")
    parser.add_argument("--host", required=True)
    parser.add_argument("--port", required=True, type=int)
    parser.add_argument("--key", required=True)
    parser.add_argument("--value", required=True)
    parser.add_argument("--password", default=None)
    parser.add_argument("--tls", action="store_true")
    parser.add_argument("--cacert", default=None)
    args = parser.parse_args()

    raw_sock = socket.create_connection((args.host, args.port), timeout=10)
    if args.tls:
        context = ssl.create_default_context(cafile=args.cacert)
        sock = context.wrap_socket(raw_sock, server_hostname=args.host)
    else:
        sock = raw_sock

    try:
        connection = RespConnection(sock)
        if args.password is not None:
            auth_response = connection.command("AUTH", args.password)
            if auth_response != "OK":
                raise RespError(f"AUTH failed: {auth_response!r}")
        set_response = connection.command("SET", args.key, args.value)
        if set_response != "OK":
            raise RespError(f"SET failed: {set_response!r}")
        get_response = connection.command("GET", args.key)
        if get_response != args.value:
            raise RespError(
                f"GET returned {get_response!r}, expected {args.value!r}"
            )
        print(get_response)
    finally:
        sock.close()


if __name__ == "__main__":
    try:
        main()
    except Exception as error:  # noqa: BLE001 - CLI smoke entrypoint reports failure
        print(f"redis-smoke failed: {error}", file=sys.stderr)
        sys.exit(1)
