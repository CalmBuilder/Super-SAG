"""D3. Disposable old v2 deployment and real TLS queries, CSV and browser downloads."""

import argparse
import csv
import hashlib
import http.client
import importlib.util
import io
import json
import os
import secrets
import socket
import sqlite3
import ssl
import subprocess
import tempfile
import time
import uuid
from contextlib import closing
from pathlib import Path
from urllib.parse import urlencode

spec = importlib.util.spec_from_file_location(
    "rollback", Path(__file__).with_name("enterprise-rollback-e2e.py")
)
fixture = importlib.util.module_from_spec(spec)
spec.loader.exec_module(fixture)


def exercise(root, binary, old, browser):
    bundle, data = root / "bundle", root / "data"
    fixture.deployment(bundle, old, "old")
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
    with closing(sqlite3.connect(data / "control.sqlite", isolation_level=None)) as db:
        before = db.execute("SELECT * FROM audit_logs ORDER BY id").fetchall()
        db.execute("UPDATE sqlite_sequence SET seq=555 WHERE name='audit_logs'")
    archive = root / "old.tar"
    info = json.loads(app("backup", "--output", str(archive)))
    app("verify-backup", str(archive), "--sha256", info["sha256"])
    bundle = root / "new"
    fixture.deployment(bundle, binary, "new")
    assert "迁移至" in app("migrate")
    assert "无需迁移" in app("migrate")
    with closing(sqlite3.connect(data / "control.sqlite", isolation_level=None)) as db:
        assert before == db.execute("SELECT * FROM audit_logs ORDER BY id").fetchall()
        assert db.execute(
            "SELECT seq FROM sqlite_sequence WHERE name='audit_logs'"
        ).fetchone() == (555,)
        db.execute(
            "INSERT INTO audit_logs(actor_type,actor_id,request_id,action,resource_id,created_at,stage) VALUES('user','a','interrupted','audit_export','',?,'started')",
            [int(time.time())],
        )
        assert db.execute("SELECT max(id) FROM audit_logs").fetchone() == (556,)
    app(
        "enterprise",
        "--data-dir",
        str(data),
        "configure-model",
        "--tenant-id",
        tenant,
        "--kind",
        "answer",
        "--url",
        "https://example.invalid/v1",
        "--model",
        "synthetic-model",
        "--key-stdin",
    )
    app("start")
    try:
        context = ssl.create_default_context(cafile=str(data / "tls/enterprise-ca.crt"))
        credentials = dict(login="owner", password=password)

        def call(path, payload=None, headers=None, status=200):
            with closing(
                http.client.HTTPSConnection(
                    "127.0.0.1", port, context=context, timeout=125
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
                    payload
                    if payload is None or isinstance(payload, bytes)
                    else json.dumps(payload),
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
                    body
                    if res.getheader("Content-Type", "").startswith("text/csv")
                    else json.loads(body),
                )

        with closing(
            sqlite3.connect(data / "control.sqlite", isolation_level=None)
        ) as db:
            assert db.execute(
                "SELECT result FROM audit_logs WHERE request_id='interrupted' AND stage='aborted'"
            ).fetchall() == [("failed",)]
            print(
                "PASS v2 offline backup, upgrade twice, high water and restart reconciliation"
            )
            result = call("/enterprise/login", credentials)
            session = {"Cookie": result[2].split(";")[0]}
            scope = call(
                "/enterprise/switch",
                dict(tenant_id=tenant, scope_version=result[3]["scope_version"]),
                session,
            )[3]
            scoped = {
                **session,
                "X-Sag-Tenant": tenant,
                "X-Sag-Scope": str(scope["scope_version"]),
            }
            platform = "/enterprise/platform/audit?"
            local = "/enterprise/audit?"

            def get(q="", path=platform, status=200, h=scoped):
                return call(path + q, headers=h, status=status)[3]

            for q in (
                "limit=101",
                "limit=0",
                "limit=5&limit=5",
                "from=42&to=42",
                "actor_id=a",
                "x=1",
                "format=csv",
            ):
                get(q, status=400)
            get("tenant_id=other", local, 403)
            get("bad=x", local, 409, session)
            empty = get("action=missing")
            assert empty["next_cursor"] == 0 and not empty["items"]
            empty_csv = get(
                "action=missing&"
                + urlencode({k: empty[k] for k in ("snapshot_id", "snapshot_max_id")})
                + "&format=csv"
            )
            assert b"#complete,0," in empty_csv
            get("", local, 401, {})
            get("bad=x", local, 409, {**scoped, "X-Sag-Scope": "0"})
            call(
                "/enterprise/platform/users",
                dict(login="reader", password=password),
                session,
            )
            call("/enterprise/invite", dict(login="reader"), scoped)
            folder = call(
                "/enterprise/folder/create",
                dict(
                    name="private-folder",
                    parent_id=None,
                    operation_id=str(uuid.uuid4()),
                ),
                scoped,
            )[3]["folder_id"]
            call(
                "/enterprise/folder/permissions",
                dict(
                    folder_id=folder,
                    acl_version=call("/enterprise/folder/permissions?folder_id=" + folder, headers=scoped)[3]["acl_version"],
                    custom=True,
                    grants=[dict(member_id=scope["member_id"], level=3)],
                ),
                scoped,
            )
            target = dict(
                folder_id=folder,
                name="private-document.md",
                operation_id=str(uuid.uuid4()),
            )
            item = call(
                "/enterprise/upload?" + urlencode(dict(target=json.dumps(target))),
                b"synthetic text",
                scoped,
            )[3]

            def wait_idle():
                deadline = time.monotonic() + 60
                while True:
                    w = call("/enterprise/workspace", headers=scoped)[3]
                    if not w["status"]["tasks"] and not any(
                        r["status"] in ("pending", "indexing") for r in w["roots"]
                    ):
                        return
                    assert time.monotonic() < deadline
                    time.sleep(0.1)

            wait_idle()
            # Reproduce a queued index, independent of processor speed.
            with closing(
                sqlite3.connect(
                    data / "tenants" / tenant / "sag.sqlite", isolation_level=None
                )
            ) as index:
                roots = index.execute("SELECT path,status FROM roots").fetchall()
                assert roots
                index.execute("UPDATE roots SET status='pending'")
                rejected = call("/enterprise/data/clear", {}, scoped, 409)
                assert rejected[3]["error"]["code"] == "indexing_busy"
                assert not db.execute(
                    "SELECT 1 FROM enterprise_maintenance_intents"
                ).fetchall()
                assert not db.execute(
                    "SELECT 1 FROM audit_logs WHERE action='tenant_data_cleared'"
                ).fetchall()
                assert index.execute(
                    "SELECT state FROM managed_files WHERE id=?", [item["id"]]
                ).fetchone() == ("active",)
                index.executemany(
                    "UPDATE roots SET status=? WHERE path=?",
                    [(status, path) for path, status in roots],
                )
            print(
                "PASS busy index preserves document, no cleanup intent or false success"
            )
            for action in ["remove", "restore", "delete"]:
                call(
                    "/enterprise/file/action",
                    dict(file_id=item["id"], revision=item["revision"], action=action),
                    scoped,
                )
                wait_idle()
            call("/enterprise/data/clear", {}, scoped)
            for i in range(6):
                call(
                    "/enterprise/login",
                    dict(login="reader", password="wrong"),
                    status=401 if i < 5 else 429,
                )
            events = get("limit=100")["items"]
            actions = {e["action"] for e in events}
            assert {
                "member_invited",
                "folder_acl_changed",
                "delete",
                "restore",
                "model_configured",
                "docling_component_imported",
                "tenant_data_cleared",
            } <= actions, actions
            assert {e["result"] for e in events if e["action"] == "login"} == {
                "denied",
                "ok",
                "failed",
            }
            for secret in (
                password,
                session["Cookie"],
                "private-document.md",
                "private-folder",
                "synthetic text",
                "wrong",
            ):
                assert secret not in str(events)
            assert all(e["source"] in ("", "127.0.0.0/24") for e in events)
            print("PASS nine real event classes and masked sources")
            ids = [tenant] + [str(uuid.uuid4()) for _ in range(19)]
            db.execute("BEGIN")
            db.executemany(
                "INSERT INTO tenants(id,name,state) VALUES(?,?,'active')",
                [(x, x) for x in ids[1:]],
            )
            stamp = int(time.time())
            sql = "INSERT INTO audit_logs(tenant_id,actor_type,actor_id,request_id,action,resource_id,result,created_at,source) VALUES(?,'member',?,?,'batch',?,'ok',?,'127.0.0.0/24')"
            db.executemany(
                sql,
                (
                    (ids[i % 20], str(i % 100), str(i), "item", stamp)
                    for i in range(100000)
                ),
            )
            db.execute("COMMIT")
            want = [
                r[0]
                for r in db.execute(
                    "SELECT id FROM audit_logs WHERE action='batch' ORDER BY id DESC"
                )
            ]
            keys = "id tenant_id actor_type actor_id request_id action resource_id result created_at stage source".split()
            if browser:
                subprocess.run(
                    ["node", Path(__file__).with_name("enterprise-audit-browser.cjs")],
                    input=json.dumps(
                        dict(
                            password=password,
                            origin=origin,
                            tenant=tenant,
                            cert=str(data / "tls/server.crt"),
                        )
                    ),
                    text=True,
                    check=True,
                    timeout=180,
                )

            def snapshot(p):
                return urlencode({k: p[k] for k in ["snapshot_id", "snapshot_max_id"]})

            def verify(body, expected, columns):
                content, marker = body.rstrip(b"\n").rsplit(b"\n", 1)
                assert (
                    marker.decode()
                    == f"#complete,{len(expected)},{hashlib.sha256(content + bytes([10])).hexdigest()}"
                )
                rows = csv.DictReader(io.StringIO(content.decode()))
                assert rows.fieldnames == columns
                assert [int(x["id"]) for x in rows] == expected

            # The wire may contain a batch already queued by the OS. Stop
            # consuming after row 50000 and check the independent abort event.
            q = "action=batch&" + snapshot(get("action=batch")) + "&format=csv"
            db.execute("BEGIN IMMEDIATE")
            try:
                get(q,status=503)
            finally:
                db.rollback()
            print("PASS locked audit BEGIN returns 503")
            if os.environ.get("SAG_TEST_SLOW_CSV"):
                with closing(http.client.HTTPSConnection("127.0.0.1",port,context=context,timeout=135)) as slow:
                    slow.connect()
                    slow.sock.setsockopt(socket.SOL_SOCKET,socket.SO_RCVBUF,8192)
                    started=time.monotonic()
                    slow.request("GET",platform+q,headers={**session,"Origin":origin})
                    blocked=slow.getresponse()
                    assert blocked.status==200
                    rid=blocked.getheader("x-request-id")
                    while True:
                        phases=db.execute("SELECT stage FROM audit_logs WHERE request_id=? ORDER BY id",[rid]).fetchall()
                        if len(phases)>1:break
                        assert time.monotonic()-started<127
                        time.sleep(.2)
                    elapsed=time.monotonic()-started
                    assert phases==[("started",),("aborted",)] and 119<=elapsed<127,(phases,elapsed)
                    blocked.close()
                    print("PASS blocked client aborted",round(elapsed,2))
            with closing(
                http.client.HTTPSConnection(
                    "127.0.0.1", port, context=context, timeout=60
                )
            ) as conn:
                conn.request("GET", platform + q, headers={**session, "Origin": origin})
                res = conn.getresponse()
                assert res.status == 200
                request_id = res.getheader("x-request-id")
                assert res.readline().startswith(b"id,tenant_id,")
                for expected in want[:50000]:
                    assert int(res.readline().split(b",")[0]) == expected
                res.close()
            deadline = time.monotonic() + 10
            while True:
                stages = db.execute(
                    "SELECT stage,result FROM audit_logs WHERE request_id=? ORDER BY id",
                    [request_id],
                ).fetchall()
                if len(stages) > 1:
                    break
                assert time.monotonic() < deadline
                time.sleep(0.05)
            assert stages == [("started", "ok"), ("aborted", "failed")], stages
            print("PASS HTTP disconnect at 50000 and independent abort")
            other = call("/enterprise/login", credentials)
            get(q, status=400, h={"Cookie": other[2].split(";")[0]})
            get("action=%ZZ", status=400)
            q = "action=batch"
            snapshots = {route: get(q + "&limit=100", route) for route in (local, platform)}
            for path, expected, columns in [
                (local, want[19::20], keys[:-1]),
                (platform, want, keys),
            ]:
                p = snapshots[path]
                bound = q + "&" + snapshot(p)
                nxt = bound + "&limit=100&after_id="
                cursor = p["next_cursor"]
                get(nxt + str(cursor + 1), path, 400)
                get(nxt.replace("batch", "other") + str(cursor), path, 400)
                get(bound + "&format=csv&limit=2", path, 400)
                import threading
                from concurrent.futures import ThreadPoolExecutor

                stop = threading.Event()
                filename = db.execute("PRAGMA database_list").fetchone()[2]

                def append_rows():
                    count = 0
                    writer = sqlite3.connect(filename, isolation_level=None)
                    try:
                        while not stop.is_set():
                            writer.execute(sql, (tenant, "1", f"late-{path}-{count}", "item", stamp))
                            count += 1
                            stop.wait(0.01)
                        return count
                    finally:
                        writer.close()

                with ThreadPoolExecutor(max_workers=1) as pool:
                    pending = pool.submit(append_rows)
                    try:
                        seen = []
                        while True:
                            assert list(p["items"][0]) == columns
                            seen.extend(row["id"] for row in p["items"])
                            if not p["next_cursor"]:
                                break
                            p = get(nxt + str(p["next_cursor"]), path)
                        assert seen == expected
                        verify(get(bound + "&format=csv", path), expected, columns)
                    finally:
                        stop.set()
                    written = pending.result()
                    assert written >= 2, written
                    print("Concurrent writes", written)
                print("PASS JSON and CSV", path, len(seen))
            q = f"tenant_id={tenant}&action=batch&actor_type=member&actor_id=0&from={stamp}&to={stamp + 1}&result=ok"
            assert len(get(q)["items"]) == 50
            assert not get(q.replace(f"from={stamp}&to={stamp + 1}", f"to={stamp}"))[
                "items"
            ]
            big = get("action=batch")
            get("action=batch&" + snapshot(big) + "&format=csv", status=413)
            for value in ["  =x", "+x", "-x", "@x", "\ttext", "\rtext", 'a,"b"\nc']:
                db.execute(
                    "INSERT INTO audit_logs(actor_type,actor_id,request_id,action,resource_id,created_at) VALUES('user','u','csv','escape',?,?)",
                    (value, stamp),
                )
            q = "action=escape&" + snapshot(get("action=escape")) + "&format=csv"
            lines = list(csv.DictReader(io.StringIO(get(q).decode())))[:-1]
            assert [r["resource_id"] for r in reversed(lines)] == [
                "'  =x",
                "'+x",
                "'-x",
                "'@x",
                "'\ttext",
                "'\rtext",
                'a,"b"\nc',
            ]
            for stage in ["started", "completed"]:
                db.execute(
                    f"CREATE TRIGGER fault BEFORE INSERT ON audit_logs WHEN NEW.stage='{stage}' BEGIN SELECT RAISE(ABORT,'fault'); END"
                )
                if stage == "started":
                    get(q, status=503)
                else:
                    assert b"#complete" not in get(q)
                    deadline = time.monotonic()+2
                    while db.execute("SELECT stage,result FROM audit_logs ORDER BY id DESC LIMIT 1").fetchone()!=("aborted","failed"):
                        assert time.monotonic()<deadline
                        time.sleep(.02)
                db.execute("DROP TRIGGER fault")
            db.execute(
                """WITH RECURSIVE seq(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM seq WHERE i<7000)
                INSERT INTO audit_logs(actor_type,actor_id,request_id,action,resource_id,created_at)
                SELECT 'deployment','test',i,'oversize',hex(zeroblob(5000)),? FROM seq""",
                [stamp],
            )
            get(
                "action=oversize&" + snapshot(get("action=oversize")) + "&format=csv",
                status=413,
            )
            print("PASS 64 MiB preflight")
            db.execute("UPDATE audit_retention SET generation=generation+1")
            assert get(q, status=409)["error"]["code"] == "snapshot_expired"
            db.execute("UPDATE users SET is_system_admin=0")
            get(q, status=403)
            db.execute("UPDATE tenant_members SET role='member'")
            get("bad=x", local, 403)
            print(
                "PASS filter boundaries, limits, escaping, audit failures, expiry, revoked access"
            )
    finally:
        app("stop")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--old", type=Path, required=True)
    parser.add_argument("--browser", action="store_true")
    a = parser.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        exercise(
            Path(tmp),
            a.binary.resolve(strict=True),
            a.old.resolve(strict=True),
            a.browser,
        )
