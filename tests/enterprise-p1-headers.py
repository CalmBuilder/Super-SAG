"""Collect the P1-1 response matrix from disposable HTTPS deployments."""
import argparse
import importlib.util
import json
import re
import tempfile
import urllib.error
import urllib.request
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

spec = importlib.util.spec_from_file_location("idle", Path(__file__).with_name("enterprise-p0-idle-e2e.py"))
idle = importlib.util.module_from_spec(spec)
spec.loader.exec_module(idle)
HEADERS = ("Content-Type", "Cache-Control", "Content-Security-Policy", "Referrer-Policy",
           "X-Content-Type-Options", "Permissions-Policy", "Strict-Transport-Security")


def probe(owner, file):
    result = {}
    state = owner.state
    headers = {"Origin": owner.origin, "X-Sag-Tenant": state["tenant_id"],
               "X-Sag-Scope": str(state["scope_version"])}

    def fetch(label, path, expected=200, client=owner):
        request = urllib.request.Request(owner.origin + path, headers=headers)
        try:
            response = client.opener.open(request, timeout=10)
        except urllib.error.HTTPError as error:
            response = error
        with response:
            assert response.status == expected, (label, response.status)
            result[label] = {key: response.headers.get(key) for key in HEADERS}
            return response.read(1 if label == "events" else -1)

    html = fetch("html", "/").decode()
    fetch("javascript", re.search(r'src="(/[^"]+\.js)"', html)[1])
    assert json.loads(fetch("json", "/enterprise/session"))["tenant_id"] == state["tenant_id"]
    error = fetch("error", "/enterprise/session", 401, idle.Client(owner.origin, owner.ca))
    assert b"sign_in_required" in error and b"/home/" not in error
    assert fetch("download", "/enterprise/file/download?file_id=" + file["id"])
    assert fetch("events", "/enterprise/events")
    for label, values in result.items():
        assert values["Strict-Transport-Security"] == "max-age=31536000", label
        assert values["X-Content-Type-Options"] == "nosniff", label
        if label in ("html", "javascript"):
            assert values["Permissions-Policy"] == "camera=(), microphone=(), geolocation=()", label
            assert "frame-ancestors 'self'" in values["Content-Security-Policy"]
            assert values["Referrer-Policy"] == "no-referrer"
        else:
            assert values["Cache-Control"] == "no-store", label
    return result


def collect(binary, proxy, root):
    args = SimpleNamespace(binary=binary, bundle=None, proxy=proxy, listen_ip="127.0.0.1",
                           service_cpus=None, browser_cpus=None, browser_worker=None,
                           audit_export=False, mixed=False, rounds=0, offline=0, ingest_tenant=None,
                           output=root, accounts_per_tenant=0, documents_per_folder=1)
    prepare = idle.prepare_tenant
    matrix = {}

    def observe(origin, ca, password, tenant, label, count, **kwargs):
        owner, folders, files = prepare(origin, ca, password, tenant, label, count, **kwargs)
        if label == "A":
            owner.ca = ca
            matrix.update(probe(owner, files[0]))
        return owner, folders, files

    with patch.object(idle, "prepare_tenant", observe):
        idle.run(args, root)
    return matrix


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    options = parser.parse_args()
    evidence = {"sha256": idle.sha256(options.binary)}
    for proxy in (False, True):
        with tempfile.TemporaryDirectory(prefix="sag-header-") as tmp:
            evidence["proxy" if proxy else "direct"] = collect(options.binary, proxy, Path(tmp))
    with options.output.open("x") as report:
        json.dump(evidence, report, indent=2)
