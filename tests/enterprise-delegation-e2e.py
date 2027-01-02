"""End-to-end employee access with a signed mock IdP, business app and model."""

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
import uuid
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack
from pathlib import Path
from urllib.parse import parse_qs, urlencode, urlsplit

import enterprise_delegation_boundaries as edges
from enterprise_identity_fixtures import (
    AccessRefused,
    Services,
    challenge,
    random_value,
)

sys.path.insert(0, str(Path.cwd() / "tests"))
sys.path.insert(0, str(Path.cwd() / "scripts"))
from enterprise_test_component import synthetic_component


def uid():
    return str(uuid.uuid4())


parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument(
    "--browser-submit",
    action="store_true",
    help="independent business form, live employee revocation and second attempted submission",
)
parser.add_argument(
    "--wall-clock",
    action="store_true",
    help="run the independent real-time 60/300/600 second checks after browser sign-in",
)
parser.add_argument("--binary", required=True, type=Path)
parser.add_argument(
    "--boundaries", action="store_true", help="run additional boundary cases on a disposable instance"
)
parser.add_argument("--barrier", action="store_true", help="requires the fault-injection test binary")
parser.add_argument("--screenshots", type=Path)
parser.add_argument("--managed-identity", action="store_true", help="Test managed SSO, mapped business login and live revocation together")
parser.add_argument("--capacity", choices=["expiry", "burst", "soak", "sustained", "storage", "contention", "large", "pilot"],
                    help="Run an isolated capacity or real-time expiry scenario")
args = parser.parse_args()
if args.capacity and (args.boundaries or args.wall_clock or args.browser_submit or args.barrier
                      or args.screenshots or args.managed_identity):
    parser.error("--capacity runs independently")
if args.managed_identity and (args.boundaries or args.wall_clock or args.browser_submit or args.barrier):
    parser.error("--managed-identity runs independently")
binary = args.binary.resolve(strict=True)
summary = {"cli_sha256": hashlib.sha256(binary.read_bytes()).hexdigest(), "sha256": {}, "passed": []}
with tempfile.TemporaryDirectory(prefix="sag-delegation-") as temp, ExitStack() as stack:
    root = Path(temp)
    data = root / "data"
    env = dict(
        os.environ,
        SAG_ENTERPRISE_DOCLING_BUNDLE=str(synthetic_component(root)),
        APPDATA=str(root / "config"),
        XDG_CONFIG_HOME=str(root / "config"),
    )
    password = secrets.token_urlsafe(25)

    def cli(*args):
        return (
            subprocess.check_output(
                [binary, "enterprise", "--data-dir", data, *args],
                input=password + "\n",
                env=env,
                text=True,
                timeout=40,
            )
            .strip()
            .split()[-1]
        )

    finance = cli("init", "--login", "owner", "--tenant", "财务部", "--system-admin", "--password-stdin")
    tech = uid()
    cli("add-tenant", "--tenant-id", tech, "--tenant", "技术部", "--owner", "owner")
    cli("add-tenant", "--tenant-id", uid(), "--tenant", "行政部", "--owner", "owner")
    cli("add-user", "--login", "employee", "--password-stdin")
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = str(sock.getsockname()[1])
    origin = "http://127.0.0.1:" + port
    fixture = Services(stack, origin)
    config = root / "oidc.json"
    config.write_text(json.dumps(fixture.config))
    config.chmod(0o600)
    env["SAG_ENTERPRISE_OIDC_CONFIG"] = str(config)
    if args.managed_identity:
        del env["SAG_ENTERPRISE_OIDC_CONFIG"]
    barrier = root / "pause"
    if args.barrier:
        env["SAG_TEST_DELEGATION_BARRIER"] = str(barrier)
    if args.boundaries:
        edges.config_limits(binary, data, env, config, port)
    service = subprocess.Popen(
        [binary, "enterprise", "--data-dir", data, "serve", "--port", port],
        env=env,
        stdout=subprocess.DEVNULL,
        stderr=stack.enter_context((root / "server.log").open("w")),
    )

    def send(opener, path, headers, body=None):
        headers = dict(headers)
        if body is not None:
            if isinstance(body, bytes):
                headers["Content-Type"] = "application/octet-stream"
            else:
                headers["Content-Type"] = "application/json"
                body = json.dumps(body).encode()
        req = urllib.request.Request(origin + path, headers=headers, data=body)
        try:
            response = opener.open(req, timeout=25)
        except urllib.error.HTTPError as ex:
            response = ex
        with response:
            val = response.read()
            rid = response.headers.get("X-Request-Id")
            assert rid and str(uuid.UUID(rid)) == rid
            if path.startswith("/v1/"):
                summary.setdefault("requests", []).append([rid, path.split("?")[0], response.status])
            assert str(root).encode() not in val
            return response.status, json.loads(val) if val else None

    class User:
        def __init__(self, name):
            self.headers = {"Origin": origin}
            self.opener = urllib.request.build_opener(
                urllib.request.ProxyHandler({}),
                urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()),
            )
            self.state = self.call("login", {"login": name, "password": password})

        def choose(self, tid):
            self.state = self.call("switch", {"tenant_id": tid, "scope_version": self.state["scope_version"]})
            self.headers.update({"X-Sag-Tenant": tid, "X-Sag-Scope": str(self.state["scope_version"])})
            return self

        def call(self, path, body=None, status=200):
            code, result = send(self.opener, "/enterprise/" + path, self.headers, body)
            assert code == status, (path.split("?")[0], code, status)
            return result

        def document(self, marker, parent=None, title="制度"):
            folder = self.call("folder/create", {"name": title, "parent_id": parent, "operation_id": uid()})[
                "folder_id"
            ]
            target = {"folder_id": folder, "operation_id": uid(), "name": "报销.md"}
            content = ("# Travel\nTravelPolicy7788 " + marker + "\n").encode()
            summary["sha256"][marker] = hashlib.sha256(content).hexdigest()
            row = self.call("upload?" + urlencode({"target": json.dumps(target)}), content)
            for _ in range(200):
                if any(x["id"] == row["id"] and x["indexed"] for x in self.call("workspace")["files"]):
                    break
                time.sleep(0.2)
            else:
                raise AssertionError("index timeout")
            return folder, row["id"]

    try:
        for _ in range(120):
            try:
                with socket.create_connection(("127.0.0.1", int(port)), 0.2):
                    break
            except OSError:
                time.sleep(0.1)
        f = User("owner").choose(finance)
        t = User("owner").choose(tech)
        e = User("employee")
        mid = t.call("invite", {"login": "employee"})["member_id"]
        e.state = e.call("accept", {"member_id": mid})
        e.choose(tech)
        f.call("invite", {"login": "employee"})
        org = uid()
        ticket = f.call("organizations", {"operation_id": org, "name": "测试公司"})
        t.call(
            "organizations/join",
            {
                "invite_code": ticket["invite_code"],
                "organization_id": org,
                "version": f.call("organizations/" + org)["version"],
            },
        )
        source, fid = f.document("17 个工作日")
        local, tid = t.document("23 个工作日")
        note = {"folder_id": source, "operation_id": uid(), "name": "来源笔记.md"}
        f.call(
            "upload?" + urlencode({"target": json.dumps(note)}),
            b"---\nsag_note: true\n---\nTravelPolicy7788 private-note\n",
        )
        f.document("private-child", source, "下级目录")
        f.document("private-doc", None, "凭证")
        assert not e.call("shared")["files"]

        def publish(action, receipt=None, allow_models=True):
            v = f.call("folder/share-preview?folder_id=" + source + "&organization_id=" + org)
            c = {
                "action": action,
                "operation_id": uid(),
                "acl_version": v["acl_version"],
                "organization_version": v["organization_version"],
            }
            c.update(receipt or {"folder_id": source, "organization_id": org})
            if action == "confirm":
                c.update(
                    folder_ids=v["folder_ids"],
                    recipient_ids=[r["tenant_id"] for r in v["recipients"]],
                    models=[fixture.target] if allow_models else [],
                )
            return f.call("folder/shares", c)

        share = publish("confirm", publish("apply"))
        query = "TravelPolicy7788"

        def web(scope):
            return [
                row["file_id"]
                for row in e.call("search", {"mode": "quick", "scope": scope, "query": query})["hits"]
            ]

        remote, child = e.call("shared")["files"]
        assert not e.call("folders") and web([remote["file_id"]]) == [remote["file_id"]]

        def passed(case):
            summary["passed"].append(case)
            print("PASS", case, flush=True)

        def machine(key, path, body=None, status=200):
            http = urllib.request.build_opener(urllib.request.ProxyHandler({}))
            code, val = send(
                http,
                "/v1/" + path,
                {"Authorization": "Bearer " + key, "Accept": "application/json, text/event-stream"},
                body,
            )
            assert code in (status if isinstance(status, tuple) else (status,)), (
                path,
                code,
                status,
                (val or {}).get("code"),
            )
            return val

        def start(aud="rest", key=None, status=200, member=mid, *, include_link=False, mapping_id=None):
            state, verifier = random_value(), random_value()
            value = machine(
                key or app,
                "delegation/start",
                {
                    "tenant_id": tech,
                    "member_id": member,
                    **({"mapping_id": mapping_id} if mapping_id is not None else {}),
                    "challenge": challenge(verifier),
                    "state": state,
                    "audience": aud,
                },
                status,
            )
            if status == 200:
                assert value["approval_url"] == origin + "/#delegation=" + value["request_id"]
            if include_link:
                return value["request_id"], state, verifier, value["approval_url"]
            return value.get("request_id"), state, verifier

        def exchange(code, v, aud="rest", key=None, status=200):
            return machine(
                key or app, "delegation/exchange", {"code": code, "verifier": v, "audience": aud}, status
            )

        def approve(aud="rest", actor=e, member=mid, scope=None, key=None, mapping_id=None):
            rid, state, v = start(aud, key, member=member, mapping_id=mapping_id)
            p = actor.call("access", {"action": "preview", "request_id": rid})
            scope = scope or p["scopes"][0]["scope_id"]
            body = {"action": "approve", "request_id": rid, "snapshot": p["snapshot"], "scope_id": scope}
            url = actor.call("access", body)["redirect"]
            actor.call("access", body, 404)
            fields = parse_qs(urlsplit(url).query)
            assert fields["state"] == [state]
            return fields["code"][0], v

        def grant(aud="rest", **kwargs):
            code, v = approve(aud, **kwargs)
            return exchange(code, v, aud, kwargs.get("key"))["access_token"]

        def search(key, scope, text=query):
            return machine(key, "knowledge/search", {"query": text, "scope_id": scope})["hits"]

        def check(key, ids, purpose="read", target=None, status=200):
            return machine(
                key, "knowledge/validate", {"purpose": purpose, "evidence_ids": ids, "target": target}, status
            ).get("valid", False)

        def register(name):
            return f.call(
                "platform/apps",
                {
                    "action": "create",
                    "name": name,
                    "purpose": "报销申请",
                    "callback": fixture.business + "/return",
                },
            )

        def permit(
            owner, folder, app_name="报销", save=True, target=fixture.target, evidence=True, status=200
        ):
            choice = next(
                v
                for v in owner.call("access")["choices"]
                if v["folder"] == folder
                and v["app"] == app_name
                and (folder != source or v["share"] == share["share_id"])
            )
            return owner.call(
                "access",
                {
                    "action": "permit",
                    "choice": choice["choice"],
                    "evidence": evidence,
                    "save": save,
                    "target": target,
                },
                status,
            ).get("id")

        if args.boundaries:
            edges.apps(f, e, fixture, uid)
            passed("T1/T2 startup config, application role, field limits and exact callback")
        app1 = register("报销")
        fixture.app_id = app1["id"]
        app2 = register("人事")
        app = app1["secret"]
        fixture.start, fixture.exchange, fixture.member, fixture.tenant = start, exchange, mid, tech
        start(status=403)
        enable = t.call("access", {"action": "enable", "app": app1["id"], "version": 1})["id"]
        t.call("access", {"action": "enable", "app": app2["id"], "version": 1})
        start(status=403)
        permit(f, source, target={**fixture.target, "model": "other"}, status=403)
        if args.boundaries:
            permit(f, source, evidence=False, save=True, target=None, status=400)
            permit(f, source, evidence=False, save=False, target=fixture.target, status=400)
            e.call("access", {"action": "enable", "app": app1["id"], "version": 1}, 403)
            t.call("access", {"action": "enable", "app": app1["id"], "version": 1}, 409)
            passed("T2/T4 duplicate enable, employee role and invalid independent action combinations")
        shared_scope = permit(f, source)
        start(key=app2["secret"], status=403)
        rid, _, _ = start()
        t.call("access", {"action": "preview", "request_id": rid}, 404)
        e.call("access", {"action": "deny", "request_id": rid})
        e.call("access", {"action": "preview", "request_id": rid}, 404)
        passed("T2/T4 web share alone insufficient, wrong recipient, application, model and decline")

        if args.capacity:
            import enterprise_delegation_capacity as capacity

            capacity.run(args.capacity, locals())
            raise SystemExit(0)

        # The first organization approves a model, the second approves only
        # the other application. These decisions cannot be combined.
        first_org = org
        org = uid()
        invitation = f.call("organizations", {"operation_id": org, "name": "第二公司"})
        t.call(
            "organizations/join",
            {
                "invite_code": invitation["invite_code"],
                "organization_id": org,
                "version": f.call("organizations/" + org)["version"],
            },
        )
        publish("confirm", publish("apply"), allow_models=False)
        choice = next(
            x
            for x in f.call("access")["choices"]
            if x["organization"] == "第二公司" and x["app"] == "人事" and x["folder"] == source
        )
        attributes = {"action": "permit", "choice": choice["choice"], "save": False, "evidence": True}
        f.call("access", {**attributes, "target": fixture.target}, 403)
        foreign_scope = f.call("access", attributes)["id"]
        start("mcp", key=app2["secret"], status=403)
        restricted = grant(scope=foreign_scope, key=app2["secret"])
        other_id = search(restricted, foreign_scope)[0]["evidence_id"]
        assert not check(restricted, [other_id], "forward", fixture.target, 403)
        org = first_org
        passed("T4 permissions from two organizations cannot be combined")

        def business_request(token, path, body=None):
            code, data = send(
                urllib.request.build_opener(urllib.request.ProxyHandler({})),
                "/v1/" + path,
                {"Authorization": "Bearer " + token},
                body,
            )
            if code == 401:
                raise AccessRefused((body or {}).get("purpose", path))
            assert code == 200
            return data

        fixture.machine = business_request
        if args.managed_identity:
            assert not t.call("auth/status")["enabled"]
            trial = t.call("platform/identity", {
                "action": "test", "version": 0, "config": dict(fixture.config, name="企业门户")
            })
            with t.opener.open(trial["redirect"], timeout=12) as response:
                assert response.status == 200
            t.call("platform/identity", {
                "action": "apply", "version": 0, "password": password, "ticket": trial["ticket"]
            })
            assert t.call("auth/status")["enabled"]
            ext = "Demo-1042"
            t.call("access", {"action": "map", "enabled": enable, "member_id": mid, "external_id": ext})

            def mapped_start(**kwargs):
                resolved = machine(app, "delegation/resolve", {"tenant_id": tech, "external_id": ext})
                assert resolved["member_id"] == mid
                return start(mapping_id=resolved["mapping_id"], **kwargs)

            fixture.start = mapped_start

        declined = start()[0] if args.boundaries else None
        screens = args.screenshots
        if screens:
            screens.mkdir(parents=True, exist_ok=True)
        subprocess.run(
            ["node", "tests/enterprise-delegation-ui.cjs"],
            input=json.dumps(
                {
                    "declined": declined,
                    "submit": args.browser_submit,
                    "origin": origin,
                    "tech": tech,
                    "password": password,
                    "business": fixture.business,
                    "session": fixture.session,
                    "screens": str(screens) if screens else None,
                }
            ),
            text=True,
            env=env,
            check=True,
            timeout=70,
        )

        if args.boundaries:
            e.call("access", {"action": "preview", "request_id": declined}, 404)
            passed(
                "T1/T2/T4/T8 browser invalid password, invalid request, stale preview, denial, registration limits and narrow layout"
            )

        if args.browser_submit:
            assert fixture.count["model"] == 1 and fixture.count["app/submit"] == 2
            assert fixture.saved == [(17, summary["sha256"]["17 个工作日"], 1)]
            passed(
                "T1-T5 real browser form saves exactly once, employee revokes, second submit denied before any model request"
            )
            summary.update(http_counts=fixture.count, saved=fixture.saved)
            print(json.dumps(summary, ensure_ascii=False))
            raise SystemExit(0)

        ((browser, rest),) = fixture.grants.items()
        assert machine(rest, "me")["member_id"] == mid
        passed("T1/T2 real browser binding, SSO, narrow view and consent with business cookie")
        if args.managed_identity:
            mapped = machine(app, "delegation/resolve", {"tenant_id": tech, "external_id": ext})
            mcp = grant("mcp", mapping_id=mapped["mapping_id"])
            pending = mapped_start()[0]
            ping = {"id": 1, "jsonrpc": "2.0", "method": "ping"}
            assert machine(mcp, "mcp", ping)["result"] == {}
            fixture.submit(browser, 200)
            assert fixture.saved == [(17, summary["sha256"]["17 个工作日"], 1)]
            t.call("platform/identity", {"action": "disable", "version": 1, "password": password})
            machine(rest, "me", status=401)
            machine(mcp, "mcp", ping, 401)
            e.call("session", status=401)
            fixture.submit(browser, 403, "me/knowledge-scopes")
            assert len(fixture.saved) == 1 and fixture.count["model"] == 1
            User("employee").choose(tech).call("access", {"action": "preview", "request_id": pending}, 404)
            assert service.poll() is None and not t.call("auth/status")["enabled"]
            passed("Managed SSO and mapped employee form approved once, live disable revokes sessions, REST, MCP and pending approvals")
            print(json.dumps(summary, ensure_ascii=False))
            raise SystemExit(0)
        scopes = machine(rest, "me/knowledge-scopes")["scopes"]
        assert len(scopes) == 1 and scopes[0]["source"] == "财务部" and scopes[0]["scope_id"] == shared_scope
        hits = search(rest, shared_scope)
        assert [v["name"] for v in hits] == ["报销.md"] and "evidence_id" in hits[0], hits
        eid = hits[0]["evidence_id"]
        proof = machine(rest, "knowledge/evidence", {"evidence_id": eid})
        assert "17 个工作日" in proof["content"] and proof["sha256"] == summary["sha256"]["17 个工作日"]
        assert proof["revision"] == 1 and not search(rest, shared_scope, "private")
        assert check(rest, [eid])
        assert not check(rest, [other_id], status=404)
        # Move the synthetic original outside the authorized folder while it
        # is indexed. A new unregistered file in its place cannot satisfy the proof.
        location = data / "tenants" / finance / "web-library" / "制度" / "报销.md"
        moved = root / "moved.md"
        location.rename(moved)
        try:
            assert not check(rest, [eid], status=(404, 409))
            location.write_bytes(b"private substitution")
            assert not check(rest, [eid], status=(404, 409))
        finally:
            moved.replace(location)
        assert check(rest, [eid])
        assert not check(rest, [], status=400)
        assert not check(rest, [eid, uid()], status=404)
        assert not check(rest, [eid], "forward", {**fixture.target, "proxy": "https://wrong.invalid"}, 403)
        fixture.submit(random_value(), 403, "session")
        fixture.submit(browser, 200)
        assert fixture.saved == [(17, proof["sha256"], 1)] and fixture.count["model"] == 1
        passed(
            "T3/T5 shared-only read, exact revision and hash, child excluded, one approved submission of 17 days"
        )

        key = grant("mcp")
        machine(key, "me", status=401)
        machine(rest, "mcp", {}, 401)

        def rpc(method, params=None, notify=False):
            value = {"jsonrpc": "2.0", "method": method, "params": params or {}}
            if not notify:
                value["id"] = 1
            return machine(key, "mcp", value, 202 if notify else 200)

        def call(name, **args):
            return rpc("tools/call", {"name": "knowledge_" + name, "arguments": args})["result"][
                "structuredContent"
            ]

        rpc(
            "initialize",
            {
                "protocolVersion": "2025-03-26",
                "clientInfo": {"name": "fixture", "version": "1"},
                "capabilities": {},
            },
        )
        rpc("notifications/initialized", notify=True)
        assert {x["name"] for x in rpc("tools/list")["result"]["tools"]} == {
            "knowledge_" + n for n in ["scopes", "search", "evidence", "validate"]
        }
        assert "error" in rpc("tools/call", {"name": "sag2_read", "arguments": {"path": "private"}})
        assert call("scopes")["scopes"] == scopes
        m_hits = call("search", query=query, scope_id=shared_scope)["hits"]
        assert [v["name"] for v in hits] == [v["name"] for v in m_hits]
        me = m_hits[0]["evidence_id"]
        assert call("evidence", evidence_id=me) == {**proof, "evidence_id": me}
        assert call("validate", evidence_ids=[me], purpose="read")["valid"]
        machine(rest, "knowledge/evidence", {"evidence_id": me}, 404)
        machine(key, "delegation/revoke", {})
        machine(key, "mcp", {}, 401)
        passed(
            "T6 MCP handshake, exact tool list, direct forbidden call, audience separation, matching sources and content"
        )

        code, v = approve()
        exchange(code, random_value(), status=401)
        exchange(code, v, key=app2["secret"], status=401)
        with ThreadPoolExecutor(2) as pool:
            results = list(pool.map(lambda _: exchange(code, v, status=(200, 401)), range(2)))
        assert sum("access_token" in row for row in results) == 1
        machine(rest, "delegation/revoke", {})
        fixture.submit(browser, 403, "me/knowledge-scopes")
        assert len(fixture.saved) == 1 and fixture.count["model"] == 1
        current = grant()
        fixture.grants[browser] = current
        fixture.paused.clear()
        fixture.resume.clear()
        with ThreadPoolExecutor(1) as pool:
            pending = pool.submit(fixture.submit, browser, 403, "save")
            assert fixture.paused.wait(8)
            machine(current, "delegation/revoke", {})
            fixture.resume.set()
            pending.result()
        assert len(fixture.saved) == 1 and fixture.count["model"] == 2
        passed("T2/T5 concurrent exchange once, incorrect verifier and app, revoked before submit")

        # Isolated test DB fault injection. All writes target this run's temporary data.
        db = sqlite3.connect(data / "control.sqlite", isolation_level=None)
        stack.callback(db.close)

        def sessions():
            return db.execute("SELECT count(*) FROM sessions").fetchone()[0]

        before = sessions()

        class NoRedirect(urllib.request.HTTPRedirectHandler):
            def redirect_request(self, *_):
                return None

        def navigate(url, jar, status):
            client = urllib.request.build_opener(
                urllib.request.ProxyHandler({}), NoRedirect, urllib.request.HTTPCookieProcessor(jar)
            )
            try:
                response = client.open(url, timeout=12)
            except urllib.error.HTTPError as error:
                response = error
            with response:
                assert response.status in status, (urlsplit(url).path, response.status, status)
                return response.headers.get("Location")

        def begin(jar):
            url = navigate(origin + "/enterprise/auth/oidc/login", jar, [303])
            return navigate(url, jar, [303])

        if args.wall_clock:
            summary["wall_clock_seconds"] = edges.real_expiry(
                db, fixture, grant, approve, exchange, machine, start, e, begin, navigate, sessions
            )
            passed("T1/T2/T6 real elapsed time for login, approval, code, REST and MCP tokens")
            summary.update(http_counts=fixture.count, saved=fixture.saved)
            print(json.dumps(summary, ensure_ascii=False))
            raise SystemExit(0)

        for fault in ["signature", "aud", "azp", "iss", "sub", "nonce", "iat", "exp", "offline"]:
            jar = http.cookiejar.CookieJar()
            fixture.fault = fault
            navigate(begin(jar), jar, [401])
            assert sessions() == before
        fixture.fault = ""
        jar = http.cookiejar.CookieJar()
        url = begin(jar)
        navigate(url, http.cookiejar.CookieJar(), [403])
        navigate(url + "&state=duplicate", jar, [400])
        navigate(url.replace("state=", "state=bad"), jar, [403])
        navigate(url, jar, [303])
        navigate(url, jar, [403])
        assert sessions() == before + 1
        passed(
            "T1 wrong token, issuer, audience, subject, clock, nonce, unavailable provider, state, browser and replay"
        )

        if args.boundaries:
            edges.identity(fixture, sessions, begin, navigate, db)
            passed("T1 time windows, signed claim requirements, audience, JWKS, exact response byte limit")
            edges.protocols(
                db,
                app,
                tech,
                mid,
                shared_scope,
                machine,
                e,
                start,
                grant,
                exchange,
                approve,
                uid,
                check,
                search,
                fixture,
            )
            passed(
                "T2/T3/T4/T5/T6 state, verifier, expiry, concurrent exchange, query, batches, target and MCP errors"
            )
            edges.limits(db, f, source, app1["id"], grant, machine, shared_scope, search, uid, check, summary)
            passed(
                "T3/T5/T6 distinct file ranks, complete UTF-8 excerpts, former thresholds, eight concurrent callers and minute reset"
            )
        # Hold the exchange at the IdP and sign in locally in the same browser.
        racing = http.cookiejar.CookieJar()
        returning = begin(racing)
        fixture.signing.clear()
        fixture.sign.clear()
        count_before = sessions()
        with ThreadPoolExecutor(1) as pool:
            flight = pool.submit(navigate, returning, racing, [409])
            try:
                assert fixture.signing.wait(5)
                client = urllib.request.build_opener(
                    urllib.request.ProxyHandler({}), urllib.request.HTTPCookieProcessor(racing)
                )
                assert (
                    send(
                        client,
                        "/enterprise/login",
                        {"Origin": origin},
                        {"login": "owner", "password": password},
                    )[0]
                    == 200
                )
            finally:
                fixture.sign.set()
            flight.result()
        assert sessions() == count_before + 1
        assert send(client, "/enterprise/session", {"Origin": origin})[1]["login"] == "owner"
        passed("T1 local sign-in supersedes a callback while the identity provider is paused")

        code, v = approve()
        db.execute("UPDATE access_flows SET expires=0 WHERE code IS NOT NULL")
        exchange(code, v, status=401)
        code, v = approve()
        exchange(code, v, "mcp", status=401)
        exchange(code, v)
        passed("T2 expired code and incorrect exchange audience denied")

        def block_audit(action):
            db.execute(
                "CREATE TRIGGER deny_audit BEFORE INSERT ON audit_logs WHEN NEW.action='"
                + action
                + "' BEGIN SELECT RAISE(ABORT,'test'); END"
            )

        code, v = approve()
        block_audit("delegation_issued")
        exchange(code, v, status=503)
        db.execute("DROP TRIGGER deny_audit")
        g = exchange(code, v)
        last = g["access_token"]
        block_audit("knowledge_search")
        machine(last, "knowledge/search", {"query": query, "scope_id": shared_scope}, 503)
        db.execute("DROP TRIGGER deny_audit")
        assert not db.execute("SELECT 1 FROM access_evidence WHERE flow=?", [g["grant_id"]]).fetchone()
        eid = search(last, shared_scope)[0]["evidence_id"]
        def settings():
            return next(x for x in f.call("platform/apps") if x["id"] == app1["id"])

        def policy(rate, minutes, status=200, actor=f, version=None):
            result = actor.call("platform/apps", dict(action="policy", app=app1["id"],
                version=version or settings()["version"], rate_limit_per_minute=rate, token_minutes=minutes), status)
            if status == 200:
                assert result["secret"] is None
                row = settings()
                assert (row["rate_limit_per_minute"], row["token_minutes"]) == (rate, minutes)

        assert settings()["rate_limit_per_minute"] == 0 and settings()["token_minutes"] == 10
        for minutes in (0, 721):
            policy(1, minutes, 400)
        for invalid_rate in (-1, 0.5, 4294967296):
            policy(invalid_rate, 10, 400)
        policy(1, 1, 403, actor=e)
        block_audit("application_policy_updated")
        policy(1, 1, 503)
        db.execute("DROP TRIGGER deny_audit")
        assert settings()["version"] == 1
        waiting = start()[0]
        code, v = approve()
        old_expiry = machine(last, "me")["expires"]
        policy(4294967295, 720)
        policy(0, 1, 409, version=1)
        e.call("access", {"action":"preview","request_id":waiting}, 404)
        exchange(code, v, status=401)
        assert machine(last, "me")["expires"] == old_expiry
        assert e.call("access", {"action":"preview","request_id":start()[0]})["token_minutes"] == 720
        assert exchange(*approve())["expires_in"] == 43200
        policy(0, 1)
        assert exchange(*approve())["expires_in"] == 60
        policy(0, 10)
        mcp_token = grant("mcp")
        # Cross both historical character thresholds on the same authorized read.
        while time.time() % 60 > 55:
            time.sleep(0.1)
        db.execute("UPDATE access_flows SET chars=8192,calls=60 WHERE id=?", [g["grant_id"]])
        db.execute("UPDATE access_apps SET chars=32768,calls=120,minute=unixepoch()/60 WHERE id=?", [app1["id"]])
        assert machine(last, "knowledge/evidence", {"evidence_id": eid})["content"]
        policy(122, 10)
        with ThreadPoolExecutor(8) as pool:
            replies = list(pool.map(lambda _: machine(last, "me", status=(200, 429)), range(8)))
        assert sum("grant_id" in row for row in replies) == 1
        start(status=429)
        machine(mcp_token, "mcp", {"jsonrpc":"2.0", "id":79, "method":"tools/call",
                "params":{"name":"knowledge_scopes","arguments":{}}}, 429)
        assert machine(mcp_token, "delegation/revoke", {})["revoked"]
        db.execute("UPDATE access_apps SET minute=minute-1 WHERE id=?", [app1["id"]])
        machine(last, "me")
        policy(1, 10)
        machine(last, "me", status=429)
        policy(0, 10)
        machine(last, "me")
        db.execute("UPDATE access_flows SET expires=0 WHERE id=?", [g["grant_id"]])
        machine(last, "me", status=401)
        passed(
            "T5/T7 audit failure rolls back issuance and search, per-app policy, grant lifetime, old limits removed, one final slot, expired token denied"
        )

        if args.boundaries:
            rollback_token = grant()
            block_audit("delegation_revoked")
            machine(rollback_token, "delegation/revoke", {}, 503)
            db.execute("DROP TRIGGER deny_audit")
            assert machine(rollback_token, "me")["member_id"] == mid
            assert machine(rollback_token, "delegation/revoke", {})["revoked"]
            machine(rollback_token, "me", status=401)
            passed("T5/T7 failed revoke rolls back, successful retry audited, old token denied")
            if args.barrier:
                edges.disconnect(db, barrier, origin, shared_scope, query, grant, machine)
                passed(
                    "T5 disconnected before delivery, no evidence, no successful audit or quota charge, retry commits once"
                )
        # Distinct business approvals for the same employee must not share proof IDs.
        g = grant()
        previous = search(g, shared_scope)[0]["evidence_id"]
        other = grant()
        machine(other, "knowledge/evidence", {"evidence_id": previous}, 404)
        if args.barrier:

            def pause_call(token, body, change, endpoint="knowledge/evidence"):
                barrier.with_suffix(".ready").unlink(missing_ok=True)
                barrier.touch()
                try:
                    with ThreadPoolExecutor(1) as pool:
                        pending = pool.submit(machine, token, endpoint, body, (401, 403, 404, 409))
                        try:
                            for _ in range(400):
                                if barrier.with_suffix(".ready").exists():
                                    break
                                time.sleep(0.01)
                            else:
                                raise AssertionError("delivery did not pause")
                            change()
                        finally:
                            barrier.unlink(missing_ok=True)
                        assert "content" not in pending.result()
                finally:
                    barrier.unlink(missing_ok=True)

            more = search(other, shared_scope)[0]["evidence_id"]
            pause_call(other, {"evidence_id": more}, lambda: machine(other, "delegation/revoke", {}))
            if args.boundaries:
                for operation in ("read", "save", "forward"):
                    transient = grant()
                    data_id = search(transient, shared_scope)[0]["evidence_id"]
                    payload = {"purpose": operation, "evidence_ids": [data_id]}
                    if operation == "forward":
                        payload["target"] = fixture.target
                    pause_call(
                        transient,
                        payload,
                        lambda token=transient: machine(token, "delegation/revoke", {}),
                        "knowledge/validate",
                    )
                passed("T5 withdrawal at read, save and forward validation barriers")
            key = grant("mcp")
            excerpt = call("search", query=query, scope_id=shared_scope)["hits"][0]["evidence_id"]
            request = {
                "jsonrpc": "2.0",
                "id": 7,
                "method": "tools/call",
                "params": {"name": "knowledge_evidence", "arguments": {"evidence_id": excerpt}},
            }
            pause_call(key, request, lambda: machine(key, "delegation/revoke", {}), "mcp")
            passed("T5 revoked during REST and MCP delivery, no excerpt")

        def replace():
            target = {
                "folder_id": source,
                "name": "报销.md",
                "operation_id": uid(),
                "replace": {"file_id": fid, "revision": 1},
            }
            row = f.call(
                "upload?" + urlencode({"target": json.dumps(target)}),
                ("# Travel\nTravelPolicy7788 19 个工作日\n").encode(),
            )
            assert row["revision"] == 2 and row["id"] == fid

        if args.barrier:
            pause_call(g, {"evidence_id": previous}, replace)
        else:
            replace()
        assert not check(g, [previous], status=(404, 409))
        passed("T3/T5 old evidence invalid after replacement")
        code, v = approve()
        publish("revoke", share)
        machine(g, "me", status=(401, 403, 409))
        exchange(code, v, status=(401, 403, 409))
        share = publish("confirm", publish("apply"))
        start(status=403)
        machine(g, "me", status=(401, 403, 409))
        shared_scope = permit(f, source)
        passed("T4 withdrawn share and pending code stay invalid after republication")

        def permission(level):
            grants = [{"member_id": t.state["member_id"], "level": 3}]
            if level:
                grants.append({"member_id": mid, "level": level})
            t.call(
                "folder/permissions",
                {
                    "folder_id": local,
                    "custom": True,
                    "grants": grants,
                    "acl_version": t.call("folder/permissions?folder_id=" + local)["acl_version"],
                },
            )

        other_grant = grant()
        t.call("organizations/" + org + "/leave", {"version": f.call("organizations/" + org)["version"]})
        t.call(
            "organizations/join",
            {
                "invite_code": ticket["invite_code"],
                "organization_id": org,
                "version": f.call("organizations/" + org)["version"],
            },
        )
        machine(other_grant, "me", status=(401, 403, 409))
        start(status=403)
        f.call("access", {"action": "remove", "permit": shared_scope})
        shared_scope = permit(f, source)
        passed("T4 rejoining department requires new source permit")
        permission(1)
        keep = grant()
        rid, _, _ = start()
        earlier = e.call("access", {"action": "preview", "request_id": rid})
        local_scope = permit(t, local, save=False, target=None)
        assert machine(keep, "me")["member_id"] == mid
        e.call(
            "access",
            {
                "action": "approve",
                "request_id": rid,
                "scope_id": shared_scope,
                "snapshot": earlier["snapshot"],
            },
            409,
        )
        local_key = grant(scope=local_scope)
        machine(local_key, "status", status=401)
        assert (
            send(
                e.opener,
                "/mcp",
                {"Authorization": "Bearer " + local_key},
                {"jsonrpc": "2.0", "id": 1, "method": "tools/list"},
            )[0]
            == 401
        )
        title_hits = search(local_key, local_scope, "报销.md")
        assert title_hits and all("evidence_id" not in v for v in title_hits)
        assert not search(local_key, local_scope, "private")
        machine(local_key, "knowledge/search", {"query": query, "scope_id": ""}, 404)
        machine(local_key, "knowledge/search", {"query": "", "scope_id": local_scope}, 400)
        h = search(local_key, local_scope)[0]
        local_proof = machine(local_key, "knowledge/evidence", {"evidence_id": h["evidence_id"]})
        assert (
            "23 个工作日" in local_proof["content"]
            and local_proof["sha256"] == summary["sha256"]["23 个工作日"]
        )
        assert not check(local_key, [h["evidence_id"]], "save", status=403)
        assert not check(local_key, [h["evidence_id"]], "forward", fixture.target, 403)
        machine(local_key, "knowledge/search", {"query": query, "scope_id": shared_scope}, 404)
        permission(0)
        permission(1)
        machine(local_key, "me", status=(401, 403, 409))
        passed(
            "T3/T4 local namesake, no forwarding or saving, stale preview, independent grant and re-grant after ACL changes"
        )

        # An independent client opts in. The other enabled apps keep their existing protocol.
        mapped_app = register("员工映射")
        mapped_key = mapped_app["secret"]
        relation = t.call("access", {"action": "enable", "app": mapped_app["id"], "version": 1})["id"]
        mapped_scope = permit(t, local, app_name="员工映射", save=False, target=None)
        old_direct = grant(scope=mapped_scope, key=mapped_key)
        pending_direct = start(key=mapped_key)[0]
        code_direct, verifier_direct = approve(scope=mapped_scope, key=mapped_key)
        unrelated = grant(scope=local_scope)
        external = "员工-Case-001"
        mapping = {"action": "map", "enabled": relation, "member_id": mid, "external_id": external}
        lookup = {"tenant_id": tech, "external_id": external}
        endpoint = "delegation/resolve"
        e.call("access", mapping, 403)
        f.call("access", mapping, 404)
        t.call("access", {**mapping, "member_id": f.state["member_id"]}, 404)
        for bad in ("", " X", "X ", "X\nY", "员" * 129):
            t.call("access", {**mapping, "external_id": bad}, 400)
        block_audit("application_member_mapped")
        t.call("access", mapping, 503)
        db.execute("DROP TRIGGER deny_audit")
        assert machine(old_direct, "me")["member_id"] == mid
        mapped_id = t.call("access", mapping)["id"]
        assert e.call("access")["mappings"] == []
        panel = t.call("access")
        assert next(x for x in panel["apps"] if x["enabled"] == relation)["mapping_required"] is True
        assert next(x for x in panel["mappings"] if x["id"] == mapped_id)["active"] is True
        t.call("access", {**mapping, "member_id": t.state["member_id"]}, 409)
        t.call("access", {**mapping, "external_id": "other"}, 409)
        assert machine(unrelated, "me")["member_id"] == mid
        machine(old_direct, "me", status=401)
        e.call("access", {"action": "preview", "request_id": pending_direct}, 404)
        exchange(code_direct, verifier_direct, key=mapped_key, status=401)
        machine(app, endpoint, lookup, 404)
        machine(unrelated, endpoint, lookup, 401)
        machine(mapped_key, endpoint, {**lookup, "tenant_id": finance}, 404)
        machine(mapped_key, endpoint, {**lookup, "external_id": external.lower()}, 404)
        assert machine(mapped_key, endpoint, lookup) == {
            "tenant_id": tech, "member_id": mid, "mapping_id": mapped_id
        }
        diagnosis = {"action": "diagnose", "mapping_id": mapped_id, "audience": "rest"}
        e.call("access", diagnosis, 403)
        f.call("access", diagnosis, 404)
        assert t.call("access", diagnosis) == {
            "enabled": True, "mapped": True, "ready": True, "reason": "ready"
        }
        assert t.call("access", {**diagnosis, "audience": "mcp"})["reason"] == "no_permit"
        start(key=mapped_key, status=403)
        start(key=mapped_key, member=t.state["member_id"], mapping_id=mapped_id, status=403)
        start(key=app, mapping_id=mapped_id, status=403)
        request = {"key": mapped_key, "mapping_id": mapped_id}
        authorized = grant(scope=mapped_scope, **request)
        mapped_eid = search(authorized, mapped_scope)[0]["evidence_id"]
        awaiting = start(**request)[0]
        mapped_code, mapped_verifier = approve(scope=mapped_scope, **request)
        remove = {"action": "unmap", "mapping_id": mapped_id}
        e.call("access", remove, 403)
        f.call("access", remove, 404)
        if args.barrier:
            pause_call(authorized, {"evidence_id": mapped_eid}, lambda: t.call("access", remove))
        else:
            t.call("access", remove)
        machine(mapped_key, endpoint, lookup, 404)
        start(key=mapped_key, status=403)
        renewed = t.call("access", mapping)["id"]
        assert renewed != mapped_id
        start(**request, status=403)
        e.call("access", {"action": "preview", "request_id": awaiting}, 404)
        exchange(mapped_code, mapped_verifier, key=mapped_key, status=401)
        machine(authorized, "me", status=401)
        renewed_key = grant(scope=mapped_scope, key=mapped_key, mapping_id=renewed)
        machine(renewed_key, "knowledge/evidence", {"evidence_id": mapped_eid}, 404)
        assert search(renewed_key, mapped_scope)
        assert not db.execute("SELECT 1 FROM audit_logs WHERE resource_id=?", [external]).fetchone()
        passed("D exact employee lookup, first mapping, conflicts, audience, revoke and remap, legacy isolation")

        # Restore a copy of an active v9 control database with binding, token, evidence, code and pending flow.
        import enterprise_review as review

        current = grant(scope=local_scope)
        old_eid = search(current, local_scope)[0]["evidence_id"]
        old_code, old_verifier = approve(scope=local_scope)
        old_rid, _, _ = start()
        snapshot = sqlite3.connect(root / "restore.db")
        db.backup(snapshot)
        snapshot.execute("PRAGMA foreign_keys=ON")
        # No key in this offline fixture. Review must discard even an unreadable envelope.
        snapshot.execute("INSERT OR IGNORE INTO identity_settings VALUES(1,1,randomblob(96))")
        snapshot.commit()
        tables = {x[0] for x in snapshot.execute("SELECT name FROM sqlite_schema WHERE type='table'")}
        assert all(
            snapshot.execute("SELECT count(*) FROM " + table).fetchone()[0]
            for table in [
                "identity_settings",
                "access_mapping_mode",
                "access_mappings",
                "access_bindings",
                "access_flows",
                "access_enables",
                "access_evidence",
                "access_permits",
                "access_apps",
            ]
        )
        review.b.check_control_schema(snapshot, 9)
        snapshot.execute("UPDATE access_mappings SET member=? WHERE id=?", [f.state["member_id"], renewed])
        try:
            review.b.check_control_schema(snapshot, 9)
        except review.b.BackupError as exc:
            assert "映射" in str(exc)
        else:
            raise AssertionError("cross-department employee mapping accepted")
        snapshot.rollback()
        if args.boundaries:
            edges.restore(snapshot, review)
            passed("T7 recovery rejects invalid range, evidence and inconsistent states")
        # A well-formed SQLite database can still contain mismatched grants.
        snapshot.execute(
            "UPDATE access_evidence SET flow=(SELECT id FROM access_flows WHERE session IS NULL LIMIT 1)"
        )
        try:
            review.b.check_control_schema(snapshot, 9)
        except review.b.BackupError as exc:
            assert "证据" in str(exc)
        else:
            raise AssertionError("pending request cannot own evidence")
        snapshot.rollback()
        snapshot.execute("UPDATE access_evidence SET proof='{}'")
        try:
            review.b.check_control_schema(snapshot, 9)
        except review.b.BackupError as exc:
            assert "证据" in str(exc)
        else:
            raise AssertionError("corrupt proof accepted")
        snapshot.rollback()
        decisions = {
            ("folder_share", sid): {"decision": "revoke"}
            for (sid,) in snapshot.execute("SELECT id FROM folder_shares WHERE state!='revoked'")
        }
        for interrupted in [True, False]:
            snapshot.execute("BEGIN IMMEDIATE")
            review.apply(snapshot, decisions, tables, uid(), "test")
            if interrupted:
                snapshot.rollback()
                assert snapshot.execute("SELECT count(*) FROM access_bindings").fetchone()[0]
                assert snapshot.execute("SELECT count(*) FROM identity_settings").fetchone()[0]
                assert snapshot.execute("SELECT count(*) FROM access_mappings").fetchone()[0]
            else:
                snapshot.commit()
        assert not snapshot.execute("SELECT 1 FROM access_apps WHERE digest IS NOT NULL").fetchone()
        for table in [
            "identity_settings",
            "access_mapping_mode",
            "access_mappings",
            "access_bindings",
            "access_enables",
            "access_evidence",
            "access_flows",
            "access_permits",
            "sessions",
        ]:
            assert not snapshot.execute("SELECT 1 FROM " + table).fetchone()
        assert not snapshot.execute("PRAGMA foreign_key_check").fetchone()
        snapshot.close()
        passed(
            "T7 v9 offline review rollback and retry clears bindings, secrets, sessions, approvals and evidence"
        )

        switcher = User("owner").choose(tech)
        personal = grant(actor=switcher, member=switcher.state["member_id"], scope=local_scope)
        other_proof = search(personal, local_scope)[0]["evidence_id"]
        machine(current, "knowledge/evidence", {"evidence_id": other_proof}, 404)
        switcher.choose(finance).choose(tech)
        machine(personal, "me", status=(401, 409))
        extra = User("employee").choose(tech)
        revoked = grant(actor=extra, scope=local_scope)
        extra.call("logout", {})
        machine(revoked, "me", status=401)
        passed(
            "T2/T3 two members, logout, switch away and back, name-only hits, empty scope, legacy credential separation"
        )

        t.call("access", {"action": "disable", "enabled": enable})
        t.call("access", {"action": "enable", "app": app1["id"], "version": settings()["version"]})
        machine(current, "me", status=401)
        start(status=403)
        old = app
        local_scope = permit(t, local)
        holder = grant(scope=local_scope)
        e.call("access", {"action": "revoke", "grant_id": machine(holder, "me")["grant_id"]})
        machine(holder, "me", status=401)
        holder = grant(scope=local_scope)
        app = f.call("platform/apps", {"action": "rotate", "app": app1["id"], "version": settings()["version"]})["secret"]
        machine(holder, "me", status=401)
        start(key=old, status=401)
        start(status=403)
        f.call("platform/apps", {"action": "stop", "app": app1["id"], "version": settings()["version"]})
        start(status=401)

        def set_active(enabled):
            version = db.execute("SELECT session_version FROM users WHERE login='employee'").fetchone()[0]
            f.call(
                "platform/user/state", {"login": "employee", "enabled": enabled, "session_version": version}
            )

        jar = http.cookiejar.CookieJar()
        pending_url = begin(jar)
        set_active(False)
        machine(mapped_key, endpoint, lookup, 404)
        assert t.call("access", {**diagnosis, "mapping_id": renewed})["reason"] == "member_inactive"
        fresh = http.cookiejar.CookieJar()
        navigate(begin(fresh), fresh, [401])
        set_active(True)
        machine(renewed_key, "me", status=(401, 403, 409))
        t.call("platform/apps", {"action": "rotate", "app": mapped_app["id"], "version": 1})
        machine(mapped_key, endpoint, lookup, 401)
        assert not any(x["id"] == renewed for x in t.call("access")["mappings"])
        navigate(pending_url, jar, [401, 409])
        e = User("employee").choose(tech)
        passed("T1 freeze rejects SSO, unfreeze cannot reuse the prior login transaction")
        jar = http.cookiejar.CookieJar()
        url = begin(jar)
        e.call("auth/oidc/unbind", {"password": password})
        navigate(url, jar, [401, 409])
        assert not db.execute("SELECT 1 FROM access_bindings").fetchone()
        navigate(begin(jar), jar, [401])
        assert (
            db.execute("""SELECT count(*) FROM (SELECT request_id FROM audit_logs WHERE action='knowledge_evidence'
            GROUP BY request_id HAVING count(DISTINCT tenant_id)=2 AND count(DISTINCT actor_type)=2)""").fetchone()[
                0
            ]
            > 0
        )
        passed(
            "T1/T2 disable/reopen, rotation and stop, unlink invalidates old callback, dual department audit"
        )

        # Restore the reviewed snapshot only into this disposable test instance.
        # The original simulation has stopped, so the restored data can keep its absolute paths.
        service.terminate()
        service.wait(timeout=15)
        db.close()
        with (
            sqlite3.connect(root / "restore.db") as reviewed,
            sqlite3.connect(data / "control.sqlite") as isolated,
        ):
            reviewed.backup(isolated)
        reviewed.close()
        isolated.close()
        service = subprocess.Popen(
            [binary, "enterprise", "--data-dir", data, "serve", "--port", port],
            env=env,
            stdout=subprocess.DEVNULL,
            stderr=stack.enter_context((root / "restarted.log").open("w")),
        )
        for _ in range(120):
            try:
                with socket.create_connection(("127.0.0.1", int(port)), 0.2):
                    break
            except OSError:
                time.sleep(0.1)
        t = User("owner").choose(tech)
        e = User("employee").choose(tech)
        assert t.call("auth/status")["enabled"] and not e.call("auth/status")["bound"]
        assert not t.call("access")["mappings"]
        machine(renewed_key, "me", status=401)
        machine(mapped_key, endpoint, lookup, 401)
        start(key=old, status=401)
        registered = next(x for x in t.call("platform/apps") if x["id"] == app1["id"])
        assert not registered["active"]
        app = t.call(
            "platform/apps", {"action": "rotate", "app": app1["id"], "version": registered["version"]}
        )["secret"]
        t.call("access", {"action": "enable", "app": app1["id"], "version": registered["version"] + 1})
        new_scope = permit(t, local)
        assert new_scope != local_scope
        new_key = grant(actor=e, scope=new_scope)
        assert search(new_key, new_scope)
        machine(new_key, "knowledge/evidence", {"evidence_id": old_eid}, 404)
        machine(current, "me", status=401)
        exchange(old_code, old_verifier, status=401)
        e.call("access", {"action": "preview", "request_id": old_rid}, 404)
        navigate(begin(jar), jar, [401])
        passed("T7 restart and re-enable, new access works and all pre-restore credentials fail")

        permission(0)
        row = next(r for r in t.call("members") if r["id"] == mid)
        t.call("member", {"member_id": mid, "action": "admin", "acl_version": row["acl_version"]})
        limited = e.call("access")
        hidden = next(r for r in limited["permits"] if r["id"] == new_scope)
        assert set(hidden) == {"id", "app", "recipient", "restricted"} and hidden["restricted"]
        assert not any(c["folder"] == local for c in limited["choices"])
        e.call("access", {"action": "remove", "permit": new_scope})
        passed("T4 department administrator without folder rights sees only withdrawal metadata")
        if args.boundaries:
            db = sqlite3.connect(data / "control.sqlite", isolation_level=None)
            stack.callback(db.close)
            edges.pending_capacity(origin, navigate, sessions)
            passed("T1 pending cap 511/512/513 and slot reuse after failed login")
        summary.update(http_counts=fixture.count, saved=fixture.saved)
        print(json.dumps(summary, ensure_ascii=False))
    finally:
        service.terminate()
        service.wait(timeout=15)
