"""D2: isolated HTTPS, real control transactions, no external services."""

import argparse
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
    "rollback", Path(__file__).with_name("enterprise-rollback-e2e.py")
)
fixture = importlib.util.module_from_spec(spec)
spec.loader.exec_module(fixture)


def exercise(root, binary):
    bundle, data = root / "bundle", root / "data"
    fixture.deployment(bundle, binary, "audit")
    password = secrets.token_urlsafe(24)
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    origin = f"https://127.0.0.1:{port}"
    env = dict(
        os.environ,
        SAG_ENTERPRISE_DATA_DIR=str(data),
        SAG_ENTERPRISE_LAN_IP="127.0.0.1",
        SAG_ENTERPRISE_PORT=str(port),
        APPDATA=str(root / "cfg"),
        XDG_CONFIG_HOME=str(root / "cfg"),
    )
    env.pop("SAG_ENTERPRISE_DOCLING_BUNDLE", None)

    def app(*args):
        return subprocess.run(
            [bundle / "app.sh", *args],
            input=password + "\n",
            text=True,
            env=env,
            capture_output=True,
            timeout=90,
            check=True,
        ).stdout

    tenant = app(
        "init", "--login", "owner", "--tenant", "fixture", "--password-stdin"
    ).split()[-1]
    app("start")
    try:
        context = ssl.create_default_context(cafile=str(data / "tls/enterprise-ca.crt"))
        credentials = dict(login="owner", password=password)

        def call(path, payload=None, headers=None, status=200):
            with closing(
                http.client.HTTPSConnection(
                    "127.0.0.1", port, context=context, timeout=15
                )
            ) as conn:
                h = {
                    "Origin": origin,
                    "X-Forwarded-For": "192.0.2.23",
                    "Forwarded": "for=192.0.2.42",
                    **(headers or {}),
                }
                if payload is not None:
                    h["Content-Type"] = "application/json"
                conn.request(
                    "POST" if payload is not None else "GET",
                    path,
                    None if payload is None else json.dumps(payload),
                    h,
                )
                res = conn.getresponse()
                body = res.read()
                assert status is None or res.status == status, (path, res.status)
                assert res.getheader("x-request-id")
                if res.status != 200:
                    assert not res.getheader("set-cookie")
                if res.status == 503:
                    assert b"audit_unavailable" in body
                return (
                    res.status,
                    res.getheader("x-request-id"),
                    res.getheader("set-cookie"),
                    json.loads(body),
                )

        with closing(
            sqlite3.connect(data / "control.sqlite", isolation_level=None)
        ) as db:

            def event(r):
                return db.execute(
                    "SELECT tenant_id,actor_type,actor_id,action,stage,result,source FROM audit_logs WHERE request_id=?",
                    (r[1],),
                ).fetchall()

            def fail():
                db.execute(
                    "CREATE TRIGGER fail BEFORE INSERT ON audit_logs BEGIN SELECT RAISE(ABORT,'fault'); END"
                )

            owner = db.execute("SELECT id FROM users").fetchone()[0]
            login = "/enterprise/login"
            result = call(login, credentials)
            assert event(result) == [
                (None, "user", owner, "login", "authentication", "ok", "127.0.0.0/24")
            ]
            session = {"Cookie": result[2].split(";")[0]}
            bad = dict(login="hidden-input", password=password)
            assert event(call(login, bad, status=401)) == [
                (
                    None,
                    "unknown",
                    "unknown",
                    "login",
                    "authentication",
                    "failed",
                    "127.0.0.0/24",
                )
            ]
            assert (
                event(call(login, dict(login="owner", password="wrong"), status=401))[
                    0
                ][2]
                == owner
            )
            fail()
            assert not event(call(login, credentials, session, 503))
            assert db.execute("SELECT count(*) FROM sessions").fetchone() == (1,)
            call("/enterprise/session", headers=session)
            call(login, bad, status=401)
            assert (
                "audit_lost_total=1" in (data / ".launcher/enterprise.log").read_text()
            )
            db.execute("DROP TRIGGER fail")
            db.executescript("""CREATE TABLE parent(id INTEGER PRIMARY KEY);
            CREATE TABLE child(id INTEGER REFERENCES parent(id) DEFERRABLE INITIALLY DEFERRED);
            CREATE TRIGGER defer_failure AFTER INSERT ON audit_logs BEGIN INSERT INTO child VALUES(1); END;""")
            assert not event(call(login, credentials, session, 503))
            db.execute("DROP TRIGGER defer_failure")
            call("/enterprise/session", headers=session)
            assert db.execute("SELECT count(*) FROM sessions").fetchone() == (1,)
            print(
                "PASS login rollback, previous session, peer masks, identity, 401 and loss alert"
            )
            users = "/enterprise/platform/users"
            new_user = dict(login="private-reader", password=password)
            fail()
            call(users, new_user, session, 503)
            assert db.execute("SELECT count(*) FROM users").fetchone() == (1,)
            db.execute("DROP TRIGGER fail")
            reader_id = call(users, new_user, session)[3]["id"]
            reader = {"Cookie": call(login, new_user)[2].split(";")[0]}
            denied = call(
                users, dict(login="private-blocked", password=password), reader, 403
            )
            assert event(denied) == [
                (
                    None,
                    "user",
                    reader_id,
                    "user_created",
                    "authorization",
                    "denied",
                    "127.0.0.0/24",
                )
            ]
            assert db.execute("SELECT count(*) FROM users").fetchone() == (2,)
            fail()
            call(users, dict(login="private-blocked", password=password), reader, 403)
            db.execute("DROP TRIGGER fail")
            assert (
                "audit_lost_total=2" in (data / ".launcher/enterprise.log").read_text()
            )
            print(
                "PASS admin rollback, user denied independently, 403 retained on audit failure"
            )
            scope = call(
                "/enterprise/switch",
                dict(tenant_id=tenant, scope_version=result[3]["scope_version"]),
                session,
            )[3]
            scoped = dict(
                session,
                **{"X-Sag-Tenant": tenant, "X-Sag-Scope": str(scope["scope_version"])},
            )
            folder = call(
                "/enterprise/folder/create",
                dict(
                    name="private-file", parent_id=None, operation_id=str(uuid.uuid4())
                ),
                scoped,
            )[3]
            create = "/enterprise/api/keys/create"
            key_input = dict(name="private-key-name", folders=[folder["folder_id"]])
            fail()
            call(create, key_input, scoped, 503)
            assert not db.execute("SELECT id FROM enterprise_api_keys").fetchall()
            db.execute("DROP TRIGGER fail")
            made = call(create, key_input, scoped)
            assert event(made)[0][3:] == (
                "api_key_created",
                "completed",
                "ok",
                "127.0.0.0/24",
            )
            auth = {"Authorization": "Bearer " + made[3]["key"]}
            fail()
            call("/v1/folders", headers=auth, status=503)
            assert db.execute(
                "SELECT last_used_at FROM enterprise_api_keys"
            ).fetchone() == (None,)
            db.execute("DROP TRIGGER fail")
            assert event(call("/v1/folders", headers=auth))[0][3:6] == (
                "/v1/folders",
                "authentication",
                "ok",
            )
            call("/v1/private-route", headers=auth, status=None)
            call("/mcp", headers={"Authorization": "Bearer private-token"}, status=401)
            print("PASS key creation and authentication rollback, no false 401")
            barrier = threading.Barrier(10)

            def concurrent(_):
                barrier.wait()
                return call(login, bad, status=None)

            with ThreadPoolExecutor(10) as pool:
                results = list(pool.map(concurrent, range(10)))
            assert {r[0] for r in results} == {401, 429}
            for r in results:
                assert event(r)[0][4:6] == (
                    "authentication",
                    "denied" if r[0] == 429 else "failed",
                )
            audit = str(db.execute("SELECT * FROM audit_logs").fetchall())
            for secret in [
                password,
                session["Cookie"],
                made[3]["key"],
                "hidden-input",
                "private-",
                "192.0.2.",
                "127.0.0.1",
            ]:
                assert secret not in audit
            print(
                "PASS concurrent 401/429 correlated individually, no secrets or raw paths"
            )
    finally:
        app("stop")
    stopped = subprocess.run(
        [bundle / "app.sh", "status"],
        env=env,
        capture_output=True,
        text=True,
        timeout=15,
    )
    assert stopped.returncode == 1 and "企业服务未运行。" in stopped.stdout
    archive = root / "offline.tar"
    info = json.loads(app("backup", "--output", str(archive)))
    app("verify-backup", str(archive), "--sha256", info["sha256"])
    assert json.loads(app("diagnose", "--phase-only"))["phase"] == "ready"
    print("PASS maintenance window stop, status, backup, verify, ready")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--binary", type=Path, required=True)
    with tempfile.TemporaryDirectory() as tmp:
        exercise(Path(tmp), parser.parse_args().binary.resolve(strict=True))
