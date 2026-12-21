"""A2.5 and B3. Local HTTPS, disposable synthetic users, no external services."""

import argparse
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing
import http.client
import importlib.util
import json
import os
from pathlib import Path
import secrets
import socket
import sqlite3
import ssl
import subprocess
import tempfile
import threading
import uuid

spec = importlib.util.spec_from_file_location(
    "fixture", Path(__file__).with_name("enterprise-rollback-e2e.py")
)
fixture = importlib.util.module_from_spec(spec)
spec.loader.exec_module(fixture)


def exercise(root, binary, controlled):
    bundle, data = root / "bundle", root / "data"
    fixture.deployment(bundle, binary, "cooldown")
    password = secrets.token_urlsafe(24)
    clock = root / "time-ms"
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    origin = f"https://127.0.0.1:{port}"
    env = dict(
        os.environ,
        SAG_ENTERPRISE_DATA_DIR=str(data),
        SAG_ENTERPRISE_PORT=str(port),
        SAG_ENTERPRISE_LAN_IP="127.0.0.1",
        SAG_ENTERPRISE_TLS_CONNECTION_LIMIT="128",
        APPDATA=str(root / "config"),
        XDG_CONFIG_HOME=str(root / "config"),
    )
    env.pop("SAG_ENTERPRISE_DOCLING_BUNDLE", None)
    env.pop("SAG_TEST_B3_CLOCK_MS_FILE", None)
    if controlled:
        clock.write_text("0")
        env["SAG_TEST_B3_CLOCK_MS_FILE"] = str(clock)

    def app(*args):
        return subprocess.run(
            [bundle / "app.sh", *args],
            input=password + "\n",
            env=env,
            capture_output=True,
            text=True,
            check=True,
            timeout=120,
        ).stdout

    tenant = app(
        "init", "--login", "owner", "--tenant", "fixture", "--password-stdin"
    ).split()[-1]
    database = data / "control.sqlite"
    with closing(sqlite3.connect(database, isolation_level=None)) as db:
        # Reuse one synthetic hash so the probe measures sign-in, not user creation.
        for name in ["frozen", "other", "target", *[f"probe-{i}" for i in range(100)]]:
            db.execute(
                "INSERT INTO users(id,login,login_key,password_hash,enabled) SELECT ?,?,?,password_hash,? FROM users WHERE login='owner'",
                (str(uuid.uuid4()), name, name, name != "frozen"),
            )
    app("start")
    try:
        tls = ssl.create_default_context(cafile=str(data / "tls/enterprise-ca.crt"))

        def call(path, payload=None, cookie=None, barrier=None):
            headers = {"Origin": origin, "Content-Type": "application/json"}
            if cookie:
                headers["Cookie"] = cookie
            with closing(
                http.client.HTTPSConnection("127.0.0.1", port, context=tls, timeout=20)
            ) as conn:
                if barrier:
                    conn.connect()
                    barrier.wait(9)
                conn.request(
                    "GET" if payload is None else "POST",
                    "/enterprise/" + path,
                    None if payload is None else json.dumps(payload),
                    headers,
                )
                r = conn.getresponse()
                body = json.loads(r.read())
                if r.status != 200:
                    assert not r.getheader("set-cookie")
                if r.status == 429:
                    assert body["error"]["code"] in ("busy", "account_cooldown")
                    assert int(r.getheader("retry-after")) > 0
                    if body["error"]["code"] == "busy":
                        assert r.getheader("retry-after") == "1"
                else:
                    assert not r.getheader("retry-after")
                return (
                    r.status,
                    body,
                    (r.getheader("set-cookie") or "").split(";")[0],
                    r.getheader("x-request-id"),
                )

        def login(name, pw=password, barrier=None):
            return call("login", dict(login=name, password=pw), barrier=barrier)

        subprocess.run(
            ["node", Path(__file__).with_name("enterprise-cooldown-browser.cjs")],
            input=json.dumps(
                dict(
                    origin=origin,
                    password=password,
                    cert=str(data / "tls/server.crt"),
                    launcher=str(bundle / "app.sh"),
                    data=str(data),
                    tenant=tenant,
                    clock=str(clock) if controlled else None,
                )
            ),
            text=True,
            env=env,
            check=True,
            timeout=80,
        )
        with closing(sqlite3.connect(database, isolation_level=None)) as db:
            events = db.execute(
                "SELECT tenant_id,stage,result FROM audit_logs WHERE action='login' ORDER BY id"
            ).fetchall()
            assert events == [
                (None, "authentication", outcome)
                for outcome in ["failed"] * 5 + ["denied"] * 2 + ["ok"]
            ], events
            admin = login("owner")[2]
            users = call("platform/users", cookie=admin)[1]
            target = next(u for u in users if u["login"] == "target")
            reset = dict(
                user_id=target["id"],
                expected_version=target["session_version"],
                admin_password="wrong",
                new_password="replacement",
                confirm_password="replacement",
            )
            change = dict(
                old_password="wrong",
                new_password="replacement",
                confirm_password="replacement",
            )
            for _ in range(2):
                assert login("OWNER", "bad")[0] == 401
            assert call("password/change", change, admin)[0] == 403
            assert call("platform/user/reset-password", reset, admin)[0] == 403
            assert (
                call(
                    "platform/user/reset-password",
                    dict(reset, expected_version=-1),
                    admin,
                )[0]
                == 409
            )
            assert (
                call(
                    "password/change", dict(change, confirm_password="different"), admin
                )[0]
                == 400
            )
            db.execute(
                "CREATE TRIGGER reject_audit BEFORE INSERT ON audit_logs BEGIN SELECT RAISE(ABORT,'fixture'); END"
            )
            assert call("password/change", change, admin)[0] == 403
            db.execute("DROP TRIGGER reject_audit")
            for path, payload in [
                ("password/change", change),
                ("platform/user/reset-password", reset),
            ]:
                status, body, _, rid = call(path, payload, admin)
                assert (status, body["error"]["code"]) == (429, "account_cooldown")
                assert db.execute(
                    "SELECT stage,result FROM audit_logs WHERE request_id=?", (rid,)
                ).fetchone() == ("authentication", "denied")
            assert login("owner")[0] == 429
            assert login("target")[0] == login("other")[0] == 200
            assert (
                "audit_lost_total=1" in (data / ".launcher/enterprise.log").read_text()
            )
            for user in ["frozen", "missing-user"]:
                for _ in range(5):
                    assert login(user)[0] == 401
                assert login(user)[0] == 429
            print(
                "PASS actor-only shared counter, audit outage, validation, frozen/unknown, other account unaffected"
            )
        app("restart")
        admin = login("owner")[2]
        assert admin
        for _ in range(4):
            assert login("owner", "bad")[0] == 401
        assert (
            call(
                "platform/user/reset-password",
                dict(reset, admin_password=password),
                admin,
            )[0]
            == 200
        )
        for _ in range(4):
            assert login("owner", "bad")[0] == 401
        assert login("owner")[0] == 200
        print("PASS restart and successful reauthentication clear prior failures")
        barrier = threading.Barrier(100)

        def probe(i):
            status, body, _, rid = login(f"probe-{i}", barrier=barrier)
            assert status == 200 or (status == 429 and body["error"]["code"] == "busy")
            return rid, status

        with ThreadPoolExecutor(100) as pool:
            results = dict(pool.map(probe, range(100)))
        assert len(results) == 100
        with closing(sqlite3.connect(database)) as db:
            for rid, status in results.items():
                assert db.execute(
                    "SELECT stage,result FROM audit_logs WHERE request_id=? AND action='login'",
                    (rid,),
                ).fetchall() == [
                    ("authentication", "ok" if status == 200 else "denied")
                ]
        print(
            "PROBE 100 users at one address; 429 counted as failures",
            dict(Counter(results.values())),
        )
    finally:
        app("stop")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--controlled", action="store_true")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        exercise(Path(tmp), args.binary.resolve(strict=True), args.controlled)
