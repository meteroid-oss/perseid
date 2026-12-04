"""Stateful mock of tests/fixtures/workflows.yaml, and of the test-only endpoint of
tests/fixtures/workflows/testing.yaml, for the workflow tests the SDKs generate.

Prints its base URL on the first line of stdout, then serves until killed. Every request needs
the `X-Api-Key: test-key` header. Every response has a `Request-Id`, a replayed export `Idempotent-Replayed: true`. Exports are done after their third read, or once completed
through the test endpoint. Decimals must be sent as strings.
"""

import json
import re
import sys
import threading
from datetime import datetime, timezone
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, unquote, urlsplit

API_KEY = "test-key"
LOCK = threading.Lock()
CUSTOMERS = {}
EXPORTS = {}
EXPORT_KEYS = {}
COUNTER = [0]


def next_id(prefix):
    COUNTER[0] += 1
    return f"{prefix}_{COUNTER[0]}"


def export_view(export):
    if export["reads"] >= 3 and export["status"] == "pending":
        export["status"], export["rows"] = "done", 7
    view = {k: v for k, v in export.items() if k != "reads"}
    return view


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def reply(self, status, body=None, headers=None):
        data = b"" if body is None else json.dumps(body).encode()
        self.send_response(status)
        self.send_header("request-id", next_id("req"))
        for name, value in (headers or {}).items():
            self.send_header(name, value)
        if body is not None:
            self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def body(self):
        length = int(self.headers.get("content-length") or 0)
        if not length:
            return None
        if not (self.headers.get("content-type") or "").startswith("application/json"):
            raise ValueError("the body is not JSON")
        return json.loads(self.rfile.read(length))

    def handle_any(self, method):
        if self.headers.get("x-api-key") != API_KEY:
            return self.reply(401, {"message": "missing or wrong X-Api-Key"})
        url = urlsplit(self.path)
        path = unquote(url.path)
        query = parse_qs(url.query)
        try:
            body = self.body()
        except ValueError as error:
            return self.reply(400, {"message": str(error)})
        with LOCK:
            return self.route(method, path, query, body)

    def route(self, method, path, query, body):
        if (method, path) == ("POST", "/customers"):
            problems = [f for f in ("name", "alias", "currency") if not isinstance((body or {}).get(f), str)]
            if problems or body["currency"] not in ("EUR", "USD"):
                return self.reply(422, {"message": f"invalid customer: {problems or body['currency']}"})
            if any(c["alias"] == body["alias"] for c in CUSTOMERS.values()):
                return self.reply(409, {"message": "alias taken"})
            customer = {
                "id": next_id("cus"),
                "name": body["name"],
                "alias": body["alias"],
                "currency": body["currency"],
                "balance": 0,
                "credit_limit": None,
                "created_at": datetime.now(timezone.utc).isoformat().replace("+00:00", "Z"),
            }
            if "tags" in body:
                customer["tags"] = body["tags"]
            CUSTOMERS[customer["id"]] = customer
            return self.reply(201, customer)
        if (method, path) == ("GET", "/customers"):
            found = list(CUSTOMERS.values())
            if "alias" in query:
                found = [c for c in found if c["alias"] == query["alias"][0]]
            if "currency" in query:
                found = [c for c in found if c["currency"] == query["currency"][0]]
            limit = int(query.get("limit", ["100"])[0])
            return self.reply(200, {"data": found[:limit], "has_more": len(found) > limit})
        match = re.fullmatch(r"/customers/([^/]+)", path)
        if match and method in ("GET", "DELETE"):
            customer = CUSTOMERS.get(match[1])
            if customer is None:
                return self.reply(404, {"message": "no such customer"})
            if method == "DELETE":
                del CUSTOMERS[match[1]]
                return self.reply(204)
            return self.reply(200, customer)
        if match and method == "PATCH":
            customer = CUSTOMERS.get(match[1])
            if customer is None:
                return self.reply(404, {"message": "no such customer"})
            body = body or {}
            if any(body.get(f) is not None and not isinstance(body[f], str) for f in ("name", "credit_limit")):
                return self.reply(422, {"message": f"name and credit_limit are strings: {body}"})
            customer.update({k: body[k] for k in ("name", "credit_limit") if k in body})
            return self.reply(200, customer)
        match = re.fullmatch(r"/customers/([^/]+)/credits", path)
        if match and method == "POST":
            customer = CUSTOMERS.get(match[1])
            if customer is None:
                return self.reply(404, {"message": "no such customer"})
            customer["balance"] += (body or {}).get("amount", 0)
            return self.reply(200, customer)
        match = re.fullmatch(r"/customers/([^/]+)/charges", path)
        if match and method == "POST":
            if match[1] not in CUSTOMERS:
                return self.reply(404, {"message": "no such customer"})
            amount = (body or {}).get("amount")
            if not isinstance(amount, str):
                return self.reply(422, {"message": f"amount is a decimal string, not {amount!r}"})
            return self.reply(201, {"id": next_id("ch"), "amount": amount, "status": "succeeded"})
        match = re.fullmatch(r"/customers/([^/]+)/exports", path)
        if match and method == "POST":
            if match[1] not in CUSTOMERS:
                return self.reply(404, {"message": "no such customer"})
            fmt = query.get("format", [None])[0]
            if fmt not in ("csv", "json"):
                return self.reply(400, {"message": f"format is {fmt}, not csv or json"})
            key = self.headers.get("idempotency-key")
            if key and key in EXPORT_KEYS:
                return self.reply(202, export_view(EXPORTS[EXPORT_KEYS[key]]), {"Idempotent-Replayed": "true"})
            export = {"id": next_id("exp"), "customer_id": match[1], "format": fmt, "status": "pending", "reads": 0}
            EXPORTS[export["id"]] = export
            if key:
                EXPORT_KEYS[key] = export["id"]
            return self.reply(202, export_view(export))
        match = re.fullmatch(r"/exports/([^/]+)", path)
        if match and method == "GET":
            export = EXPORTS.get(match[1])
            if export is None:
                return self.reply(404, {"message": "no such export"})
            export["reads"] += 1
            return self.reply(200, export_view(export))
        match = re.fullmatch(r"/testing/exports/([^/]+)/complete", path)
        if match and method == "POST":
            export = EXPORTS.get(match[1])
            if export is None:
                return self.reply(404, {"message": "no such export"})
            export["status"], export["rows"] = "done", (body or {}).get("rows", 0)
            return self.reply(200, export_view(export))
        return self.reply(404, {"message": f"no route {method} {path}"})

    def do_GET(self):
        self.handle_any("GET")

    def do_POST(self):
        self.handle_any("POST")

    def do_DELETE(self):
        self.handle_any("DELETE")

    def do_PATCH(self):
        self.handle_any("PATCH")


def main():
    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    print(f"http://127.0.0.1:{server.server_address[1]}", flush=True)
    server.serve_forever()


if __name__ == "__main__":
    sys.exit(main())
