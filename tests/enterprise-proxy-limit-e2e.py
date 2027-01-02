"""Exercise real proxy saturation and recovery with a disposable enterprise instance."""
import argparse
import contextlib
import http.client
import json
import os
import secrets
import socket
import ssl
import subprocess
import tempfile
import time
from pathlib import Path

LIMIT = "SAG_ENTERPRISE_HTTP_CONNECTION_LIMIT"


def run(binary, root, legacy):
    data = root / "data"
    env = dict(os.environ, XDG_CONFIG_HOME=str(root), APPDATA=str(root))
    env.pop(LIMIT, None)
    env["SAG_ENTERPRISE_TLS_CONNECTION_LIMIT"] = "96"
    cli = [str(binary), "enterprise", "--data-dir", str(data)]
    subprocess.run([*cli, "init", "--login", "test-owner", "--tenant", "代理验收", "--password-stdin"],
                   env=env, input=secrets.token_urlsafe(24), text=True, check=True, capture_output=True)
    cert, key = root / "cert.pem", root / "key.pem"
    subprocess.run(["openssl", "req", "-new", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "1",
                    "-subj", "/CN=127.0.0.1", "-addext", "subjectAltName=IP:127.0.0.1",
                    "-keyout", key, "-out", cert], check=True, capture_output=True)
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    serve = [*cli, "serve", "--host", "127.0.0.1", "--port", str(port)]
    if not legacy:
        ttl = "SAG_ENTERPRISE_SESSION_TTL_SECONDS"
        for value in ["", "899", "43201", " 900", "+900", "900.5", "９００"]:
            result = subprocess.run(serve, env={**env, ttl: value},
                                    capture_output=True, text=True, timeout=10)
            assert result.returncode != 0 and ttl in result.stderr, value
        print("PASS invalid session lifetimes rejected by CLI")
        for value in ["", "-1", "0", "65536", " 96", "3.5", "+64"]:
            result = subprocess.run([*serve, "--origin", "https://example.test"], env={**env, LIMIT: value},
                                    capture_output=True, text=True, timeout=10)
            assert result.returncode != 0 and LIMIT in result.stderr, value
        print("PASS invalid limits rejected")
    for limit in ([None] if legacy else [None, 1, 96]):
        cap = limit or (64 if legacy else 1024)
        ready = root / f"ready-{cap}"
        trace = root / f"trace-{cap}"
        with contextlib.ExitStack() as stack:
            def start(cmd, environment, **kwargs):
                proc = stack.enter_context(subprocess.Popen(cmd, env=environment, text=True, **kwargs))
                stack.callback(proc.terminate)
                return proc

            proxy = start(["node", Path(__file__).with_name("enterprise-p0-proxy.cjs")], env, stdin=subprocess.PIPE)
            proxy.stdin.write(json.dumps(dict(backend=port, certificate=str(cert), key=str(key),
                                              ready=str(ready), trace=str(trace))))
            proxy.stdin.close()
            end = time.monotonic() + 10
            while not ready.exists():
                assert time.monotonic() < end and proxy.poll() is None
                time.sleep(.05)
            external = json.loads(ready.read_text())["port"]
            service = start([*serve, "--origin", f"https://127.0.0.1:{external}"],
                            env if limit is None else {**env, LIMIT: str(cap)})
            end = time.monotonic() + 10
            while True:
                try:
                    with socket.create_connection(("127.0.0.1", port), timeout=1):
                        break
                except OSError:
                    assert time.monotonic() < end and service.poll() is None
                    time.sleep(.05)
            time.sleep(.1)
            if not legacy:
                with contextlib.closing(http.client.HTTPConnection("127.0.0.1", port, timeout=3)) as loop:
                    loop.request("GET", "/enterprise/session", headers={"X-Forwarded-Proto": "https"})
                    reply = loop.getresponse()
                    assert reply.status == 401 and not reply.getheader("Strict-Transport-Security")
                    assert reply.getheader("X-Content-Type-Options") == "nosniff"
                    reply.read()
                time.sleep(.1)
            tls = ssl.create_default_context(cafile=str(cert))
            def request():
                conn = http.client.HTTPSConnection("127.0.0.1", external, context=tls, timeout=3)
                stack.callback(conn.close)
                conn.request("GET", "/enterprise/session", headers={"X-Sag-Benchmark-Id": secrets.token_hex(16) + "abcd"})
                response = conn.getresponse()
                response.read()
                return response.status
            # Hold backend sockets directly to prevent pooling by the proxy.
            held = []
            for _ in range(cap):
                client = http.client.HTTPConnection("127.0.0.1", port, timeout=3)
                stack.callback(client.close)
                client.request("GET", "/enterprise/session")
                response = client.getresponse()
                response.read()
                assert response.status == 401 and not response.will_close
                held.append(client)
                if cap == 96 and len(held) == 64:
                    assert request() == 401
                    # The proxy keeps one idle backend socket for up to 3 seconds.
                    time.sleep(3.3)
            assert request() == 502
            errors = [json.loads(line) for line in trace.read_text().splitlines() if '"phase":"error"' in line]
            assert errors, "missing backend error trace"
            held.pop().close()
            time.sleep(.1)
            assert request() == 401
            print("PASS", cap, "active, overflow 502", errors[-1]["upstream_request_error"], "released slot 401")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--legacy", action="store_true")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as temp:
        run(args.binary.resolve(strict=True), Path(temp), args.legacy)
