#!/usr/bin/env python3
"""Create a disposable enterprise dataset and run F1.1 browser load probes."""
import argparse
import hashlib
import http.cookiejar
import ipaddress
import json
import mmap
import os
from pathlib import Path
import secrets
import select
import shutil
import signal
import socket
import socketserver
import ssl
import sqlite3
import subprocess
import tempfile
import threading
import time
import urllib.parse
import urllib.request
from uuid import NAMESPACE_URL, uuid4, uuid5

from enterprise_p0_model import ANSWER, FixtureModel

SEED = "super-sag-enterprise-f1.1-idle-v1"


def sha256(file):
    with file.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def corpus(tenant, folder, index, single_term=False):
    term = f"Baseline{tenant}Folder{folder:02}Record{index:03}ZX"
    # PascalCase expands into OR terms including ZX, shared by every A2.3 upload.
    if single_term:
        term = term.lower()
    header = f"{term}\n{SEED}\n".encode()
    padding = b"synthetic repeatable indexing text\n"
    return term, (header + padding * 2048)[:65536]


class Client:
    def __init__(self, origin, ca):
        self.origin = origin
        self.cookies = http.cookiejar.CookieJar()
        self.opener = urllib.request.build_opener(
            urllib.request.ProxyHandler({}),
            urllib.request.HTTPSHandler(context=ssl.create_default_context(cafile=str(ca))),
            urllib.request.HTTPCookieProcessor(self.cookies),
        )
        self.state = None

    def call(self, route, data=None, scoped=True):
        headers = {"Origin": self.origin}
        if scoped and self.state and self.state["tenant_id"]:
            headers["X-Sag-Tenant"] = self.state["tenant_id"]
            headers["X-Sag-Scope"] = str(self.state["scope_version"])
        if data is not None and not isinstance(data, bytes):
            data = json.dumps(data).encode()
            headers["Content-Type"] = "application/json"
        try:
            with self.opener.open(urllib.request.Request(
                f"{self.origin}/enterprise/{route}", data=data, headers=headers,
            ), timeout=30) as response:
                return json.load(response)
        except urllib.error.HTTPError as error:
            raise RuntimeError(f"{route.split('?')[0]} returned HTTP {error.code}") from None

    def login(self, login, password):
        self.state = self.call("login", {"login": login, "password": password}, scoped=False)
        return self

    def switch(self, tenant):
        self.state = self.call("switch", {"tenant_id": tenant, "scope_version": self.state["scope_version"]},
                               scoped=False)
        return self

    def credentials(self):
        return {"cookie": "; ".join(f"{cookie.name}={cookie.value}" for cookie in self.cookies),
                "tenant_id": self.state["tenant_id"], "scope_version": self.state["scope_version"]}


def prepare_tenant(origin, ca, owner_password, tenant, suffix, documents_per_folder, single_term=False):
    owner = Client(origin, ca).login("p0-owner", owner_password).switch(tenant)
    folders, manifest = [], []
    for number in range(1, 11):
        name = f"基线资料{suffix}{number:02}"
        folder_id = owner.call("folder/create", {
            "name": name, "parent_id": None, "operation_id": str(uuid4()),
        })["folder_id"]
        owner.call("folder/permissions", {
            "folder_id": folder_id, "custom": True,
            "acl_version": owner.call("folder/permissions?folder_id=" + folder_id)["acl_version"],
            "grants": [{"member_id": None, "level": 1}, {"member_id": owner.state["member_id"], "level": 3}],
        })
        folders.append({"id": folder_id, "name": name})
        expected = set()
        for index in range(1, documents_per_folder + 1):
            term, data = corpus(suffix, number, index, single_term)
            filename = f"资料-{number:02}-{index:03}.txt"
            target = {"folder_id": folder_id, "name": filename, "operation_id": str(uuid4())}
            uploaded = owner.call("upload?" + urllib.parse.urlencode({"target": json.dumps(target)}), data)
            expected.add(uploaded["id"])
            manifest.append({"id": uploaded["id"], "revision": uploaded["revision"], "term": term,
                             "sha256": hashlib.sha256(data).hexdigest(), "name": filename, "folder_id": folder_id})
        if expected:
            route = "files?" + urllib.parse.urlencode({"folder_id": folder_id})
            until = time.monotonic() + 180
            while True:
                indexed = {row["id"] for row in owner.call(route) if row["indexed"]}
                if expected <= indexed:
                    break
                if time.monotonic() >= until:
                    raise RuntimeError(f"Folder {name} indexed {len(indexed & expected)} of {len(expected)} files")
                time.sleep(0.25)
    return owner, folders, manifest


def write_json(path, data):
    with path.open("x", encoding="utf-8") as stream:
        json.dump(data, stream, ensure_ascii=False, indent=2)
        stream.write("\n")


def check_timing_response(owner, folder, file):
    # Probe the actual serving path with a disposable Key. Never include this
    # request in the business Key's /v1/search audit totals.
    key = owner.call("api/keys/create", {"name": "A3 preflight", "folders": [folder["id"]]})["key"]
    key_id = next(k["id"] for k in owner.call("api/keys") if k["prefix"] == key[:12])
    try:
        request = urllib.request.Request(
            owner.origin + "/v1/search",
            json.dumps({"query": file["term"], "mode": "fast"}).encode(),
            {"Authorization": "Bearer " + key, "Content-Type": "application/json"})
        with owner.opener.open(request, timeout=10) as response:
            timing = json.loads(response.headers.get("x-sag-test-a3-timing", "{}"))
            body = json.load(response)
        if not any(file["term"] in hit["content"] for hit in body.get("results", [])):
            raise RuntimeError("A3 preflight search did not find its fixture")
        for name in ("read_wait", "read_held", "write_wait", "transaction_begin",
                     "transaction_body", "transaction_commit"):
            values = timing.get(name)
            if not isinstance(values, list) or not values or not all(
                    type(value) is int and value >= 0 for value in values):
                raise RuntimeError(f"A3 preflight: missing or invalid {name}")
            if not name.startswith("read_") and len(values) != 1:
                raise RuntimeError(f"A3 preflight: invalid count for {name}")
        if len(timing["read_wait"]) != len(timing["read_held"]):
            raise RuntimeError("A3 preflight: inconsistent read timings")
    finally:
        owner.call("api/keys/revoke", {"id": key_id})


def record_early_exit(server, output, cli_hash):
    if server is None or (code := server.poll()) is None:
        return False
    # Only retain process metadata. Never copy the environment or request payloads.
    event = {"observed_at_ms": time.time_ns() // 1_000_000, "pid": server.pid,
             "cli_sha256": cli_hash, "returncode": code}
    if code < 0:
        try:
            event["signal"] = signal.Signals(-code).name
        except ValueError:
            event["signal"] = str(-code)
    write_json(output / "unexpected-service-exit.json", event)
    print(f"Disposable service exited early (code {code}); stopping load", flush=True)
    return True


def observe_service(server, port, stop, samples, proxy_port=None):
    last = time.monotonic_ns()
    while not stop.is_set() and server.poll() is None:
        wake = time.monotonic_ns()
        try:
            status = dict(line.split(":", 1) for line in Path(f"/proc/{server.pid}/status").read_text().splitlines()
                          if ":" in line)
            memory = {name: int(status[field].split()[0]) for field, name in (
                ("VmRSS", "service_rss_kib"), ("RssAnon", "service_rss_anon_kib"),
                ("RssFile", "service_rss_file_kib"), ("RssShmem", "service_rss_shmem_kib"),
                ("Threads", "service_threads"),
            )}
            open_fds = sum(1 for _ in Path(f"/proc/{server.pid}/fd").iterdir())
            established = [int(fields[1].rsplit(":", 1)[1], 16)
                           for line in Path(f"/proc/{server.pid}/net/tcp").read_text().splitlines()[1:]
                           if (fields := line.split())[3] == "01"]
        except (OSError, KeyError):
            break
        finished = time.monotonic_ns()
        sample = {"at": time.time_ns() // 1_000_000, "established_tcp": established.count(port),
                  "sampler_sleep_ms": (wake - last) // 1_000_000,
                  "sampler_read_ms": (finished - wake) // 1_000_000,
                  "service_open_fds": open_fds, **memory}
        if proxy_port:
            sample["proxy_frontend_tcp"] = established.count(proxy_port)
        samples.append(sample)
        last = time.monotonic_ns()
        stop.wait(0.5)


class TlsRelay(socketserver.ThreadingTCPServer):
    """One TCP connection per browser socket. The application still terminates TLS."""
    daemon_threads = True

    def __init__(self, backend, blocked):
        self.backend = backend
        self.blocked = blocked
        super().__init__(("127.0.0.1", 0), RelayConnection)


class RelayConnection(socketserver.BaseRequestHandler):
    def handle(self):
        if self.server.blocked.exists():
            return
        try:
            with socket.create_connection(("127.0.0.1", self.server.backend), timeout=2) as backend:
                while not self.server.blocked.exists():
                    readable, _, _ = select.select([self.request, backend], [], [], 0.1)
                    for source in readable:
                        data = source.recv(65536)
                        if not data or self.server.blocked.exists():
                            return
                        destination = backend if source is self.request else self.request
                        destination.sendall(data)
        except OSError:
            return


def run(args, root, frozen=None):
    reuse = frozen is not None and frozen.prepared
    bundle = args.bundle.resolve(strict=True) if args.bundle else None
    metadata = json.loads((bundle / "bundle-info.json").read_text()) if bundle else {}
    binary = bundle / "src-tauri/bin/sag" if bundle else args.binary.resolve(strict=True)
    cli_hash = sha256(binary)
    if bundle and cli_hash != metadata["cli_sha256"]:
        raise RuntimeError("CLI digest differs from bundle metadata")
    if getattr(args, "load_reduction", False):
        metadata_path = binary.with_name("timing-build.json")
        if metadata_path.is_file():
            timing = json.loads(metadata_path.read_text())
            if (timing["diagnostic_sha256"] != cli_hash or timing["patch_sha256"] !=
                    sha256(Path(__file__).with_name("enterprise-a3-timing.patch"))):
                raise ValueError("A3 timing metadata mismatch")
            write_json(args.output / "timing-build.json", timing)
    docling_hash = None
    if bundle and args.ingest_tenant:
        docling_hash = sha256(bundle / "enterprise-components/docling/manifest.json")
        if docling_hash != metadata["docling_manifest_sha256"]:
            raise RuntimeError("Docling manifest digest differs from bundle metadata")
    listen_ip = str(args.listen_ip)
    backend_ip = "127.0.0.1" if args.proxy else listen_ip
    with socket.socket() as sock:
        sock.bind((backend_ip, 0))
        port = sock.getsockname()[1]
    data = root / "data"
    env = dict(os.environ, SAG_ENTERPRISE_DATA_DIR=str(data), SAG_ENTERPRISE_LAN_IP="127.0.0.1",
               SAG_ENTERPRISE_PORT=str(port), XDG_CONFIG_HOME=str(root / "config"), APPDATA=str(root / "config"))
    owner_password = frozen.password if frozen else secrets.token_urlsafe(24)

    def app(*command, password=None):
        try:
            return subprocess.run([str(bundle / "app.sh"), *command], env=env, check=True, text=True,
                                  input=password + "\n" if password is not None else None,
                                  stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=300).stdout.strip()
        except subprocess.CalledProcessError as error:
            diagnostic = error.stderr.strip().replace(str(root), "<临时实例>").replace(str(bundle), "<部署包>")
            raise RuntimeError(f"app.sh {command[0]} failed ({error.returncode}): {diagnostic}") from None

    def admin(*command, password=None):
        if bundle:
            return app("enterprise", "--data-dir", str(data), *command, password=password)
        return subprocess.run([str(binary), "enterprise", "--data-dir", str(data), *command],
                              env=env, check=True, text=True, capture_output=True, timeout=60,
                              input=password + "\n" if password is not None else None).stdout.strip()

    tenant_ids = {label: str(uuid5(NAMESPACE_URL, f"{SEED}-{label}")) for label in ("A", "B")}
    if not reuse:
        init = app if bundle else admin
        init("init", "--login", "p0-owner", "--tenant", "企业基线甲", "--tenant-id", tenant_ids["A"],
             "--password-stdin", password=owner_password)
        admin("add-tenant", "--tenant-id", tenant_ids["B"], "--tenant", "企业基线乙", "--owner", "p0-owner")
    audit_sample = None
    if not reuse and (args.audit_export or frozen):
        labels = tenant_ids if frozen else [args.ingest_tenant]
        for history_label in labels:
            # This disposable database has not started serving. Seed history only,
            # never count these rows towards A2.2 business traffic.
            stamp = (int(time.time()) // 86400 - 1) * 86400
            with sqlite3.connect(data / "control.sqlite") as db:
                db.executemany("""INSERT INTO audit_logs
                    (tenant_id,actor_type,actor_id,request_id,action,resource_id,created_at)
                    VALUES(?,'deployment','fixture',?,'fixture_history','fixture',?)""",
                    [(tenant_ids[history_label], f"history-{history_label}-{i}", stamp) for i in range(5000)])
                ids = [str(row[0]) for row in db.execute(
                    "SELECT id FROM audit_logs WHERE action='fixture_history' AND tenant_id=? ORDER BY id DESC", (tenant_ids[history_label],))]
                assert len(ids) == 5000
                audit_sample = {"from": stamp, "to": stamp + 1, "action": "fixture_history",
                                "ids_sha256": hashlib.sha256(",".join(ids).encode()).hexdigest()}
            db.close()
            if frozen:
                frozen.history[history_label] = audit_sample
    if frozen:
        audit_sample = frozen.history[args.ingest_tenant] if args.audit_export else None
    ca, certificate = data / "tls/enterprise-ca.crt", data / "tls/server.crt"
    server = None
    relay = None
    proxy = None
    proxy_port = None
    model = None
    audit_keys = {}
    diagnostics = {}
    try:
        if args.offline:
            relay = TlsRelay(port, root / "network-blocked")
            threading.Thread(target=relay.serve_forever, daemon=True).start()
        origin = f"https://{listen_ip}:{relay.server_address[1] if relay else port}"
        if bundle and not relay and not args.proxy:
            app("start")
        else:
            key, certificate = root / "tls.key", root / "tls.crt"
            openssl = shutil.which("openssl")
            if not openssl:
                raise RuntimeError("openssl is required with --binary")
            subprocess.run([openssl, "req", "-new", "-x509", "-newkey", "rsa:2048", "-nodes",
                            "-days", "1", "-subj", f"/CN={listen_ip}", "-addext", f"subjectAltName=IP:{listen_ip}",
                            "-keyout", str(key), "-out", str(certificate)], check=True, capture_output=True)
            ca = certificate
            if args.proxy:
                ready = root / f"proxy-{uuid4()}.json"
                with (root / "proxy.log").open("wb") as log:
                    proxy = subprocess.Popen(
                        ["node", str(Path(__file__).with_name("enterprise-p0-proxy.cjs").resolve())],
                        env=env, stdin=subprocess.PIPE, text=True, stdout=log, stderr=log,
                    )
                    proxy.stdin.write(json.dumps({"backend": port, "host": listen_ip, "certificate": str(certificate),
                                                   "key": str(key), "ready": str(ready),
                                                   "trace": str(args.output / "proxy-transport.ndjson")
                                                   if args.mixed else None}))
                    proxy.stdin.close()
                until = time.monotonic() + 10
                while not ready.exists() and proxy.poll() is None and time.monotonic() < until:
                    time.sleep(0.05)
                if not ready.exists():
                    raise RuntimeError("temporary TLS terminator failed to start")
                proxy_port = json.loads(ready.read_text())["port"]
                origin = f"https://{listen_ip}:{proxy_port}"
            with (root / "server.log").open("wb") as log:
                command = [str(binary), "enterprise", "--data-dir", str(data), "serve",
                           "--host", backend_ip, "--port", str(port), "--origin", origin]
                if not proxy:
                    command.extend(["--tls-cert", str(certificate), "--tls-key", str(key)])
                if getattr(args, "debug_service", False):
                    from enterprise_p0_debug import DebugService
                    server = DebugService(command, binary, env, log, args.output, args.service_cpus)
                    diagnostics["debugger"] = "gdb, local diagnostic only"
                else:
                    if args.service_cpus:
                        command = ["taskset", "--cpu-list", args.service_cpus, *command]
                    server = subprocess.Popen(command, env=env, stdout=log, stderr=log)
            wait_for_https(origin, ca, server)
            diagnostics["service_cpus"] = sorted(os.sched_getaffinity(server.pid))
            diagnostics["browser_cpu_list"] = args.browser_cpus
            diagnostics["service_fd_limit"] = next(
                (line.split()[3] for line in Path(f"/proc/{server.pid}/limits").read_text().splitlines()
                 if line.startswith("Max open files")), None)
        print("Disposable HTTPS instance ready", flush=True)
        accounts, fixture, helpers = {}, {}, {}
        if args.mixed:
            model = frozen.model if frozen else FixtureModel()
        if reuse:
            accounts, fixture, helpers, audit_keys = frozen.state
        else:
            for label, tenant in tenant_ids.items():
                if model:
                    admin("configure-model", "--tenant-id", tenant, "--kind", "answer", "--url", model.endpoint,
                          "--model", "enterprise-load-fixture", "--key-stdin", password=secrets.token_urlsafe(24))
                owner, folders, files = prepare_tenant(origin, ca, owner_password, tenant, label, args.documents_per_folder, single_term=frozen is not None)
                if getattr(args, "load_reduction", False):
                    check_timing_response(owner, folders[0], files[0])
                    print(f"Tenant {label}: A3 API timings verified", flush=True)
                fixture[label] = {"tenant_id": tenant, "folders": folders, "files": files}
                accounts[label] = []
                for index in range(args.accounts_per_tenant):
                    login = f"p0-{label.lower()}-{index + 1:03}"
                    password = secrets.token_urlsafe(24)
                    admin("add-user", "--login", login, "--password-stdin", password=password)
                    invite = owner.call("invite", {"login": login})["member_id"]
                    invitee = Client(origin, ca).login(login, password)
                    invitee.call("accept", {"member_id": invite}, scoped=False)
                    invitee.call("logout", {}, scoped=False)
                    accounts[label].append({"login": login, "password": password, "tenantLabel": label,
                                            "tenantId": tenant, "folder": folders[0]["name"]})
                print(f"Tenant {label}: {len(files)} indexed files, {len(accounts[label])} accounts", flush=True)
                if model:
                    switcher = Client(origin, ca).login("p0-owner", owner_password).switch(tenant)
                    created = owner.call("api/keys/create", {"name": "A2.2", "folders": [folders[0]["id"]]})
                    audit_keys[label] = next(key["id"] for key in owner.call("api/keys") if key["prefix"] == created["key"][:12])
                    helpers[label] = {"api_key": created["key"], "reader": owner.credentials(),
                                      "switcher": switcher.credentials(), "file": dict(files[0], answer=ANSWER)}

                if frozen:
                    from enterprise_p0_corpus import add_samples
                    fixture[label]["additional"] = add_samples(owner, folders[-2]["id"], label, files[-1])
            if frozen:
                frozen.state = accounts, fixture, helpers, audit_keys

        for label, other in (("A", "B"), ("B", "A")):
            if not args.documents_per_folder:
                continue
            own = fixture[label]["files"][0]
            foreign = fixture[other]["files"][0]
            for account in accounts[label]:
                account["isolation"] = {"tenantId": account["tenantId"], "ownTerm": own["term"],
                                        "otherTerm": foreign["term"], "ownId": own["id"],
                                        "otherId": foreign["id"], "ownSha": own["sha256"]}
        transport = ("HTTPS termination followed by loopback HTTP" if proxy else
                     "TLS through a transparent TCP relay" if relay else "direct HTTPS")
        write_json(args.output / "fixture.json", {
            "seed": SEED, "marker": "single-token-v2" if frozen else "camel-v1", "bundle_version": metadata.get("enterprise_version"), "cli_sha256": cli_hash,
            "bundle_source": metadata.get("source_checkout_commit"), "visible_cpus": sorted(os.sched_getaffinity(0)),
            "transport": transport,
            "listen_ip": listen_ip,
            "browser_driver": "external worker" if args.browser_worker else "local process",
            "diagnostics": diagnostics,
            **({"audit_sample": audit_sample} if audit_sample else {}),
            "accounts_per_tenant": args.accounts_per_tenant,
            "folder_acl": "owner: manage, tenant members: read", "tenants": fixture,
            **({"ingest_tenant": args.ingest_tenant, "docling_manifest_sha256": docling_hash} if args.ingest_tenant else {}),
        })
        runner = Path(__file__).with_name("enterprise-p0-idle-browser.cjs").resolve()
        failed = False
        for round_no in range(1, args.rounds + 1):
            for tier_index, tier in enumerate(args.tiers):
                if args.split and tier > 1:
                    selected = [person for pair in zip(accounts["A"], accounts["B"]) for person in pair][:tier]
                else:
                    selected = accounts["A"][:tier]
                payload = {
                    "origin": origin, "accounts": selected, "certificate": str(certificate),
                    "browserPath": str(args.browser) if args.browser_worker else str(args.browser.resolve(strict=True)),
                    "report": str(args.output / f"round-{round_no}-pages-{tier}.json"),
                    "warmupSeconds": args.warmup, "steadySeconds": args.steady,
                    "offlineSeconds": args.offline, "checkIsolation": args.documents_per_folder > 0,
                    "offlineMarker": str(relay.blocked) if relay else None,
                }
                if model:
                    selected_helpers = {label: helpers[label] for label in {item["tenantLabel"] for item in selected}}
                    if reuse or round_no > 1 or tier_index > 0:
                        # Each browser process advances the independent switch session.
                        # Start the next window with fresh sessions and known scope versions.
                        for label, helper in selected_helpers.items():
                            for use in ("reader", "switcher"):
                                session = Client(origin, ca).login("p0-owner", owner_password)
                                helper[use] = session.switch(tenant_ids[label]).credentials()
                    payload["commonLoad"] = {
                        "ca": str(ca), "drainSeconds": args.drain,
                        "helpers": selected_helpers,
                        "loadReduction": args.load_reduction,
                        "mixedReport": str(args.output / f"round-{round_no}-pages-{tier}-mixed.json"),
                    }
                    if getattr(args, "incident_replay", False):
                        payload["commonLoad"]["incidentReplay"] = True
                    if args.ingest_tenant:
                        label = args.ingest_tenant
                        writer = Client(origin, ca).login("p0-owner", owner_password).switch(tenant_ids[label])
                        payload["commonLoad"]["ingest"] = {
                            **({"auditSample": audit_sample} if audit_sample else {}),
                            "tenant": label, "writer": writer.credentials(), "folder": fixture[label]["folders"][-1]["id"],
                            "runId": f"Round{round_no}Pages{tier}",
                            "report": str(args.output / f"round-{round_no}-pages-{tier}-interference.json"),
                        }
                print(f"Round {round_no}, {tier} pages", flush=True)
                stop, samples = threading.Event(), []
                sampler = None
                if server:
                    sampler = threading.Thread(target=observe_service, args=(server, port, stop, samples, proxy_port))
                    sampler.start()
                try:
                    command = [str(args.browser_worker.resolve(strict=True))] if args.browser_worker else ["node", str(runner)]
                    if args.browser_cpus:
                        command = ["taskset", "--cpu-list", args.browser_cpus, *command]
                    ramp_budget = 375 if args.load_reduction else 0
                    result = subprocess.run(command, input=json.dumps(payload), text=True,
                                            timeout=args.warmup + args.steady + args.drain + ramp_budget + (tier * 30) + 120)
                finally:
                    stop.set()
                    if sampler:
                        sampler.join()
                        write_json(args.output / f"round-{round_no}-pages-{tier}-service.json", samples)
                    exited = record_early_exit(server, args.output, cli_hash)
                if exited:
                    return True
                failed |= result.returncode != 0
                if getattr(args, "incident_replay", False):
                    report = json.loads(Path(payload["commonLoad"]["mixedReport"]).read_text())
                    if report.get("workload") != "incident-replay" or len(report["requests"]) != 1394:
                        raise RuntimeError("missing incident replay evidence")
                if audit_sample and not result.returncode:
                    # A worker running the old A2.3 script must not silently pass A2.4.
                    report = json.loads(Path(payload["commonLoad"]["ingest"]["report"]).read_text())
                    exports = report.get("exports", [])
                    if (report.get("workload") != "A2.4" or not report.get("exportsMet")
                            or len(exports) != (args.steady + 59) // 60
                            or any(not row["ok"] or row["duration_ms"] > 30000
                                   or row["ids_sha256"] != audit_sample["ids_sha256"]
                                   or row["planned_at"] != report["start"] + i * 60000
                                   for i, row in enumerate(exports))):
                        raise RuntimeError("missing or invalid A2.4 export report")
        return failed
    finally:
        if relay:
            relay.shutdown()
            relay.server_close()
        if proxy and proxy.poll() is None:
            proxy.terminate()
            try:
                proxy.wait(timeout=5)
            except subprocess.TimeoutExpired:
                proxy.kill()
                proxy.wait()
        if bundle and not relay and not args.proxy:
            app("stop")
        elif server and server.poll() is None:
            server.terminate()
            try:
                server.wait(timeout=15)
            except subprocess.TimeoutExpired:
                server.kill()
                server.wait()
        if args.proxy:
            log = root / "server.log"
            if log.is_file():
                for line in log.read_text(errors="replace").splitlines():
                    limit = line.removeprefix("企业回环 HTTP 连接上限：")
                    if limit != line and limit.isdecimal():
                        write_json(args.output / "http-connection-limit.json", {"limit": int(limit)})
                        break
        else:
            log = data / ".launcher/enterprise.log" if bundle and not relay else root / "server.log"
            if log.is_file():
                for line in log.read_text(errors="replace").splitlines():
                    limit = line.removeprefix("企业直连 HTTPS 连接上限：")
                    if limit != line and limit.isdecimal():
                        write_json(args.output / "tls-connection-limit.json", {"limit": int(limit)})
                        break
                    if line in ("P1-4 direct TLS comparison, connection limit: 64",
                                "P1-4 direct TLS comparison, connection limit: 96"):
                        write_json(args.output / "experimental-tls-limit.json", {"limit": int(line.split()[-1])})
                        break
        if model:
            if not frozen:
                model.shutdown()
                model.server_close()
            database = (data / "control.sqlite").as_uri() + "?mode=ro"
            with sqlite3.connect(database, uri=True) as control:
                audits = {
                    label: control.execute(
                        "SELECT count(*) FROM audit_logs WHERE actor_type='api_key' AND actor_id=? AND action='/v1/search'",
                        (key_id,),
                    ).fetchone()[0] for label, key_id in audit_keys.items()
                }
            write_json(args.output / "mixed-service-evidence.json", {"model_fixture": model.counts,
                                                                    "api_search_audits": audits})


def wait_for_https(origin, certificate, server):
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}),
        urllib.request.HTTPSHandler(context=ssl.create_default_context(cafile=str(certificate))))
    until = time.monotonic() + 25
    while server.poll() is None and time.monotonic() < until:
        try:
            with opener.open(origin, timeout=1) as response:
                if response.status == 200:
                    return
        except OSError:
            time.sleep(0.2)
    raise RuntimeError("disposable HTTPS service failed to start")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    executable = parser.add_mutually_exclusive_group(required=True)
    executable.add_argument("--bundle", type=Path)
    executable.add_argument("--binary", type=Path, help="run a CLI outside a published package")
    parser.add_argument("--browser", type=Path, required=True)
    parser.add_argument("--listen-ip", type=ipaddress.IPv4Address, default=ipaddress.IPv4Address("127.0.0.1"),
                        help="interface address for a disposable service and external browser worker")
    parser.add_argument("--browser-worker", type=Path,
                        help="executable that forwards browser input on stdin and copies reports back")
    parser.add_argument("--output", type=Path, required=True, help="new directory for reports")
    parser.add_argument("--tiers", type=int, nargs="+", default=[1, 10, 30])
    parser.add_argument("--split", action="store_true", help="spread tiers above one page across both tenants")
    parser.add_argument("--accounts-per-tenant", type=int, default=100)
    parser.add_argument("--documents-per-folder", type=int, default=100)
    parser.add_argument("--rounds", type=int, default=3)
    parser.add_argument("--warmup", type=int, default=120)
    parser.add_argument("--steady", type=int, default=600, help="steady time, or recovery time for A2.6")
    parser.add_argument("--offline", type=int, default=10)
    parser.add_argument("--service-cpus", help="Linux taskset CPU list for the disposable service")
    parser.add_argument("--browser-cpus", help="Linux taskset CPU list for the browser and driver")
    parser.add_argument("--mixed", action="store_true", help="add scheduled A2.2 business traffic")
    parser.add_argument("--load-reduction", action="store_true", help="run sixty-second A2.6 steps and then recover at the original rate")
    parser.add_argument("--audit-export", action="store_true", help="A2.4: add a fresh snapshot and 5000-row export every minute")
    parser.add_argument("--ingest-tenant", choices=["A", "B"], help="add A2.3 uploads and index/convert checks for this tenant")
    parser.add_argument("--proxy", action="store_true", help="terminate TLS before the loopback HTTP backend")
    parser.add_argument("--drain", type=int, default=60, help="observe idle traffic after the A2.2 request window")
    parser.add_argument("--debug-service", action="store_true",
                        help="record fault stacks for a disposable loopback CLI with GDB (diagnostic only)")
    parser.add_argument("--incident-replay", action="store_true",
                        help="local only, replay recovery seconds [150,180) and [540,570) at original load")
    args = parser.parse_args()
    if args.debug_service and (not args.binary or args.browser_worker or str(args.listen_ip) != "127.0.0.1"):
        parser.error("debug service requires a new local --binary instance")
    if args.debug_service and (not shutil.which("gdb") or not hasattr(os, "pidfd_open")
                               or not hasattr(signal, "pidfd_send_signal")):
        parser.error("debug service requires GDB and Linux Python with pidfds, try /usr/bin/python3")
    if args.incident_replay and (not args.binary or args.browser_worker or args.load_reduction or
                                 args.ingest_tenant or args.audit_export or args.offline or not args.mixed or
                                 not args.proxy or not args.split or args.steady != 60 or args.rounds != 1 or
                                 args.tiers != [30] or args.documents_per_folder != 100):
        parser.error("incident replay requires one local 30-page mixed proxy split, 100 files/folder, "
                     "60 seconds, no disconnect or other workload")
    if args.browser_worker and (args.listen_ip.is_loopback or args.bundle or args.offline or args.browser_cpus):
        parser.error("an external worker requires --binary, a LAN --listen-ip and --offline 0; set worker CPU affinity on that host")
    if not args.browser_worker and not args.listen_ip.is_loopback:
        parser.error("use --browser-worker for the LAN load path")
    if args.listen_ip.is_unspecified or args.listen_ip.is_multicast:
        parser.error("use a specific local unicast interface address")
    max_accounts = (max(args.tiers) + 1) // 2 if args.split else max(args.tiers)
    if (min(args.tiers) < 1 or max(args.tiers) > 100 or len(set(args.tiers)) != len(args.tiers)
            or not max_accounts <= args.accounts_per_tenant <= 100 or args.rounds < 1
            or args.warmup < 0 or args.steady < 25 or args.offline < 0 or args.documents_per_folder < 0):
        parser.error("invalid tier or fixture parameters")
    if args.service_cpus and args.bundle and not args.offline and not args.proxy:
        parser.error("set service affinity with --binary or with the temporary fault relay")
    if args.drain < 0 or (args.mixed and args.documents_per_folder < 1):
        parser.error("invalid drain time or missing A2.2 seed document")
    if args.audit_export and not args.ingest_tenant:
        parser.error("A2.4 requires --ingest-tenant A or B")
    if args.ingest_tenant and (not args.mixed or not args.split or min(args.tiers) < 2 or args.drain < 1):
        parser.error("A2.3 requires --mixed, --split, two tenants and a drain window")
    if args.load_reduction and (not args.mixed or args.ingest_tenant or args.offline):
        parser.error("A2.6 load reduction requires --mixed --offline 0 and a separate run from A2.3")
    if args.proxy and args.offline:
        parser.error("pass --offline 0 for the TLS-terminating proxy workload")
    if args.load_reduction:
        # The driver cannot enter the ramp without API control timings. Reject a
        # plain release before provisioning users or starting the browser worker.
        # This is only a preflight. Actual timings are still checked per response.
        binary = args.bundle / "src-tauri/bin/sag" if args.bundle else args.binary
        with binary.open("rb") as stream, mmap.mmap(stream.fileno(), 0, access=mmap.ACCESS_READ) as image:
            if image.find(b"x-sag-test-a3-timing") < 0:
                parser.error("A2.6 requires the isolated A3 timing build, missing x-sag-test-a3-timing")
        if os.environ.get("SAG_TEST_A3_TIMING") != "1":
            parser.error("enable SAG_TEST_A3_TIMING=1 for the isolated A2.6 service")
    args.output = args.output.absolute()
    args.output.mkdir(mode=0o700, parents=True, exist_ok=False)
    with tempfile.TemporaryDirectory(prefix="sag-p0-instance-") as directory:
        return int(run(args, Path(directory)))


if __name__ == "__main__":
    raise SystemExit(main())
