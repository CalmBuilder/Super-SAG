"""Isolated policy regression scenarios. No external endpoint or real identity."""
import asyncio
import hashlib
import math
import shutil
import threading
from collections import Counter, defaultdict
import json
import os
import sqlite3
import time
import urllib.request
from pathlib import Path


def record(event, **fields):
    print(json.dumps(dict(event=event, epoch=time.time(), **fields), ensure_ascii=False), flush=True)


def memory(pid):
    data = Path(f"/proc/{pid}/status").read_text().splitlines()
    return {line.split(':')[0]: int(line.split()[1]) for line in data
            if line.startswith(("VmRSS:", "VmHWM:", "VmSwap:", "Threads:"))}


def policy(ctx, app, minutes, rate=0):
    admin = ctx["f"]
    row = next(x for x in admin.call("platform/apps") if x["id"] == app["id"])
    admin.call("platform/apps", dict(action="policy", app=app["id"], version=row["version"],
                                     rate_limit_per_minute=rate, token_minutes=minutes))


def expiry(ctx):
    # Approvals, tokens, server and host clocks remain entirely unmodified.
    # Issue 719 first, so it can expire ahead of the actual login session.
    machine = ctx["machine"]
    db = sqlite3.connect(f"file:{ctx['data']}/control.sqlite?mode=ro", uri=True)
    tokens = {}
    deadlines = {}
    start = time.monotonic()
    for minutes in [1, 719, 720]:
        policy(ctx, ctx["app1"], minutes)
        row = ctx["exchange"](*ctx["approve"](scope=ctx["shared_scope"]))
        ttl = row["expires_in"]
        assert ttl == minutes * 60
        token = row["access_token"]
        session, expires = db.execute(
            "SELECT s.expires_at,g.expires FROM access_flows g JOIN sessions s ON g.session=s.digest WHERE g.id=?",
            (row["grant_id"],)).fetchone()
        assert expires == row["expires"] and machine(token, "me")["member_id"] == ctx["mid"]
        evidence = ctx["search"](token, ctx["shared_scope"])[0]["evidence_id"]
        tokens[minutes] = token, evidence
        deadlines[minutes] = expires
        record("issued", minutes=minutes, session=session, token=expires, ttl=ttl)
        if minutes == 719:
            assert expires < session
    assert deadlines[719] < session <= deadlines[720]
    schedule = [(time.time()+i*60, "heartbeat") for i in range(720)]
    for label, deadline in [*deadlines.items(), ("session", session)]:
        for delta in (-2, 0.25, 2):
            schedule.append((deadline+delta, f"{label}/{delta}"))
    failures = 0
    count = 0
    for when, label in sorted(schedule):
        time.sleep(max(0, when-time.time()))
        outcomes = {}
        for minutes, (token, evidence) in tokens.items():
            before = time.time()
            if label == "heartbeat" and before >= min(deadlines[minutes],session):
                continue
            live = before < min(deadlines[minutes],session)
            try:
                response = machine(token, "knowledge/evidence", {"evidence_id":evidence}, (200,401,403,409))
                status = ctx["summary"]["requests"][-1][-1]
                content = response.get("content")
                ok = ("17 个工作日" in content and "23 个工作日" not in content) if live and content else (
                    not live and status == 401 and "content" not in response)
                outcomes[minutes] = [round(before,3), live, status, ok]
            except Exception as err:
                ok = False
                outcomes[minutes] = [round(before,3), live, type(err).__name__, False]
            failures += int(not ok)
            count += 1
        record("probe", at=label, results=outcomes, memory=memory(ctx["service"].pid),
               elapsed_s=round(time.monotonic()-start,3))
    record("finished", probes=count, failures=failures, elapsed_s=time.monotonic()-start)
    assert failures == 0


def run(scenario, ctx):
    assert ctx["origin"].startswith("http://127.0.0.1:")
    record("begin", scenario=scenario, binary=ctx["summary"]["cli_sha256"], pid=ctx["service"].pid,
           connection_limit=int(ctx["env"].get("SAG_ENTERPRISE_HTTP_CONNECTION_LIMIT", 1024)))
    if scenario == "expiry":
        return expiry(ctx)
    return bench(scenario, ctx)


def tenants(ctx):
    """Two independent cross-department recipients, with distinct documents of the same name."""
    f, uid = ctx["f"], ctx["uid"]
    other = uid()
    f.call("platform/tenants", dict(tenant_id=other, name="工程部", owner="owner"))
    receiver = ctx["User"]("owner").choose(other)
    org = uid()
    invite = f.call("organizations", dict(operation_id=org, name="第二测试公司"))
    receiver.call("organizations/join", dict(invite_code=invite["invite_code"], organization_id=org,
                                              version=f.call("organizations/"+org)["version"]))
    folder, _ = f.document("29 个工作日", title="第二制度")
    preview = f.call(f"folder/share-preview?folder_id={folder}&organization_id={org}")
    def share(action, **kwargs):
        p = f.call(f"folder/share-preview?folder_id={folder}&organization_id={org}")
        return f.call("folder/shares", dict(action=action, operation_id=uid(), acl_version=p["acl_version"],
                                              organization_version=p["organization_version"], **kwargs))
    pending = share("apply", folder_id=folder, organization_id=org)
    share("confirm", **pending, folder_ids=preview["folder_ids"], recipient_ids=[other],
          models=[ctx["fixture"].target])
    receiver.call("access", dict(action="enable", app=ctx["app2"]["id"], version=1))
    permit = ctx["permit"](f, folder, app_name="人事")
    pairs = [(ctx["t"], ctx["tech"], ctx["app1"], ctx["shared_scope"], "17 个工作日"),
             (receiver, other, ctx["app2"], permit, "29 个工作日")]
    for _, _, app, _, _ in pairs:
        policy(ctx, app, 360)
    return pairs


def issue(ctx, person, pair, aud):
    owner, tenant, app, scope, marker = pair
    employee, member = person
    state, verifier = ctx["random_value"](), ctx["random_value"]()
    req = ctx["machine"](app["secret"], "delegation/start", dict(
        tenant_id=tenant, member_id=member, challenge=ctx["challenge"](verifier), state=state, audience=aud))
    request_id = req["request_id"]
    preview = employee.call("access", dict(action="preview", request_id=request_id))
    assert preview["token_minutes"] == 360 and [p["scope_id"] for p in preview["scopes"]] == [scope]
    redirect = employee.call("access", dict(action="approve", request_id=request_id,
                                            snapshot=preview["snapshot"], scope_id=scope))["redirect"]
    fields = ctx["parse_qs"](ctx["urlsplit"](redirect).query)
    assert fields["state"] == [state]
    result = ctx["exchange"](fields["code"][0], verifier, aud, app["secret"])
    assert (result["member_id"], result["tenant_id"], result["app_id"]) == (member, tenant, app["id"])
    return dict(aud=aud, marker=marker, key=result["access_token"], tenant=tenant,
                app=app["id"], scope=scope, member=member, grant=result["grant_id"])


def accounts(ctx, n):
    pairs = tenants(ctx)
    people = []
    started = time.monotonic()
    for i in range(n):
        owner, tenant, *_ = pairs[i%2]
        login = f"capacity-{i:04d}"
        ctx["f"].call("platform/users", dict(login=login, password=ctx["password"]))
        member = owner.call("invite", dict(login=login))["member_id"]
        employee = ctx["User"](login)
        employee.state = employee.call("accept", dict(member_id=member))
        employee.choose(tenant)
        people.append((employee, member))
        if (i+1) % 100 == 0:
            record("provision", users=i+1, elapsed=time.monotonic()-started)
    clients = []
    for i, person in enumerate(people):
        client = issue(ctx, person, pairs[i%2], ("rest", "mcp")[(i//2)%2])
        clients.append(client)
        if (i+1) % 100 == 0:
            record("approved", users=i+1, elapsed=time.monotonic()-started)
    for key, expected in (("member", n), ("key", n), ("grant", n), ("tenant", 2), ("scope", 2), ("app", 2)):
        assert len({client[key] for client in clients}) == expected
    record("population", users=n, departments=2, apps=2, elapsed=time.monotonic()-started)
    return clients


def operation(client, op, args):
    if client["aud"] == "mcp":
        return "mcp", dict(jsonrpc="2.0", id=1, method="tools/call",
                           params=dict(name="knowledge_"+op, arguments=args))
    return "knowledge/"+op, args


def payload(client, op):
    if op == "search":
        args = dict(query="TravelPolicy7788", scope_id=client["scope"])
    elif op == "evidence":
        args = dict(evidence_id=client["eid"])
    else:
        args = dict(evidence_ids=[client["eid"]], purpose="read")
    return operation(client, op, args)


def unwrap(client, body):
    if client["aud"] == "mcp":
        result = body["result"]
        assert not result["isError"]
        assert json.loads(result["content"][0]["text"]) == result["structuredContent"]
        return result["structuredContent"]
    return body


def check_value(client, op, body):
    obj = unwrap(client, body)
    if op == "search":
        assert [v["name"] for v in obj["hits"]] == ["报销.md"]
        return obj["hits"][0]["evidence_id"]
    if op == "validate":
        assert obj["valid"] is True
    if op == "evidence" and "exact" in client:
        assert obj["evidence_id"] == client["eid"] and obj["truncated"] is False
        assert obj["content"] == client["exact"] and obj["sha256"] == client["sha"]
        return
    if op == "evidence":
        assert obj["evidence_id"] == client["eid"] and obj["truncated"] is False
        assert obj["content"] == "TravelPolicy7788 " + client["marker"], len(obj["content"])
        assert obj["sha256"] == hashlib.sha256(("# Travel\nTravelPolicy7788 "+client["marker"]+"\n").encode()).hexdigest()


class Monitor:
    """Sample the server process independently from the load generator."""
    def __init__(self, pid):
        self.pid = pid
        self.done = threading.Event()
        self.peak = Counter()
        self.thread = threading.Thread(target=self.sample, daemon=True)
        self.thread.start()

    def sample(self):
        while True:
            values = memory(self.pid)
            values["fds"] = len(list(Path(f"/proc/{self.pid}/fd").iterdir()))
            self.peak |= Counter(values)
            if self.done.wait(.05):
                return

    def close(self):
        self.done.set()
        self.thread.join()
        return dict(self.peak)


def percentiles(values):
    if not values:
        return {}
    times = sorted(values)
    return {f"p{p}": round(times[math.ceil(len(times)*p/100)-1], 2) for p in (50, 95, 99, 100)}


def audit_check(ctx, db, since, expected):
    rows = defaultdict(set)
    for req, actor, who, dept, op, resource in db.execute(
        """SELECT request_id,actor_type,actor_id,tenant_id,action,resource_id FROM audit_logs
           WHERE id>? AND stage='completed' AND result='ok' AND action LIKE 'knowledge_%'""", [since]):
        rows[req].add((actor, who, dept, op, resource))
    for req, (c, op) in expected.items():
        action = "knowledge_"+op
        seen = rows[req]
        assert ("member", c["member"], c["tenant"], action, c["grant"]) in seen, (op, len(seen))
        assert ("application", c["app"], c["tenant"], action, c["scope"]) in seen
        assert any(row[:4] == ("application", c["app"], ctx["finance"], action) for row in seen)
        assert len(seen) == 3
    return len(set(rows) - set(expected))


def workload(client, kind, i):
    op = ("search", "evidence", "validate")[i % 3] if kind == "mixed" else kind
    path, args = payload(client, op)
    return client, op, path, args


async def wave(ctx, db, clients, kind, width, phase, keep=False, offset=0):
    import aiohttp
    since = db.execute("SELECT max(id) FROM audit_logs").fetchone()[0]
    expected, latency, failed = {}, [], []
    result, segments = Counter(), Counter()
    per_recipient = defaultdict(list)
    sent = []
    gate, slots = asyncio.Event(), asyncio.Semaphore(width)
    monitor = Monitor(ctx["service"].pid)
    connections = aiohttp.TCPConnector(limit=0, force_close=True)
    async with aiohttp.ClientSession(connector=connections, timeout=aiohttp.ClientTimeout(total=60),
                                     trust_env=False) as session:
        async def request(i, c):
            client, op, path, args = workload(c, kind, i+offset)
            await gate.wait()
            async with slots:
                clock = time.monotonic()
                sent.append(clock)
                try:
                    async with session.post(ctx["origin"]+"/v1/"+path, json=args, allow_redirects=False,
                                            headers={"Authorization":"Bearer "+client["key"]}) as response:
                        body = await response.read()
                        status = str(response.status)
                        if status == "200":
                            obj = json.loads(body)
                            value = check_value(client, op, obj)
                            if keep and op == "search":
                                client["eid"] = value
                            rid = response.headers["X-Request-Id"]
                            assert rid and rid not in expected
                            expected[rid] = client, op
                        else:
                            assert b'"content"' not in body and b'"hits"' not in body
                            if status in ("503", "429"):
                                err = json.loads(body)
                                cause = err.get("error", err)
                                if isinstance(cause, dict):
                                    status += "/" + cause.get("code", "?")
                except (aiohttp.ClientError, TimeoutError, OSError) as exc:
                    status = type(exc).__name__
                result[status] += 1
                segments[f"{client['marker'][:2]}/{client['aud']}/{op}/{status}"] += 1
                ms = (time.monotonic()-clock)*1000
                if status == "200":
                    latency.append(ms)
                    per_recipient[client["marker"][:2]].append(ms)
                else:
                    failed.append(ms)

        tasks = [asyncio.create_task(request(i, c)) for i, c in enumerate(clients)]
        await asyncio.sleep(0)
        start = time.monotonic()
        gate.set()
        try:
            await asyncio.gather(*tasks)
        finally:
            peak = monitor.close()
        elapsed = time.monotonic()-start
    extra = audit_check(ctx, db, since, expected)
    return dict(n=len(clients), width=width, phase=phase, kind=kind, elapsed=round(elapsed,3),
                delivered_per_s=round(len(expected)/elapsed,2), statuses=dict(result), success_ms=percentiles(latency),
                failed_ms=percentiles(failed), audited=len(expected), other_commits=extra,
                launch_ms=round((max(sent)-min(sent))*1000,2),
                by_recipient_ms={key:percentiles(values) for key,values in per_recipient.items()},
                segments=dict(segments), peak=peak), latency


def negative(ctx, clients):
    for i in range(4):
        c = clients[i]
        other = clients[i^1]
        for op, args in [("search", dict(query="TravelPolicy7788", scope_id=other["scope"])),
                         ("evidence", dict(evidence_id=other["eid"]))]:
            path, body = operation(c, op, args)
            if c["aud"] == "mcp":
                res = ctx["machine"](c["key"], path, body)["result"]
                assert res["isError"] and "structuredContent" not in res
            else:
                ctx["machine"](c["key"], path, body, (403,404))
    record("foreign-denied", checks=8)


async def burst(ctx, db, clients, pilot_mode):
    for n in ([12] if pilot_mode else [100,500,1000]):
        for trial in range(1, 2 if pilot_mode else 4):
            for kind in ["search", "evidence", "mixed"]:
                result, _ = await wave(ctx, db, clients[:n], kind, n, "simultaneous", offset=trial-1)
                record("wave", trial=trial, **result)
                await asyncio.sleep(2)
            result, _ = await wave(ctx, db, clients[:n], "mixed", min(n,16), "paced", offset=trial-1)
            record("wave", trial=trial, **result)
            assert result["audited"] == n
            negative(ctx,clients)


def storage(db, stage):
    # Include all indexes in their parent table total. Unused pages remain reusable by SQLite.
    sizes = dict(db.execute("""SELECT s.tbl_name,sum(d.pgsize) FROM dbstat d
        JOIN sqlite_schema s ON s.name=d.name GROUP BY s.tbl_name"""))
    count = {name: db.execute("SELECT count(*) FROM "+name).fetchone()[0]
             for name in ("audit_logs", "access_evidence", "access_flows")}
    free = db.execute("PRAGMA freelist_count").fetchone()[0]
    page = db.execute("PRAGMA page_size").fetchone()[0]
    total = db.execute("PRAGMA page_count").fetchone()[0]
    record("storage", stage=stage, allocated=page*total, reusable=page*free, bytes=sizes, rows=count)


def compare_audit_indexes(db, first, requests):
    # Replay identical, ordered rows in isolated databases. No writes to the service.
    from contextlib import closing
    table = db.execute("SELECT sql FROM sqlite_schema WHERE name='audit_logs'").fetchone()[0]
    current = dict(db.execute("SELECT name,sql FROM sqlite_schema WHERE tbl_name='audit_logs' AND type='index'"))
    old = dict(audit_tenant_page="tenant_id,id DESC", audit_actor_page="actor_type,actor_id,id DESC",
               audit_action_page="action,id DESC", audit_cleanup="created_at,id")
    assert current.keys() == old.keys()
    where = "WHERE id>? AND result='ok' AND stage='completed' AND action LIKE 'knowledge_%'"
    rows = db.execute("SELECT count(*) FROM audit_logs "+where, (first,)).fetchone()[0]
    assert rows == requests * 3
    with closing(sqlite3.connect(":memory:")) as replay:
        replay.execute(table)
        for name, keys in old.items():
            replay.execute(f"CREATE INDEX {name} ON audit_logs({keys})")
        replay.execute("ATTACH DATABASE ':memory:' AS candidate")
        replay.execute(table.replace("TABLE audit_logs", "TABLE candidate.audit_logs"))
        for ddl in current.values():
            replay.execute(ddl.replace("CREATE INDEX ", "CREATE INDEX candidate."))
        batch = db.execute("SELECT * FROM audit_logs "+where+" ORDER BY id", (first,))
        while chunk := batch.fetchmany(1000):
            for schema in ("main", "candidate"):
                replay.executemany(f"INSERT INTO {schema}.audit_logs VALUES(?,?,?,?,?,?,?,?,?,?,?)", chunk)
        def sizes(schema):
            return dict(replay.execute(f"SELECT name,sum(pgsize) FROM dbstat('{schema}') GROUP BY name"))
        before, after = sizes("main"), sizes("candidate")
        assert before["audit_logs"] == after["audit_logs"]
        assert all(after[key] < before[key] for key in old)
        record("index-replay", rows=rows, legacy=before, compact=after)
        sample = replay.execute("SELECT tenant_id,actor_type,actor_id,action,created_at,id FROM audit_logs "
                                "ORDER BY id LIMIT 1 OFFSET ?", (rows//2,)).fetchone()
        tenant, typ, actor, action, stamp, cursor = sample
        for key, query, args in [
            ("audit_tenant_page", "tenant_id=? AND id<? ORDER BY id DESC LIMIT 500", (tenant,cursor)),
            ("audit_actor_page", "actor_type=? AND actor_id=? AND id<? ORDER BY id DESC LIMIT 500", (typ,actor,cursor)),
            ("audit_action_page", "action=? AND id<? ORDER BY id DESC LIMIT 500", (action,cursor)),
            ("audit_cleanup", "created_at<? ORDER BY created_at,id LIMIT 1000", (stamp,)),
        ]:
            sql = "SELECT id FROM {}.audit_logs WHERE "+query
            plan = " ".join(r[3] for r in replay.execute("EXPLAIN QUERY PLAN "+sql.format("candidate"), args))
            assert key in plan and "TEMP B-TREE" not in plan, plan
            ids = list(replay.execute(sql.format("candidate"), args))
            assert ids and ids == list(replay.execute(sql.format("main"), args))
            record("index-plan", name=key, rows=len(ids), plan=plan)
        # Match retention deletion batches on this disposable copy only.
        target = "candidate.audit_logs"
        while replay.execute(f"DELETE FROM {target} WHERE id IN (SELECT id FROM {target} "
                             "WHERE created_at<? ORDER BY created_at,id LIMIT 1000)", (stamp,)).rowcount:
            pass
        assert not replay.execute(f"SELECT 1 FROM {target} WHERE created_at<?", (stamp,)).fetchone()
        assert replay.execute(f"SELECT count(*) FROM {target}").fetchone() == replay.execute(
            "SELECT count(*) FROM main.audit_logs WHERE created_at>=?", (stamp,)).fetchone()
        free = replay.execute("PRAGMA candidate.freelist_count").fetchone()[0]
        replay.execute(f"INSERT INTO {target} SELECT * FROM main.audit_logs WHERE created_at<? ORDER BY id", (stamp,))
        remaining = replay.execute("PRAGMA candidate.freelist_count").fetchone()[0]
        assert remaining < free
        assert replay.execute("PRAGMA candidate.integrity_check").fetchone() == ("ok",)
        record("index-reuse", free_pages=free, remaining_pages=remaining)


async def soak(ctx, db, clients, width, seconds, *, paced=True):
    start = time.monotonic()
    rounds = requests = delivered = misses = 0
    block = Counter()
    times = []
    sizes = {}
    for step in range(seconds):
        wait = start+step-time.monotonic()
        if paced and wait > 0:
            await asyncio.sleep(wait)
        if paced and time.monotonic() > start+step+1:
            record("miss", step=step, lag=time.monotonic()-start-step)
            misses += 1
            continue
        i = step*width % len(clients)
        result, latency = await wave(ctx, db, clients[i:i+width], "mixed", width, "soak", offset=step)
        if result["elapsed"] > 0.5 or result["audited"] != width:
            record("delayed", tick=step, **result)
        block.update(result["statuses"])
        times.extend(latency)
        rounds += 1
        requests += result["n"]
        delivered += result["audited"]
        if step % 60 == 0 or step == seconds-1:
            sizes = {p.name:p.stat().st_size for p in ctx["data"].glob("control.sqlite*")}
            record("soak", tick=step, rounds=rounds, requests=requests, audited=delivered, missed=misses,
                   elapsed=round(time.monotonic()-start,2), statuses=dict(block), ms=percentiles(times),
                   mem=memory(ctx["service"].pid), db=sizes)
            assert shutil.disk_usage(ctx["data"]).free > 5*1024**3
            times.clear()
            block.clear()
        if step%1800 == 0:
            negative(ctx, clients)
    if paced:
        await asyncio.sleep(max(0, start + seconds - time.monotonic()))
    record("soak-finish", requests=requests, delivered=delivered, elapsed=time.monotonic()-start, missed=misses,
           scheduled=seconds*width, unsent=seconds*width-requests)
    if times:
        record("remaining", statuses=dict(block), ms=percentiles(times))
    assert delivered == requests


def department_concurrency(ctx, db, clients):
    owner, tenant = ctx["t"], ctx["tech"]
    policy_path = "platform/concurrency"

    def department():
        return next(x for x in owner.call(policy_path)["tenants"] if x["tenant_id"] == tenant)

    def limit(value):
        owner.call(policy_path, dict(tenant_id=tenant, version=department()["version"], limit=value))

    def calls():
        return db.execute("SELECT calls FROM access_apps WHERE id=?", (clients[0]["app"],)).fetchone()[0]

    limit(1)
    previous = calls()
    with owner.opener.open(urllib.request.Request(
            ctx["origin"] + "/enterprise/events", headers=owner.headers), timeout=5) as events:
        assert events.readline().strip() == b": connected"
        for client in clients[:4]:
            blocked = client["tenant"] == tenant
            result = ctx["machine"](client["key"], *payload(client, "evidence"), status=429 if blocked else 200)
            if blocked:
                assert result["error"]["code"] == "busy"
            else:
                check_value(client, "evidence", result)
        assert calls() == previous
        assert department()["history"]["denied"] == 2
        limit(0)
        for client in clients[:4:2]:
            check_value(client, "evidence", ctx["machine"](client["key"], *payload(client, "evidence")))
    record("department", blocked=2, unaffected=2, restored=2)


def bench(scenario, ctx):
    db = sqlite3.connect(f"file:{ctx['data']}/control.sqlite?mode=ro", uri=True)
    if scenario == "large":
        return large(ctx, db)
    clients = accounts(ctx, dict(pilot=12, burst=1000, soak=64, sustained=64, storage=64, contention=1000)[scenario])
    result, _ = asyncio.run(wave(ctx,db,clients,"search",8,"setup",keep=True))
    record("wave", **result)
    assert result["audited"] == len(clients)
    negative(ctx, clients)
    if scenario == "pilot":
        department_concurrency(ctx, db, clients)
    if scenario == "contention":
        asyncio.run(contention(ctx, db, clients))
    elif scenario in ("soak", "sustained", "storage"):
        width, seconds = (8, 14400) if scenario == "soak" else (32, 3600)
        storage(db, "before")
        first = db.execute("SELECT max(id) FROM audit_logs").fetchone()[0]
        asyncio.run(soak(ctx, db, clients, width, seconds, paced=scenario != "storage"))
        if scenario == "storage":
            compare_audit_indexes(db, first, width * seconds)
        storage(db, "after")
        for client in clients:
            assert ctx["machine"](client["key"], "delegation/revoke", {})["revoked"]
            ctx["machine"](client["key"], *payload(client, "evidence"), status=401)
        assert db.execute("SELECT count(*) FROM access_evidence").fetchone()[0] == 0
        storage(db, "revoked")
    else:
        asyncio.run(burst(ctx,db,clients,scenario=="pilot"))
    assert not db.execute("PRAGMA foreign_key_check").fetchone()
    assert db.execute("PRAGMA integrity_check").fetchone() == ("ok",)
    record("complete", scenario=scenario, memory=memory(ctx["service"].pid))


def large(ctx, db):
    from urllib.parse import urlencode
    f = ctx["f"]
    policy(ctx, ctx["app1"], 360)
    scope = ctx["shared_scope"]
    pid = ctx["service"].pid
    record("before-files", mem=memory(pid))
    apps = []
    for aud in ("rest", "mcp"):
        grant = ctx["exchange"](*ctx["approve"](aud, scope=scope), aud)
        apps.append(dict(grant=grant["grant_id"], member=grant["member_id"], app=grant["app_id"],
                         tenant=grant["tenant_id"], key=grant["access_token"], aud=aud, marker="17", scope=scope))
    for size in (32769,262143,262144,262145,1048576,4194304):
        # One long sentence. The index may split the line above its 256 KiB fallback.
        marker = f"IndexMeter{size}K"
        filler = "travel allocation payroll invoice fiscal account "
        contents = (marker+" "+filler*(1+size//len(filler)))[:size-1]+"X"
        data = contents.encode()
        assert len(data) == size
        sha = hashlib.sha256(data).hexdigest()
        name = f"sample-{size}.md"
        target = dict(folder_id=ctx["source"], name=name, operation_id=ctx["uid"]())
        start = time.monotonic()
        row = f.call("upload?"+urlencode({"target":json.dumps(target)}), data)
        for _ in range(600):
            files = f.call("workspace")["files"]
            if any(r["id"] == row["id"] and r["indexed"] for r in files):
                break
            time.sleep(.2)
        else:
            raise AssertionError(("index timeout", size))
        indexed = time.monotonic()-start
        for c in apps:
            path, args = operation(c,"search",dict(query=marker,scope_id=scope))
            values = unwrap(c,ctx["machine"](c["key"],path,args))["hits"]
            hit = next(v for v in values if v["name"] == name)
            c["eid"] = hit["evidence_id"]
            proof = json.loads(db.execute("SELECT proof FROM access_evidence WHERE id=?", [c["eid"]]).fetchone()[0])
            c["exact"] = data[proof["start"]:proof["end"]].decode()
            assert marker in c["exact"]
            if size <= 262144:
                assert c["exact"] == contents, (size,len(c["exact"]))
            c["sha"] = sha
            check_value(c, "evidence", ctx["machine"](c["key"], *payload(c, "evidence")))
        assert apps[0]["exact"] == apps[1]["exact"]
        record("indexed", bytes=size, span=len(apps[0]["exact"]), sha=sha,
               index_seconds=round(indexed,3), mem=memory(pid))
        if size == 262144:
            for width in [1,8,16,32,48]:
                count = width if width>1 else 2
                result, _ = asyncio.run(wave(ctx,db,[apps[i%2] for i in range(count)],
                                              "evidence",width,"full-span"))
                record("wave", **result)
                assert result["audited"] == count
            time.sleep(5)
            record("after-span", mem=memory(pid))
    assert db.execute("PRAGMA integrity_check").fetchone() == ("ok",)
    record("complete", scenario="large", mem=memory(pid))


async def contention(ctx, db, clients):
    # No direct writes to counters. Enter each natural minute with no counted
    # request and keep the original employee grants through all policy changes.
    apps = (ctx["app1"], ctx["app2"])
    for limited in [0, 1]:
        for index, app in enumerate(apps):
            policy(ctx, app, 360, 1 if limited == index else 0)
        await asyncio.sleep(60.5 - time.time() % 60)
        minute = int(time.time()) // 60
        result, _ = await wave(ctx, db, clients, "evidence", len(clients), "one-slot")
        record("wave", limited=limited, **result)
        assert int(time.time()) // 60 == minute
        assert result["audited"] == 501 and not result["other_commits"]
        assert sum(n for k,n in result["statuses"].items() if k.startswith("429")) == 499
        for index, app in enumerate(apps):
            row = db.execute("SELECT minute,calls FROM access_apps WHERE id=?", (app["id"],)).fetchone()
            assert row == (minute, 1 if limited == index else 500), (index, row)
        ctx["machine"](clients[limited]["key"], *payload(clients[limited], "evidence"), status=429)
        policy(ctx, apps[limited], 360, 0)
        result, _ = await wave(ctx, db, clients, "evidence", len(clients), "reopen")
        record("wave", formerly_limited=limited, **result)
        assert result["audited"] == 1000 and not result["other_commits"]
        negative(ctx, clients)
