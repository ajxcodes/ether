import json


def handler(event, context):
    path = (event or {}).get("rawPath") or (event or {}).get("path") or "/"
    if path == "/hello" or path.endswith("/hello"):
        return {
            "statusCode": 200,
            "headers": {"content-type": "application/json"},
            "body": json.dumps(
                {"ok": True, "service": "ether-fullstack"}, separators=(",", ":")
            ),
        }
    return {
        "statusCode": 200,
        "headers": {"content-type": "text/html"},
        "body": "<!doctype html><html><body><h1>Ether Fullstack Smoke</h1></body></html>",
    }
