"""A2.2–A2.4 on one stopped disposable image. No production data or saved logins."""
import argparse
import gzip
import hashlib
import os
import subprocess
import importlib.util
import ipaddress
import json
import secrets
import shutil
import tempfile
import time
from pathlib import Path
from types import SimpleNamespace

spec = importlib.util.spec_from_file_location("idle", Path(__file__).with_name("enterprise-p0-idle-e2e.py"))
idle = importlib.util.module_from_spec(spec)
spec.loader.exec_module(idle)


def digest(root):
    h = hashlib.sha256()
    for path in sorted(root.rglob("*")):
        if path.is_symlink():
            raise ValueError("unexpected symbolic link")
        if path.is_file():
            h.update(path.relative_to(root).as_posix().encode() + b"\0")
            h.update(bytes.fromhex(idle.sha256(path)))
    return h.hexdigest()


def cases(smoke, focused=False, proxy_only=False):
    if proxy_only:
        yield "A2.4", 30, True, "B", True, 1
        return
    if focused:
        # Repeat only the affected two-tenant scenario, once per transport.
        yield "A2.4", 10, True, "A", False, 1
        yield "A2.4", 30, True, "B", True, 1
        return
    if smoke:
        yield "A2.4", 2, True, "A", False, 1
        yield "A2.4", 2, True, "B", True, 1
        return
    for iteration in range(1, 4):
        for scenario in ("A2.4", "A2.2", "A2.3"):
            for tier in ([1, 10, 30] if scenario == "A2.2" else [10, 30]):
                for split, writer in ([(False, None)] + ([(True, None)] if tier > 1 else [])
                                      if scenario == "A2.2" else [(True, "A"), (True, "B")]):
                    for proxy in (False, True):
                        yield scenario, tier, split, writer, proxy, iteration


def assess(directory, tier, scenario, smoke, local=False):
    def read(suffix):
        return json.loads((directory / f"round-1-pages-{tier}{suffix}.json").read_text())

    browser, mixed, service = read(""), read("-mixed"), read("-service")
    evidence = json.loads((directory / "mixed-service-evidence.json").read_text())
    groups = browser["groups"]
    isolated = [p for p in browser["pages"] if "isolation" in p]
    isolation = ({p["tenant"] for p in isolated} == set(groups)
                 and all(p["isolation"]["passed"] for p in isolated))
    errors = sorted({r.get("error", "unknown") for r in mixed["requests"] if not r.get("ok")})
    critical = any(e.endswith("mismatch") or e in ("duplicate_conversation", "download_digest") for e in errors)
    audit = all(evidence["api_search_audits"][t] >= sum(
        r["tenant"] == t and r["operation"] == "api" and bool(r.get("ok")) for r in mixed["requests"]
    ) for t in groups)
    worker = browser.get("worker", {})
    outcome = dict(planned=len(mixed["requests"]), completed=sum(bool(r.get("ok")) for r in mixed["requests"]),
                   errors=errors, audit=audit, isolation=isolation, mixed=mixed["all_met"],
                   browser=browser["browser"], sustained=sum(g["sustained"] for g in groups.values()),
                   tcp_max_ms=None if local else max(worker["tcp_connect_ms"]),
                   peak_rss_kib=max(r["service_rss_kib"] for r in service))
    if (not local and worker.get("platform") != "win32") or not isolation or critical or not audit:
        raise RuntimeError("worker identity, isolation, content or audit failed")
    if not smoke and (outcome["planned"] != 13940 or browser["steadySeconds"] != 600
                      or browser["warmupSeconds"] != 120):
        raise RuntimeError("unexpected measurement window")
    if scenario != "A2.2":
        ingest = read("-interference")
        outcome.update(uploads=ingest["completed"], recovered=ingest["recovered"])
        if ingest["workload"] != scenario or not smoke and ingest["planned"] != 40:
            raise RuntimeError("unexpected upload workload")
        if scenario == "A2.4":
            exports = ingest["exports"]
            outcome.update(exports=sum(bool(row["ok"]) for row in exports), exports_met=ingest["exportsMet"])
            if not ingest["exportsMet"] or len(exports) != (1 if smoke else 10):
                raise RuntimeError("export validation failed")
    return outcome


def execute(args, root, frozen, snapshot):
    out = args.output
    out.mkdir(parents=True)
    scope = Path("/sys/fs/cgroup") / Path("/proc/self/cgroup").read_text().strip().split(":")[-1].lstrip("/")
    limit = (scope / "memory.max").read_text().strip()
    if not args.smoke and (limit != "8589934592" or os.sched_getaffinity(0) != set(range(4))):
        raise RuntimeError("A1 needs 4 CPUs and 8 GiB")
    idle.write_json(out / "host.json", dict(memory_max=limit, platform=os.uname().release,
        cpu=Path("/proc/cpuinfo").read_text().split("model name")[1].splitlines()[0],
        disks=subprocess.check_output(["lsblk", "-dn", "-o", "NAME,ROTA,MODEL"], text=True).splitlines(),
        scripts={f.name: idle.sha256(f) for mask in ("enterprise-p0-*", "enterprise_p0_*.py")
                 for f in Path(__file__).parent.glob(mask) if f.is_file()}))
    args.output = out / "prepare"
    args.output.mkdir()
    args.rounds = 0
    idle.run(args, root, frozen)
    data = root / "data"
    expected = digest(data)
    shutil.copytree(data, snapshot)
    if digest(snapshot) != expected:
        raise RuntimeError("stopped image mismatch")
    frozen.prepared = True
    args.rounds = 1
    binary_hash = idle.sha256(args.binary)
    idle.write_json(out / "source.json", dict(data=expected, binary=binary_hash, smoke=args.smoke, focused=args.focused, proxy_only=args.proxy_only, local=bool(args.local_browser)))
    failed = False
    for scenario, tier, split, writer, proxy, iteration in cases(args.smoke, args.focused, args.proxy_only):
        while shutil.disk_usage(root).free < 1024**3:
            print(time.strftime("%FT%T"), "waiting for disk space", flush=True)
            time.sleep(120)
        if idle.sha256(args.binary) != binary_hash:
            raise RuntimeError("binary changed")
        with tempfile.TemporaryDirectory(dir=root) as retired:
            data.rename(Path(retired) / "previous")
        shutil.copytree(snapshot, data)
        if digest(data) != expected:
            raise RuntimeError("restored image mismatch")
        with frozen.model.lock:
            frozen.model.counts = dict.fromkeys(frozen.model.counts, 0)
        args.tiers, args.split, args.ingest_tenant = [tier], split, writer
        args.proxy, args.audit_export = proxy, scenario == "A2.4"
        name = "-".join([scenario, str(tier), "AB" if split else "A", writer or "common",
                         "proxy" if proxy else "direct", str(iteration)])
        args.output = out / name
        args.output.mkdir()
        print(time.strftime("%FT%T"), name, expected, flush=True)
        result = idle.run(args, root, frozen)
        failed |= result
        metrics = assess(args.output, tier, scenario, args.smoke, bool(args.local_browser))
        print(name, metrics, flush=True)
        with (out / "rounds.jsonl").open("a") as log:
            print(json.dumps(dict(name=name, worker_ok=not result, data=expected, ended=time.time(), **metrics)), file=log)
        # Keep full per-request evidence within the host disk budget.
        for file in args.output.iterdir():
            if file.stat().st_size >= 1024 ** 2 and file.suffix in (".json", ".ndjson"):
                packed = file.with_suffix(file.suffix + ".gz")
                partial = packed.with_suffix(".partial")
                with file.open("rb") as src, gzip.open(partial, "xb", compresslevel=3) as dest:
                    shutil.copyfileobj(src, dest)
                with gzip.open(partial, "rb") as check:
                    if hashlib.file_digest(check, "sha256").hexdigest() != idle.sha256(file):
                        raise RuntimeError("report compression mismatch")
                partial.rename(packed)
                file.unlink()
        if metrics["peak_rss_kib"] > 7 * 1024**2:
            raise RuntimeError("service memory pressure")
    return failed


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    driver = parser.add_mutually_exclusive_group(required=True)
    driver.add_argument("--browser-worker", type=Path)
    driver.add_argument("--local-browser", type=Path, help="Loopback diagnostic only")
    for key in ("binary", "output"):
        parser.add_argument("--" + key, required=True, type=Path)
    parser.add_argument("--listen-ip", required=True, type=ipaddress.IPv4Address)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--proxy-only", action="store_true", help="One 30-page proxy A2.4 regression")
    mode.add_argument("--smoke", action="store_true")
    mode.add_argument("--focused", action="store_true", help="One direct and one proxy A2.4 regression")
    args = parser.parse_args()
    args.output = args.output.resolve()
    args.bundle = args.browser_cpus = args.ingest_tenant = None
    if bool(args.local_browser) != args.listen_ip.is_loopback:
        parser.error("local diagnostics require loopback, external workers require a LAN address")
    args.browser = args.local_browser or Path("auto")
    if args.local_browser:
        args.browser_cpus = "4-11"
    args.service_cpus = "0-3"
    args.mixed = True
    args.proxy = args.load_reduction = args.audit_export = False
    args.offline = 0
    args.accounts_per_tenant, args.documents_per_folder = (2, 1) if args.smoke else (100, 100)
    args.warmup, args.steady, args.drain = (3, 25, 10) if args.smoke else (120, 600, 60)
    with (tempfile.TemporaryDirectory(prefix="sag-matrix-") as tmp,
          tempfile.TemporaryDirectory(prefix="sag-image-", dir="/dev/shm") as image):
        frozen = SimpleNamespace(model=idle.FixtureModel(), prepared=False, history={}, password=secrets.token_urlsafe(24))
        try:
            raise SystemExit(execute(args, Path(tmp), frozen, Path(image) / "snapshot"))
        finally:
            frozen.model.shutdown()
            frozen.model.server_close()
