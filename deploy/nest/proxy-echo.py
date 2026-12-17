#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Shows what Nest's reverse proxy puts in front of a request, so the rate limits can be trusted.

Tandem counts requests per client address and, behind a proxy, reads the LAST entry of X-Forwarded-For. That is only
safe if the proxy appends the real client address and a client cannot reach the server any other way. Run this on the
port a test domain points to, then:

    curl -s -H 'X-Forwarded-For: 1.2.3.4' https://TEST-DOMAIN/ ; curl -s https://TEST-DOMAIN/

Pass if the last X-Forwarded-For entry is your own address in both, and 1.2.3.4 is not the last. Then try the container's
own IPv6 address directly (http://[ADDRESS]:PORT/): if that answers, the proxy can be bypassed and the firewall step in
README.md is required. Prints only headers it received. Stop it when done.
"""
import http.server
import sys

class Echo(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        body = f"peer {self.client_address[0]}\n" + "".join(
            f"{k}: {v}\n" for k, v in self.headers.items() if k.lower() in ("x-forwarded-for", "x-forwarded-proto", "x-real-ip", "host", "forwarded")
        )
        self.send_response(200)
        self.end_headers()
        self.wfile.write(body.encode())

    def log_message(self, *args):
        pass

port = int(sys.argv[1]) if len(sys.argv) > 1 else 8099
http.server.ThreadingHTTPServer(("::", port), Echo).serve_forever()
