import base64
import socketserver
import sys

PORT, LOG, LOGIN = int(sys.argv[1]), sys.argv[2], sys.argv[3]
EXPECTED = "Basic " + base64.b64encode(LOGIN.encode()).decode()


class Handler(socketserver.StreamRequestHandler):
    timeout = 20

    def handle(self):
        first = self.rfile.readline().decode("latin-1").strip()
        headers = {}
        while True:
            line = self.rfile.readline().decode("latin-1").strip()
            if not line:
                break
            name, _, value = line.partition(":")
            headers[name.lower()] = value.strip()
        allowed = headers.get("proxy-authorization") == EXPECTED
        with open(LOG, "a", encoding="utf-8") as log:
            log.write(f"{'ok' if allowed else 'denied'} {first}\n")
        if not allowed:
            self.wfile.write(b"HTTP/1.1 407 Proxy Authentication Required\r\nContent-Length: 0\r\n\r\n")
            return
        self.wfile.write(b"HTTP/1.1 200 OK\r\n\r\nhello-through-proxy\n")


class Server(socketserver.ThreadingTCPServer):
    allow_reuse_address = True
    daemon_threads = True


Server(("0.0.0.0", PORT), Handler).serve_forever()
