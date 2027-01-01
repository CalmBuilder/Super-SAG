"""Black-box calls and white-box assertions on a disposable delegation fixture only."""

import hashlib
import http.client
import http.cookiejar
import json
import sqlite3
import subprocess
import time
from concurrent.futures import ThreadPoolExecutor
from urllib.parse import parse_qs, urlencode, urlsplit

from enterprise_identity_fixtures import challenge, random_value


def config_limits(binary, data, env, config, port):
    """Check the startup gate before launching the main fixture."""
    raw = config.read_bytes()
    original = json.loads(raw)
    variants = [
        ("readable", raw, 0o644),
        ("empty", b"", 0o600),
        ("bad-url", json.dumps(dict(original, jwks=original["jwks"] + "?extra=1")).encode(), 0o600),
        ("empty-client", json.dumps(dict(original, client_id="")).encode(), 0o600),
        ("too-large", raw.ljust(65536), 0o600),
    ]
    try:
        for label, encoded, mode in variants:
            config.write_bytes(encoded)
            config.chmod(mode)
            res = subprocess.run(
                [binary, "enterprise", "--data-dir", data, "serve", "--port", port],
                env=env,
                capture_output=True,
                check=False,
                timeout=10,
            )
            assert res.returncode != 0 and original["client_secret"].encode() not in res.stderr, label
    finally:
        config.chmod(0o600)
        config.write_bytes(raw.ljust(65535))


def identity(fixture, sessions, begin, navigate, db):
    for case, ok in (
        ("multi", False),
        ("single", True),
        ("no-azp", True),
        ("future", True),
        ("beyond", False),
        ("past", True),
        ("too-old", False),
        ("expired-first", False),
        ("blank", False),
        ("no-iat", False),
        ("no-sub", False),
        ("no-exp", False),
        ("no-nonce", False),
        ("wrong-kid", False),
        ("jwks-multiple", False),
        ("key-usage", False),
        ("max-response", True),
        ("big-response", False),
    ):
        jar = http.cookiejar.CookieJar()
        fixture.fault = case
        initial = sessions()
        navigate(begin(jar), jar, [303] if ok else [401])
        assert sessions() == initial + int(ok), case
    fixture.fault = ""
    # Same employee and issuer on the local test database. Only the subject length varies.
    original = fixture.subject
    try:
        for n in (1, 254, 255, 256):
            fixture.subject = "s" * n
            assert db.execute("UPDATE access_bindings SET subject=?", [fixture.subject]).rowcount == 1
            jar = http.cookiejar.CookieJar()
            before = sessions()
            navigate(begin(jar), jar, [303] if n <= 255 else [401])
            assert sessions() == before + int(n <= 255)
    finally:
        fixture.subject = original
        db.execute("UPDATE access_bindings SET subject=?", [original])

    jar = http.cookiejar.CookieJar()
    cb = begin(jar)
    before = sessions()
    for extra, status in (("&code=duplicate", 400), ("&error=denied", 403), ("&iss=other", 403)):
        navigate(cb + extra, jar, [status])
    assert sessions() == before
    navigate(cb, jar, [303])
    assert sessions() == before + 1


def pending_capacity(origin, navigate, sessions):
    # Run on the freshly restarted instance, after other SSO transactions have finished.
    url = origin + "/enterprise/auth/oidc/login"

    def attempt():
        jar = http.cookiejar.CookieJar()
        location = navigate(url, jar, [303, 403])
        return (jar, location)

    initial = sessions()
    first = attempt()
    assert first[1]
    for _ in range(510):
        assert attempt()[1]
    with ThreadPoolExecutor(4) as pool:
        results = list(pool.map(lambda _: attempt(), range(4)))
    assert sum(bool(r[1]) for r in results) == 1
    assert not attempt()[1]
    callback = navigate(first[1], first[0], [303])
    navigate(callback, first[0], [401])  # restore cleared binding
    assert attempt()[1] and sessions() == initial


def apps(f, e, fixture, uid):
    cb = fixture.business + "/return"

    def create(n, purpose="用途", callback=cb, status=200):
        return f.call(
            "platform/apps", {"action": "create", "name": n, "purpose": purpose, "callback": callback}, status
        )

    for length in (0, 1, 99, 100, 101):
        code = 200 if 1 <= length <= 100 else 400
        create("测" * length, status=code)
        create("用途" + str(length), "文" * length, status=code)
    create(" 测 ", status=409)
    for bad in (" ", "a\nb", "a\0b"):
        create(bad, status=400)
    for bad in (cb + "?x=y", cb + "#x", "http://example.invalid/return", "https://u:p@example.invalid/"):
        create(uid(), callback=bad, status=400)
    for length in (2047, 2048, 2049):
        create(uid(), callback=cb.ljust(length, "x"), status=400 if length > 2048 else 200)
    e.call("platform/apps", {"action": "create", "name": "no", "purpose": "no", "callback": cb}, 403)
    assert all("secret" not in row for row in f.call("platform/apps"))


def protocols(
    db, app, tech, mid, scope, machine, e, start, grant, exchange, approve, uid, check, search, fixture
):
    def fresh():
        db.execute("UPDATE access_apps SET calls=0,chars=0,minute=0 WHERE id=?", [fixture.app_id])

    fresh()

    def row(rid):
        return db.execute("SELECT expires,code,token FROM access_flows WHERE id=?", [rid]).fetchone()

    def preflight(change, expected):
        p = {
            "tenant_id": tech,
            "member_id": mid,
            "challenge": challenge(random_value()),
            "state": random_value(),
            "audience": "rest",
        }
        p.update(change)
        count = db.execute("select count(*) from access_flows").fetchone()[0]
        result = machine(app, "delegation/start", p, expected)
        if expected == 200:
            assert row(result["request_id"])
        else:
            assert "access_token" not in result and "secret" not in result
        if expected != 200:
            assert db.execute("select count(*) from access_flows").fetchone()[0] == count
        return result["request_id"] if expected == 200 else None

    for n in (0, 1, 15, 16, 17, 255, 256, 257):
        preflight({"state": "Z" * n}, 200 if 16 <= n <= 256 else 400)
    for invalid in (
        {"state": "+" * 16},
        {"state": "中" * 16},
        {"challenge": "a" * 42},
        {"challenge": "A" * 44},
        {"challenge": "~" * 43},
        {"audience": "REST"},
        {"audience": ""},
        {"member_id": None},
        {"extra": True},
    ):
        preflight(invalid, 400)
    for n in (0, 42, 43, 44, 127, 128, 129):
        v = ("a" * max(0, n - 4) + "-._~") if n else ""
        state = random_value()
        ts = int(time.time())
        rid = preflight({"challenge": challenge(v), "state": state}, 200)
        assert ts + 300 <= row(rid)[0] <= int(time.time()) + 300
        p = e.call("access", {"action": "preview", "request_id": rid})
        cmd = {"action": "approve", "request_id": rid, "scope_id": scope, "snapshot": p["snapshot"]}
        e.call("access", dict(cmd, snapshot=""), 409)
        e.call("access", dict(cmd, scope_id=uid()), 409)
        ts = int(time.time())
        fields = parse_qs(urlsplit(e.call("access", cmd)["redirect"]).query)
        code = fields["code"][0]
        expiry, stored, token = row(rid)
        assert fields["state"] == [state] and ts + 60 <= expiry <= int(time.time()) + 60
        assert stored == hashlib.sha256(code.encode()).hexdigest() and token is None
        if n < 43 or n > 128:
            exchange(code, v, status=400)
            assert row(rid)[1] == stored
        else:
            ts = int(time.time())
            value = exchange(code, v)
            expiry, used, token = row(rid)
            assert (
                ts + 600 <= expiry <= int(time.time()) + 600 and used is None and value["expires_in"] == 600
            )
            assert token == hashlib.sha256(value["access_token"].encode()).hexdigest()
            assert machine(value["access_token"], "me")["grant_id"] == rid
    rid, _, _ = start()
    db.execute("UPDATE access_flows SET expires=unixepoch() WHERE id=?", [rid])
    e.call("access", {"action": "preview", "request_id": rid}, 404)
    code, v = approve()
    db.execute(
        "UPDATE access_flows SET expires=unixepoch() WHERE code=?",
        [hashlib.sha256(code.encode()).hexdigest()],
    )
    exchange(code, v, status=401)
    code, v = approve()
    with ThreadPoolExecutor(8) as pool:
        values = list(pool.map(lambda _: exchange(code, v, status=(200, 401)), range(8)))
    assert sum("access_token" in val for val in values) == 1
    valid = next(val for val in values if "access_token" in val)
    db.execute("UPDATE access_flows SET expires=unixepoch() WHERE id=?", [valid["grant_id"]])
    machine(valid["access_token"], "me", status=401)
    key = grant()
    for bad in ("a", key[:-1], key + "x", app):
        machine(bad, "me", status=401)
    machine(key, "me", {}, 405)
    for size in (0, 1, 1999, 2000, 2001):
        body = {"query": "汉" * size, "scope_id": scope}
        resp = machine(key, "knowledge/search", body, 200 if 0 < size <= 2000 else 400)
        if 0 < size <= 2000:
            assert resp == {"hits": []}
    machine(key, "knowledge/search", {"scope_id": scope, "query": "  "}, 400)
    machine(key, "knowledge/search", {"scope_id": scope, "query": "test", "path": "/"}, 400)
    machine(key, "knowledge/search", {"scope_id": uid(), "query": "x"}, 404)
    ids = [search(key, scope)[0]["evidence_id"] for _ in range(11)]
    assert len(set(ids)) == 11
    for n in (0, 1, 9, 10, 11):
        ok = 0 < n <= 10
        assert check(key, ids[:n], status=200 if ok else 400) == ok
    for pos in (0, 4, 9):
        page = ids[:10]
        page[pos] = uid()
        assert not check(key, page, status=404)
    assert not check(key, ids[:1], "save", fixture.target, 403)
    for field in ("model", "url", "proxy"):
        assert not check(key, ids[:1], "forward", {**fixture.target, field: "https://other.invalid"}, 403)
    assert check(key, ids[:10], "forward", fixture.target)
    assert check(key, ids[:10], "save")
    fresh()
    mcp = grant("mcp")

    def rpc(payload, status=200):
        return machine(mcp, "mcp", payload, status)

    def request(method, params, number):
        return {"jsonrpc": "2.0", "method": method, "params": params, "id": number}

    for ident in (0, 1, 2**31 - 1, "req-中文"):
        reply = rpc(request("ping", {}, ident))
        assert reply["id"] == ident and reply["result"] == {}
    rpc({"jsonrpc": "1.0", "method": "ping", "id": 1}, 400)
    assert rpc(request("unknown", {}, 1))["error"]["code"] == -32601
    for tool, arguments in (("knowledge_scopes", {"extra": 1}), ("read", {}), ("knowledge_write", {})):
        body = request("tools/call", {"name": tool, "arguments": arguments}, 2)
        assert rpc(body)["error"]["code"] == -32602
    for params in (
        {"query": "", "scope_id": scope},
        {"query": "A" * 2001, "scope_id": scope},
        {"query": "x", "scope_id": uid()},
    ):
        result = rpc(request("tools/call", {"name": "knowledge_search", "arguments": params}, 3))["result"]
        assert result["isError"] and "structuredContent" not in result
    machine(mcp, "delegation/revoke", {})
    rpc(request("tools/list", {}, 1), 401)
    fresh()


def limits(db, owner, folder, app_id, grant, machine, scope, search, uid, check, summary):
    uploaded = []

    def upload(i):
        name = f"limit{i}.md"
        text = f"RankLimit4455 UniqueToken{i:02d} ".ljust(1900, "字")
        target = {"folder_id": folder, "operation_id": uid(), "name": name}
        row = owner.call("upload?" + urlencode({"target": json.dumps(target)}), text.encode())
        uploaded.append(row["id"])
        for _ in range(250):
            if all(
                any(r["id"] == fid and r["indexed"] for r in owner.call("workspace")["files"])
                for fid in uploaded[-1:]
            ):
                return
            time.sleep(0.08)
        raise AssertionError("index wait")

    key = grant()
    for n in (0, 1, 9, 10, 11):
        while len(uploaded) < n:
            upload(len(uploaded))
        values = search(key, scope, "RankLimit4455")
        assert len(values) == min(n, 10), (len(values), n)
        assert all(item["name"].startswith("limit") for item in values)
        assert len({item["name"] for item in values}) == len(values)
    ids = [i["evidence_id"] for i in values]
    assert check(key, ids)
    m = grant("mcp")
    hit = machine(
        m,
        "mcp",
        {
            "id": 77,
            "jsonrpc": "2.0",
            "method": "tools/call",
            "params": {
                "name": "knowledge_search",
                "arguments": {"query": "RankLimit4455", "scope_id": scope},
            },
        },
    )
    other = hit["result"]["structuredContent"]["hits"]
    assert [v["name"] for v in values] == [v["name"] for v in other]
    rid = machine(key, "me")["grant_id"]
    evidence = ids[0]
    body = {"evidence_id": evidence}

    def read(status=200):
        return machine(key, "knowledge/evidence", body, status)

    proof = json.loads(db.execute("select proof from access_evidence where id=?", [evidence]).fetchone()[0])
    # Exercise the fragment boundary with exact UTF-8 positions on the same verified file.
    original = proof.copy()
    doc = ("RankLimit4455 UniqueToken" + values[0]["name"][5:-3].zfill(2) + " ").ljust(1900, "字")
    assert hashlib.sha256(doc.encode()).hexdigest() == proof["original"]
    summary["hit_cap"] = [v["name"] for v in values]
    # Use real, unmodified search results first. Check REST and MCP against
    # the indexed range, then exercise sustained reads on a single grant.
    expected = doc.encode()[original["start"]:original["end"]].decode()
    assert expected and read()["content"] == expected
    tool = machine(m, "mcp", {
        "id": 78, "jsonrpc": "2.0", "method": "tools/call", "params": {
            "name": "knowledge_evidence", "arguments": {"evidence_id": other[0]["evidence_id"]},
        },
    })["result"]["structuredContent"]
    assert tool["content"] == expected and tool["truncated"] is False
    for _ in range(121):
        result = read()
        assert result["content"] == expected and result["truncated"] is False
    summary["repeated_reads"] = {"requests": 121, "characters": 121 * len(expected)}
    print("PASS 121 consecutive evidence reads on one grant, characters:", 121 * len(expected))
    for length in (1, 1023, 1024, 1025, len(doc)):
        proof.update(start=0, end=len(doc[:length].encode()))
        db.execute("update access_evidence set proof=? where id=?", [json.dumps(proof), evidence])
        result = read()
        assert result["content"] == doc[:length]
        assert result["truncated"] is False
    proof.update(end=len(doc[:1025].encode()) - 1)
    db.execute("update access_evidence set proof=? where id=?", [json.dumps(proof), evidence])
    read(409)
    db.execute("update access_evidence set proof=? where id=?", [json.dumps(original), evidence])
    length = len(read()["content"])
    assert 0 < length <= len(doc)

    def stats():
        return db.execute(
            "select g.calls,g.chars,p.calls,p.chars from access_flows g,access_apps p where g.id=? and p.id=?",
            [rid, app_id],
        ).fetchone()

    def reset(calls, chars, acalls, achars):
        while time.time() % 60 > 57:
            time.sleep(0.12)
        db.execute("update access_flows set calls=?,chars=? where id=?", [calls, chars, rid])
        db.execute(
            "update access_apps set calls=?,chars=?,minute=unixepoch()/60 where id=?",
            [acalls, achars, app_id],
        )

    for level in (0, 1):
        for gap in (1, 0, -1):
            left = (8192 if level == 0 else 32768) - length - gap
            reset(0, left if not level else 0, 0, left if level else 0)
            prev = stats()
            read()
            assert stats() == (1, prev[1] + length, 1, prev[3] + length)
    reset(58, 0, 118, 0)
    with ThreadPoolExecutor(8) as pool:
        results = list(pool.map(lambda _: machine(key, "me"), range(8)))
    assert all("grant_id" in r for r in results)
    assert stats() == (66, 0, 126, 0)
    db.execute("update access_apps set minute=minute-1 where id=?", [app_id])
    machine(key, "me")
    assert stats() == (67, 0, 1, 0)
    assert not db.execute("PRAGMA foreign_key_check").fetchall()


def restore(snapshot, review):
    def rejects(statement):
        snapshot.execute("BEGIN")
        try:
            assert snapshot.execute(statement).rowcount
            review.b.check_control_schema(snapshot, 9)
        except review.b.BackupError:
            pass
        else:
            raise AssertionError(statement)
        finally:
            snapshot.rollback()

    snapshot.execute("UPDATE access_flows SET calls=1001,chars=100000")
    review.b.check_control_schema(snapshot, 9)
    snapshot.rollback()
    for col in ("chars", "calls"):
        for n in (-1, 1.5):
            rejects(f"update access_flows set {col}={n}")
    for field, bad in (
        ("start", -1),
        ("end", -1),
        ("revision", 0),
        ("original", "a" * 63),
        ("indexed", "x" * 65),
    ):
        rejects(f"update access_evidence set proof=json_set(proof,'$.{field}',{json.dumps(bad)})")
    for statement in (
        "update access_permits set evidence=0,save=1",
        "update access_flows set audience='unexpected'",
        "update access_flows set token='notempty' where session is null",
    ):
        try:
            snapshot.execute(statement)
        except sqlite3.IntegrityError:
            pass
        else:
            raise AssertionError(statement)
        finally:
            snapshot.rollback()
    review.b.check_control_schema(snapshot, 9)


def real_expiry(db, fixture, grant, approve, exchange, machine, start, employee, begin, navigate, sessions):
    """Check the live timers without changing server state or the machine clock."""

    def deadline(key):
        digest = hashlib.sha256(key.encode()).hexdigest()
        return db.execute(
            "SELECT expires FROM access_flows WHERE token=? OR code=?", [digest, digest]
        ).fetchone()[0]

    def wait_for(timestamp):
        time.sleep(max(0, timestamp - time.time()))

    def mark(k, t):
        elapsed[k] = round(time.monotonic() - t, 2)
        print("TIME", k, elapsed[k], flush=True)

    elapsed = {}
    zero = time.monotonic()
    rest, mcp = grant(), grant("mcp")
    tokens = [deadline(rest), deadline(mcp)]
    first, v1 = approve()
    last, v2 = approve()
    codes = [deadline(first), deadline(last)]
    rid = start()[0]
    expires = db.execute("SELECT expires FROM access_flows WHERE id=?", [rid]).fetchone()[0]
    jars = [http.cookiejar.CookieJar() for _ in range(2)]
    callbacks = [begin(j) for j in jars]
    login_start = time.monotonic()
    for jar in jars:
        cookie = next(c for c in jar if c.name.startswith("sag"))
        assert cookie.has_nonstandard_attr("HttpOnly") and cookie.get_nonstandard_attr("SameSite") == "Lax"
        assert 298 <= cookie.expires - int(time.time()) <= 300
        # Preserve the synthetic client cookie so expiry must also be checked on the server.
        cookie.expires += 300
    wait_for(min(codes) - 1.8)
    assert exchange(first, v1)["expires_in"] == 600
    mark("code_before", zero)
    wait_for(max(codes) + 0.1)
    exchange(last, v2, status=401)
    mark("code_expired", zero)
    wait_for(expires - 2.5)
    assert employee.call("access", {"action": "preview", "request_id": rid})["scopes"]
    before = sessions()
    navigate(callbacks[0], jars[0], [303])
    assert sessions() == before + 1
    mark("pending_before", zero)
    wait_for(expires + 0.1)
    employee.call("access", {"action": "preview", "request_id": rid}, 404)
    time.sleep(max(0, 300.2 - time.monotonic() + login_start))
    token_calls = fixture.count["idp/token"]
    navigate(callbacks[1], jars[1], [403])
    assert sessions() == before + 1 and fixture.count["idp/token"] == token_calls
    mark("pending_expired", zero)
    wait_for(min(tokens) - 1.8)
    ping = {"id": 1, "jsonrpc": "2.0", "method": "ping"}
    assert machine(rest, "me")["audience"] == "rest"
    assert machine(mcp, "mcp", ping)["result"] == {}
    mark("token_before", zero)
    wait_for(max(tokens) + 0.1)
    machine(rest, "me", status=401)
    machine(mcp, "mcp", ping, 401)
    mark("token_expired", zero)
    return elapsed


def disconnect(db, barrier, origin, scope, query, grant, machine):
    token = grant()
    flow = machine(token, "me")["grant_id"]

    def state():
        return db.execute(
            """SELECT calls,chars,(SELECT count(*) FROM access_evidence WHERE flow=g.id),
        (SELECT count(*) FROM audit_logs WHERE action='knowledge_search' AND result='ok' AND resource_id=g.id)
        FROM access_flows g WHERE id=?""",
            [flow],
        ).fetchone()

    before = state()
    assert before == (1, 0, 0, 0)
    url = urlsplit(origin)
    conn = http.client.HTTPConnection(url.hostname, url.port, timeout=8)
    marker = barrier.with_suffix(".ready")
    marker.unlink(missing_ok=True)
    barrier.touch()
    try:
        conn.request(
            "POST",
            "/v1/knowledge/search",
            json.dumps({"scope_id": scope, "query": query}),
            {"Content-Type": "application/json", "Authorization": "Bearer " + token},
        )
        for _ in range(400):
            if marker.exists():
                break
            time.sleep(0.01)
        else:
            raise AssertionError("search did not reach delivery")
        conn.close()
        time.sleep(0.35)
    finally:
        conn.close()
        barrier.unlink(missing_ok=True)
    time.sleep(0.4)
    assert state() == before, ("disconnected", state())
    assert machine(token, "knowledge/search", {"scope_id": scope, "query": query})["hits"]
    assert state() == (2, 0, 1, 1)
