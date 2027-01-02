"""Hold real SSE bodies on two tenants and check the enterprise request budget."""
import argparse
import contextlib
import json
import os
from pathlib import Path
import runpy
import secrets
import socket
import struct
import zlib
import subprocess
import tempfile
import time
import urllib.error
import urllib.request
import uuid

bench = runpy.run_path(str(Path(__file__).with_name("enterprise-p0-idle-e2e.py")))
Client = bench["Client"]


def stream(client):
    state = client.credentials()
    request = urllib.request.Request(client.origin + "/enterprise/events", headers={
        "Origin": client.origin, "X-Sag-Tenant": state["tenant_id"],
        "X-Sag-Scope": str(state["scope_version"]),
    })
    response = client.opener.open(request, timeout=5)
    assert response.readline().strip() == b": connected"
    return response


def image():
    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", 8, 8, 8, 2, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(bytes(8 * 25))) + chunk(b"IEND", b""))


def busy_request(client, route, body=None):
    state = client.credentials()
    request = urllib.request.Request(client.origin + "/enterprise/" + route, data=body, headers={
        "Origin": client.origin, "X-Sag-Tenant": state["tenant_id"],
        "X-Sag-Scope": str(state["scope_version"]), "Content-Type": "application/json",
    })
    try:
        with client.opener.open(request, timeout=5):
            raise AssertionError("expected busy for " + route)
    except urllib.error.HTTPError as exc:
        with exc:
            assert exc.code == 429 and exc.headers["Retry-After"] == "1"
            payload = json.load(exc)
            assert payload["error"]["code"] == "busy"
            assert payload["request_id"] == exc.headers["x-request-id"]


def busy(client):
    try:
        with stream(client):
            raise AssertionError("excess stream admitted")
    except urllib.error.HTTPError as exc:
        with exc:
            assert exc.code == 429 and exc.headers["Retry-After"] == "1"
            payload = json.load(exc)
            assert payload["error"]["code"] == "busy"
            assert payload["request_id"] == exc.headers["x-request-id"]


def exercise(binary, direct, limit):
    with tempfile.TemporaryDirectory(prefix="sag-admission-") as tmp, contextlib.ExitStack() as stack:
        root = Path(tmp)
        cert, key = root / "cert", root / "key"
        env = dict(os.environ, APPDATA=tmp, XDG_CONFIG_HOME=tmp)
        for variable in ("SAG_ENTERPRISE_TLS_CONNECTION_LIMIT", "SAG_ENTERPRISE_HTTP_CONNECTION_LIMIT"):
            if limit is None:
                env.pop(variable, None)
            else:
                env[variable] = str(limit)
        if limit is None:
            limit = 1024
        cmd = [str(binary), "enterprise", "--data-dir", str(root / "data")]
        password = secrets.token_urlsafe(24)
        a, b = str(uuid.uuid4()), str(uuid.uuid4())
        for args in [
            ["init", "--tenant-id", a, "--tenant", "A", "--login", "test-owner", "--password-stdin"],
            ["add-tenant", "--tenant-id", b, "--tenant", "B", "--owner", "test-owner"],
            ["add-user", "--login", "test-reader", "--password-stdin"],
        ]:
            subprocess.run(cmd + args, env=env, text=True, input=password + "\n" if "--password-stdin" in args else "",
                           stdout=subprocess.DEVNULL, check=True)
        subprocess.run(["openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "1",
                        "-subj", "/CN=localhost", "-addext", "subjectAltName=IP:127.0.0.1",
                        "-keyout", key, "-out", cert], check=True, capture_output=True)
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            port = sock.getsockname()[1]
        origin = f"https://127.0.0.1:{port}"
        tls = ["--tls-cert", str(cert), "--tls-key", str(key)]
        if not direct:
            ready = root / "ready"
            proxy = stack.enter_context(subprocess.Popen(
                ["node", str(Path(__file__).with_name("enterprise-p0-proxy.cjs"))],
                text=True, stdin=subprocess.PIPE))
            stack.callback(proxy.terminate)
            proxy.stdin.write(json.dumps(dict(backend=port, maxSockets=limit, certificate=str(cert), key=str(key), ready=str(ready))))
            proxy.stdin.close()
            for _ in range(100):
                if ready.exists():
                    break
                time.sleep(.05)
            origin = "https://127.0.0.1:" + str(json.loads(ready.read_text())["port"])
            tls = []
        server = stack.enter_context(subprocess.Popen(cmd + ["serve", "--host", "127.0.0.1",
            "--origin", origin, "--port", str(port)] + tls, env=env, stdout=subprocess.DEVNULL))
        stack.callback(server.terminate)
        bench["wait_for_https"](origin, cert, server)
        first = Client(origin, cert).login("test-owner", password).switch(a)
        second = Client(origin, cert).login("test-owner", password).switch(b)
        member = first.call("invite", {"login": "test-reader"})["member_id"]
        reader = Client(origin, cert).login("test-reader", password)
        reader.state = reader.call("accept", {"member_id": member}, scoped=False)
        reader.switch(a)
        total = limit - min(4, limit // 4)
        other = min(2, limit // 8)
        upload = "attachment?name=sample.png"
        photo = first.call(upload, image())
        read = "attachment?image_id=" + photo["id"]
        assert first.call(read)["id"] == photo["id"]
        held = [stack.enter_context(stream(first)) for _ in range(total - other)]
        busy(first)
        busy_request(first, upload, image())
        busy_request(first, read)
        busy_request(first, "ask", b'{"question":"check"}')
        busy_request(first, "search", b'{"query":"check","mode":"quick"}')
        assert second.call(upload, image())["width"] == 8
        for _ in range(other):
            stack.enter_context(stream(second))
        busy(second)
        assert Client(origin, cert).login("test-owner", password).switch(a).call("folders") is not None
        review = first.call("member/handover?member_id=" + member)
        first.call("member", {"member_id": member, "action": "remove", "acl_version": review["acl_version"]})
        try:
            reader.call("folders")
        except RuntimeError as exc:
            assert str(exc).endswith((" 401", " 403", " 409")), exc
        else:
            raise AssertionError("revoked user still has access")
        held[0].close()
        for _ in range(40):
            try:
                stack.enter_context(stream(first))
                break
            except urllib.error.HTTPError as exc:
                exc.close()
                if exc.code != 429:
                    raise
                time.sleep(.05)
        else:
            raise AssertionError("stream capacity not released after disconnect")
        held[1].close()
        for _ in range(40):
            try:
                assert first.call(read)["id"] == photo["id"]
                break
            except RuntimeError as exc:
                if not str(exc).endswith(" 429"):
                    raise
                time.sleep(.05)
        else:
            raise AssertionError("attachment capacity did not recover")
        assert first.call(upload, image())["height"] == 8
        assert "hits" in first.call("search", {"query": "check", "mode": "quick"})
        print("PASS", "TLS" if direct else "proxy", limit, total - other, other, "login, folders, revoke, refill")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--binary", type=Path, required=True)
    args = parser.parse_args()
    for direct in [True, False]:
        exercise(args.binary.resolve(), direct, 64)
        exercise(args.binary.resolve(), direct, None)
