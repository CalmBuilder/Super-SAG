"""Use a disposable enterprise instance, two local signed OIDC issuers and real HTTP cookies."""

import argparse
import hashlib
import http.cookiejar
import json
import os
import secrets
import socket
import sqlite3
import subprocess
import sys
import tempfile
import time
import urllib.request
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack
from pathlib import Path

from enterprise_identity_fixtures import Services

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
from enterprise_test_component import synthetic_component


class Identity(Services):
    def identity(self, request, path, fields, data):
        if path == "/.well-known/openid-configuration":
            if self.fault == "redirect":
                return 302, {"Location": self.issuer + "/should-not-follow"}, {}
            if self.fault == "size":
                return {"padding": "x" * 131072}
            doc = {
                "issuer": self.issuer,
                "authorization_endpoint": self.config["authorization"],
                "token_endpoint": self.config["token"],
                "jwks_uri": self.config["jwks"],
                "response_types_supported": ["code"],
                "token_endpoint_auth_methods_supported": ["client_secret_post"],
                "id_token_signing_alg_values_supported": ["RS256"],
                "code_challenge_methods_supported": ["S256"],
            }
            if self.fault in doc:
                doc[self.fault] = "https://unrelated.invalid/endpoint"
            return doc
        return super().identity(request, path, fields, data)


class Manual(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *args):
        return None


class Browser:
    def __init__(self, origin):
        self.origin = origin
        self.agent = urllib.request.build_opener(
            urllib.request.ProxyHandler({}),
            Manual(),
            urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()),
        )

    def call(self, path, body=None, status=200):
        url = path if path.startswith("http") else self.origin + "/enterprise/" + path
        req = urllib.request.Request(url)
        if body is not None:
            req.add_header("Origin", self.origin)
            req.add_header("Content-Type", "application/json")
            req.data = json.dumps(body).encode()
        try:
            r = self.agent.open(req, timeout=10)
        except urllib.error.HTTPError as err:
            r = err
        with r:
            assert r.status == status, (path.split("?")[0], status, r.status)
            if status == 303:
                return r.headers["Location"]
            content = r.read()
            return json.loads(content) if content else None

    def settings(self, *args):
        return self.call("platform/identity", *args)

    def command(self, action, version, status=200, **kwargs):
        return self.settings(dict(action=action, version=version, **kwargs), status)

    def probe(self, version, **kwargs):
        trial = self.command("test", version, **kwargs)
        callback = self.call(trial["redirect"], None, 303)
        self.call(callback)
        assert self.settings()["verified"] == trial["ticket"]
        return trial["ticket"]


def exercise(args, root, stack):
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = str(sock.getsockname()[1])
    origin = "http://127.0.0.1:" + port
    first = Identity(stack, origin)
    second = Identity(stack, origin)
    password = secrets.token_urlsafe(32)
    data = root / "data"
    env = dict(
        os.environ,
        SAG_ENTERPRISE_DOCLING_BUNDLE=str(synthetic_component(root)),
        APPDATA=str(root / "cfg"),
        XDG_CONFIG_HOME=str(root / "cfg"),
    )
    env.pop("SAG_ENTERPRISE_OIDC_CONFIG", None)
    cmd = [args.binary, "enterprise", "--data-dir", data]
    for parts in [
        ["init", "--tenant", "技术部", "--system-admin", "--login", "owner"],
        ["add-user", "--login", "employee"],
    ]:
        subprocess.run(
            cmd + parts + ["--password-stdin"],
            input=(password + "\n").encode(),
            check=True,
            stdout=subprocess.DEVNULL,
            env=env,
        )

    def boot():
        p = subprocess.Popen(
            cmd + ["serve", "--port", port],
            env=env,
            stdout=subprocess.DEVNULL,
            stderr=stack.enter_context((root / "server.log").open("a")),
        )

        def stop():
            if p.poll() is None:
                p.terminate()
            p.wait(12)

        stack.callback(stop)
        for _ in range(200):
            if p.poll() is not None:
                raise RuntimeError("enterprise startup failed")
            try:
                if Browser(origin).call("health")["status"] == "ok":
                    return p
            except OSError:
                pass
            time.sleep(0.05)
        raise TimeoutError

    def login(user="owner"):
        browser = Browser(origin)
        browser.call("login", {"login": user, "password": password})
        return browser

    if args.legacy:
        file = root / "provider.json"
        file.write_text(json.dumps(first.config))
        file.chmod(0o600)
        env["SAG_ENTERPRISE_OIDC_CONFIG"] = str(file)
        p = boot()
        admin = login()
        imported = admin.settings()
        assert imported["version"] == 0 and imported["source"] == "file"
        assert imported["current"][
            "client_secret"
        ] == "" and first.secret not in json.dumps(imported)
        assert Browser(origin).call("auth/status") == {"enabled": True, "bound": False}
        # Reusing the file's secret is allowed for the same provider only.
        cfg = imported["current"]
        cfg["name"] = "托管身份"
        ticket = admin.probe(0, config=cfg)
        admin.command("apply", 0, ticket=ticket, password=password)
        assert admin.settings()["source"] == "managed"
        admin.command("disable", 1, password=password)
        p.terminate()
        p.wait(12)
        file.write_text(json.dumps(second.config))
        p = boot()
        admin = login()
        assert (
            not admin.settings()["enabled"] and admin.settings()["source"] == "managed"
        )
        admin.call("auth/oidc/login", None, 404)
        admin.command(
            "apply", 2, ticket=admin.probe(2, previous=True), password=password
        )
        assert admin.settings()["current"]["issuer"] == first.issuer
        print(
            "PASS file import, no secret disclosure, disabled overrides changed file after restart and previous provider restores"
        )
        p.terminate()
        p.wait(12)
        key = root / ".data.maintenance" / "identity.key"
        key.chmod(0o644)
        p = boot()
        admin = login()
        assert admin.settings()["unreadable"] and not admin.settings()["enabled"]
        p.terminate()
        p.wait(12)
        key.rename(root / "removed.key")
        p = boot()
        admin = login()
        assert admin.settings()["unreadable"] and not admin.settings()["enabled"]
        admin.command("check", 3, 400, config=cfg)
        cfg["client_secret"] = first.secret
        admin.command("apply", 3, ticket=admin.probe(3, config=cfg), password=password)
        assert key.stat().st_mode & 0o077 == 0
        p.terminate()
        p.wait(12)
        boot()
        status = login().settings()
        assert not status["unreadable"] and status["enabled"] and status["version"] == 4
        assert status["current"]["issuer"] == first.issuer
        logs = (root / "server.log").read_text()
        assert all(
            value not in logs
            for value in (password, ticket, first.secret, second.secret)
        )
        print(
            "PASS loose or lost key keeps local sign-in only, reconfiguration generates a private key, no credentials in server logs"
        )
        return
    p = boot()
    if args.probe_limits:
        cfg = dict(name="企业门户", **first.config)
        admin = login()
        obsolete = admin.probe(0, config=cfg)
        ticket = admin.probe(0, config=cfg)
        admin.command("apply", 0, 403, ticket=obsolete, password=password)
        for _ in range(31):
            login().command("test", 0, config=cfg)
        next_admin = login()
        next_admin.command("test", 0, 403, config=cfg)
        print(
            "PASS replacement invalidates the previous ticket, 32 separate trials allowed, 33rd denied"
        )
        start = time.monotonic()
        time.sleep(300.2)
        assert admin.settings()["verified"] is None
        admin.command("apply", 0, 403, ticket=ticket, password=password)
        next_admin.probe(0, config=cfg)
        assert p.poll() is None and not admin.settings()["enabled"]
        print(
            "PASS expired trial cannot publish and a new trial obtains a free slot after",
            round(time.monotonic() - start, 2),
            "seconds",
        )
        return
    if args.browser:
        payload = {
            "origin": origin,
            "password": password,
            "issuer": first.issuer,
            "client_id": "sag",
            "client_secret": first.secret,
            "login": "owner",
            "action": "cycle",
            "screens": str(args.screens) if args.screens else None,
        }
        subprocess.run(
            ["node", "tests/enterprise-identity-ui.cjs"],
            input=json.dumps(payload),
            text=True,
            check=True,
            timeout=155,
        )
        assert p.poll() is None and login().settings()["enabled"]
        print("PASS Chromium publish, pause, rollback without restart")
        return
    a, b = login(), login()
    employee = login("employee")
    db = sqlite3.connect(data / "control.sqlite", isolation_level=None)
    stack.callback(db.close)

    def rows(t):
        return db.execute("select count(*) from " + t).fetchone()[0]

    assert a.settings()["source"] == "none"
    employee.settings(None, 403)
    employee.command("disable", 0, 403, password=password)
    Browser(origin).settings(None, 401)
    for raw in [
        "http://127.0.0.1:90/?q",
        "http://169.254.169.254",
        "http://user@localhost",
        "https://127.0.0.1",
        "http://localhost/#f",
    ]:
        a.command("discover", 0, 403 if raw == "https://127.0.0.1" else 400, issuer=raw)
    for error in [
        "issuer",
        "redirect",
        "size",
        "code_challenge_methods_supported",
        "jwks_uri",
    ]:
        first.fault = error
        a.command(
            "discover", 0, 403 if error == "jwks_uri" else 400, issuer=first.issuer
        )
    first.fault = ""
    assert first.count["idp/should-not-follow"] == 0
    cfg = dict(name="企业门户", **first.config)
    discovered = a.command("discover", 0, issuer=first.issuer)
    assert all(discovered[k] == cfg[k] for k in ("authorization", "token", "jwks"))
    for key, sizes, limit in [
        ("name", [0, 1, 99, 100, 101], 100),
        ("client_id", [0, 1, 255, 256, 257], 256),
        ("client_secret", [0, 1, 4095, 4096, 4097], 4096),
    ]:
        for size in sizes:
            a.command(
                "check",
                0,
                200 if 0 < size <= limit else 400,
                config={**cfg, key: "a" * size},
            )
    first.fault = "jwks-multiple"
    a.command("check", 0, 400, config=cfg)
    first.fault = ""
    print(
        "PASS administrator gate, discovery and size boundaries, duplicate kid, invalid issuers and redirects"
    )
    before = (rows("sessions"), rows("access_bindings"))
    trial = a.command("test", 0, config=cfg)
    cb = a.call(trial["redirect"], None, 303)
    a.command("apply", 0, 403, ticket=trial["ticket"], password=password)
    b.call(cb, None, 403)
    a.call(cb)
    a.call(cb, None, 403)
    assert before == (rows("sessions"), rows("access_bindings"))
    b.command("apply", 0, 403, ticket=trial["ticket"], password=password)
    a.command("apply", 0, 401, ticket=trial["ticket"], password="incorrect")
    db.execute(
        "CREATE TRIGGER reject_change BEFORE INSERT ON audit_logs WHEN NEW.action='identity_applied' BEGIN SELECT RAISE(ABORT,'audit'); END"
    )
    a.command("apply", 0, 503, ticket=trial["ticket"], password=password)
    assert not rows("identity_settings") and not a.settings()["enabled"]
    db.execute("DROP TRIGGER reject_change")
    a.command("apply", 0, ticket=trial["ticket"], password=password)
    b.command("disable", 0, 409, password=password)
    assert a.settings()["version"] == 1 and first.secret not in json.dumps(a.settings())
    assert (
        first.secret.encode()
        not in db.execute("select cipher from identity_settings").fetchone()[0]
    )
    key = root / ".data.maintenance" / "identity.key"
    assert key.stat().st_mode & 0o077 == 0 and key.stat().st_size == 32
    print(
        "PASS isolated probe, browser and administrator binding, password, stale writes, rollback, ciphertext"
    )

    def bind(person):
        flow = person.call("auth/oidc/bind", {"password": password})
        cb = person.call(flow["redirect"], None, 303)
        person.call(cb, None, 303)

    def signin(person):
        return person.call(person.call("auth/oidc/login", None, 303), None, 303)

    bind(employee)
    assert employee.call("auth/status") == {
        "enabled": True,
        "bound": True,
        "name": cfg["name"],
    }
    old = Browser(origin)
    old.call(signin(old), None, 303)
    assert rows("access_bindings") == 1
    # Changing any endpoint must never send the old secret to it.
    a.command(
        "check",
        1,
        400,
        config=dict(cfg, client_secret="", token=first.issuer + "/another"),
    )
    same = dict(cfg, client_secret="", name="重命名")
    trial = a.command("test", 1, config=same)
    first.fault = "nonce"
    a.call(a.call(trial["redirect"], None, 303), None, 401)
    assert a.settings()["verified"] is None and a.settings()["version"] == 1
    first.fault = ""
    first.signing.clear()
    first.sign.clear()
    pending = Browser(origin)
    delayed = signin(pending)
    with ThreadPoolExecutor(2) as pool:
        waiting = pool.submit(pending.call, delayed, None, 409)
        try:
            assert first.signing.wait(3)
            a.command("disable", 1, password=password)
        finally:
            first.sign.set()
        waiting.result()
    assert rows("access_bindings") == 1 and not a.settings()["enabled"]
    employee.call("session", None, 401)
    old.call("session", None, 401)
    assert b.settings()["version"] == 2 and p.poll() is None
    print(
        "PASS in-flight callback blocked, bound sessions revoked, unbound administrator survives"
    )
    ticket = b.probe(2, previous=True)
    b.command("apply", 2, ticket=ticket, password=password)
    assert a.settings()["current"]["name"] == cfg["name"]
    again = Browser(origin)
    again.call(signin(again), None, 303)
    next_cfg = dict(name="新身份中心", **second.config)
    ticket = a.probe(3, config=next_cfg)
    a.command("apply", 3, ticket=ticket, password=password)
    assert rows("access_bindings") == 0 and p.poll() is None
    again.call("session", None, 401)
    other = Browser(origin)
    other.call(signin(other), None, 401)
    assert a.settings()["version"] == 4
    print(
        "PASS previous configuration verified, issuer switch clears bindings, same subject refused"
    )
    bind(login("employee"))
    other.call(signin(other), None, 303)
    first_admin = a.probe(4, config=dict(next_cfg, client_secret=""))
    second_admin = b.probe(4, config=dict(next_cfg, client_secret=""))

    def race(person, t):
        try:
            person.command("apply", 4, ticket=t, password=password)
            return True
        except AssertionError as ex:
            assert ex.args[0] == ("platform/identity", 200, 409), ex
            return False

    with ThreadPoolExecutor(2) as pool:
        assert sum(pool.map(race, [a, b], [first_admin, second_admin])) == 1
    assert rows("access_bindings") == 1 and a.settings()["version"] == 5
    assert other.call("auth/status")["bound"]
    p.terminate()
    p.wait(12)
    p = boot()
    restored = login()
    saved = restored.settings()
    assert (
        saved["enabled"]
        and saved["version"] == 5
        and saved["current"]["issuer"] == second.issuer
    )
    restored.command("disable", 5, password=password)
    restored.command(
        "apply", 6, ticket=restored.probe(6, previous=True), password=password
    )
    restored.command("rollback", 7, password=password)
    assert not restored.settings()["enabled"]
    print("PASS concurrent CAS, restart, masked secret reuse, rollback to disabled")
    p.terminate()
    p.wait(12)
    db.execute("update identity_settings set cipher=zeroblob(32)")
    boot()
    status = login().settings()
    assert status["unreadable"] and not status["enabled"]
    print("PASS corrupt ciphertext keeps local recovery login and no active issuer")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--browser", action="store_true")
    parser.add_argument(
        "--legacy",
        action="store_true",
        help="Check file migration, missing key and recovery",
    )
    parser.add_argument(
        "--probe-limits",
        action="store_true",
        help="Check 32 trials and real five-minute expiry",
    )
    parser.add_argument("--screens", type=Path)
    args = parser.parse_args()
    print("candidate", hashlib.sha256(args.binary.read_bytes()).hexdigest(), flush=True)
    with (
        tempfile.TemporaryDirectory(prefix="identity-live-") as tmp,
        ExitStack() as stack,
    ):
        exercise(args, Path(tmp), stack)
