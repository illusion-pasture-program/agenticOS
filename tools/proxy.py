#!/usr/bin/env python3
"""
agenticOS Claude API Proxy

A lightweight HTTP proxy that bridges the kernel's plain HTTP to the
Claude API over HTTPS. Runs on the host machine, listens for requests
from the QEMU guest via user-mode networking (10.0.2.2 from guest's
perspective).

The kernel sends:
    POST /v1/messages HTTP/1.1 to 10.0.2.2:8080

The proxy forwards to:
    POST https://api.anthropic.com/v1/messages

API key is read from ANTHROPIC_API_KEY environment variable.
"""

import http.server
import json
import os
import sys
import urllib.request
import urllib.error
import ssl

API_KEY = os.environ.get("ANTHROPIC_API_KEY", "")
API_URL = "https://api.anthropic.com/v1/messages"
LISTEN_PORT = int(sys.argv[1]) if len(sys.argv) > 1 else 8080


class ClaudeProxyHandler(http.server.BaseHTTPRequestHandler):
    """Proxy POST /v1/messages to the Claude API."""

    def do_POST(self):
        if self.path != "/v1/messages":
            self.send_error(404, "Only /v1/messages is proxied")
            return

        if not API_KEY:
            self.send_error(500, "ANTHROPIC_API_KEY not set")
            return

        # Read the request body from the kernel
        content_length = int(self.headers.get("Content-Length", 0))
        body = self.rfile.read(content_length)

        print(f"  [proxy] <-- kernel: {body[:200]}...")

        # Forward to Claude API
        req = urllib.request.Request(
            API_URL,
            data=body,
            headers={
                "Content-Type": "application/json",
                "x-api-key": API_KEY,
                "anthropic-version": "2023-06-01",
            },
            method="POST",
        )

        try:
            ctx = ssl.create_default_context()
            with urllib.request.urlopen(req, context=ctx, timeout=30) as resp:
                resp_body = resp.read()
                print(f"  [proxy] --> kernel: {resp_body[:200]}...")

                self.send_response(200)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(resp_body)))
                self.end_headers()
                self.wfile.write(resp_body)

        except urllib.error.HTTPError as e:
            err_body = e.read()
            print(f"  [proxy] API error {e.code}: {err_body[:200]}")
            self.send_response(e.code)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(err_body)))
            self.end_headers()
            self.wfile.write(err_body)

        except Exception as e:
            err_msg = json.dumps({"error": str(e)}).encode()
            print(f"  [proxy] Error: {e}")
            self.send_response(502)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(err_msg)))
            self.end_headers()
            self.wfile.write(err_msg)

    def do_GET(self):
        """Health check endpoint."""
        if self.path == "/health":
            body = b'{"status":"ok","target":"api.anthropic.com"}'
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
        else:
            self.send_error(404)

    def log_message(self, format, *args):
        """Override to add prefix."""
        print(f"  [proxy] {args[0]}")


def main():
    if not API_KEY:
        print("WARNING: ANTHROPIC_API_KEY not set!")
        print("  Set it: export ANTHROPIC_API_KEY=sk-ant-...")
        print("  The proxy will return 500 for all requests.\n")

    server = http.server.HTTPServer(("0.0.0.0", LISTEN_PORT), ClaudeProxyHandler)
    print(f"==> Claude API proxy listening on :{LISTEN_PORT}")
    print(f"    From QEMU guest: http://10.0.2.2:{LISTEN_PORT}/v1/messages")
    print(f"    API key: {'set (' + API_KEY[:12] + '...)' if API_KEY else 'NOT SET'}")
    print()

    try:
        server.serve_forever()
    except KeyboardInterrupt:
        print("\n==> Proxy stopped.")
        server.server_close()


if __name__ == "__main__":
    main()
