"""P0-1: isolated HTTPS, real control transactions, no external services."""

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
import pty
import select
import time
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

    ttl = "SAG_ENTERPRISE_SESSION_TTL_SECONDS"
    env.pop(ttl, None)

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

        users = "/enterprise/platform/users"
        reset = "/enterprise/platform/user/reset-password"
        change = "/enterprise/password/change"
        login = "/enterprise/login"
        sessions = "/enterprise/sessions"

        def signin(name, pw):
            result = call(login, dict(login=name, password=pw))
            return dict(Cookie=result[2].split(";")[0])

        def update(old, new):
            return dict(old_password=old, new_password=new, confirm_password=new)

        def info(name):
            return next(u for u in call(users, headers=admin)[3] if u["login"] == name)

        def resetting(name, new):
            u = info(name)
            return dict(
                user_id=u["id"],
                expected_version=u["session_version"],
                admin_password=password,
                new_password=new,
                confirm_password=new,
            )

        def invalid(h):
            assert call(sessions, headers=h, status=401)[3]["error"]["code"] == "sign_in_required"

        def check_ttl(seconds):
            before = int(time.time())
            cookie = call(login, dict(login="owner", password=password))[2]
            flags = set(cookie.split("; ")[1:])
            assert {"HttpOnly", "Secure", "SameSite=Strict", f"Max-Age={seconds}"} <= flags
            headers = dict(Cookie=cookie.split(";")[0])
            rows = call(sessions, headers=headers)[3]["items"]
            expiry = next(row["expires_at"] for row in rows if row["current"])
            assert before + seconds <= expiry <= int(time.time()) + seconds
            return headers, expiry

        default, _ = check_ttl(43200)
        for bad in ["", "899", "43201", "+900", " 900", "900.5", "９００"]:
            env[ttl] = bad
            try:
                app("restart")
            except subprocess.CalledProcessError as error:
                assert ttl in error.stderr
            else:
                raise AssertionError("invalid TTL accepted")
            call(sessions, headers=default)
        env[ttl] = "900"
        # Simulate a previous LAN address on this disposable instance. The
        # original trust context must still work after leaf reissuance.
        ca = data / "tls/enterprise-ca.crt"
        leaf = data / "tls/server.crt"
        ca_before, leaf_before = ca.read_bytes(), leaf.read_bytes()
        (data / "tls/server.json").write_text(json.dumps({"ip": "192.0.2.13"}))
        app("restart")
        assert ca.read_bytes() == ca_before and leaf.read_bytes() != leaf_before
        call(sessions, headers=default)
        print("PASS certificate reissued, original CA and session remain valid")
        short, expiry = check_ttl(900)
        env[ttl] = "43200"
        app("restart")
        admin, _ = check_ttl(43200)
        items = call(sessions, headers=short)[3]["items"]
        assert next(i["expires_at"] for i in items if i["current"]) == expiry
        cleared = call("/enterprise/logout", {}, short)[2]
        assert "Max-Age=0" in cleared.split("; ")
        invalid(short)
        print("PASS default, TTL boundaries, rejected restart, old expiry and logout")
        old, new, final = [secrets.token_urlsafe(20) for _ in range(3)]
        uid = call(users, dict(login="reader", password=old), admin)[3]["id"]
        one = signin("reader", old)
        two = signin("reader", old)
        call(reset, resetting("owner", new), admin, 403)
        call(reset, resetting("owner", new), one, 403)
        call(change, update(old, old), one, 400)
        call(change, update(old, "short"), one, 400)
        call(change, dict(update(old, new), confirm_password="other"), one, 400)
        assert (
            call(change, update("wrong", new), one, 403)[3]["error"]["code"]
            == "reauthentication_failed"
        )
        call(sessions + "/revoke-others", {"unexpected": True}, one, 400)
        items = call(sessions, headers=one)[3]["items"]
        assert (
            len(items) == 2
            and sum(i["current"] for i in items) == 1
            and all(set(i) == {"current", "expires_at"} for i in items)
        )
        for count in [1, 0]:
            assert call(sessions + "/revoke-others", {}, one)[3] == dict(
                revoked_count=count
            )
        invalid(two)
        cmd = ["enterprise", "--data-dir", str(data)]
        cli = cmd + ["session"]
        assert tenant in app(
            *cli,
            "login",
            "--server",
            origin,
            "--login",
            "owner",
            "--tenant-id",
            tenant,
            "--password-stdin",
        )
        print(
            "PASS two sessions, CLI, identity checks, wrong values and repeated revoke"
        )
        keys = []
        for i in range(2):
            tid = str(uuid.uuid4())
            app(
                *cmd,
                "add-tenant",
                "--tenant-id",
                tid,
                "--tenant",
                "Team" + str(i),
                "--owner",
                "reader",
            )
            h = signin("reader", old)
            state = call("/enterprise/session", headers=h)[3]
            state = call(
                "/enterprise/switch",
                dict(tenant_id=tid, scope_version=state["scope_version"]),
                h,
            )[3]
            h.update({"X-Sag-Tenant": tid, "X-Sag-Scope": str(state["scope_version"])})
            folder = call(
                "/enterprise/folder/create",
                dict(name="source", parent_id=None, operation_id=str(uuid.uuid4())),
                h,
            )[3]["folder_id"]
            key = call(
                "/enterprise/api/keys/create", dict(name="client", folders=[folder]), h
            )[3]["key"]
            keys.append(dict(Authorization="Bearer " + key))
            with closing(
                sqlite3.connect(data / "control.sqlite", isolation_level=None)
            ) as db:
                job = str(uuid.uuid4())
                db.execute(
                    "INSERT INTO enterprise_online_jobs(id,tenant_id,member_id,user_id,folder_id,state) VALUES(?,?,?,?,?,'active')",
                    (job, tid, state["member_id"], uid, folder),
                )
                if i:
                    db.execute(
                        "INSERT INTO enterprise_artifact_jobs(job_id,tenant_id,member_id,agent,source_folder_id,formats,auto_sync) VALUES(?,?,?,'fixture',?,'[]',1)",
                        (job, tid, state["member_id"], folder),
                    )
        with closing(
            sqlite3.connect(data / "control.sqlite", isolation_level=None)
        ) as db:

            def jobs():
                return db.execute(
                    "SELECT state,scope_version FROM enterprise_online_jobs WHERE user_id=?",
                    (uid,),
                ).fetchall()

            db.execute(
                "CREATE TRIGGER fail BEFORE INSERT ON audit_logs WHEN NEW.action IN ('password_changed','password_reset') BEGIN SELECT RAISE(ABORT,'fault'); END"
            )
            call(change, update(old, new), one, 503)
            call(reset, resetting("reader", new), admin, 503)
            assert jobs() == [("active", 1)] * 2
            db.execute("DROP TRIGGER fail")
            result = call(change, update(old, new), one)
            assert "Max-Age=0" in result[2]
            invalid(one)
            invalid(h)
            call(login, dict(login="reader", password=old), status=401)
            reader = signin("reader", new)
            for k in keys:
                call("/v1/folders", headers=k)
            assert jobs() == [("active", 1)] * 2
            call(reset, resetting("reader", new), admin, 400)
            payload = resetting("reader", final)
            call(reset, dict(payload, admin_password="wrong"), admin, 403)
            with ThreadPoolExecutor(2) as pool:
                results = list(
                    pool.map(lambda _: call(reset, payload, admin, None)[0], range(2))
                )
            assert sorted(results) == [200, 409], results
            call(reset, payload, admin, 409)
            invalid(reader)
            for k in keys:
                call("/v1/folders", headers=k, status=401)
            assert jobs() == [("disabled", 2)] * 2
            assert db.execute(
                "SELECT count(*) FROM enterprise_job_stop_reasons WHERE reason='security'"
            ).fetchone() == (2,)
            assert db.execute(
                "SELECT previous_auto_sync,auto_sync FROM enterprise_job_suspensions JOIN enterprise_artifact_jobs USING(job_id)"
            ).fetchall() == [(1, 0)]
            print(
                "PASS transactional rollback, cross-tenant keys and jobs, competing resets"
            )
            reader = signin("reader", final)
            another = secrets.token_urlsafe(24)
            payload = resetting("reader", another)
            with ThreadPoolExecutor(2) as pool:
                attempt = pool.submit(
                    call, login, dict(login="reader", password=final), None, None
                )
                call(reset, payload, admin)
                result = attempt.result()
            assert result[0] in (200, 401)
            if result[0] == 200:
                invalid(dict(Cookie=result[2].split(";")[0]))
            invalid(reader)
            assert db.execute(
                "SELECT count(*) FROM sessions WHERE user_id=?", (uid,)
            ).fetchone() == (0,)
            call(users, dict(login="frozen", password=old), admin)
            state = "/enterprise/platform/user/state"
            call(state, dict(login="frozen", enabled=False, session_version=info("frozen")["session_version"]), admin)
            call(reset, resetting("frozen", new), admin)
            assert not info("frozen")["enabled"]
            call(login, dict(login="frozen", password=new), status=401)
            call(state, dict(login="frozen", enabled=True, session_version=info("frozen")["session_version"]), admin)
            signin("frozen", new)
            call(login, dict(login="frozen", password=old), status=401)
            audit = str(db.execute("SELECT * FROM audit_logs").fetchall())
            assert all(s not in audit for s in [old, new, final, password, another])
            print(
                "PASS old-login race, frozen reset, explicit unfreeze and audit redaction"
            )
        recovery = [
            str(bundle / "app.sh"),
            "recover-admin",
            "--login",
            "owner",
            "--ticket",
            "APP-123",
        ]

        def refuse(args):
            assert (
                subprocess.run(
                    args,
                    env=env,
                    capture_output=True,
                    timeout=12,
                    stdin=subprocess.DEVNULL,
                ).returncode
                != 0
            )

        refuse(recovery)
        app(*cmd, "system-admin", "grant", "--login", "frozen")
        if os.environ.get("SAG_PASSWORD_BROWSER"):
            subprocess.run(
                [
                    "node",
                    str(Path(__file__).with_name("enterprise-password-browser.cjs")),
                ],
                input=json.dumps(
                    dict(
                        origin=origin,
                        password=password,
                        cert=str(data / "tls/server.crt"),
                    )
                ),
                text=True,
                check=True,
                timeout=90,
            )
    finally:
        app("stop")
    refuse(recovery)
    app(*cmd, "system-admin", "revoke", "--login", "frozen")

    def recover(pw, confirmation, expected):
        pid, fd = pty.fork()
        if pid == 0:
            os.execve(recovery[0], recovery, env)
        try:
            output = b""
            for marker, value in [("企业口令：", pw), ("确认口令：", confirmation)]:
                deadline = time.monotonic() + 12
                while marker.encode() not in output:
                    assert (
                        time.monotonic() < deadline
                        and select.select([fd], [], [], 12)[0]
                    )
                    output += os.read(fd, 4096)
                os.write(fd, value.encode() + b"\n")
            assert select.select([fd], [], [], 15)[0]
            output += os.read(fd, 4096)
            status = os.waitpid(pid, 0)[1]
            if pw.encode() in output or confirmation.encode() in output:
                raise AssertionError("Unexpected terminal echo during recovery")
            assert (status == 0) == expected, (status, expected)
        finally:
            os.close(fd)

    recover(new, old, False)
    recover(password, password, False)
    recover(final, final, True)
    app("start")
    try:
        invalid(admin)
        refuse([bundle / "app.sh", *cli, "status"])
        call(login, dict(login="owner", password=password), status=401)
        signin("owner", final)
        with closing(sqlite3.connect(data / "control.sqlite")) as db:
            assert db.execute(
                "SELECT count(*) FROM audit_logs WHERE actor_type='deployment' AND actor_id=? AND resource_id LIKE '%:APP-123' AND result='ok'",
                (f"uid:{os.geteuid()}",),
            ).fetchone() == (1,)
        print(
            "PASS offline exclusive sole admin, PTY confirmation, old CLI and web session invalidated"
        )
    finally:
        app("stop")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--binary", type=Path, required=True)
    with tempfile.TemporaryDirectory() as tmp:
        exercise(Path(tmp), parser.parse_args().binary.resolve(strict=True))
