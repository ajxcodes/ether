#!/usr/bin/env python3
"""Minimal Memcached text-protocol smoke client using only stdlib.

Sends set and get commands over a socket and asserts STORED plus the VALUE
data returned by END.
"""

import argparse
import socket
import sys


class MemcachedError(RuntimeError):
    pass


class MemcachedConnection:
    def __init__(self, sock):
        self.sock = sock
        self.buffer = b""

    def read_line(self):
        while b"\r\n" not in self.buffer:
            chunk = self.sock.recv(4096)
            if not chunk:
                raise MemcachedError("unexpected EOF while reading response")
            self.buffer += chunk
        line, self.buffer = self.buffer.split(b"\r\n", 1)
        return line

    def read_exact(self, length):
        while len(self.buffer) < length:
            chunk = self.sock.recv(4096)
            if not chunk:
                raise MemcachedError("unexpected EOF while reading data block")
            self.buffer += chunk
        data = self.buffer[:length]
        self.buffer = self.buffer[length:]
        return data


def main():
    parser = argparse.ArgumentParser(description="Memcached set/get smoke client")
    parser.add_argument("--host", required=True)
    parser.add_argument("--port", required=True, type=int)
    parser.add_argument("--key", required=True)
    parser.add_argument("--value", required=True)
    args = parser.parse_args()

    value_bytes = args.value.encode("utf-8")
    sock = socket.create_connection((args.host, args.port), timeout=10)
    try:
        connection = MemcachedConnection(sock)
        set_command = (
            f"set {args.key} 0 60 {len(value_bytes)}\r\n".encode("utf-8")
            + value_bytes
            + b"\r\n"
        )
        sock.sendall(set_command)
        store_response = connection.read_line().decode("utf-8", "replace")
        if store_response != "STORED":
            raise MemcachedError(f"set failed: {store_response!r}")

        sock.sendall(f"get {args.key}\r\n".encode("utf-8"))
        header = connection.read_line().decode("utf-8", "replace")
        parts = header.split()
        if len(parts) != 4 or parts[0] != "VALUE" or parts[1] != args.key:
            raise MemcachedError(f"unexpected VALUE header: {header!r}")
        length = int(parts[3])
        data = connection.read_exact(length)
        connection.read_exact(2)
        end_line = connection.read_line().decode("utf-8", "replace")
        if end_line != "END":
            raise MemcachedError(f"missing END marker: {end_line!r}")
        returned = data.decode("utf-8")
        if returned != args.value:
            raise MemcachedError(
                f"get returned {returned!r}, expected {args.value!r}"
            )
        print(returned)
    finally:
        sock.close()


if __name__ == "__main__":
    try:
        main()
    except Exception as error:  # noqa: BLE001 - CLI smoke entrypoint reports failure
        print(f"memcached-smoke failed: {error}", file=sys.stderr)
        sys.exit(1)
